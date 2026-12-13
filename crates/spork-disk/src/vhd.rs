//! VHD images (DSK-35 to DSK-39): footer validation and the mapping of
//! the disk data, fixed and dynamic (DSK-36b). A `.vhd` file without a
//! footer is raw data (DSK-36a).

use spork_config::DeviceType;

use crate::store::{ImageStore, StoreError};

/// Length of the VHD footer at the end of the file.
pub const FOOTER_LEN: usize = 512;

/// Largest accepted current size (DSK-36).
pub const MAX_SIZE: u64 = 4 << 40;

/// Why a VHD was rejected (DSK-36, DSK-37).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum VhdError {
    /// The file is shorter than the footer.
    TooShort,
    /// Format version other than 1.0.
    Version(u32),
    Checksum,
    /// Disk type 4.
    Differencing,
    /// Any disk type other than 2, 3 or 4.
    DiskType(u32),
    /// Current size 0 or above 4 TiB.
    Size(u64),
    /// Current size beyond the data in front of the footer.
    SizeBeyondFile,
    /// The dynamic disk header (DSK-36b) cannot be read, lacks its
    /// cookie, fails its checksum, or describes a block table or block
    /// size the file cannot hold.
    DynamicHeader,
}

/// A validated fixed VHD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Vhd {
    /// Size of the disk data, which starts at file offset 0 (DSK-37).
    pub size: u64,
    /// Footer geometry: heads and sectors per track (DSK-38).
    pub heads: u8,
    pub sectors_per_track: u8,
    /// First 8 bytes of the UUID as lower-case hex (DSK-39).
    pub serial: [u8; 16],
    /// A dynamic VHD (DSK-36b): the offset of its dynamic disk header.
    pub dynamic: Option<u64>,
}

impl Vhd {
    /// Capacity in 512-byte blocks (DSK-37).
    pub fn blocks(&self) -> u64 {
        self.size / 512
    }

    /// The footer geometry when both values are non-zero (DSK-38), as
    /// (heads, sectors per track).
    pub fn geometry(&self) -> Option<(u8, u8)> {
        (self.heads != 0 && self.sectors_per_track != 0)
            .then_some((self.heads, self.sectors_per_track))
    }
}

/// A `.vhd` file is accepted only on a fixed disk with 512-byte blocks
/// (DSK-35).
pub fn accepted_for(device_type: DeviceType, block_size: u32) -> bool {
    device_type == DeviceType::Fixed && block_size == 512
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Validates the footer read from the last 512 bytes of a file of
/// `file_size` bytes (DSK-36, DSK-37): `None` when they carry no
/// `conectix` cookie, so the file is a raw image (DSK-36a).
pub fn parse_footer(footer: &[u8; FOOTER_LEN], file_size: u64) -> Result<Option<Vhd>, VhdError> {
    if file_size < FOOTER_LEN as u64 {
        return Err(VhdError::TooShort);
    }
    if &footer[0..8] != b"conectix" {
        return Ok(None);
    }
    let version = be32(footer, 12);
    if version != 0x0001_0000 {
        return Err(VhdError::Version(version));
    }
    let sum = footer
        .iter()
        .enumerate()
        .filter(|(i, _)| !(64..68).contains(i))
        .fold(0u32, |acc, (_, &b)| acc.wrapping_add(u32::from(b)));
    if !sum != be32(footer, 64) {
        return Err(VhdError::Checksum);
    }
    let dynamic = match be32(footer, 60) {
        2 => None,
        3 => Some(u64::from_be_bytes(
            footer[16..24].try_into().expect("8 bytes"),
        )),
        4 => return Err(VhdError::Differencing),
        t => return Err(VhdError::DiskType(t)),
    };
    let size = u64::from_be_bytes(footer[48..56].try_into().expect("8 bytes"));
    if size == 0 || size > MAX_SIZE {
        return Err(VhdError::Size(size));
    }
    // A dynamic VHD holds only its allocated blocks.
    if dynamic.is_none() && size > file_size - FOOTER_LEN as u64 {
        return Err(VhdError::SizeBeyondFile);
    }
    let mut serial = [0u8; 16];
    for (i, &b) in footer[68..76].iter().enumerate() {
        serial[2 * i] = b"0123456789abcdef"[usize::from(b >> 4)];
        serial[2 * i + 1] = b"0123456789abcdef"[usize::from(b & 0x0F)];
    }
    Ok(Some(Vhd {
        size,
        heads: footer[58],
        sectors_per_track: footer[59],
        serial,
        dynamic,
    }))
}

/// Length of the dynamic disk header (DSK-36b).
pub const HEADER_LEN: u64 = 1024;
/// A block table entry of a block that holds no data.
const UNALLOCATED: u32 = 0xFFFF_FFFF;

/// A dynamic VHD (DSK-36b), served read-only through its block table:
/// sectors of unallocated blocks, and those the block's sector bitmap
/// does not mark, read as zeros. It keeps only the last table entry it
/// read, so it adds a few bytes to a disk: a read reads the table entry
/// of each block it touches once and the bitmap bytes of its sectors.
pub struct DynamicVhd<S> {
    inner: S,
    size: u64,
    table: u64,
    entries: u32,
    block_bytes: u32,
    bitmap_bytes: u32,
    /// The last table entry read: block number and entry.
    last: Option<(u32, u32)>,
}

/// The fields of a checked dynamic disk header (DSK-36b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DynamicHeader {
    table: u64,
    entries: u32,
    block_bytes: u32,
    bitmap_bytes: u32,
}

