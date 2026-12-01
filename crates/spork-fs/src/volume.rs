//! Mounting (PLT-055) and the geometry of FAT12/16/32 (Microsoft FAT
//! specification, fatgen103) and exFAT (Microsoft exFAT specification)
//! volumes.

use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::dir::Dir;
use crate::error::Error;
use crate::partition::{self, Partition, Scheme, le16, le32, le64};

/// File system type of a mounted volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum FsType {
    Fat12,
    Fat16,
    Fat32,
    ExFat,
}

impl FsType {
    /// Name for the PLT-056 log line.
    pub fn name(self) -> &'static str {
        match self {
            FsType::Fat12 => "FAT12",
            FsType::Fat16 => "FAT16",
            FsType::Fat32 => "FAT32",
            FsType::ExFat => "exFAT",
        }
    }
}

/// Where a volume keeps its root directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub(crate) enum Root {
    /// FAT12/16: a fixed sector range after the FATs.
    Fixed { lba: u64, sectors: u32 },
    /// FAT32 and exFAT: a cluster chain.
    Cluster(u32),
}

/// The value of a FAT entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Cluster(u32),
    End,
}

/// A mounted volume: its place on the device and its geometry. It holds no
/// buffers; operations take the device as an argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Volume {
    fs_type: FsType,
    partition: Partition,
    /// First sector of the active FAT.
    fat_lba: u64,
    /// First sector of cluster 2.
    data_lba: u64,
    /// log2 of the sectors per cluster.
    cluster_shift: u8,
    /// Number of data clusters; valid cluster numbers are 2..=clusters+1.
    clusters: u32,
    root: Root,
    /// Sectors per FAT.
    fat_sectors: u32,
    /// FAT copies an update writes, from `fat_lba` on: every FAT when the
    /// FATs mirror each other, the active one otherwise.
    fat_copies: u8,
    /// FAT32 FSInfo sector; 0 when the volume has none.
    fsinfo_lba: u64,
    /// exFAT: the active allocation bitmap's first cluster; 0 when the
    /// volume cannot be written (no bitmap, or its clusters are not
    /// consecutive).
    bitmap_cluster: u32,
    /// exFAT: first cluster and length in bytes of the up-case table; 0
    /// when it is missing or its clusters are not consecutive.
    upcase_cluster: u32,
    upcase_bytes: u32,
}

/// A sector buffer that remembers which sector it holds.
pub(crate) struct SectorBuf {
    lba: Option<u64>,
    pub(crate) data: [u8; SECTOR_SIZE],
}

impl SectorBuf {
    pub(crate) const fn new() -> Self {
        SectorBuf {
            lba: None,
            data: [0; SECTOR_SIZE],
        }
    }

    pub(crate) async fn load<D: BlockDevice>(
        &mut self,
        dev: &mut D,
        lba: u64,
    ) -> Result<&[u8; SECTOR_SIZE], Error<D::Error>> {
        if self.lba != Some(lba) {
            self.lba = None;
            dev.read(lba, &mut self.data).await?;
            self.lba = Some(lba);
        }
        Ok(&self.data)
    }
}

impl Volume {
    /// Mounts the volume of `dev` (PLT-055): the first FAT or exFAT
    /// partition of an MBR or GPT, and when that fails, the whole device.
    /// [`Error::NoFilesystem`] when neither holds a valid volume.
    pub async fn mount<D: BlockDevice>(dev: &mut D) -> Result<Volume, Error<D::Error>> {
        let mut buf = [0u8; SECTOR_SIZE];
        dev.read(0, &mut buf).await?;
        if let Some(p) = partition::find(dev, &buf).await? {
            match Self::mount_at(dev, p).await {
                Err(Error::Device(e)) => return Err(Error::Device(e)),
                Err(_) => {}
                ok => return ok,
            }
        }
        let whole = Partition {
            scheme: Scheme::Whole,
            start: 0,
            sectors: dev.sectors(),
        };
        Self::mount_at(dev, whole).await
    }

    /// Mounts the volume whose boot sector is the first sector of `p`.
    pub async fn mount_at<D: BlockDevice>(
        dev: &mut D,
        p: Partition,
    ) -> Result<Volume, Error<D::Error>> {
        let mut buf = [0u8; SECTOR_SIZE];
        dev.read(p.start, &mut buf).await?;
        if &buf[3..11] == b"EXFAT   " {
            Self::exfat(dev, p, &buf).await
        } else {
            Self::fat(p, &buf)
        }
    }

