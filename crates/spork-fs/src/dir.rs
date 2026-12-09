//! Directories: entries in on-disk order with long names (FAT long file
//! name entries, exFAT file entry sets), attributes, size and first
//! cluster; path lookup.

use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::error::Error;
use crate::partition::{le16, le32, le64};
use crate::volume::{FsType, Next, Root, SectorBuf, Volume};

/// A name buffer that holds every name: 255 UTF-16 code units are at most
/// 765 bytes of UTF-8.
pub const NAME_BUF_LEN: usize = 765;

pub(crate) const ENTRY: usize = 32;
pub(crate) const ENTRIES_PER_SECTOR: u8 = (SECTOR_SIZE / ENTRY) as u8;

/// FAT/exFAT attribute bits of an entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Attributes(pub u8);

impl Attributes {
    pub const READ_ONLY: u8 = 0x01;
    pub const HIDDEN: u8 = 0x02;
    pub const SYSTEM: u8 = 0x04;
    pub const DIRECTORY: u8 = 0x10;
    pub const ARCHIVE: u8 = 0x20;

    pub fn is_dir(self) -> bool {
        self.0 & Self::DIRECTORY != 0
    }

    pub fn hidden(self) -> bool {
        self.0 & Self::HIDDEN != 0
    }

    /// The read-only attribute (CFG-080).
    pub fn read_only(self) -> bool {
        self.0 & Self::READ_ONLY != 0
    }
}

/// One directory entry. Its name went into the buffer passed to
/// [`DirIter::next`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct DirEntry {
    pub attributes: Attributes,
    /// File size in bytes; 0 for FAT directories.
    pub size: u64,
    /// Bytes holding written data: the exFAT valid data length, the size
    /// on FAT. Reads past it return zeros.
    pub valid_size: u64,
    /// First cluster; 0 when no cluster is allocated.
    pub first_cluster: u32,
    /// The clusters are consecutive and the FAT does not describe them
    /// (exFAT NoFatChain).
    pub contiguous: bool,
    /// Length of the UTF-8 name in bytes.
    pub name_len: usize,
    /// Last modification (PLT-198); [`spork_time::UNSET_STAMP`] where the
    /// entry has none.
    pub modified: spork_time::FatStamp,
    /// Where the entry lies in its directory.
    pub(crate) loc: Loc,
}

/// The directory slots of an entry: `count` consecutive 32-byte entries
/// from slot `index` of the directory `chain` (FAT: the long-name entries
/// and the short entry; exFAT: the entry set).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub(crate) struct Loc {
    pub(crate) chain: Chain,
    pub(crate) index: u32,
    pub(crate) count: u8,
}

/// The sectors a directory occupies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub(crate) enum Chain {
    /// FAT12/16 root directory.
    Fixed { lba: u64, sectors: u32 },
    /// A cluster chain; `count` consecutive clusters when the FAT does not
    /// describe it.
    Clusters { first: u32, count: Option<u32> },
}

/// A directory, ready to iterate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Dir {
    pub(crate) chain: Chain,
    /// The directory's own entry in its parent; `None` for the root.
    pub(crate) entry: Option<Loc>,
}

impl Dir {
    pub(crate) fn root(root: Root) -> Dir {
        let chain = match root {
            Root::Fixed { lba, sectors } => Chain::Fixed { lba, sectors },
            Root::Cluster(first) => Chain::Clusters { first, count: None },
        };
        Dir { chain, entry: None }
    }

    /// The directory `e` describes.
    pub fn of<E>(vol: &Volume, e: &DirEntry) -> Result<Dir, Error<E>> {
        if !e.attributes.is_dir() {
            return Err(Error::NotADirectory);
        }
        if !vol.valid_cluster(e.first_cluster) {
            return Err(Error::Corrupt);
        }
        let count = e
            .contiguous
            .then(|| e.size.div_ceil(vol.cluster_bytes()) as u32);
        Ok(Dir {
            chain: Chain::Clusters {
                first: e.first_cluster,
                count,
            },
            entry: Some(e.loc),
        })
    }

