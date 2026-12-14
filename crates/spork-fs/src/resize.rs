//! Changing the size of a file (TAP-35: tape image files grow as data is
//! appended and are cut at the head): clusters added behind the file's
//! last cluster or freed from its end, and the new size in its entry.

use crate::alloc::Alloc;
use crate::block::BlockDevice;
use crate::dir::{DirEntry, ENTRY};
use crate::error::Error;
use crate::volume::{FsType, Volume};

/// Free clusters a file's first allocation looks for, so that the file
/// can grow behind its last cluster.
const GROWTH_ROOM: u32 = 256;

impl Volume {
    /// Sets the size of the file `entry` describes to `size` bytes and
    /// updates `entry` and the directory entry on the card.
    ///
    /// A growing file takes the clusters directly behind its last one
    /// while they are free, so a file written from start to end stays in
    /// one piece; otherwise free clusters found by a scan. On exFAT a
    /// NoFatChain file that cannot grow in place gets a FAT chain. The
    /// added bytes hold what their clusters held before, for the caller to
    /// write; on exFAT the valid data length follows the size when the
    /// whole file was valid. A shrinking file frees the clusters behind
    /// its new end. The free count (FAT32 FSInfo) follows the change; the
    /// exFAT PercentInUse field becomes FFh, "not available", so no scan
    /// of the allocation bitmap is needed.
    ///
    /// [`Error::FileTooLarge`] beyond 4 GiB - 1 on FAT, [`Error::NoSpace`]
    /// when the volume is full, [`Error::ReadOnly`] for a read-only file.
    pub async fn set_size<D: BlockDevice>(
        &self,
        dev: &mut D,
        entry: &mut DirEntry,
        size: u64,
    ) -> Result<(), Error<D::Error>> {
        self.set_size_from(dev, entry, size, None).await
    }

    /// [`Volume::set_size`] with the file's last cluster known: a growing
    /// FAT chain is extended there without following it from its start.
    pub(crate) async fn set_size_from<D: BlockDevice>(
        &self,
        dev: &mut D,
        entry: &mut DirEntry,
        size: u64,
        last: Option<u32>,
    ) -> Result<(), Error<D::Error>> {
        if entry.attributes.is_dir() {
            return Err(Error::IsADirectory);
        }
        if entry.attributes.read_only() {
            return Err(Error::ReadOnly);
        }
        let exfat = self.fs_type() == FsType::ExFat;
        if (!exfat && size > u64::from(u32::MAX)) || size > i64::MAX as u64 {
            return Err(Error::FileTooLarge);
        }
        if exfat && self.bitmap_cluster() == 0 {
            return Err(Error::Unsupported);
        }
        if size == entry.size {
            return Ok(());
        }
        let cb = self.cluster_bytes();
        let old_n = entry.size.div_ceil(cb);
        let new_n = size.div_ceil(cb);
        if new_n > u64::from(self.clusters()) {
            return Err(Error::NoSpace);
        }
        let (old_n, new_n) = (old_n as u32, new_n as u32);
        let mut alloc = Alloc::new(self);
        let fully_valid = entry.valid_size == entry.size;
        if size > entry.size {
            if new_n > old_n {
                self.grow(dev, &mut alloc, entry, old_n, new_n - old_n, last)
                    .await?;
            }
            entry.size = size;
            if fully_valid {
                entry.valid_size = size;
            }
            self.write_size(dev, entry).await
        } else {
            entry.size = size;
            entry.valid_size = entry.valid_size.min(size);
            let first = entry.first_cluster;
            let contiguous = entry.contiguous;
            if new_n == 0 {
                entry.first_cluster = 0;
                entry.contiguous = false;
            }
            // The entry first: an interruption leaves lost clusters, never
            // a file on free clusters.
            self.write_size(dev, entry).await?;
            if new_n < old_n {
                self.shrink(dev, &mut alloc, first, contiguous, old_n, new_n)
                    .await?;
            }
            Ok(())
        }
    }