    /// A FAT12/16/32 boot sector (fatgen103, sections 3 and 4).
    fn fat<E>(p: Partition, b: &[u8; SECTOR_SIZE]) -> Result<Volume, Error<E>> {
        let none = Err(Error::NoFilesystem);
        if b[510..512] != [0x55, 0xAA] || !(b[0] == 0xEB || b[0] == 0xE9) {
            return none;
        }
        let bytes_per_sector = le16(b, 11);
        match bytes_per_sector {
            512 => {}
            1024 | 2048 | 4096 => return Err(Error::UnsupportedSectorSize),
            _ => return none,
        }
        let sectors_per_cluster = b[13];
        let reserved = u64::from(le16(b, 14));
        let fats = u64::from(b[16]);
        let root_entries = u64::from(le16(b, 17));
        let total16 = le16(b, 19);
        let media = b[21];
        let fat16_size = le16(b, 22);
        let total = if total16 != 0 {
            u64::from(total16)
        } else {
            u64::from(le32(b, 32))
        };
        let fat_size = if fat16_size != 0 {
            u64::from(fat16_size)
        } else {
            u64::from(le32(b, 36))
        };
        if !sectors_per_cluster.is_power_of_two()
            || reserved == 0
            || fats == 0
            || !(media == 0xF0 || media >= 0xF8)
            || fat_size == 0
            || total == 0
            || total > p.sectors
        {
            return none;
        }
        let root_sectors = (root_entries * 32).div_ceil(SECTOR_SIZE as u64);
        let first_data = reserved + fats * fat_size + root_sectors;
        if first_data >= total {
            return none;
        }
        let clusters = (total - first_data) / u64::from(sectors_per_cluster);
        let fs_type = if clusters < 4085 {
            FsType::Fat12
        } else if clusters < 65525 {
            FsType::Fat16
        } else {
            FsType::Fat32
        };
        let clusters = clusters as u32;
        // The FAT covers every cluster.
        let fat_bits: u64 = match fs_type {
            FsType::Fat12 => 12,
            FsType::Fat16 => 16,
            _ => 32,
        };
        if fat_size * SECTOR_SIZE as u64 * 8 < (u64::from(clusters) + 2) * fat_bits {
            return none;
        }
        let mut active = None;
        let root = if fs_type == FsType::Fat32 {
            let root_cluster = le32(b, 44);
            if root_entries != 0 || fat16_size != 0 || !(2..=clusters + 1).contains(&root_cluster) {
                return none;
            }
            // Extended flags: bit 7 set means only the FAT in bits 0–3 is
            // active.
            let ext_flags = le16(b, 40);
            if ext_flags & 0x80 != 0 {
                let a = u64::from(ext_flags & 0x0F);
                if a >= fats {
                    return none;
                }
                active = Some(a);
            }
            Root::Cluster(root_cluster)
        } else {
            if root_entries == 0 {
                return none;
            }
            Root::Fixed {
                lba: p.start + reserved + fats * fat_size,
                sectors: root_sectors as u32,
            }
        };
        // FAT12/16 and a mirrored FAT32 update every FAT; a FAT32 with
        // mirroring off updates the active one.
        let (active, fat_copies) = match active {
            Some(a) => (a, 1),
            None => (0, fats.min(u64::from(u8::MAX)) as u8),
        };
        let fsinfo = u64::from(le16(b, 48));
        let fsinfo_lba = if fs_type == FsType::Fat32 && fsinfo != 0 && fsinfo < reserved {
            p.start + fsinfo
        } else {
            0
        };
        Ok(Volume {
            fs_type,
            partition: Partition {
                sectors: total,
                ..p
            },
            fat_lba: p.start + reserved + active * fat_size,
            data_lba: p.start + first_data,
            cluster_shift: sectors_per_cluster.trailing_zeros() as u8,
            clusters,
            root,
            fat_sectors: fat_size.min(u64::from(u32::MAX)) as u32,
            fat_copies,
            fsinfo_lba,
            bitmap_cluster: 0,
            upcase_cluster: 0,
            upcase_bytes: 0,
        })
    }

