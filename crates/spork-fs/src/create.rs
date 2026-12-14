//! Creating and removing files (CFG-101, CFG-105, CFG-071): directory
//! entries with long names, cluster allocation, directory growth, zero
//! fill and the exFAT valid data length.
//!
//! FAT entries follow fatgen103 section 7 (long names, short-name basis
//! and numeric tails, the short-name checksum); exFAT entry sets follow
//! the exFAT specification, sections 6 and 7.4 to 7.7 (set checksum, name
//! hash over the up-cased name).

use crate::alloc::{Alloc, Cache};
use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::dir::{
    Attributes, Chain, Dir, DirEntry, ENTRIES_PER_SECTOR, ENTRY, Loc, NAME_BUF_LEN, set_checksum,
    short_checksum,
};
use crate::error::Error;
use crate::partition::le16;
use crate::volume::{FsType, Next, SectorBuf, Volume};

/// Most slots one entry takes: 20 long-name entries and the short entry
/// (FAT), or a file entry, a stream extension and 17 name entries
/// (exFAT).
const MAX_SLOTS: usize = 21;

/// Largest FAT directory, in entries (fatgen103, section 6).
const FAT_DIR_MAX: u32 = 65536;

/// Timestamp of new entries: 1980-01-01 00:00:00, the FAT epoch (the
/// firmware has no clock). FAT date and time words; exFAT uses the same
/// layout with the date in the high half.
const DOS_DATE: u16 = (1 << 5) | 1;
const DOS_TIME: u16 = 0;

/// A file made by [`Volume::create_file`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Created {
    /// The new entry, for [`crate::File::open`], [`Volume::zero_fill`]
    /// and [`Volume::set_valid_size`].
    pub entry: DirEntry,
    /// Runs of consecutive clusters holding the data; 1 when the
    /// preallocation is contiguous, 0 for an empty file (CFG-101 logs
    /// more than 1).
    pub fragments: u32,
}

/// Where a new entry goes, from one pass over the directory.
struct Slots {
    /// Slots in the directory's sectors, counted up to where the room
    /// behind the last entry suffices.
    total: u32,
    /// The slot after the last entry in use.
    tail: u32,
    /// The first run of free slots long enough, anywhere.
    first_fit: Option<u32>,
    /// FAT: the short-name basis is taken as it is.
    basis_taken: bool,
    /// FAT: numeric tails 1 to 999 taken for the basis.
    tails: [u8; 125],
}

/// A FAT short name and how it relates to the long name.
#[derive(Clone, Copy)]
struct ShortName {
    /// 8.3 name, space padded.
    name: [u8; 11],
    /// Length of the name part.
    base_len: usize,
    /// The conversion lost characters, so the short name carries a
    /// numeric tail.
    lossy: bool,
    /// The long name is exactly this short name, so no long-name entries
    /// are needed.
    exact: bool,
}

impl Volume {
    /// Creates the file `name` of `size` bytes in the directory `dir`
    /// (CFG-101, CFG-105) and allocates its clusters.
    ///
    /// The clusters are one contiguous run where the volume has one, so
    /// a disk image maps to a single extent; otherwise they are free
    /// clusters in ascending order and [`Created::fragments`] counts the
    /// runs. On exFAT a contiguous file is NoFatChain.
    ///
    /// The data is not written: [`Volume::zero_fill`] fills it with zeros
    /// as CFG-101 requires. Until then a FAT file holds what the clusters
    /// held before; an exFAT file has a valid data length of 0, so it
    /// reads as zeros and [`crate::File::write`] refuses writes until
    /// [`Volume::zero_fill`] or [`Volume::set_valid_size`] has run.
    ///
    /// The new entry goes behind the last entry of the directory, so
    /// entries keep their indices; a full directory grows by a cluster,
    /// and a FAT12/16 root directory, which cannot grow, takes the first
    /// free slots large enough. [`Error::Exists`] when an entry of that
    /// name exists (ASCII case folded, as [`Volume::lookup`] compares),
    /// [`Error::InvalidName`] for an empty name, `.` or `..`, a name with
    /// control characters or `"*/:<>?\|`, ending in a space or period, or
    /// longer than 255 UTF-16 units.
    pub async fn create_file<D: BlockDevice>(
        &self,
        dev: &mut D,
        dir: &[u8],
        name: &[u8],
        size: u64,
    ) -> Result<Created, Error<D::Error>> {
        self.create(dev, dir, name, size, false).await
    }

    /// As [`Volume::create_file`], with the new entry in the first free
    /// slots large enough anywhere in the directory, for files that are
    /// replaced again and again (the log, the board configuration's
    /// export): the directory keeps its size. The entry may come before
    /// entries already listed.
    pub async fn create_file_in_free_slots<D: BlockDevice>(
        &self,
        dev: &mut D,
        dir: &[u8],
        name: &[u8],
        size: u64,
    ) -> Result<Created, Error<D::Error>> {
        self.create(dev, dir, name, size, true).await
    }