impl DynamicHeader {
    /// Reads and checks the dynamic disk header of `v` in `inner`, in
    /// 64-byte pieces, so the caller's stack holds no 1 KiB buffer. It
    /// takes the image by reference: the reading future stays small.
    pub async fn read<S: ImageStore>(inner: &mut S, v: &Vhd) -> Result<Self, VhdError> {
        let at = v.dynamic.ok_or(VhdError::DynamicHeader)?;
        if at
            .checked_add(HEADER_LEN)
            .is_none_or(|end| end > inner.size())
        {
            return Err(VhdError::DynamicHeader);
        }
        let mut sum = 0u32;
        let mut head = [0u8; 40];
        let mut piece = [0u8; 64];
        let mut pos = 0usize;
        while pos < HEADER_LEN as usize {
            inner
                .read(at + pos as u64, &mut piece)
                .await
                .map_err(|_| VhdError::DynamicHeader)?;
            for (i, &b) in piece.iter().enumerate() {
                let o = pos + i;
                if o < head.len() {
                    head[o] = b;
                }
                if !(36..40).contains(&o) {
                    sum = sum.wrapping_add(u32::from(b));
                }
            }
            pos += piece.len();
        }
        if &head[0..8] != b"cxsparse" || !sum != be32(&head, 36) {
            return Err(VhdError::DynamicHeader);
        }
        let table = u64::from_be_bytes(head[16..24].try_into().expect("8 bytes"));
        let entries = be32(&head, 28);
        let block_bytes = be32(&head, 32);
        if block_bytes == 0 || block_bytes % 512 != 0 {
            return Err(VhdError::DynamicHeader);
        }
        let blocks = v.size.div_ceil(u64::from(block_bytes));
        let table_end = table.checked_add(u64::from(entries) * 4);
        if u64::from(entries) < blocks || table_end.is_none_or(|end| end > inner.size()) {
            return Err(VhdError::DynamicHeader);
        }
        // One bit per sector, in whole sectors.
        let bitmap_bytes = (block_bytes / 512).div_ceil(8).next_multiple_of(512);
        Ok(DynamicHeader {
            table,
            entries,
            block_bytes,
            bitmap_bytes,
        })
    }
}

impl<S: ImageStore> DynamicVhd<S> {
    /// Serves `inner`, a dynamic VHD `v` whose header [`DynamicHeader::read`]
    /// checked.
    pub fn new(inner: S, v: &Vhd, h: DynamicHeader) -> Self {
        DynamicVhd {
            inner,
            size: v.size,
            table: h.table,
            entries: h.entries,
            block_bytes: h.block_bytes,
            bitmap_bytes: h.bitmap_bytes,
            last: None,
        }
    }

