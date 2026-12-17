//! Files mapped to their extents (CFG-081), read and written within their
//! size.

use heapless::Vec;

use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::dir::{Attributes, DirEntry};
use crate::error::Error;
use crate::io::{self, SectorMap};
use crate::volume::{Next, SectorBuf, Volume};

/// A run of consecutive sectors of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Extent {
    /// Position in the file, in sectors.
    pub file_sector: u64,
    /// First device sector.
    pub lba: u64,
    /// Length in sectors.
    pub sectors: u64,
}

/// An open file: its extents, at most `N`, covering the sectors that hold
/// its size. The file is mapped once when opened; reads and writes then
/// go to the device without consulting the FAT.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File<const N: usize> {
    extents: Vec<Extent, N>,
    size: u64,
    valid_size: u64,
    attributes: Attributes,
}

impl<const N: usize> File<N> {
    /// Maps the file `e` describes: one extent for an exFAT NoFatChain
    /// file, otherwise one per run of consecutive clusters in its FAT
    /// chain. [`Error::TooFragmented`] with the extent count when there
    /// are more than `N`.
    pub async fn open<D: BlockDevice>(
        vol: &Volume,
        dev: &mut D,
        e: &DirEntry,
    ) -> Result<Self, Error<D::Error>> {
        if e.attributes.is_dir() {
            return Err(Error::IsADirectory);
        }
        let mut map = Mapper {
            file: File {
                extents: Vec::new(),
                size: e.size,
                valid_size: e.valid_size.min(e.size),
                attributes: e.attributes,
            },
            shift: vol.cluster_shift(),
            total: e.size.div_ceil(SECTOR_SIZE as u64),
            remaining: e.size.div_ceil(SECTOR_SIZE as u64),
            fragments: 0,
        };
        let need = e.size.div_ceil(vol.cluster_bytes());
        if need == 0 {
            return Ok(map.file);
        }
        if need > u64::from(vol.clusters()) || !vol.valid_cluster(e.first_cluster) {
            return Err(Error::Corrupt);
        }
        let need = need as u32;
        if e.contiguous {
            if !vol.valid_cluster(e.first_cluster + (need - 1)) {
                return Err(Error::Corrupt);
            }
            map.push(vol, e.first_cluster, need);
        } else {
            let mut cache = SectorBuf::new();
            let mut start = e.first_cluster;
            let mut run = 1;
            let mut c = start;
            for _ in 1..need {
                let Next::Cluster(n) = vol.next_cluster(dev, &mut cache, c).await? else {
                    return Err(Error::Corrupt);
                };
                if n == c + 1 {
                    run += 1;
                } else {
                    map.push(vol, start, run);
                    start = n;
                    run = 1;
                }
                c = n;
            }
            map.push(vol, start, run);
        }
        if map.fragments as usize > N {
            return Err(Error::TooFragmented {
                fragments: map.fragments,
            });
        }
        Ok(map.file)
    }

    /// File size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Bytes holding written data (exFAT valid data length).
    pub fn valid_size(&self) -> u64 {
        self.valid_size
    }

    pub fn attributes(&self) -> Attributes {
        self.attributes
    }

    /// The read-only attribute (CFG-080).
    pub fn read_only(&self) -> bool {
        self.attributes.read_only()
    }

    pub fn extents(&self) -> &[Extent] {
        &self.extents
    }

    /// The cluster holding the file's last sector, from its mapping.
    fn last_cluster(&self, vol: &Volume) -> Option<u32> {
        let e = self.extents.last()?;
        let lba = e.lba + e.sectors - 1;
        let first = vol.cluster_lba(2);
        Some(((lba.checked_sub(first)? >> vol.cluster_shift()) + 2) as u32)
    }