    /// An iterator from the first entry.
    pub fn iter(&self) -> DirIter {
        let (cluster, end) = match self.chain {
            Chain::Fixed { sectors, .. } => (0, sectors == 0),
            Chain::Clusters { first, count } => (first, count == Some(0)),
        };
        DirIter {
            chain: self.chain,
            cluster,
            sector: 0,
            slot: 0,
            hops: 0,
            mark: cluster,
            pos: 0,
            end,
            pushback: None,
            buf: SectorBuf::new(),
        }
    }
}

/// Position in a directory. It holds one sector buffer and no reference
/// to the volume or device, so it can be kept between calls and resumed.
pub struct DirIter {
    chain: Chain,
    cluster: u32,
    /// Sector within the cluster, or within a fixed root directory.
    sector: u32,
    /// Next entry within the sector.
    slot: u8,
    /// Clusters left behind; bounds the walk on a looping chain.
    hops: u32,
    /// The cluster reached after the last power-of-two number of hops:
    /// meeting it again means the chain loops (Brent's cycle detection),
    /// found within about twice the clusters up to and around the loop.
    mark: u32,
    /// Slot index of the raw entry returned next.
    pos: u32,
    end: bool,
    /// An entry read ahead while checking an exFAT entry set.
    pushback: Option<[u8; ENTRY]>,
    buf: SectorBuf,
}

