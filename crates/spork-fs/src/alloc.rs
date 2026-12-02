//! Cluster allocation: the FAT of FAT12/16/32 volumes with its copies and
//! the FAT32 FSInfo sector (fatgen103, sections 4 and 5), the allocation
//! bitmap and FAT of exFAT volumes (exFAT specification, sections 4.1 and
//! 7.1).

use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::error::Error;
use crate::partition::le32;
use crate::volume::{FsType, Volume};

const SECTOR: u64 = SECTOR_SIZE as u64;

/// A sector read, patched and written back. A dirty sector goes to
/// `copies` places `stride` sectors apart (the FAT copies) before another
/// sector is loaded, and on [`Cache::flush`].
pub(crate) struct Cache {
    lba: Option<u64>,
    dirty: bool,
    copies: u8,
    stride: u64,
    pub(crate) data: [u8; SECTOR_SIZE],
}

impl Cache {
    pub(crate) const fn new(copies: u8, stride: u64) -> Self {
        Cache {
            lba: None,
            dirty: false,
            copies,
            stride,
            data: [0; SECTOR_SIZE],
        }
    }

    /// A cache for a volume's FAT, writing every copy the volume updates.
    pub(crate) fn fat(vol: &Volume) -> Self {
        Cache::new(vol.fat_copies(), u64::from(vol.fat_sectors()))
    }

    pub(crate) async fn get<D: BlockDevice>(
        &mut self,
        dev: &mut D,
        lba: u64,
    ) -> Result<&mut [u8; SECTOR_SIZE], Error<D::Error>> {
        if self.lba != Some(lba) {
            self.flush(dev).await?;
            self.lba = None;
            dev.read(lba, &mut self.data).await?;
            self.lba = Some(lba);
        }
        Ok(&mut self.data)
    }

    /// The sector at `lba` for patching.
    pub(crate) async fn get_mut<D: BlockDevice>(
        &mut self,
        dev: &mut D,
        lba: u64,
    ) -> Result<&mut [u8; SECTOR_SIZE], Error<D::Error>> {
        self.get(dev, lba).await?;
        self.dirty = true;
        Ok(&mut self.data)
    }

    pub(crate) async fn flush<D: BlockDevice>(
        &mut self,
        dev: &mut D,
    ) -> Result<(), Error<D::Error>> {
        if let (true, Some(lba)) = (self.dirty, self.lba) {
            for k in 0..u64::from(self.copies) {
                dev.write(lba + k * self.stride, &self.data).await?;
            }
            self.dirty = false;
        }
        Ok(())
    }
}

/// Clusters given to a file or directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Allocation {
    pub(crate) first: u32,
    pub(crate) last: u32,
    /// Runs of consecutive clusters.
    pub(crate) fragments: u32,
    /// exFAT: one run that the FAT does not describe (NoFatChain).
    pub(crate) no_fat_chain: bool,
}

/// The two caches an allocation works through.
pub(crate) struct Alloc {
    fat: Cache,
    bitmap: Cache,
}

impl Alloc {
    pub(crate) fn new(vol: &Volume) -> Self {
        Alloc {
            fat: Cache::fat(vol),
            bitmap: Cache::new(1, 0),
        }
    }

    pub(crate) async fn flush<D: BlockDevice>(
        &mut self,
        dev: &mut D,
    ) -> Result<(), Error<D::Error>> {
        self.fat.flush(dev).await?;
        self.bitmap.flush(dev).await
    }

    /// Byte `off` of the FAT: its sector and position.
    fn fat_byte(vol: &Volume, off: u64) -> (u64, usize) {
        (vol.fat_lba() + off / SECTOR, (off % SECTOR) as usize)
    }