    /// Grows the file `e` describes to `size` and maps the clusters added,
    /// without following its FAT chain from the start: the chain is
    /// extended at the mapped last cluster, and only the new clusters are
    /// looked up. The cost of a growth step does not depend on the file's
    /// length (INI-050).
    pub async fn grow<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        e: &mut DirEntry,
        size: u64,
    ) -> Result<(), Error<D::Error>> {
        let last = self.last_cluster(vol);
        let old_n = self.size.div_ceil(vol.cluster_bytes());
        let r = vol.set_size_from(dev, e, size, last).await;
        let new_n = e.size.div_ceil(vol.cluster_bytes());
        // An empty file, a contiguous one, or a mapping that does not fit
        // the entry: mapped afresh.
        let Some(mut c) = last.filter(|_| old_n > 0 && !e.contiguous && new_n >= old_n) else {
            *self = File::open(vol, dev, e).await?;
            return r;
        };
        let shift = vol.cluster_shift();
        let mut map = Mapper {
            file: File {
                extents: Vec::new(),
                size: e.size,
                valid_size: e.valid_size.min(e.size),
                attributes: e.attributes,
            },
            shift,
            total: e.size.div_ceil(SECTOR_SIZE as u64),
            remaining: e.size.div_ceil(SECTOR_SIZE as u64),
            fragments: 0,
        };
        // The old extents as runs of whole clusters; the last one stays
        // open to take the new clusters that follow it.
        let first_lba = vol.cluster_lba(2);
        let runs = self.extents.len();
        let mut start = 0;
        let mut run = 0;
        for (i, x) in self.extents.iter().enumerate() {
            let s = (((x.lba - first_lba) >> shift) + 2) as u32;
            let n = (x.sectors.div_ceil(1 << shift)) as u32;
            if i + 1 < runs {
                map.push(vol, s, n);
            } else {
                start = s;
                run = n;
            }
        }
        let mut cache = SectorBuf::new();
        for _ in old_n..new_n {
            let Next::Cluster(n) = vol.next_cluster(dev, &mut cache, c).await? else {
                return Err(Error::Corrupt);
            };
            if n == c + 1 {
                run += 1;
            } else {
                map.push(vol, start, run);
                start = n;
                run = 1;
            }
            c = n;
        }
        map.push(vol, start, run);
        if map.fragments as usize > N {
            return Err(Error::TooFragmented {
                fragments: map.fragments,
            });
        }
        *self = map.file;
        r
    }

    /// Number of extents (CFG-081 fragment count).
    pub fn fragments(&self) -> usize {
        self.extents.len()
    }

    /// DSK-25: a contiguous file whose data is all valid grows to the end
    /// of its last cluster (`cluster_sectors` sectors per cluster): its
    /// size becomes the size the FAT allocated. The new size, or `None`
    /// for a fragmented or empty file and for exFAT data beyond the valid
    /// length, which keep their size.
    pub fn extend_to_allocation(&mut self, cluster_sectors: u64) -> Option<u64> {
        if self.valid_size != self.size || cluster_sectors == 0 {
            return None;
        }
        let [e] = self.extents.as_mut_slice() else {
            return None;
        };
        e.sectors = e.sectors.div_ceil(cluster_sectors) * cluster_sectors;
        self.size = e.sectors * 512;
        self.valid_size = self.size;
        Some(self.size)
    }

    /// The data lies in one run of device sectors.
    pub fn is_contiguous(&self) -> bool {
        self.extents.len() <= 1
    }

    /// First and last device sector of a contiguous, non-empty file
    /// (CFG-081).
    pub fn sector_range(&self) -> Option<(u64, u64)> {
        match self.extents.as_slice() {
            [e] => Some((e.lba, e.lba + e.sectors - 1)),
            _ => None,
        }
    }

    /// Reads `buf.len()` bytes at byte `offset`. Bytes past the valid data
    /// length read as zeros.
    pub async fn read<D: BlockDevice>(
        &self,
        dev: &mut D,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<(), Error<D::Error>> {
        let end = offset
            .checked_add(buf.len() as u64)
            .filter(|&end| end <= self.size)
            .ok_or(Error::OutOfRange)?;
        let data = (end.min(self.valid_size).max(offset) - offset) as usize;
        io::read(dev, self, offset, &mut buf[..data]).await?;
        buf[data..].fill(0);
        Ok(())
    }

    /// Writes `data` at byte `offset`, within the file's size.
    pub async fn write<D: BlockDevice>(
        &self,
        dev: &mut D,
        offset: u64,
        data: &[u8],
    ) -> Result<(), Error<D::Error>> {
        if self.read_only() {
            return Err(Error::ReadOnly);
        }
        let end = offset
            .checked_add(data.len() as u64)
            .filter(|&end| end <= self.size)
            .ok_or(Error::OutOfRange)?;
        if end > self.valid_size {
            return Err(Error::BeyondValidData);
        }
        io::write(dev, self, offset, data).await
    }
}

impl<const N: usize> SectorMap for File<N> {
    fn locate(&self, sector: u64) -> Option<(u64, u64)> {
        let i = self
            .extents
            .partition_point(|e| e.file_sector + e.sectors <= sector);
        let e = self.extents.get(i)?;
        let skip = sector.checked_sub(e.file_sector)?;
        Some((e.lba + skip, e.sectors - skip))
    }
}

/// Collects the extents of a file while its chain is walked.
struct Mapper<const N: usize> {
    file: File<N>,
    shift: u8,
    /// Sectors holding the file.
    total: u64,
    /// Sectors of the file not yet mapped.
    remaining: u64,
    fragments: u32,
}

impl<const N: usize> Mapper<N> {
    /// Adds `count` clusters from `first`; extents past capacity are only
    /// counted.
    fn push(&mut self, vol: &Volume, first: u32, count: u32) {
        let sectors = (u64::from(count) << self.shift).min(self.remaining);
        if sectors == 0 {
            return;
        }
        self.fragments += 1;
        let _ = self.file.extents.push(Extent {
            file_sector: self.total - self.remaining,
            lba: vol.cluster_lba(first),
            sectors,
        });
        self.remaining -= sectors;
    }
}

impl Volume {
    /// The file at `path`, mapped (see [`File::open`]).
    pub async fn open_file<D: BlockDevice, const N: usize>(
        &self,
        dev: &mut D,
        path: &[u8],
    ) -> Result<File<N>, Error<D::Error>> {
        match self.lookup(dev, path).await? {
            None => Err(Error::IsADirectory),
            Some(e) => File::open(self, dev, &e).await,
        }
    }
}