    async fn create<D: BlockDevice>(
        &self,
        dev: &mut D,
        dir: &[u8],
        name: &[u8],
        size: u64,
        first_free: bool,
    ) -> Result<Created, Error<D::Error>> {
        let mut units = [0u16; 255];
        let n_units = utf16_name(name, &mut units).ok_or(Error::InvalidName)?;
        let units = &units[..n_units];
        let exfat = self.fs_type() == FsType::ExFat;
        if (!exfat && size > u64::from(u32::MAX)) || size > i64::MAX as u64 {
            return Err(Error::FileTooLarge);
        }
        if exfat && (self.bitmap_cluster() == 0 || self.upcase().0 == 0) {
            return Err(Error::Unsupported);
        }
        let mut d = self.open_dir(dev, dir).await?;
        if self.find(dev, &d, name).await?.is_some() {
            return Err(Error::Exists);
        }
        let short = if exfat {
            None
        } else {
            Some(short_basis(units))
        };
        let slots_needed = match short {
            Some(s) if s.exact => 1,
            Some(_) => 1 + n_units.div_ceil(13),
            None => 2 + n_units.div_ceil(15),
        } as u32;
        let slots = self
            .free_slots(dev, &d, slots_needed, short.as_ref())
            .await?;
        let short = match short {
            Some(s) if s.exact && slots.basis_taken => return Err(Error::Exists),
            Some(s) => Some(pick_short(s, &slots)?),
            None => None,
        };

        let clusters = size.div_ceil(self.cluster_bytes());
        if clusters > u64::from(self.clusters()) {
            return Err(Error::NoSpace);
        }
        let mut alloc = Alloc::new(self);
        let data = if clusters > 0 {
            Some(
                alloc
                    .allocate(self, dev, clusters as u32, None, true)
                    .await?,
            )
        } else {
            None
        };

        // Room for the entry: in the first free run when asked, behind
        // the last entry, in a grown directory, or in the first free run.
        let room = slots.total - slots.tail;
        let index = if let Some(fit) = slots.first_fit.filter(|_| first_free) {
            Ok(fit)
        } else if room >= slots_needed {
            Ok(slots.tail)
        } else {
            let per_cluster = u32::from(ENTRIES_PER_SECTOR) * self.cluster_sectors();
            let grow = (slots_needed - room).div_ceil(per_cluster);
            let fits = exfat || slots.total + grow * per_cluster <= FAT_DIR_MAX;
            let grown = if fits && matches!(d.chain, Chain::Clusters { .. }) {
                self.grow_dir(dev, &mut alloc, &mut d, grow).await
            } else {
                Err(Error::DirectoryFull)
            };
            match (grown, slots.first_fit) {
                (Ok(()), _) => Ok(slots.tail),
                (Err(Error::Device(e)), _) => Err(Error::Device(e)),
                (Err(_), Some(fit)) => Ok(fit),
                (Err(e), None) => Err(e),
            }
        };
        let index = match index {
            Ok(i) => i,
            Err(e) => {
                if let Some(a) = data {
                    let count = a.no_fat_chain.then_some(clusters as u32);
                    alloc.free(self, dev, a.first, count).await?;
                }
                return Err(e);
            }
        };

        let first_cluster = data.map_or(0, |a| a.first);
        let no_fat_chain = data.is_some_and(|a| a.no_fat_chain);
        let mut set = [[0u8; ENTRY]; MAX_SLOTS];
        let count = match short {
            Some(short) => fat_entries(&mut set, units, &short, first_cluster, size, self),
            None => {
                let hash = self.name_hash(dev, units).await?;
                exfat_entries(&mut set, units, hash, first_cluster, size, no_fat_chain)
            }
        };
        let loc = Loc {
            chain: d.chain,
            index,
            count: count as u8,
        };
        self.write_slots(dev, loc, &set[..count]).await?;
        Ok(Created {
            entry: DirEntry {
                attributes: Attributes(Attributes::ARCHIVE),
                size,
                valid_size: if exfat { 0 } else { size },
                first_cluster,
                contiguous: no_fat_chain,
                name_len: name.len(),
                modified: spork_time::UNSET_STAMP,
                loc,
            },
            fragments: data.map_or(0, |a| a.fragments),
        })
    }

    /// Number of free clusters, counted in the FAT or the exFAT
    /// allocation bitmap.
    pub async fn free_clusters<D: BlockDevice>(&self, dev: &mut D) -> Result<u32, Error<D::Error>> {
        if self.fs_type() == FsType::ExFat && self.bitmap_cluster() == 0 {
            return Err(Error::Unsupported);
        }
        Ok(Alloc::new(self).scan(self, dev, u32::MAX, false).await?.0)
    }

    /// Writes zeros over the data of `entry` (CFG-101), through `buf` (its
    /// contents are overwritten; whole sectors of it are used, at least
    /// one). `progress` gets the bytes written so far after each device
    /// call, for the LED, the watchdog and the speed log. On exFAT the
    /// valid data length then becomes the size.
    pub async fn zero_fill<D: BlockDevice>(
        &self,
        dev: &mut D,
        entry: &mut DirEntry,
        buf: &mut [u8],
        mut progress: impl FnMut(u64),
    ) -> Result<(), Error<D::Error>> {
        let chunk = buf.len() / SECTOR_SIZE * SECTOR_SIZE;
        if chunk == 0 {
            return Err(Error::OutOfRange);
        }
        let buf = &mut buf[..chunk];
        buf.fill(0);
        let mut left = entry.size.div_ceil(SECTOR_SIZE as u64);
        let mut done = 0u64;
        let mut cache = SectorBuf::new();
        let mut c = entry.first_cluster;
        let per_cluster = u64::from(self.cluster_sectors());
        while left > 0 {
            if !self.valid_cluster(c) {
                return Err(Error::Corrupt);
            }
            // A run of consecutive clusters from `c`.
            let start = c;
            let mut run = 1u32;
            while u64::from(run) * per_cluster < left {
                let next = if entry.contiguous {
                    Next::Cluster(c + 1)
                } else {
                    self.next_cluster(dev, &mut cache, c).await?
                };
                match next {
                    Next::Cluster(n) if n == c + 1 => {
                        run += 1;
                        c = n;
                    }
                    Next::Cluster(n) => {
                        c = n;
                        break;
                    }
                    Next::End => return Err(Error::Corrupt),
                }
            }
            let mut lba = self.cluster_lba(start);
            let mut sectors = (u64::from(run) * per_cluster).min(left);
            left -= sectors;
            while sectors > 0 {
                let n = sectors.min((chunk / SECTOR_SIZE) as u64);
                dev.write(lba, &buf[..n as usize * SECTOR_SIZE]).await?;
                lba += n;
                sectors -= n;
                done = (done + n * SECTOR_SIZE as u64).min(entry.size);
                progress(done);
            }
        }
        self.set_valid_size(dev, entry, entry.size).await
    }