    /// Adds `k` clusters behind the `n` clusters of `entry`.
    async fn grow<D: BlockDevice>(
        &self,
        dev: &mut D,
        alloc: &mut Alloc,
        entry: &mut DirEntry,
        n: u32,
        k: u32,
        last_known: Option<u32>,
    ) -> Result<(), Error<D::Error>> {
        let exfat = self.fs_type() == FsType::ExFat;
        if n == 0 {
            // At the start of a free run with room to grow, where there is
            // one.
            let (_, room) = alloc.scan(self, dev, k.max(GROWTH_ROOM), true).await?;
            let a = alloc.allocate(self, dev, k, room, true).await?;
            entry.first_cluster = a.first;
            entry.contiguous = a.no_fat_chain;
            return Ok(());
        }
        let first = entry.first_cluster;
        if !self.valid_cluster(first) {
            return Err(Error::Corrupt);
        }
        let last = if entry.contiguous {
            first + (n - 1)
        } else if let Some(c) = last_known.filter(|&c| self.valid_cluster(c)) {
            c
        } else {
            let mut c = first;
            for _ in 1..n {
                c = alloc.fat_get(self, dev, c).await?;
                if !self.valid_cluster(c) {
                    return Err(Error::Corrupt);
                }
            }
            c
        };
        let mut in_place = true;
        for c in last + 1..=last.saturating_add(k) {
            if !self.valid_cluster(c) || !alloc.is_free(self, dev, c).await? {
                in_place = false;
                break;
            }
        }
        if in_place {
            for c in last + 1..=last + k {
                if exfat {
                    alloc.set_bit(self, dev, c, true).await?;
                }
                if !entry.contiguous {
                    let next = if c == last + k {
                        Alloc::eoc(self)
                    } else {
                        c + 1
                    };
                    alloc.fat_set(self, dev, c, next).await?;
                }
            }
            if !entry.contiguous {
                alloc.fat_set(self, dev, last, last + 1).await?;
            }
            alloc.flush(dev).await?;
            return alloc.adjust_free(self, dev, -i64::from(k)).await;
        }
        let a = alloc.allocate(self, dev, k, None, false).await?;
        if entry.contiguous {
            // The file's clusters go into the FAT, linked to the new ones.
            for c in first..last {
                alloc.fat_set(self, dev, c, c + 1).await?;
            }
            entry.contiguous = false;
        }
        alloc.fat_set(self, dev, last, a.first).await?;
        alloc.flush(dev).await
    }

    /// Frees the clusters of a file behind its first `new_n` of `old_n`.
    async fn shrink<D: BlockDevice>(
        &self,
        dev: &mut D,
        alloc: &mut Alloc,
        first: u32,
        contiguous: bool,
        old_n: u32,
        new_n: u32,
    ) -> Result<(), Error<D::Error>> {
        if !self.valid_cluster(first) {
            return Err(Error::Corrupt);
        }
        let exfat = self.fs_type() == FsType::ExFat;
        let mut freed = 0u32;
        if contiguous {
            for c in first + new_n..first + old_n {
                alloc.set_bit(self, dev, c, false).await?;
                freed += 1;
            }
        } else {
            let mut c = first;
            if new_n > 0 {
                for _ in 1..new_n {
                    c = alloc.fat_get(self, dev, c).await?;
                    if !self.valid_cluster(c) {
                        return Err(Error::Corrupt);
                    }
                }
                let next = alloc.fat_get(self, dev, c).await?;
                alloc.fat_set(self, dev, c, Alloc::eoc(self)).await?;
                c = next;
            }
            while self.valid_cluster(c) && freed < old_n - new_n {
                let next = alloc.fat_get(self, dev, c).await?;
                alloc.fat_set(self, dev, c, 0).await?;
                if exfat {
                    alloc.set_bit(self, dev, c, false).await?;
                }
                freed += 1;
                c = next;
            }
        }
        alloc.flush(dev).await?;
        alloc.adjust_free(self, dev, i64::from(freed)).await
    }