impl DirIter {
    /// The next entry in on-disk order (CFG-062), its UTF-8 name in
    /// `name`; `Ok(None)` after the last entry.
    ///
    /// Deleted entries, volume labels, `.` and `..` and the exFAT
    /// allocation bitmap, up-case table and volume GUID entries are
    /// skipped. A name longer than `name` gives [`Error::NameTooLong`] and
    /// the next call continues after that entry; a buffer of
    /// [`NAME_BUF_LEN`] bytes holds every name.
    pub async fn next<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        name: &mut [u8],
    ) -> Result<Option<DirEntry>, Error<D::Error>> {
        if vol.fs_type() == FsType::ExFat {
            self.next_exfat(vol, dev, name).await
        } else {
            self.next_fat(vol, dev, name).await
        }
    }

    /// Slot index of the raw entry [`DirIter::raw`] returns next.
    pub(crate) fn pos(&self) -> u32 {
        self.pos
    }

    fn push_back(&mut self, e: [u8; ENTRY]) {
        self.pushback = Some(e);
        self.pos -= 1;
    }

    /// The next raw 32-byte entry, through the end of the directory's
    /// sectors.
    pub(crate) async fn raw<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
    ) -> Result<Option<[u8; ENTRY]>, Error<D::Error>> {
        if let Some(e) = self.pushback.take() {
            self.pos += 1;
            return Ok(Some(e));
        }
        if self.end {
            return Ok(None);
        }
        if self.slot == ENTRIES_PER_SECTOR {
            self.advance(vol, dev).await?;
            if self.end {
                return Ok(None);
            }
        }
        let lba = match self.chain {
            Chain::Fixed { lba, .. } => lba + u64::from(self.sector),
            Chain::Clusters { .. } => {
                if !vol.valid_cluster(self.cluster) {
                    return Err(Error::Corrupt);
                }
                vol.cluster_lba(self.cluster) + u64::from(self.sector)
            }
        };
        let s = self.buf.load(dev, lba).await?;
        let at = usize::from(self.slot) * ENTRY;
        let mut e = [0u8; ENTRY];
        e.copy_from_slice(&s[at..at + ENTRY]);
        self.slot += 1;
        self.pos += 1;
        Ok(Some(e))
    }

    /// Moves to the next sector of the directory.
    async fn advance<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
    ) -> Result<(), Error<D::Error>> {
        let sector = self.sector + 1;
        match self.chain {
            Chain::Fixed { sectors, .. } => {
                self.end = sector >= sectors;
            }
            Chain::Clusters { count, .. } => {
                if sector < vol.cluster_sectors() {
                    self.sector = sector;
                    self.slot = 0;
                    return Ok(());
                }
                if self.hops >= vol.clusters() {
                    return Err(Error::Corrupt);
                }
                let next = match count {
                    Some(n) if self.hops + 1 >= n => Next::End,
                    Some(_) => Next::Cluster(self.cluster + 1),
                    None => vol.next_cluster(dev, &mut self.buf, self.cluster).await?,
                };
                self.hops += 1;
                match next {
                    Next::End => self.end = true,
                    Next::Cluster(c) => {
                        if count.is_none() {
                            if c == self.mark {
                                return Err(Error::Corrupt);
                            }
                            if self.hops.is_power_of_two() {
                                self.mark = c;
                            }
                        }
                        self.cluster = c;
                        self.sector = 0;
                        self.slot = 0;
                    }
                }
                return Ok(());
            }
        }
        self.sector = sector;
        self.slot = 0;
        Ok(())
    }

    async fn next_fat<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        name: &mut [u8],
    ) -> Result<Option<DirEntry>, Error<D::Error>> {
        let mut lfn = [0u16; 20 * 13];
        // Ordinal of the long-name entry expected next; 0 when the long
        // name is complete or absent.
        let mut expect = 0u8;
        let mut lfn_units = 0usize;
        let mut lfn_sum = 0u8;
        let mut have_lfn = false;
        // Slot of the first long-name entry.
        let mut lfn_start = 0u32;
        loop {
            let Some(e) = self.raw(vol, dev).await? else {
                return Ok(None);
            };
            if e[0] == 0x00 {
                // No entries follow.
                self.end = true;
                return Ok(None);
            }
            if e[0] == 0xE5 {
                expect = 0;
                have_lfn = false;
                continue;
            }
            let attr = e[11];
            if attr & 0x3F == 0x0F {
                let ord = e[0] & 0x1F;
                if e[0] & 0x40 != 0 {
                    if ord == 0 || ord > 20 {
                        expect = 0;
                        have_lfn = false;
                        continue;
                    }
                    lfn_sum = e[13];
                    lfn_units = usize::from(ord) * 13;
                    lfn_start = self.pos - 1;
                } else if expect == 0 || ord != expect || e[13] != lfn_sum {
                    expect = 0;
                    have_lfn = false;
                    continue;
                }
                let base = (usize::from(ord) - 1) * 13;
                for (k, at) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30]
                    .into_iter()
                    .enumerate()
                {
                    lfn[base + k] = le16(&e, at);
                }
                expect = ord - 1;
                have_lfn = expect == 0;
                continue;
            }
            let long = have_lfn && expect == 0 && short_checksum(&e[0..11]) == lfn_sum;
            let short_at = self.pos - 1;
            let loc = if long {
                Loc {
                    chain: self.chain,
                    index: lfn_start,
                    count: (short_at - lfn_start + 1) as u8,
                }
            } else {
                Loc {
                    chain: self.chain,
                    index: short_at,
                    count: 1,
                }
            };
            expect = 0;
            have_lfn = false;
            if attr & 0x08 != 0 || e[0] == b'.' {
                continue;
            }
            let name_len = if long {
                let units = &lfn[..lfn_units];
                let len = units
                    .iter()
                    .position(|&u| u == 0x0000 || u == 0xFFFF)
                    .unwrap_or(units.len())
                    .min(255);
                utf16_to_utf8(&units[..len], name)
            } else {
                short_name(&e, name)
            };
            let Some(name_len) = name_len else {
                return Err(Error::NameTooLong);
            };
            let high = if vol.fs_type() == FsType::Fat32 {
                u32::from(le16(&e, 20)) << 16
            } else {
                0
            };
            let size = u64::from(le32(&e, 28));
            return Ok(Some(DirEntry {
                attributes: Attributes(attr),
                size,
                valid_size: size,
                first_cluster: high | u32::from(le16(&e, 26)),
                contiguous: false,
                name_len,
                modified: spork_time::FatStamp {
                    date: le16(&e, 24),
                    time: le16(&e, 22),
                    centis: 0,
                    utc: 0,
                },
                loc,
            }));
        }
    }

    async fn next_exfat<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        name: &mut [u8],
    ) -> Result<Option<DirEntry>, Error<D::Error>> {
        let mut units = [0u16; 255];
        'sets: loop {
            let Some(e) = self.raw(vol, dev).await? else {
                return Ok(None);
            };
            if e[0] == 0x00 {
                self.end = true;
                return Ok(None);
            }
            // File directory entry: in use, primary, type code 5.
            if e[0] != 0x85 {
                continue;
            }
            let secondaries = e[1];
            if !(2..=18).contains(&secondaries) {
                continue;
            }
            let loc = Loc {
                chain: self.chain,
                index: self.pos - 1,
                count: secondaries + 1,
            };
            let mut sum = 0u16;
            for (k, &b) in e.iter().enumerate() {
                if k != 2 && k != 3 {
                    sum = set_checksum(sum, b);
                }
            }
            let attributes = Attributes(le16(&e, 4) as u8);
            let mut flags = 0u8;
            let mut name_units = 0usize;
            let mut stored = 0usize;
            let mut valid_size = 0u64;
            let mut first_cluster = 0u32;
            let mut size = 0u64;
            for k in 0..secondaries {
                let Some(s) = self.raw(vol, dev).await? else {
                    return Ok(None);
                };
                // In-use secondary entries: bits 7 and 6 set.
                if s[0] & 0xC0 != 0xC0 || (k == 0 && s[0] != 0xC0) {
                    self.push_back(s);
                    continue 'sets;
                }
                for &b in &s {
                    sum = set_checksum(sum, b);
                }
                if k == 0 {
                    flags = s[1];
                    name_units = usize::from(s[3]);
                    valid_size = le64(&s, 8);
                    first_cluster = le32(&s, 20);
                    size = le64(&s, 24);
                } else if s[0] == 0xC1 {
                    for i in 0..15 {
                        if stored < units.len() {
                            units[stored] = le16(&s, 2 + 2 * i);
                            stored += 1;
                        }
                    }
                }
            }
            if sum != le16(&e, 2) || name_units == 0 || name_units > stored {
                continue;
            }
            let Some(name_len) = utf16_to_utf8(&units[..name_units], name) else {
                return Err(Error::NameTooLong);
            };
            return Ok(Some(DirEntry {
                attributes,
                size,
                valid_size: valid_size.min(size),
                first_cluster,
                contiguous: flags & 0x02 != 0,
                name_len,
                modified: spork_time::FatStamp {
                    date: (le32(&e, 12) >> 16) as u16,
                    time: le32(&e, 12) as u16,
                    centis: e[21],
                    utc: e[23],
                },
                loc,
            }));
        }
    }
}

