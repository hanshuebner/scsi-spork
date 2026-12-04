//! Fixed VHD images (DSK-35 to DSK-39): footer validation and the mapping
//! of the disk data. A `.vhd` file without a footer is raw data (DSK-36a).

use spork_config::DeviceType;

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
    /// Disk type 3.
    Dynamic,
    /// Disk type 4.
    Differencing,
    /// Any disk type other than 2, 3 or 4.
    DiskType(u32),
    /// Current size 0 or above 4 TiB.
    Size(u64),
    /// Current size beyond the data in front of the footer.
    SizeBeyondFile,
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
    match be32(footer, 60) {
        2 => {}
        3 => return Err(VhdError::Dynamic),
        4 => return Err(VhdError::Differencing),
        t => return Err(VhdError::DiskType(t)),
    }
    let size = u64::from_be_bytes(footer[48..56].try_into().expect("8 bytes"));
    if size == 0 || size > MAX_SIZE {
        return Err(VhdError::Size(size));
    }
    if size > file_size - FOOTER_LEN as u64 {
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
    }))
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
        assert_eq!(parse_footer(&footer(size, 3), file), Err(VhdError::Dynamic));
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

    #[test]
    fn dsk_35_fixed_512_only() {
        assert!(accepted_for(DeviceType::Fixed, 512));
        assert!(!accepted_for(DeviceType::Fixed, 1024));
        assert!(!accepted_for(DeviceType::Removable, 512));
    }
}