    /// [`DynamicHeader::read`] and [`DynamicVhd::new`] in one.
    pub async fn open(mut inner: S, v: &Vhd) -> Result<Self, VhdError> {
        let h = DynamicHeader::read(&mut inner, v).await?;
        Ok(DynamicVhd::new(inner, v, h))
    }

    /// The table entry of `block`: the sector of its bitmap, or
    /// [`UNALLOCATED`].
    async fn entry(&mut self, block: u32) -> Result<u32, StoreError> {
        if let Some((b, e)) = self.last
            && b == block
        {
            return Ok(e);
        }
        if block >= self.entries {
            return Err(StoreError::Seek);
        }
        let mut e = [0u8; 4];
        self.inner
            .read(self.table + u64::from(block) * 4, &mut e)
            .await?;
        let e = u32::from_be_bytes(e);
        self.last = Some((block, e));
        Ok(e)
    }

    /// Reads `out` from byte `within` of an allocated block whose bitmap
    /// starts at `bitmap` and data at `data`: runs of marked sectors from
    /// the file, the others as zeros.
    async fn read_marked(
        &mut self,
        bitmap: u64,
        data: u64,
        within: u64,
        out: &mut [u8],
    ) -> Result<(), StoreError> {
        let end = within + out.len() as u64;
        let mut p = within;
        // The bitmap bytes of up to 256 sectors at a time.
        let mut bits = [0u8; 32];
        while p < end {
            let byte0 = p / 512 / 8;
            let nbytes = (((end - 1) / 512 / 8 - byte0 + 1) as usize).min(bits.len());
            self.inner.read(bitmap + byte0, &mut bits[..nbytes]).await?;
            let covered = ((byte0 + nbytes as u64) * 8 * 512).min(end);
            let marked = |s: u64| bits[(s / 8 - byte0) as usize] & (0x80 >> (s % 8)) != 0;
            while p < covered {
                let m = marked(p / 512);
                // The run of sectors with the same mark.
                let mut q = ((p / 512 + 1) * 512).min(covered);
                while q < covered && marked(q / 512) == m {
                    q = ((q / 512 + 1) * 512).min(covered);
                }
                let (a, b) = ((p - within) as usize, (q - within) as usize);
                if m {
                    self.inner.read(data + p, &mut out[a..b]).await?;
                } else {
                    out[a..b].fill(0);
                }
                p = q;
            }
        }
        Ok(())
    }
}

impl<S: ImageStore> ImageStore for DynamicVhd<S> {
    fn size(&self) -> u64 {
        self.size
    }

    /// The firmware never allocates in a dynamic VHD (DSK-36b).
    fn read_only(&self) -> bool {
        true
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        if offset
            .checked_add(buf.len() as u64)
            .is_none_or(|end| end > self.size)
        {
            return Err(StoreError::Seek);
        }
        let block_bytes = u64::from(self.block_bytes);
        let mut done = 0;
        while done < buf.len() {
            let pos = offset + done as u64;
            let block = u32::try_from(pos / block_bytes).map_err(|_| StoreError::Seek)?;
            let within = pos % block_bytes;
            let n = ((block_bytes - within) as usize).min(buf.len() - done);
            let entry = self.entry(block).await?;
            let out = &mut buf[done..done + n];
            if entry == UNALLOCATED {
                out.fill(0);
            } else {
                let bitmap = u64::from(entry) * 512;
                let data = bitmap + u64::from(self.bitmap_bytes);
                self.read_marked(bitmap, data, within, out).await?;
            }
            done += n;
        }
        Ok(())
    }