    /// Sets the exFAT valid data length of `entry` to `valid` bytes, for a
    /// file whose data up to there has been written (kiosk restore copies
    /// a whole file, CFG-105). FAT has no valid data length: the call
    /// only checks `valid`.
    pub async fn set_valid_size<D: BlockDevice>(
        &self,
        dev: &mut D,
        entry: &mut DirEntry,
        valid: u64,
    ) -> Result<(), Error<D::Error>> {
        if valid > entry.size {
            return Err(Error::OutOfRange);
        }
        if self.fs_type() != FsType::ExFat {
            return Ok(());
        }
        self.update_stream(dev, entry.loc, |s| {
            s[8..16].copy_from_slice(&valid.to_le_bytes());
        })
        .await?;
        entry.valid_size = valid;
        Ok(())
    }

    /// Removes the file at `path` (CFG-071 `CLEAR_ROM`, CFG-101 command
    /// files, CFG-105 restore targets): its entries are marked deleted and
    /// its clusters freed. The read-only attribute does not protect a
    /// file from removal. [`Error::IsADirectory`] for a directory.
    pub async fn remove<D: BlockDevice>(
        &self,
        dev: &mut D,
        path: &[u8],
    ) -> Result<(), Error<D::Error>> {
        match self.lookup(dev, path).await? {
            None => Err(Error::IsADirectory),
            Some(e) => self.remove_entry(dev, &e).await,
        }
    }

    /// Removes the file `e` describes; see [`Volume::remove`].
    pub async fn remove_entry<D: BlockDevice>(
        &self,
        dev: &mut D,
        e: &DirEntry,
    ) -> Result<(), Error<D::Error>> {
        if e.attributes.is_dir() {
            return Err(Error::IsADirectory);
        }
        let exfat = self.fs_type() == FsType::ExFat;
        if exfat && self.bitmap_cluster() == 0 {
            return Err(Error::Unsupported);
        }
        // Entries first: an interruption leaves lost clusters, never a
        // file on free clusters.
        self.delete_slots(dev, e.loc).await?;
        if self.valid_cluster(e.first_cluster) {
            let count = e
                .contiguous
                .then(|| e.size.div_ceil(self.cluster_bytes()) as u32);
            Alloc::new(self)
                .free(self, dev, e.first_cluster, count)
                .await?;
        }
        Ok(())
    }

    /// Renames the file `e` in the directory `dir` to `name` (PLT-072:
    /// `log.txt` becomes `lastlog.txt`) and returns its new entry. The
    /// data stays in its clusters: a new entry of that name, in the first
    /// free slots as [`Volume::create_file_in_free_slots`] places it,
    /// takes them over and the old entry is deleted. Errors as
    /// [`Volume::create_file`] for the new name; [`Error::IsADirectory`]
    /// for a directory.
    pub async fn rename<D: BlockDevice>(
        &self,
        dev: &mut D,
        dir: &[u8],
        e: &DirEntry,
        name: &[u8],
    ) -> Result<DirEntry, Error<D::Error>> {
        if e.attributes.is_dir() {
            return Err(Error::IsADirectory);
        }
        let mut new = self.create(dev, dir, name, 0, true).await?.entry;
        // The old entry goes first: an interruption leaves lost clusters,
        // never two files on the same clusters.
        self.delete_slots(dev, e.loc).await?;
        new.size = e.size;
        new.valid_size = e.valid_size;
        new.first_cluster = e.first_cluster;
        new.contiguous = e.contiguous;
        self.write_size(dev, &new).await?;
        Ok(new)
    }

    /// Renames the file or directory `e` in the directory `dir` to
    /// `name`, keeping its attributes and data (SCF-85). The new entry,
    /// in the first free slots large enough, is written before the old
    /// one is deleted: an interruption leaves both names on the same
    /// data, never neither, and [`Volume::unlink`] then removes the old
    /// name. Errors as [`Volume::create_file`] for the new name.
    pub async fn rename_entry<D: BlockDevice>(
        &self,
        dev: &mut D,
        dir: &[u8],
        e: &DirEntry,
        name: &[u8],
    ) -> Result<DirEntry, Error<D::Error>> {
        let mut new = self.create(dev, dir, name, 0, true).await?.entry;
        new.size = e.size;
        new.valid_size = e.valid_size;
        new.first_cluster = e.first_cluster;
        new.contiguous = e.contiguous;
        new.attributes = e.attributes;
        self.write_size(dev, &new).await?;
        self.write_attributes(dev, &new).await?;
        self.delete_slots(dev, e.loc).await?;
        Ok(new)
    }

    /// Makes the folder `name` in the directory `dir` (WEB-171): one
    /// cluster, zeroed, with the `.` and `..` entries on FAT. Errors as
    /// [`Volume::create_file`].
    pub async fn make_dir<D: BlockDevice>(
        &self,
        dev: &mut D,
        dir: &[u8],
        name: &[u8],
    ) -> Result<DirEntry, Error<D::Error>> {
        let parent = match self.lookup(dev, dir).await? {
            Some(e) if e.attributes.is_dir() => e.first_cluster,
            Some(_) => return Err(Error::NotADirectory),
            None => 0,
        };
        let cb = self.cluster_bytes();
        let file = self.create(dev, dir, name, cb, false).await?.entry;
        match self.finish_dir(dev, file, parent).await {
            Ok(e) => Ok(e),
            Err(err) => {
                // Until its attributes are written the folder is a file of
                // one cluster: a failed step removes it, so a card error
                // leaves no file in the folder's place (WEB-171).
                let _ = self.remove_entry(dev, &file).await;
                Err(err)
            }
        }
    }