pub(crate) fn set_checksum(sum: u16, b: u8) -> u16 {
    sum.rotate_right(1).wrapping_add(u16::from(b))
}

/// Checksum of an 8.3 name that its long-name entries carry.
pub(crate) fn short_checksum(name: &[u8]) -> u8 {
    name.iter()
        .fold(0u8, |sum, &b| sum.rotate_right(1).wrapping_add(b))
}

/// The 8.3 name of `e`, with the lower-case flags of byte 12. Bytes above
/// 0x7F (OEM code page) become U+FFFD.
fn short_name(e: &[u8; ENTRY], out: &mut [u8]) -> Option<usize> {
    let mut len = 0;
    let mut put = |c: u8, lower: bool, out: &mut [u8]| -> Option<()> {
        let bytes: &[u8] = if c >= 0x80 {
            "\u{FFFD}".as_bytes()
        } else if lower {
            &[c.to_ascii_lowercase()]
        } else {
            &[c]
        };
        out.get_mut(len..len + bytes.len())?.copy_from_slice(bytes);
        len += bytes.len();
        Some(())
    };
    let mut base = [0u8; 8];
    base.copy_from_slice(&e[0..8]);
    if base[0] == 0x05 {
        base[0] = 0xE5;
    }
    let base_len = base.iter().rposition(|&c| c != b' ').map_or(0, |p| p + 1);
    let ext = &e[8..11];
    let ext_len = ext.iter().rposition(|&c| c != b' ').map_or(0, |p| p + 1);
    for &c in &base[..base_len] {
        put(c, e[12] & 0x08 != 0, out)?;
    }
    if ext_len > 0 {
        put(b'.', false, out)?;
        for &c in &ext[..ext_len] {
            put(c, e[12] & 0x10 != 0, out)?;
        }
    }
    Some(len)
}