    async fn write(&mut self, _offset: u64, _data: &[u8]) -> Result<(), StoreError> {
        Err(StoreError::Write)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn footer(size: u64, disk_type: u32) -> [u8; FOOTER_LEN] {
        let mut f = [0u8; FOOTER_LEN];
        f[0..8].copy_from_slice(b"conectix");
        f[12..16].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        f[48..56].copy_from_slice(&size.to_be_bytes());
        f[56..58].copy_from_slice(&100u16.to_be_bytes());
        f[58] = 4;
        f[59] = 17;
        f[60..64].copy_from_slice(&disk_type.to_be_bytes());
        f[68..84].copy_from_slice(&[
            0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x23, 0x45, 0x67, 9, 9, 9, 9, 9, 9, 9, 9,
        ]);
        let sum = f.iter().fold(0u32, |a, &b| a.wrapping_add(u32::from(b)));
        f[64..68].copy_from_slice(&(!sum).to_be_bytes());
        f
    }

    #[test]
    fn dsk_36_dsk_37_dsk_38_dsk_39_valid_fixed_vhd() {
        let v = parse_footer(&footer(1 << 20, 2), (1 << 20) + 512)
            .unwrap()
            .unwrap();
        assert_eq!(v.blocks(), 2048);
        assert_eq!(v.geometry(), Some((4, 17)));
        assert_eq!(&v.serial, b"deadbeef01234567");
    }

    #[test]
    fn dsk_36_rejections() {
        let size = 1u64 << 20;
        let file = size + 512;
        assert_eq!(parse_footer(&footer(size, 2), 511), Err(VhdError::TooShort));
        assert_eq!(
            parse_footer(&footer(size, 4), file),
            Err(VhdError::Differencing)
        );
        assert_eq!(
            parse_footer(&footer(size, 5), file),
            Err(VhdError::DiskType(5))
        );
        assert_eq!(parse_footer(&footer(0, 2), file), Err(VhdError::Size(0)));
        assert_eq!(
            parse_footer(&footer(MAX_SIZE + 512, 2), u64::MAX),
            Err(VhdError::Size(MAX_SIZE + 512))
        );
        let mut bad = footer(size, 2);
        bad[100] ^= 1;
        assert_eq!(parse_footer(&bad, file), Err(VhdError::Checksum));
    }

    #[test]
    fn dsk_36a_no_cookie_is_raw_data() {
        let mut raw = footer(1 << 20, 2);
        raw[0] = b'C';
        assert_eq!(parse_footer(&raw, 1 << 20), Ok(None));
        assert_eq!(parse_footer(&[0; FOOTER_LEN], 1 << 20), Ok(None));
        assert_eq!(parse_footer(&[0; FOOTER_LEN], 511), Err(VhdError::TooShort));
    }

    #[test]
    fn dsk_37_size_beyond_file() {
        assert_eq!(
            parse_footer(&footer(1 << 20, 2), 1 << 20),
            Err(VhdError::SizeBeyondFile)
        );
    }

    extern crate std;

    /// An image in memory.
    struct Mem(std::vec::Vec<u8>);

    impl ImageStore for Mem {
        fn size(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_only(&self) -> bool {
            false
        }
        async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
            let o = offset as usize;
            buf.copy_from_slice(self.0.get(o..o + buf.len()).ok_or(StoreError::Seek)?);
            Ok(())
        }
        async fn write(&mut self, _offset: u64, _data: &[u8]) -> Result<(), StoreError> {
            Err(StoreError::Write)
        }
    }

    const BLOCK: usize = 4096;
    const SIZE: u64 = 16 * BLOCK as u64;

    /// A dynamic VHD of 16 blocks of 4 KiB: block 1 with sectors 0, 1
    /// and 5 marked, block 3 with all eight; the expected disk data.
    fn dynamic_image() -> (std::vec::Vec<u8>, std::vec::Vec<u8>) {
        let mut f = footer(SIZE, 3);
        f[16..24].copy_from_slice(&512u64.to_be_bytes());
        f[64..68].fill(0);
        let sum = f.iter().fold(0u32, |a, &b| a.wrapping_add(u32::from(b)));
        f[64..68].copy_from_slice(&(!sum).to_be_bytes());
        let mut img = f.to_vec();
        let mut h = [0u8; 1024];
        h[0..8].copy_from_slice(b"cxsparse");
        h[8..16].fill(0xFF);
        h[16..24].copy_from_slice(&1536u64.to_be_bytes());
        h[24..28].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        h[28..32].copy_from_slice(&16u32.to_be_bytes());
        h[32..36].copy_from_slice(&(BLOCK as u32).to_be_bytes());
        let sum = h.iter().fold(0u32, |a, &b| a.wrapping_add(u32::from(b)));
        h[36..40].copy_from_slice(&(!sum).to_be_bytes());
        img.extend_from_slice(&h);
        // The table: 16 entries, padded to sector 4.
        let mut table = [0xFFu8; 512];
        table[4..8].copy_from_slice(&4u32.to_be_bytes());
        table[12..16].copy_from_slice(&13u32.to_be_bytes());
        img.extend_from_slice(&table);
        let mut want = std::vec![0u8; SIZE as usize];
        for (sector_at, block, marks) in [(4usize, 1usize, 0b1100_0100u8), (13, 3, 0xFF)] {
            img.resize(sector_at * 512, 0);
            let mut bitmap = [0u8; 512];
            bitmap[0] = marks;
            img.extend_from_slice(&bitmap);
            for s in 0..8 {
                let fill = (block * 8 + s) as u8 | 0x80;
                img.extend_from_slice(&[fill; 512]);
                if marks & (0x80 >> s) != 0 {
                    let at = block * BLOCK + s * 512;
                    want[at..at + 512].fill(fill);
                }
            }
        }
        img.extend_from_slice(&f);
        (img, want)
    }

    fn open_dynamic(img: std::vec::Vec<u8>) -> Result<DynamicVhd<Mem>, VhdError> {
        let size = img.len() as u64;
        let f: [u8; FOOTER_LEN] = img[img.len() - FOOTER_LEN..].try_into().unwrap();
        let v = parse_footer(&f, size).unwrap().unwrap();
        assert_eq!(v.dynamic, Some(512));
        assert_eq!(v.blocks(), SIZE / 512);
        embassy_futures::block_on(DynamicVhd::open(Mem(img), &v))
    }

    #[test]
    fn dsk_36b_dynamic_vhd_reads_through_its_block_table() {
        let (img, want) = dynamic_image();
        let mut d = open_dynamic(img).unwrap();
        assert_eq!(d.size(), SIZE);
        assert!(d.read_only());
        let mut all = std::vec![0u8; SIZE as usize];
        embassy_futures::block_on(d.read(0, &mut all)).unwrap();
        assert_eq!(all, want);
        // Pieces across sector, run and block boundaries.
        for (at, len) in [
            (512, 1024),
            (4096 + 1024, 3072),
            (3584, 9216),
            (12288 + 512, 512),
        ] {
            let mut part = std::vec![0u8; len];
            embassy_futures::block_on(d.read(at, &mut part)).unwrap();
            assert_eq!(part, want[at as usize..at as usize + len], "{at} {len}");
        }
        let mut past = [0u8; 512];
        assert_eq!(
            embassy_futures::block_on(d.read(SIZE, &mut past)),
            Err(StoreError::Seek)
        );
        assert_eq!(
            embassy_futures::block_on(d.write(0, &[0; 512])),
            Err(StoreError::Write)
        );
    }

    #[test]
    fn dsk_36b_a_bad_dynamic_header_is_refused() {
        let (mut img, _) = dynamic_image();
        img[512 + 100] ^= 1;
        assert_eq!(open_dynamic(img).err(), Some(VhdError::DynamicHeader));
        let (mut img, _) = dynamic_image();
        img[512] = b'X';
        assert_eq!(open_dynamic(img).err(), Some(VhdError::DynamicHeader));
    }

    #[test]
    fn dsk_35_fixed_512_only() {
        assert!(accepted_for(DeviceType::Fixed, 512));
        assert!(!accepted_for(DeviceType::Fixed, 1024));
        assert!(!accepted_for(DeviceType::Removable, 512));
    }
}