    /// Writes the size, valid data length, first cluster and NoFatChain
    /// flag of `entry` into its directory entry.
    /// Writes `stamp` as the entry's modification and access time
    /// (PLT-198); the creation time stays.
    pub async fn set_modified<D: BlockDevice>(
        &self,
        dev: &mut D,
        entry: &mut DirEntry,
        stamp: spork_time::FatStamp,
    ) -> Result<(), Error<D::Error>> {
        if self.fs_type() == FsType::ExFat {
            let word = (u32::from(stamp.date) << 16 | u32::from(stamp.time)).to_le_bytes();
            self.update_set(dev, entry.loc, |set| {
                let f = &mut set[0];
                f[12..16].copy_from_slice(&word);
                f[16..20].copy_from_slice(&word);
                f[21] = stamp.centis;
                f[23] = stamp.utc;
                f[24] = stamp.utc;
            })
            .await?;
        } else {
            let count = usize::from(entry.loc.count);
            if count == 0 {
                return Err(Error::Corrupt);
            }
            let mut short = [[0u8; ENTRY]; 1];
            let loc = crate::dir::Loc {
                index: entry.loc.index + (count as u32 - 1),
                count: 1,
                ..entry.loc
            };
            self.read_slots(dev, loc, &mut short).await?;
            let s = &mut short[0];
            s[18..20].copy_from_slice(&stamp.date.to_le_bytes());
            s[22..24].copy_from_slice(&stamp.time.to_le_bytes());
            s[24..26].copy_from_slice(&stamp.date.to_le_bytes());
            self.write_slots(dev, loc, &short).await?;
        }
        entry.modified = spork_time::FatStamp {
            centis: if self.fs_type() == FsType::ExFat {
                stamp.centis
            } else {
                0
            },
            utc: if self.fs_type() == FsType::ExFat {
                stamp.utc
            } else {
                0
            },
            ..stamp
        };
        Ok(())
    }

    /// Writes `size` into the directory entry of `entry` and leaves its
    /// clusters as they are: a file being written can show size 0 on the
    /// card while it holds its whole cluster chain (OQ-PLT-27). Removing
    /// such a file frees the chain, which it follows from the first
    /// cluster. [`Error::Unsupported`] for an exFAT NoFatChain file
    /// recorded shorter than its clusters: its size is the only record of
    /// how many it has.
    pub async fn record_size<D: BlockDevice>(
        &self,
        dev: &mut D,
        entry: &DirEntry,
        size: u64,
    ) -> Result<(), Error<D::Error>> {
        if entry.contiguous
            && size.div_ceil(self.cluster_bytes()) < entry.size.div_ceil(self.cluster_bytes())
        {
            return Err(Error::Unsupported);
        }
        let mut e = *entry;
        e.size = size;
        e.valid_size = e.valid_size.min(size);
        self.write_size(dev, &e).await
    }

    pub(crate) async fn write_size<D: BlockDevice>(
        &self,
        dev: &mut D,
        entry: &DirEntry,
    ) -> Result<(), Error<D::Error>> {
        let first = entry.first_cluster;
        if self.fs_type() == FsType::ExFat {
            return self
                .update_stream(dev, entry.loc, |s| {
                    if entry.contiguous {
                        s[1] |= 0x02;
                    } else {
                        s[1] &= !0x02;
                    }
                    s[8..16].copy_from_slice(&entry.valid_size.to_le_bytes());
                    s[20..24].copy_from_slice(&first.to_le_bytes());
                    s[24..32].copy_from_slice(&entry.size.to_le_bytes());
                })
                .await;
        }
        let count = usize::from(entry.loc.count);
        if count == 0 {
            return Err(Error::Corrupt);
        }
        let mut short = [[0u8; ENTRY]; 1];
        let loc = crate::dir::Loc {
            index: entry.loc.index + (count as u32 - 1),
            count: 1,
            ..entry.loc
        };
        self.read_slots(dev, loc, &mut short).await?;
        let s = &mut short[0];
        s[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
        s[26..28].copy_from_slice(&(first as u16).to_le_bytes());
        s[28..32].copy_from_slice(&(entry.size as u32).to_le_bytes());
        self.write_slots(dev, loc, &short).await
    }
}