    /// An exFAT main boot region (exFAT specification, section 3.1).
    async fn exfat<D: BlockDevice>(
        dev: &mut D,
        p: Partition,
        b: &[u8; SECTOR_SIZE],
    ) -> Result<Volume, Error<D::Error>> {
        let none = Err(Error::NoFilesystem);
        if b[0..3] != [0xEB, 0x76, 0x90] || b[510..512] != [0x55, 0xAA] {
            return none;
        }
        if b[11..64].iter().any(|&x| x != 0) {
            return none;
        }
        let volume_length = le64(b, 72);
        let fat_offset = u64::from(le32(b, 80));
        let fat_length = u64::from(le32(b, 84));
        let heap_offset = u64::from(le32(b, 88));
        let clusters = le32(b, 92);
        let root_cluster = le32(b, 96);
        let flags = le16(b, 106);
        let sector_shift = b[108];
        let cluster_shift = b[109];
        let fats = b[110];
        match sector_shift {
            9 => {}
            10..=12 => return Err(Error::UnsupportedSectorSize),
            _ => return none,
        }
        if cluster_shift > 25 - sector_shift
            || !(fats == 1 || fats == 2)
            || volume_length > p.sectors
            || fat_offset < 24
            || fat_length == 0
            || heap_offset < fat_offset + u64::from(fats) * fat_length
            || clusters == 0
            || clusters > 0xFFFF_FFF5
            || heap_offset + (u64::from(clusters) << cluster_shift) > volume_length
            || fat_length * (SECTOR_SIZE as u64 / 4) < u64::from(clusters) + 2
            || !(2..=clusters + 1).contains(&root_cluster)
        {
            return none;
        }
        // Boot checksum over sectors 0–10, repeated through sector 11
        // (section 3.4), skipping VolumeFlags and PercentInUse.
        let mut sum = 0u32;
        let mut s = *b;
        for i in 0..11u64 {
            if i > 0 {
                dev.read(p.start + i, &mut s).await?;
            }
            for (k, &byte) in s.iter().enumerate() {
                if i == 0 && (k == 106 || k == 107 || k == 112) {
                    continue;
                }
                sum = sum.rotate_right(1).wrapping_add(u32::from(byte));
            }
        }
        dev.read(p.start + 11, &mut s).await?;
        if s.chunks_exact(4).any(|c| le32(c, 0) != sum) {
            return none;
        }
        let active = if fats == 2 && flags & 1 != 0 { 1 } else { 0 };
        let mut vol = Volume {
            fs_type: FsType::ExFat,
            partition: Partition {
                sectors: volume_length,
                ..p
            },
            fat_lba: p.start + fat_offset + active * fat_length,
            data_lba: p.start + heap_offset,
            cluster_shift,
            clusters,
            root: Root::Cluster(root_cluster),
            fat_sectors: fat_length.min(u64::from(u32::MAX)) as u32,
            fat_copies: 1,
            fsinfo_lba: 0,
            bitmap_cluster: 0,
            upcase_cluster: 0,
            upcase_bytes: 0,
        };
        vol.exfat_system_files(dev, active as u8).await?;
        Ok(vol)
    }

    /// Finds the allocation bitmap of FAT `active` and the up-case table
    /// in the root directory (exFAT specification, sections 7.1 and 7.2).
    /// Either one missing, or lying in clusters that are not consecutive,
    /// leaves the volume readable and makes writes fail.
    async fn exfat_system_files<D: BlockDevice>(
        &mut self,
        dev: &mut D,
        active: u8,
    ) -> Result<(), Error<D::Error>> {
        let mut it = self.root().iter();
        let mut cache = SectorBuf::new();
        loop {
            let e = match it.raw(self, dev).await {
                Ok(Some(e)) => e,
                Ok(None) | Err(Error::Corrupt) => return Ok(()),
                Err(e) => return Err(e),
            };
            let first = le32(&e, 20);
            let len = le64(&e, 24);
            if e[0] == 0x00 {
                return Ok(());
            }
            let bitmap = e[0] == 0x81 && e[1] & 1 == active;
            let upcase = e[0] == 0x82;
            let fits = if bitmap {
                len >= u64::from(self.clusters).div_ceil(8)
            } else {
                upcase && (2..=2 * 0x1_0000).contains(&len)
            };
            if fits && self.consecutive(dev, &mut cache, first, len).await? {
                if bitmap {
                    self.bitmap_cluster = first;
                } else {
                    self.upcase_cluster = first;
                    self.upcase_bytes = len as u32;
                }
            }
            if self.bitmap_cluster != 0 && self.upcase_cluster != 0 {
                return Ok(());
            }
        }
    }