    /// The raw FAT entry of cluster `c`; FAT32 without the reserved top
    /// bits.
    pub(crate) async fn fat_get<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        c: u32,
    ) -> Result<u32, Error<D::Error>> {
        let c64 = u64::from(c);
        Ok(match vol.fs_type() {
            FsType::Fat12 => {
                let off = c64 + c64 / 2;
                let (lba, at) = Self::fat_byte(vol, off);
                let lo = self.fat.get(dev, lba).await?[at];
                let (lba, at) = Self::fat_byte(vol, off + 1);
                let hi = self.fat.get(dev, lba).await?[at];
                let v = u16::from_le_bytes([lo, hi]);
                u32::from(if c & 1 != 0 { v >> 4 } else { v & 0x0FFF })
            }
            FsType::Fat16 => {
                let (lba, at) = Self::fat_byte(vol, c64 * 2);
                let s = self.fat.get(dev, lba).await?;
                u32::from(u16::from_le_bytes([s[at], s[at + 1]]))
            }
            FsType::Fat32 => {
                let (lba, at) = Self::fat_byte(vol, c64 * 4);
                le32(self.fat.get(dev, lba).await?, at) & 0x0FFF_FFFF
            }
            FsType::ExFat => {
                let (lba, at) = Self::fat_byte(vol, c64 * 4);
                le32(self.fat.get(dev, lba).await?, at)
            }
        })
    }

    /// Sets the FAT entry of cluster `c`; FAT32 keeps the reserved top
    /// bits.
    pub(crate) async fn fat_set<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        c: u32,
        v: u32,
    ) -> Result<(), Error<D::Error>> {
        let c64 = u64::from(c);
        match vol.fs_type() {
            FsType::Fat12 => {
                let off = c64 + c64 / 2;
                let v = v & 0x0FFF;
                let (lba, at) = Self::fat_byte(vol, off);
                let s = self.fat.get_mut(dev, lba).await?;
                s[at] = if c & 1 != 0 {
                    (s[at] & 0x0F) | ((v << 4) as u8)
                } else {
                    v as u8
                };
                let (lba, at) = Self::fat_byte(vol, off + 1);
                let s = self.fat.get_mut(dev, lba).await?;
                s[at] = if c & 1 != 0 {
                    (v >> 4) as u8
                } else {
                    (s[at] & 0xF0) | (v >> 8) as u8
                };
            }
            FsType::Fat16 => {
                let (lba, at) = Self::fat_byte(vol, c64 * 2);
                let s = self.fat.get_mut(dev, lba).await?;
                s[at..at + 2].copy_from_slice(&(v as u16).to_le_bytes());
            }
            FsType::Fat32 => {
                let (lba, at) = Self::fat_byte(vol, c64 * 4);
                let s = self.fat.get_mut(dev, lba).await?;
                let v = (le32(s, at) & 0xF000_0000) | (v & 0x0FFF_FFFF);
                s[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            FsType::ExFat => {
                let (lba, at) = Self::fat_byte(vol, c64 * 4);
                let s = self.fat.get_mut(dev, lba).await?;
                s[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        Ok(())
    }

    /// The end-of-chain mark.
    pub(crate) fn eoc(vol: &Volume) -> u32 {
        match vol.fs_type() {
            FsType::Fat12 => 0x0FFF,
            FsType::Fat16 => 0xFFFF,
            FsType::Fat32 => 0x0FFF_FFFF,
            FsType::ExFat => 0xFFFF_FFFF,
        }
    }

    /// The bitmap byte holding cluster `c`: its sector and position.
    fn bitmap_byte(vol: &Volume, c: u32) -> (u64, usize, u8) {
        let bit = c - 2;
        let off = u64::from(bit / 8);
        (
            vol.cluster_lba(vol.bitmap_cluster()) + off / SECTOR,
            (off % SECTOR) as usize,
            1 << (bit % 8),
        )
    }

    /// Whether cluster `c` is free.
    pub(crate) async fn is_free<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        c: u32,
    ) -> Result<bool, Error<D::Error>> {
        if vol.fs_type() == FsType::ExFat {
            let (lba, at, mask) = Self::bitmap_byte(vol, c);
            Ok(self.bitmap.get(dev, lba).await?[at] & mask == 0)
        } else {
            Ok(self.fat_get(vol, dev, c).await? == 0)
        }
    }

    /// Marks cluster `c` in use in the exFAT bitmap, or free.
    pub(crate) async fn set_bit<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        c: u32,
        used: bool,
    ) -> Result<(), Error<D::Error>> {
        let (lba, at, mask) = Self::bitmap_byte(vol, c);
        let s = self.bitmap.get_mut(dev, lba).await?;
        if used {
            s[at] |= mask;
        } else {
            s[at] &= !mask;
        }
        Ok(())
    }

    /// Counts the free clusters and finds the first run of at least `n`.
    /// With `stop` the scan ends at that run, and the count covers the
    /// clusters before it.
    pub(crate) async fn scan<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        n: u32,
        stop: bool,
    ) -> Result<(u32, Option<u32>), Error<D::Error>> {
        let mut free = 0u32;
        let mut run_start = 0u32;
        let mut run = 0u32;
        let mut found = None;
        let end = vol.clusters() + 2;
        let mut c = 2u32;
        while c < end && !(stop && found.is_some()) {
            // Whole bitmap bytes at a time where they are full or empty,
            // through the rest of the bitmap sector.
            if vol.fs_type() == FsType::ExFat && (c - 2) % 8 == 0 && end - c >= 8 {
                let (lba, at, _) = Self::bitmap_byte(vol, c);
                let sector = self.bitmap.get(dev, lba).await?;
                let from = c;
                for &byte in &sector[at..] {
                    if end - c < 8 {
                        break;
                    }
                    match byte {
                        0xFF => run = 0,
                        0x00 => {
                            if run == 0 {
                                run_start = c;
                            }
                            run += 8;
                            free += 8;
                            if found.is_none() && run >= n {
                                found = Some(run_start);
                            }
                        }
                        _ => break,
                    }
                    c += 8;
                }
                if c != from {
                    continue;
                }
            }
            if self.is_free(vol, dev, c).await? {
                if run == 0 {
                    run_start = c;
                }
                run += 1;
                free += 1;
                if found.is_none() && run >= n {
                    found = Some(run_start);
                }
            } else {
                run = 0;
            }
            c += 1;
        }
        Ok((free, found))
    }

    /// Allocates `n` clusters (`n` > 0): the first run of `n` free
    /// consecutive clusters, or when there is none, free clusters in
    /// ascending order. The `n` clusters from `prefer` are taken first
    /// when they are free (a directory growing into the cluster behind
    /// it, a file placed at the start of a long free run).
    ///
    /// FAT volumes link the clusters into a chain ending in an
    /// end-of-chain mark. exFAT marks them in the bitmap; a single run is
    /// NoFatChain when `no_fat_chain` is allowed, otherwise the FAT links
    /// it as well. The scan for free clusters ends at the first run of
    /// `n`; the FSInfo free count and next-free hint (FAT32) or the
    /// PercentInUse field (exFAT) follow, as [`Alloc::adjust_free`] records
    /// a change when the scan did not count the whole volume.
    pub(crate) async fn allocate<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        n: u32,
        prefer: Option<u32>,
        no_fat_chain: bool,
    ) -> Result<Allocation, Error<D::Error>> {
        if vol.fs_type() == FsType::ExFat && vol.bitmap_cluster() == 0 {
            return Err(Error::Unsupported);
        }
        let mut start = prefer;
        if let Some(p) = prefer {
            for c in p..p.saturating_add(n) {
                if !vol.valid_cluster(c) || !self.is_free(vol, dev, c).await? {
                    start = None;
                    break;
                }
            }
        }
        // A run found ends the scan early; without one the scan counted
        // every free cluster.
        let (free, run) = match start {
            Some(_) => (None, None),
            None => match self.scan(vol, dev, n, true).await? {
                (_, Some(run)) => (None, Some(run)),
                (free, None) if free < n => return Err(Error::NoSpace),
                (free, None) => (Some(free), None),
            },
        };
        let exfat = vol.fs_type() == FsType::ExFat;
        let alloc = if let Some(first) = start.or(run) {
            let last = first + (n - 1);
            let chain = !exfat || !no_fat_chain;
            for c in first..=last {
                if exfat {
                    self.set_bit(vol, dev, c, true).await?;
                }
                if chain {
                    let next = if c == last { Self::eoc(vol) } else { c + 1 };
                    self.fat_set(vol, dev, c, next).await?;
                }
            }
            Allocation {
                first,
                last,
                fragments: 1,
                no_fat_chain: exfat && no_fat_chain,
            }
        } else {
            let mut first = 0;
            let mut prev = 0;
            let mut fragments = 0;
            let mut left = n;
            let mut c = 2;
            while left > 0 {
                if !vol.valid_cluster(c) {
                    return Err(Error::Corrupt);
                }
                if self.is_free(vol, dev, c).await? {
                    if exfat {
                        self.set_bit(vol, dev, c, true).await?;
                    }
                    if prev == 0 {
                        first = c;
                    } else {
                        self.fat_set(vol, dev, prev, c).await?;
                    }
                    if prev == 0 || c != prev + 1 {
                        fragments += 1;
                    }
                    // Marked now, so a FAT12/16/32 scan sees it in use.
                    self.fat_set(vol, dev, c, Self::eoc(vol)).await?;
                    prev = c;
                    left -= 1;
                }
                c += 1;
            }
            Allocation {
                first,
                last: prev,
                fragments,
                no_fat_chain: false,
            }
        };
        self.flush(dev).await?;
        if free.is_none() {
            self.adjust_free(vol, dev, -i64::from(n)).await?;
        }
        self.update_free(vol, dev, free.map(|f| f - n), alloc.last.checked_add(1))
            .await?;
        Ok(alloc)
    }

    /// Frees the clusters of a file or directory: `count` consecutive
    /// clusters from `first` for an exFAT NoFatChain allocation, otherwise
    /// the FAT chain from `first`. The free count follows without a scan
    /// of the volume ([`Alloc::adjust_free`] on exFAT).
    pub(crate) async fn free<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        first: u32,
        no_fat_chain: Option<u32>,
    ) -> Result<(), Error<D::Error>> {
        if !vol.valid_cluster(first) {
            return Ok(());
        }
        let exfat = vol.fs_type() == FsType::ExFat;
        if exfat && vol.bitmap_cluster() == 0 {
            return Err(Error::Unsupported);
        }
        let mut freed = 0u32;
        if let Some(count) = no_fat_chain {
            for c in first..first.saturating_add(count) {
                if !vol.valid_cluster(c) {
                    break;
                }
                self.set_bit(vol, dev, c, false).await?;
                freed += 1;
            }
        } else {
            let eoc_from = match vol.fs_type() {
                FsType::Fat12 => 0x0FF7,
                FsType::Fat16 => 0xFFF7,
                FsType::Fat32 => 0x0FFF_FFF7,
                FsType::ExFat => 0xFFFF_FFF7,
            };
            let mut c = first;
            loop {
                let next = self.fat_get(vol, dev, c).await?;
                if !exfat && next == 0 {
                    // Already free: the chain ends here.
                    break;
                }
                self.fat_set(vol, dev, c, 0).await?;
                if exfat {
                    self.set_bit(vol, dev, c, false).await?;
                }
                freed += 1;
                if next >= eoc_from || !vol.valid_cluster(next) || freed >= vol.clusters() {
                    break;
                }
                c = next;
            }
        }
        self.flush(dev).await?;
        if exfat {
            self.adjust_free(vol, dev, i64::from(freed)).await
        } else {
            self.add_free(vol, dev, freed).await
        }
    }

    /// Records the free cluster count after a change: the FSInfo sector
    /// on FAT32, PercentInUse in the exFAT boot sector. Both are single
    /// sectors, patched through the one-copy bitmap cache.
    async fn update_free<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        free: Option<u32>,
        next: Option<u32>,
    ) -> Result<(), Error<D::Error>> {
        match vol.fs_type() {
            FsType::Fat32 => {
                let Some(s) = self.fsinfo(vol, dev).await? else {
                    return Ok(());
                };
                if let Some(free) = free {
                    s[488..492].copy_from_slice(&free.to_le_bytes());
                }
                if let Some(next) = next.filter(|&c| vol.valid_cluster(c)) {
                    s[492..496].copy_from_slice(&next.to_le_bytes());
                }
                self.bitmap.flush(dev).await
            }
            FsType::ExFat => {
                let Some(free) = free else {
                    return Ok(());
                };
                let used = u64::from(vol.clusters() - free.min(vol.clusters()));
                let percent = (used * 100 / u64::from(vol.clusters())) as u8;
                // PercentInUse is outside the boot checksum.
                let s = self.bitmap.get_mut(dev, vol.partition().start).await?;
                s[112] = percent;
                self.bitmap.flush(dev).await
            }
            FsType::Fat12 | FsType::Fat16 => Ok(()),
        }
    }

    /// Records a change of the free cluster count by `delta` without a
    /// scan: the FSInfo free count on FAT32 when it is valid, PercentInUse
    /// FFh ("not available") on exFAT.
    pub(crate) async fn adjust_free<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        delta: i64,
    ) -> Result<(), Error<D::Error>> {
        match vol.fs_type() {
            FsType::Fat32 => {
                if let Some(s) = self.fsinfo(vol, dev).await? {
                    let count = le32(s, 488);
                    if count <= vol.clusters() {
                        let count = (i64::from(count) + delta).clamp(0, i64::from(vol.clusters()));
                        s[488..492].copy_from_slice(&(count as u32).to_le_bytes());
                    }
                    self.bitmap.flush(dev).await?;
                }
                Ok(())
            }
            FsType::ExFat => {
                // PercentInUse is outside the boot checksum.
                let boot = vol.partition().start;
                if self.bitmap.get(dev, boot).await?[112] != 0xFF {
                    self.bitmap.get_mut(dev, boot).await?[112] = 0xFF;
                    self.bitmap.flush(dev).await?;
                }
                Ok(())
            }
            FsType::Fat12 | FsType::Fat16 => Ok(()),
        }
    }

    /// Adds `freed` clusters to a valid FSInfo free count.
    async fn add_free<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        freed: u32,
    ) -> Result<(), Error<D::Error>> {
        if let Some(s) = self.fsinfo(vol, dev).await? {
            let count = le32(s, 488);
            if count <= vol.clusters() {
                let count = count.saturating_add(freed).min(vol.clusters());
                s[488..492].copy_from_slice(&count.to_le_bytes());
            }
            self.bitmap.flush(dev).await?;
        }
        Ok(())
    }

    /// The FSInfo sector, loaded for patching into the bitmap cache, when
    /// it carries its three signatures.
    async fn fsinfo<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
    ) -> Result<Option<&mut [u8; SECTOR_SIZE]>, Error<D::Error>> {
        if vol.fsinfo_lba() == 0 {
            return Ok(None);
        }
        let s = self.bitmap.get(dev, vol.fsinfo_lba()).await?;
        if le32(s, 0) != 0x4161_5252 || le32(s, 484) != 0x6141_7272 || le32(s, 508) != 0xAA55_0000 {
            return Ok(None);
        }
        self.bitmap.get_mut(dev, vol.fsinfo_lba()).await.map(Some)
    }
}