    /// The steps of [`Volume::make_dir`] after its entry is made as a
    /// file: the cluster zeroed, `.` and `..` on FAT, then the size and
    /// the directory attribute.
    async fn finish_dir<D: BlockDevice>(
        &self,
        dev: &mut D,
        mut e: DirEntry,
        parent: u32,
    ) -> Result<DirEntry, Error<D::Error>> {
        let cb = self.cluster_bytes();
        // A zeroed sector shared from flash keeps the future small.
        static ZERO: [u8; SECTOR_SIZE] = [0; SECTOR_SIZE];
        let lba = self.cluster_lba(e.first_cluster);
        for i in 0..u64::from(self.cluster_sectors()) {
            dev.write(lba + i, &ZERO).await.map_err(Error::Device)?;
        }
        e.attributes = crate::dir::Attributes(Attributes::DIRECTORY);
        if self.fs_type() == FsType::ExFat {
            e.valid_size = cb;
        } else {
            // `.` and `..`, the root as cluster 0 (fatgen103, section 6.7).
            let mut sector = [0u8; SECTOR_SIZE];
            for (k, (n, c)) in [
                (&b".          "[..], e.first_cluster),
                (b"..         ", parent),
            ]
            .into_iter()
            .enumerate()
            {
                let d = &mut sector[k * ENTRY..(k + 1) * ENTRY];
                d[0..11].copy_from_slice(n);
                d[11] = Attributes::DIRECTORY;
                d[16..18].copy_from_slice(&DOS_DATE.to_le_bytes());
                d[24..26].copy_from_slice(&DOS_DATE.to_le_bytes());
                d[20..22].copy_from_slice(&((c >> 16) as u16).to_le_bytes());
                d[26..28].copy_from_slice(&(c as u16).to_le_bytes());
            }
            dev.write(lba, &sector).await.map_err(Error::Device)?;
            // A FAT directory entry has the size 0.
            e.size = 0;
            e.valid_size = 0;
        }
        self.write_size(dev, &e).await?;
        self.write_attributes(dev, &e).await?;
        Ok(e)
    }

    /// Removes the empty folder at `path` and frees its clusters
    /// (WEB-171); [`Error::Exists`] while it holds entries.
    pub async fn remove_dir<D: BlockDevice>(
        &self,
        dev: &mut D,
        path: &[u8],
    ) -> Result<(), Error<D::Error>> {
        let Some(e) = self.lookup(dev, path).await? else {
            return Err(Error::InvalidName);
        };
        let d = Dir::of(self, &e)?;
        let mut it = d.iter();
        let mut name = [0u8; crate::dir::NAME_BUF_LEN];
        while let Some(x) = it.next(self, dev, &mut name).await? {
            let n = &name[..x.name_len];
            if n != b"." && n != b".." {
                return Err(Error::Exists);
            }
        }
        self.delete_slots(dev, e.loc).await?;
        if self.valid_cluster(e.first_cluster) {
            let count = e
                .contiguous
                .then(|| e.size.div_ceil(self.cluster_bytes()).max(1) as u32);
            Alloc::new(self)
                .free(self, dev, e.first_cluster, count)
                .await?;
        }
        Ok(())
    }

    /// Removes the name at `path` and leaves its data in place: the old
    /// name of an interrupted [`Volume::rename_entry`], whose data the
    /// new name holds.
    pub async fn unlink<D: BlockDevice>(
        &self,
        dev: &mut D,
        path: &[u8],
    ) -> Result<(), Error<D::Error>> {
        match self.lookup(dev, path).await? {
            None => Err(Error::IsADirectory),
            Some(e) => self.delete_slots(dev, e.loc).await,
        }
    }

    /// Writes the attributes of `entry` into its directory entry.
    async fn write_attributes<D: BlockDevice>(
        &self,
        dev: &mut D,
        entry: &DirEntry,
    ) -> Result<(), Error<D::Error>> {
        let count = usize::from(entry.loc.count);
        if self.fs_type() == FsType::ExFat {
            let mut set = [[0u8; ENTRY]; MAX_SLOTS];
            if !(3..=19).contains(&count) {
                return Err(Error::Corrupt);
            }
            let set = &mut set[..count];
            self.read_slots(dev, entry.loc, set).await?;
            set[0][4..6].copy_from_slice(&u16::from(entry.attributes.0).to_le_bytes());
            let sum = exfat_set_checksum(set);
            set[0][2..4].copy_from_slice(&sum.to_le_bytes());
            return self.write_slots(dev, entry.loc, set).await;
        }
        if count == 0 {
            return Err(Error::Corrupt);
        }
        let mut short = [[0u8; ENTRY]; 1];
        let loc = Loc {
            index: entry.loc.index + (count as u32 - 1),
            count: 1,
            ..entry.loc
        };
        self.read_slots(dev, loc, &mut short).await?;
        short[0][11] = entry.attributes.0;
        self.write_slots(dev, loc, &short).await
    }

    /// Marks the directory slots `loc` deleted. When no entry in use
    /// follows them, the deleted slots behind the last entry in use
    /// become end-of-directory slots, so passes over the directory stop
    /// there.
    async fn delete_slots<D: BlockDevice>(
        &self,
        dev: &mut D,
        loc: Loc,
    ) -> Result<(), Error<D::Error>> {
        let mut set = [[0u8; ENTRY]; MAX_SLOTS + 1];
        let n = usize::from(loc.count);
        self.read_slots(dev, loc, &mut set[..n]).await?;
        for s in set[..n].iter_mut() {
            if self.fs_type() == FsType::ExFat {
                s[0] &= 0x7F;
            } else {
                s[0] = 0xE5;
            }
        }
        self.write_slots(dev, loc, &set[..n]).await?;
        let next = Loc {
            index: loc.index + u32::from(loc.count),
            count: 1,
            ..loc
        };
        // The slot behind the set: past the directory's sectors there is
        // none, which ends it like an end-of-directory slot.
        let follows = match self.read_slots(dev, next, &mut set[n..]).await {
            Ok(()) => !self.slot_free(&set[n]),
            Err(Error::Device(e)) => return Err(Error::Device(e)),
            Err(_) => false,
        };
        if follows {
            return Ok(());
        }
        self.trim(dev, loc.chain).await
    }

    /// The slot holds no entry: deleted or end of directory.
    fn slot_free(&self, e: &[u8; ENTRY]) -> bool {
        if self.fs_type() == FsType::ExFat {
            e[0] & 0x80 == 0
        } else {
            e[0] == 0x00 || e[0] == 0xE5
        }
    }