    /// Whether the FAT chain from `first` covering `len` bytes runs through
    /// consecutive clusters.
    async fn consecutive<D: BlockDevice>(
        &self,
        dev: &mut D,
        cache: &mut SectorBuf,
        first: u32,
        len: u64,
    ) -> Result<bool, Error<D::Error>> {
        let n = len.div_ceil(self.cluster_bytes());
        if !self.valid_cluster(first) || n == 0 || n > u64::from(self.clusters) {
            return Ok(false);
        }
        let n = n as u32;
        if !self.valid_cluster(first + (n - 1)) {
            return Ok(false);
        }
        for c in first..first + n - 1 {
            match self.next_cluster(dev, cache, c).await {
                Ok(Next::Cluster(x)) if x == c + 1 => {}
                Ok(_) | Err(Error::Corrupt) => return Ok(false),
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    pub fn fs_type(&self) -> FsType {
        self.fs_type
    }

    /// Where the volume lies on the device; `sectors` is the volume's own
    /// length from its boot sector.
    pub fn partition(&self) -> Partition {
        self.partition
    }

    /// Volume size in bytes (PLT-056).
    pub fn size_bytes(&self) -> u64 {
        self.partition.sectors * SECTOR_SIZE as u64
    }

    /// Number of data clusters.
    pub fn clusters(&self) -> u32 {
        self.clusters
    }

    /// Sectors per cluster.
    pub fn cluster_sectors(&self) -> u32 {
        1 << self.cluster_shift
    }

    /// Bytes per cluster.
    pub fn cluster_bytes(&self) -> u64 {
        (SECTOR_SIZE as u64) << self.cluster_shift
    }

    /// The root directory.
    pub fn root(&self) -> Dir {
        Dir::root(self.root)
    }

    pub(crate) fn cluster_shift(&self) -> u8 {
        self.cluster_shift
    }

    /// Whether `c` is a data cluster number.
    pub(crate) fn valid_cluster(&self, c: u32) -> bool {
        c >= 2 && c - 2 < self.clusters
    }

    /// First sector of cluster `c`.
    pub(crate) fn cluster_lba(&self, c: u32) -> u64 {
        self.data_lba + (u64::from(c - 2) << self.cluster_shift)
    }

    pub(crate) fn fat_lba(&self) -> u64 {
        self.fat_lba
    }

    pub(crate) fn fat_sectors(&self) -> u32 {
        self.fat_sectors
    }

    pub(crate) fn fat_copies(&self) -> u8 {
        self.fat_copies
    }

    pub(crate) fn fsinfo_lba(&self) -> u64 {
        self.fsinfo_lba
    }

    pub(crate) fn bitmap_cluster(&self) -> u32 {
        self.bitmap_cluster
    }

    pub(crate) fn upcase(&self) -> (u32, u32) {
        (self.upcase_cluster, self.upcase_bytes)
    }

    /// The FAT entry of cluster `c`, read through `cache`.
    pub(crate) async fn next_cluster<D: BlockDevice>(
        &self,
        dev: &mut D,
        cache: &mut SectorBuf,
        c: u32,
    ) -> Result<Next, Error<D::Error>> {
        let sector_bytes = SECTOR_SIZE as u64;
        let (value, bad, end) = match self.fs_type {
            FsType::Fat12 => {
                let off = u64::from(c) + u64::from(c) / 2;
                let lba = self.fat_lba + off / sector_bytes;
                let at = (off % sector_bytes) as usize;
                let lo = cache.load(dev, lba).await?[at];
                let hi = if at + 1 < SECTOR_SIZE {
                    cache.data[at + 1]
                } else {
                    cache.load(dev, lba + 1).await?[0]
                };
                let v = u16::from_le_bytes([lo, hi]);
                let v = if c & 1 != 0 { v >> 4 } else { v & 0x0FFF };
                (u32::from(v), 0xFF7, 0xFF8)
            }
            FsType::Fat16 => {
                let off = u64::from(c) * 2;
                let s = cache.load(dev, self.fat_lba + off / sector_bytes).await?;
                let v = le16(s, (off % sector_bytes) as usize);
                (u32::from(v), 0xFFF7, 0xFFF8)
            }
            FsType::Fat32 | FsType::ExFat => {
                let off = u64::from(c) * 4;
                let s = cache.load(dev, self.fat_lba + off / sector_bytes).await?;
                let v = le32(s, (off % sector_bytes) as usize);
                if self.fs_type == FsType::Fat32 {
                    (v & 0x0FFF_FFFF, 0x0FFF_FFF7, 0x0FFF_FFF8)
                } else {
                    (v, 0xFFFF_FFF7, 0xFFFF_FFF8)
                }
            }
        };
        if value >= end {
            Ok(Next::End)
        } else if value == bad || !self.valid_cluster(value) {
            Err(Error::Corrupt)
        } else {
            Ok(Next::Cluster(value))
        }
    }
}
