//! Counting the free clusters of a volume in pieces, so a caller that
//! must stay responsive (the web interface between SCSI commands, WEB-161)
//! reads a bounded number of sectors at a time: the FAT32 FSInfo free
//! count where it is valid, else the FAT entries or the exFAT allocation
//! bitmap.

use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::error::Error;
use crate::partition::le32;
use crate::volume::{FsType, Volume};

/// The state of a count: the next cluster and the free ones before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FreeCounter {
    next: u32,
    free: u32,
}

impl FreeCounter {
    pub const fn new() -> Self {
        FreeCounter { next: 2, free: 0 }
    }

    /// The FSInfo free cluster count of a FAT32 volume when it is valid;
    /// `buf` holds one sector.
    pub async fn hint<D: BlockDevice>(
        vol: &Volume,
        dev: &mut D,
        buf: &mut [u8; SECTOR_SIZE],
    ) -> Result<Option<u32>, Error<D::Error>> {
        if vol.fs_type() != FsType::Fat32 || vol.fsinfo_lba() == 0 {
            return Ok(None);
        }
        dev.read(vol.fsinfo_lba(), buf)
            .await
            .map_err(Error::Device)?;
        let signed = le32(buf, 0) == 0x4161_5252
            && le32(buf, 484) == 0x6141_7272
            && le32(buf, 508) == 0xAA55_0000;
        let count = le32(buf, 488);
        Ok((signed && count <= vol.clusters()).then_some(count))
    }

    /// Counts on through the sectors that fit `buf` (a whole number of
    /// sectors) with one read; the free clusters once the count is done.
    /// FAT12 volumes are [`Error::Unsupported`].
    pub async fn step<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        buf: &mut [u8],
    ) -> Result<Option<u32>, Error<D::Error>> {
        let end = vol.clusters() + 2;
        if self.next >= end {
            return Ok(Some(self.free));
        }
        let sectors = (buf.len() / SECTOR_SIZE).max(1) as u64;
        let sector_bytes = SECTOR_SIZE as u64;
        match vol.fs_type() {
            FsType::ExFat => {
                if vol.bitmap_cluster() == 0 {
                    return Err(Error::Unsupported);
                }
                // One bit per cluster from cluster 2.
                let bit = u64::from(self.next - 2);
                let first = bit / (sector_bytes * 8);
                let total = u64::from(vol.clusters()).div_ceil(sector_bytes * 8);
                let n = sectors.min(total - first);
                let buf = &mut buf[..(n * sector_bytes) as usize];
                dev.read(vol.cluster_lba(vol.bitmap_cluster()) + first, buf)
                    .await
                    .map_err(Error::Device)?;
                let base = first * sector_bytes * 8;
                for (i, byte) in buf.iter().enumerate() {
                    let at = base + i as u64 * 8;
                    let in_vol = (u64::from(vol.clusters()) - at.min(u64::from(vol.clusters())))
                        .min(8) as u32;
                    if in_vol == 0 {
                        break;
                    }
                    let mask = if in_vol == 8 {
                        0xFF
                    } else {
                        (1u8 << in_vol) - 1
                    };
                    self.free += (!byte & mask).count_ones();
                }
                self.next = (2 + base + n * sector_bytes * 8).min(u64::from(end)) as u32;
            }
            FsType::Fat32 | FsType::Fat16 => {
                let width = if vol.fs_type() == FsType::Fat32 { 4 } else { 2 };
                let first = u64::from(self.next) * width / sector_bytes;
                let total = (u64::from(end) * width).div_ceil(sector_bytes);
                let n = sectors.min(total - first);
                let buf = &mut buf[..(n * sector_bytes) as usize];
                dev.read(vol.fat_lba() + first, buf)
                    .await
                    .map_err(Error::Device)?;
                let base = first * sector_bytes / width;
                for (i, e) in buf.chunks_exact(width as usize).enumerate() {
                    let c = base + i as u64;
                    if c < 2 {
                        continue;
                    }
                    if c >= u64::from(end) {
                        break;
                    }
                    let v = if width == 4 {
                        le32(e, 0) & 0x0FFF_FFFF
                    } else {
                        u32::from(u16::from_le_bytes([e[0], e[1]]))
                    };
                    if v == 0 {
                        self.free += 1;
                    }
                }
                self.next = (base + n * sector_bytes / width).min(u64::from(end)) as u32;
            }
            FsType::Fat12 => return Err(Error::Unsupported),
        }
        Ok((self.next >= end).then_some(self.free))
    }
}