    /// Writes end-of-directory slots over the deleted slots behind the
    /// last entry in use of the directory `chain`.
    async fn trim<D: BlockDevice>(&self, dev: &mut D, chain: Chain) -> Result<(), Error<D::Error>> {
        let mut it = Dir { chain, entry: None }.iter();
        let mut tail = 0;
        let mut end = 0;
        while let Some(e) = it.raw(self, dev).await? {
            end = it.pos();
            if e[0] == 0x00 {
                end -= 1;
                break;
            }
            if !self.slot_free(&e) {
                tail = end;
            }
        }
        let mut fat = SectorBuf::new();
        let mut cache = Cache::new(1, 0);
        for index in tail..end {
            let (lba, at) = self.slot_at(dev, &mut fat, chain, index).await?;
            cache.get_mut(dev, lba).await?[at..at + ENTRY].fill(0);
        }
        cache.flush(dev).await
    }

    /// The entry named `name` in `dir`, ASCII case folded.
    async fn find<D: BlockDevice>(
        &self,
        dev: &mut D,
        dir: &Dir,
        name: &[u8],
    ) -> Result<Option<DirEntry>, Error<D::Error>> {
        let mut buf = [0u8; NAME_BUF_LEN];
        let mut it = dir.iter();
        loop {
            match it.next(self, dev, &mut buf).await {
                Ok(Some(e)) if buf[..e.name_len].eq_ignore_ascii_case(name) => return Ok(Some(e)),
                Ok(Some(_)) | Err(Error::NameTooLong) => {}
                Ok(None) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }

    /// One pass over the slots of `dir`: where `needed` free slots are,
    /// and on FAT which short names derived from `short` are taken.
    async fn free_slots<D: BlockDevice>(
        &self,
        dev: &mut D,
        dir: &Dir,
        needed: u32,
        short: Option<&ShortName>,
    ) -> Result<Slots, Error<D::Error>> {
        let exfat = self.fs_type() == FsType::ExFat;
        let mut slots = Slots {
            total: 0,
            tail: 0,
            first_fit: None,
            basis_taken: false,
            tails: [0; 125],
        };
        let mut it = dir.iter();
        let mut ended = false;
        let mut run_start = 0;
        let mut run = 0;
        while let Some(e) = it.raw(self, dev).await? {
            let index = it.pos() - 1;
            slots.total = index + 1;
            if e[0] == 0x00 {
                ended = true;
            }
            let free = ended
                || if exfat {
                    e[0] & 0x80 == 0
                } else {
                    e[0] == 0xE5
                };
            if free {
                if run == 0 {
                    run_start = index;
                }
                run += 1;
                if slots.first_fit.is_none() && run >= needed {
                    slots.first_fit = Some(run_start);
                }
                // Behind the end of the directory every slot is free, and
                // the room behind the last entry is known to suffice.
                if ended && run >= needed {
                    break;
                }
                continue;
            }
            run = 0;
            slots.tail = index + 1;
            if let Some(short) = short {
                if e[11] & 0x3F != 0x0F && e[11] & 0x08 == 0 {
                    note_short(&mut slots, short, &e);
                }
            }
        }
        Ok(slots)
    }

    /// Adds `clusters` zeroed clusters to the end of `dir` and updates
    /// `dir` to the grown chain. An exFAT subdirectory stays NoFatChain
    /// when the clusters behind it are free; otherwise its clusters move
    /// into the FAT. Its stream extension records the new size.
    async fn grow_dir<D: BlockDevice>(
        &self,
        dev: &mut D,
        alloc: &mut Alloc,
        dir: &mut Dir,
        clusters: u32,
    ) -> Result<(), Error<D::Error>> {
        let Chain::Clusters { first, count } = dir.chain else {
            return Err(Error::DirectoryFull);
        };
        let exfat = self.fs_type() == FsType::ExFat;
        let mut cache = SectorBuf::new();
        // The last cluster and the number of clusters.
        let (mut last, mut n) = match count {
            Some(n) if n > 0 => (first + (n - 1), n),
            Some(_) => return Err(Error::Corrupt),
            None => {
                let mut c = first;
                let mut n = 1u32;
                while let Next::Cluster(x) = self.next_cluster(dev, &mut cache, c).await? {
                    n += 1;
                    if n > self.clusters() {
                        return Err(Error::Corrupt);
                    }
                    c = x;
                }
                (c, n)
            }
        };
        let mut contiguous = count.is_some();
        for _ in 0..clusters {
            let a = alloc
                .allocate(self, dev, 1, last.checked_add(1), contiguous)
                .await?;
            let zero = [0u8; SECTOR_SIZE];
            for s in 0..u64::from(self.cluster_sectors()) {
                dev.write(self.cluster_lba(a.first) + s, &zero).await?;
            }
            if contiguous && a.first != last + 1 {
                // The directory's clusters go into the FAT, linked to the
                // new one.
                for c in first..last {
                    alloc.fat_set(self, dev, c, c + 1).await?;
                }
                alloc.fat_set(self, dev, a.first, Alloc::eoc(self)).await?;
                contiguous = false;
            }
            if !contiguous {
                alloc.fat_set(self, dev, last, a.first).await?;
            }
            alloc.flush(dev).await?;
            last = a.first;
            n += 1;
        }
        dir.chain = Chain::Clusters {
            first,
            count: contiguous.then_some(n),
        };
        if exfat {
            if let Some(loc) = dir.entry {
                let bytes = u64::from(n) * self.cluster_bytes();
                self.update_stream(dev, loc, |s| {
                    if !contiguous {
                        s[1] &= !0x02;
                    }
                    s[8..16].copy_from_slice(&bytes.to_le_bytes());
                    s[24..32].copy_from_slice(&bytes.to_le_bytes());
                })
                .await?;
            }
        }
        Ok(())
    }

    /// Patches the stream extension of the exFAT entry set at `loc` and
    /// renews the set checksum.
    pub(crate) async fn update_stream<D: BlockDevice>(
        &self,
        dev: &mut D,
        loc: Loc,
        patch: impl FnOnce(&mut [u8; ENTRY]),
    ) -> Result<(), Error<D::Error>> {
        self.update_set(dev, loc, |set| patch(&mut set[1])).await
    }

    /// Rewrites the exFAT entry set at `loc` after `patch` changed it
    /// (`set[0]` the file entry, `set[1]` the stream extension), with its
    /// checksum.
    pub(crate) async fn update_set<D: BlockDevice>(
        &self,
        dev: &mut D,
        loc: Loc,
        patch: impl FnOnce(&mut [[u8; ENTRY]]),
    ) -> Result<(), Error<D::Error>> {
        let mut set = [[0u8; ENTRY]; MAX_SLOTS];
        let count = usize::from(loc.count);
        if !(3..=19).contains(&count) {
            return Err(Error::Corrupt);
        }
        let set = &mut set[..count];
        self.read_slots(dev, loc, set).await?;
        if set[0][0] != 0x85 || usize::from(set[0][1]) + 1 != count || set[1][0] != 0xC0 {
            return Err(Error::Corrupt);
        }
        patch(set);
        let sum = exfat_set_checksum(set);
        set[0][2..4].copy_from_slice(&sum.to_le_bytes());
        self.write_slots(dev, loc, set).await
    }

    /// The device sector and byte offset of slot `index` of `chain`.
    async fn slot_at<D: BlockDevice>(
        &self,
        dev: &mut D,
        fat: &mut SectorBuf,
        chain: Chain,
        index: u32,
    ) -> Result<(u64, usize), Error<D::Error>> {
        let sector = index / u32::from(ENTRIES_PER_SECTOR);
        let at = (index % u32::from(ENTRIES_PER_SECTOR)) as usize * ENTRY;
        match chain {
            Chain::Fixed { lba, sectors } => {
                if sector >= sectors {
                    return Err(Error::Corrupt);
                }
                Ok((lba + u64::from(sector), at))
            }
            Chain::Clusters { first, count } => {
                let hops = sector >> self.cluster_shift();
                let within = sector & (self.cluster_sectors() - 1);
                let c = match count {
                    Some(n) if hops < n => first + hops,
                    Some(_) => return Err(Error::Corrupt),
                    None => {
                        let mut c = first;
                        for _ in 0..hops {
                            match self.next_cluster(dev, fat, c).await? {
                                Next::Cluster(x) => c = x,
                                Next::End => return Err(Error::Corrupt),
                            }
                        }
                        c
                    }
                };
                if !self.valid_cluster(c) {
                    return Err(Error::Corrupt);
                }
                Ok((self.cluster_lba(c) + u64::from(within), at))
            }
        }
    }

    pub(crate) async fn read_slots<D: BlockDevice>(
        &self,
        dev: &mut D,
        loc: Loc,
        out: &mut [[u8; ENTRY]],
    ) -> Result<(), Error<D::Error>> {
        let mut fat = SectorBuf::new();
        let mut cache = Cache::new(1, 0);
        for (k, e) in out.iter_mut().enumerate() {
            let (lba, at) = self
                .slot_at(dev, &mut fat, loc.chain, loc.index + k as u32)
                .await?;
            e.copy_from_slice(&cache.get(dev, lba).await?[at..at + ENTRY]);
        }
        Ok(())
    }

    pub(crate) async fn write_slots<D: BlockDevice>(
        &self,
        dev: &mut D,
        loc: Loc,
        entries: &[[u8; ENTRY]],
    ) -> Result<(), Error<D::Error>> {
        let mut fat = SectorBuf::new();
        let mut cache = Cache::new(1, 0);
        for (k, e) in entries.iter().enumerate() {
            let (lba, at) = self
                .slot_at(dev, &mut fat, loc.chain, loc.index + k as u32)
                .await?;
            cache.get_mut(dev, lba).await?[at..at + ENTRY].copy_from_slice(e);
        }
        cache.flush(dev).await
    }

    /// The exFAT name hash of `units`, up-cased through the volume's
    /// up-case table (exFAT specification, sections 7.2 and 7.6.4).
    async fn name_hash<D: BlockDevice>(
        &self,
        dev: &mut D,
        units: &[u16],
    ) -> Result<u16, Error<D::Error>> {
        let mut upper = [0u16; 255];
        let upper = &mut upper[..units.len()];
        upper.copy_from_slice(units);
        let (cluster, bytes) = self.upcase();
        let mut buf = SectorBuf::new();
        let base = self.cluster_lba(cluster);
        // Table entry `k` holds the up-case form of character `ch`; 0xFFFF
        // followed by a count skips that many characters that map to
        // themselves.
        let mut ch: u32 = 0;
        let mut k = 0u32;
        let entries = bytes / 2;
        let mut skip_next = false;
        // The walk ends behind the name's highest character.
        let last = units.iter().copied().max().map_or(0, u32::from);
        while k < entries && ch <= last {
            let off = u64::from(k) * 2;
            let s = buf.load(dev, base + off / SECTOR_SIZE as u64).await?;
            let v = le16(s, (off % SECTOR_SIZE as u64) as usize);
            k += 1;
            if skip_next {
                ch += u32::from(v);
                skip_next = false;
                continue;
            }
            if v == 0xFFFF && k < entries {
                skip_next = true;
                continue;
            }
            for (u, o) in upper.iter_mut().zip(units) {
                if u32::from(*o) == ch {
                    *u = v;
                }
            }
            ch += 1;
        }
        let mut hash = 0u16;
        for &u in upper.iter() {
            for b in u.to_le_bytes() {
                hash = set_checksum(hash, b);
            }
        }
        Ok(hash)
    }
}

/// The name as UTF-16 units, checked for a valid long file name.
/// `name` can be a file's name: what [`Volume::create_file`] takes,
/// without a path.
pub fn valid_name(name: &[u8]) -> bool {
    utf16_name(name, &mut [0; 255]).is_some()
}

fn utf16_name(name: &[u8], out: &mut [u16; 255]) -> Option<usize> {
    let s = core::str::from_utf8(name).ok()?;
    if s.is_empty() || s == "." || s == ".." || s.ends_with(['.', ' ']) {
        return None;
    }
    let mut n = 0;
    for c in s.chars() {
        if (c as u32) < 0x20 || "\"*/:<>?\\|".contains(c) {
            return None;
        }
        let mut pair = [0u16; 2];
        for &u in c.encode_utf16(&mut pair).iter() {
            *out.get_mut(n)? = u;
            n += 1;
        }
    }
    Some(n)
}

/// The short-name basis of a long name (fatgen103, section 7.4): upper
/// case, characters outside the short-name set as `_`, spaces and
/// leading periods dropped, the name part to the last period cut to 8
/// characters and the extension to 3.
fn short_basis(units: &[u16]) -> ShortName {
    let mut name = [b' '; 11];
    let mut lossy = false;
    let dot = u16::from(b'.');
    let lead = units.iter().position(|&u| u != dot).unwrap_or(units.len());
    let last_dot = units[lead..]
        .iter()
        .rposition(|&u| u == dot)
        .map(|d| lead + d);
    let mut base_len = 0;
    let mut ext_len = 0;
    let mut leading = true;
    for (i, &u) in units.iter().enumerate() {
        if u == u16::from(b' ') || (leading && u == u16::from(b'.')) {
            lossy = true;
            continue;
        }
        leading = false;
        let in_ext = last_dot.is_some_and(|d| i > d);
        if Some(i) == last_dot {
            continue;
        }
        if u == u16::from(b'.') {
            // A period before the last one.
            lossy = true;
            continue;
        }
        let c = short_char(u);
        if u >= 0x80 || c != (u as u8).to_ascii_uppercase() {
            lossy = true;
        }
        if in_ext {
            if ext_len < 3 {
                name[8 + ext_len] = c;
                ext_len += 1;
            } else {
                lossy = true;
            }
        } else if base_len < 8 {
            name[base_len] = c;
            base_len += 1;
        } else {
            lossy = true;
        }
    }
    if base_len == 0 {
        name[0] = b'_';
        base_len = 1;
        lossy = true;
    }
    if name[0] == 0xE5 {
        name[0] = 0x05;
    }
    // Exact: the long name is the 8.3 name in upper case.
    let exact = !lossy && {
        let mut formed = [0u16; 12];
        let mut n = 0;
        for &c in &name[..base_len] {
            formed[n] = u16::from(c);
            n += 1;
        }
        if ext_len > 0 {
            formed[n] = u16::from(b'.');
            n += 1;
            for &c in &name[8..8 + ext_len] {
                formed[n] = u16::from(c);
                n += 1;
            }
        }
        formed[..n] == *units
    };
    ShortName {
        name,
        base_len,
        lossy,
        exact,
    }
}

/// A UTF-16 unit as a short-name character: ASCII letters in upper case,
/// digits and `$%'-_@~`!(){}^#&` as they are, everything else `_`.
fn short_char(u: u16) -> u8 {
    if u >= 0x80 {
        return b'_';
    }
    let c = (u as u8).to_ascii_uppercase();
    if c.is_ascii_alphanumeric() || b"$%'-_@~`!(){}^#&".contains(&c) {
        c
    } else {
        b'_'
    }
}

/// Records in `slots` whether the short name `e` takes the basis of
/// `short` or one of its numeric tails.
fn note_short(slots: &mut Slots, short: &ShortName, e: &[u8; ENTRY]) {
    if e[0..11] == short.name {
        slots.basis_taken = true;
        return;
    }
    if e[8..11] != short.name[8..11] {
        return;
    }
    let base = &e[0..8];
    let Some(t) = base.iter().position(|&c| c == b'~') else {
        return;
    };
    let digits = &base[t + 1..];
    let digits = &digits[..digits
        .iter()
        .position(|&c| c == b' ')
        .unwrap_or(digits.len())];
    if digits.is_empty() || digits.len() > 3 || !digits.iter().all(u8::is_ascii_digit) {
        return;
    }
    let n = digits
        .iter()
        .fold(0usize, |n, &d| n * 10 + usize::from(d - b'0'));
    if n == 0 || t != short.base_len.min(8 - 1 - digits.len()) || base[..t] != short.name[..t] {
        return;
    }
    slots.tails[n / 8] |= 1 << (n % 8);
}

/// The short name for the new entry: the basis when it is exact or
/// carries no loss and is free, otherwise the basis with the lowest free
/// numeric tail `~1` to `~999`.
fn pick_short<E>(short: ShortName, slots: &Slots) -> Result<ShortName, Error<E>> {
    if !short.lossy && !slots.basis_taken {
        return Ok(short);
    }
    for n in 1..1000usize {
        if slots.tails[n / 8] & (1 << (n % 8)) != 0 {
            continue;
        }
        let mut digits = [0u8; 3];
        let mut len = 0;
        let mut v = n;
        while v > 0 {
            digits[len] = b'0' + (v % 10) as u8;
            v /= 10;
            len += 1;
        }
        let keep = short.base_len.min(8 - 1 - len);
        let mut name = short.name;
        name[keep] = b'~';
        for i in 0..len {
            name[keep + 1 + i] = digits[len - 1 - i];
        }
        name[keep + 1 + len..8].fill(b' ');
        return Ok(ShortName {
            name,
            base_len: keep + 1 + len,
            lossy: true,
            exact: false,
        });
    }
    Err(Error::Exists)
}

/// The long-name entries and the short entry of a new FAT file, in
/// on-disk order; returns their number.
fn fat_entries(
    set: &mut [[u8; ENTRY]; MAX_SLOTS],
    units: &[u16],
    short: &ShortName,
    first_cluster: u32,
    size: u64,
    vol: &Volume,
) -> usize {
    let lfn = if short.exact {
        0
    } else {
        units.len().div_ceil(13)
    };
    let sum = short_checksum(&short.name);
    for (slot, ord) in (1..=lfn).rev().enumerate() {
        let e = &mut set[slot];
        e[0] = ord as u8 | if ord == lfn { 0x40 } else { 0 };
        e[11] = 0x0F;
        e[13] = sum;
        for (k, at) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30]
            .into_iter()
            .enumerate()
        {
            let i = (ord - 1) * 13 + k;
            let u = match i.cmp(&units.len()) {
                core::cmp::Ordering::Less => units[i],
                core::cmp::Ordering::Equal => 0x0000,
                core::cmp::Ordering::Greater => 0xFFFF,
            };
            e[at..at + 2].copy_from_slice(&u.to_le_bytes());
        }
    }
    let e = &mut set[lfn];
    e[0..11].copy_from_slice(&short.name);
    e[11] = Attributes::ARCHIVE;
    for at in [16, 18, 24] {
        e[at..at + 2].copy_from_slice(&DOS_DATE.to_le_bytes());
    }
    for at in [14, 22] {
        e[at..at + 2].copy_from_slice(&DOS_TIME.to_le_bytes());
    }
    if vol.fs_type() == FsType::Fat32 {
        e[20..22].copy_from_slice(&((first_cluster >> 16) as u16).to_le_bytes());
    }
    e[26..28].copy_from_slice(&(first_cluster as u16).to_le_bytes());
    e[28..32].copy_from_slice(&(size as u32).to_le_bytes());
    lfn + 1
}

/// The entry set of a new exFAT file with a valid data length of 0;
/// returns its number of entries.
fn exfat_entries(
    set: &mut [[u8; ENTRY]; MAX_SLOTS],
    units: &[u16],
    hash: u16,
    first_cluster: u32,
    size: u64,
    no_fat_chain: bool,
) -> usize {
    let names = units.len().div_ceil(15);
    let count = 2 + names;
    let stamp = (u32::from(DOS_DATE) << 16) | u32::from(DOS_TIME);
    let f = &mut set[0];
    f[0] = 0x85;
    f[1] = (count - 1) as u8;
    f[4..6].copy_from_slice(&u16::from(Attributes::ARCHIVE).to_le_bytes());
    for at in [8, 12, 16] {
        f[at..at + 4].copy_from_slice(&stamp.to_le_bytes());
    }
    let s = &mut set[1];
    s[0] = 0xC0;
    // AllocationPossible, NoFatChain.
    s[1] = 0x01 | if no_fat_chain { 0x02 } else { 0 };
    s[3] = units.len() as u8;
    s[4..6].copy_from_slice(&hash.to_le_bytes());
    s[20..24].copy_from_slice(&first_cluster.to_le_bytes());
    s[24..32].copy_from_slice(&size.to_le_bytes());
    for (k, chunk) in units.chunks(15).enumerate() {
        let n = &mut set[2 + k];
        n[0] = 0xC1;
        for (i, &u) in chunk.iter().enumerate() {
            n[2 + 2 * i..4 + 2 * i].copy_from_slice(&u.to_le_bytes());
        }
    }
    let sum = exfat_set_checksum(&set[..count]);
    set[0][2..4].copy_from_slice(&sum.to_le_bytes());
    count
}

/// The checksum of an exFAT entry set, skipping its own field.
fn exfat_set_checksum(set: &[[u8; ENTRY]]) -> u16 {
    let mut sum = 0u16;
    for (i, e) in set.iter().enumerate() {
        for (k, &b) in e.iter().enumerate() {
            if i != 0 || (k != 2 && k != 3) {
                sum = set_checksum(sum, b);
            }
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn basis(s: &str) -> (String, bool, bool) {
        let b = short_basis(&units(s));
        (
            String::from_utf8(b.name.to_vec()).unwrap(),
            b.lossy,
            b.exact,
        )
    }

    #[test]
    fn short_name_basis() {
        assert_eq!(basis("HD40.BIN"), ("HD40    BIN".into(), false, true));
        assert_eq!(basis("hd40.bin"), ("HD40    BIN".into(), false, false));
        assert_eq!(
            basis("A long file name.image"),
            ("ALONGFILIMA".into(), true, false)
        );
        assert_eq!(basis(".hidden"), ("HIDDEN     ".into(), true, false));
        assert_eq!(basis("a.b.c"), ("AB      C  ".into(), true, false));
        assert_eq!(basis("Übergröße.img"), ("_BERGR__IMG".into(), true, false));
        assert_eq!(basis("x+y=z"), ("X_Y_Z      ".into(), true, false));
    }

    #[test]
    fn numeric_tails() {
        let short = short_basis(&units("A long file name.img"));
        let mut slots = Slots {
            total: 0,
            tail: 0,
            first_fit: None,
            basis_taken: false,
            tails: [0; 125],
        };
        let pick = |slots: &Slots| {
            String::from_utf8(pick_short::<()>(short, slots).unwrap().name.to_vec()).unwrap()
        };
        assert_eq!(pick(&slots), "ALONGF~1IMG");
        let mut e = [0u8; ENTRY];
        e[0..11].copy_from_slice(b"ALONGF~1IMG");
        note_short(&mut slots, &short, &e);
        e[0..11].copy_from_slice(b"ALONGF~2IMG");
        note_short(&mut slots, &short, &e);
        // Another extension does not take a tail.
        e[0..11].copy_from_slice(b"ALONGF~3TXT");
        note_short(&mut slots, &short, &e);
        assert_eq!(pick(&slots), "ALONGF~3IMG");
        for n in 3..10 {
            let name = format!("ALONGF~{n}IMG");
            e[0..11].copy_from_slice(name.as_bytes());
            note_short(&mut slots, &short, &e);
        }
        assert_eq!(pick(&slots), "ALONG~10IMG");
        // A short basis keeps all of its characters.
        let short = short_basis(&units("ab+.c"));
        let fresh = Slots {
            tails: [0; 125],
            ..slots
        };
        assert_eq!(
            String::from_utf8(pick_short::<()>(short, &fresh).unwrap().name.to_vec()).unwrap(),
            "AB_~1   C  "
        );
    }

    #[test]
    fn long_name_validity() {
        let mut out = [0u16; 255];
        assert_eq!(utf16_name(b"HD40.bin", &mut out), Some(8));
        assert_eq!(utf16_name("😀.img".as_bytes(), &mut out), Some(6));
        for bad in [
            "", ".", "..", "a/b", "a:b", "name.", "name ", "a\u{1}b", "a*",
        ] {
            assert_eq!(utf16_name(bad.as_bytes(), &mut out), None, "{bad:?}");
        }
        assert_eq!(utf16_name(&[0xFF], &mut out), None);
        assert_eq!(utf16_name("x".repeat(255).as_bytes(), &mut out), Some(255));
        assert_eq!(utf16_name("x".repeat(256).as_bytes(), &mut out), None);
    }
}