/// UTF-16 to UTF-8; unpaired surrogates become U+FFFD. `None` when `out`
/// is too short.
fn utf16_to_utf8(units: &[u16], out: &mut [u8]) -> Option<usize> {
    let mut len = 0;
    for c in char::decode_utf16(units.iter().copied()) {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        let n = c.len_utf8();
        c.encode_utf8(out.get_mut(len..len + n)?);
        len += n;
    }
    Some(len)
}

impl Volume {
    /// The entry at `path`, components separated by `/`; `Ok(None)` for
    /// the root directory. Names match with ASCII case folding.
    pub async fn lookup<D: BlockDevice>(
        &self,
        dev: &mut D,
        path: &[u8],
    ) -> Result<Option<DirEntry>, Error<D::Error>> {
        let mut name = [0u8; NAME_BUF_LEN];
        let mut found: Option<DirEntry> = None;
        for comp in path.split(|&b| b == b'/') {
            if comp.is_empty() || comp == b"." {
                continue;
            }
            let dir = match &found {
                Some(e) => Dir::of(self, e)?,
                None => self.root(),
            };
            let mut it = dir.iter();
            found = loop {
                match it.next(self, dev, &mut name).await {
                    Ok(Some(e)) if name[..e.name_len].eq_ignore_ascii_case(comp) => break Some(e),
                    Ok(Some(_)) | Err(Error::NameTooLong) => {}
                    Ok(None) => return Err(Error::NotFound),
                    Err(e) => return Err(e),
                }
            };
        }
        Ok(found)
    }

    /// The directory at `path`.
    pub async fn open_dir<D: BlockDevice>(
        &self,
        dev: &mut D,
        path: &[u8],
    ) -> Result<Dir, Error<D::Error>> {
        match self.lookup(dev, path).await? {
            None => Ok(self.root()),
            Some(e) => Dir::of(self, &e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_name_with_case_flags() {
        let mut e = [0u8; ENTRY];
        e[0..11].copy_from_slice(b"README  TXT");
        e[12] = 0x08;
        let mut out = [0u8; 16];
        let n = short_name(&e, &mut out).unwrap();
        assert_eq!(&out[..n], b"readme.TXT");
        e[0] = 0x05;
        e[12] = 0;
        let n = short_name(&e, &mut out).unwrap();
        assert_eq!(&out[..n], "\u{FFFD}EADME.TXT".as_bytes());
    }

    #[test]
    fn utf16_with_surrogates() {
        let units: [u16; 4] = [0x0041, 0xD83D, 0xDE00, 0xDC00];
        let mut out = [0u8; 16];
        let n = utf16_to_utf8(&units, &mut out).unwrap();
        assert_eq!(&out[..n], "A😀\u{FFFD}".as_bytes());
        assert_eq!(utf16_to_utf8(&units, &mut out[..4]), None);
    }

    #[test]
    fn short_name_checksum() {
        // Checksum per the FAT specification's ChkSum routine.
        let mut sum = 0u8;
        for &b in b"FOO     BAR" {
            sum = (if sum & 1 != 0 { 0x80u8 } else { 0 })
                .wrapping_add(sum >> 1)
                .wrapping_add(b);
        }
        assert_eq!(short_checksum(b"FOO     BAR"), sum);
    }
}
