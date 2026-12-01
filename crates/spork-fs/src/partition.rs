//! Partition tables: the MBR and the GUID Partition Table (UEFI
//! specification, chapter 5) (PLT-055).

use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::error::Error;

/// Where a mounted volume was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Scheme {
    /// An MBR partition entry with this partition type.
    Mbr(u8),
    /// A GPT partition entry with the Basic Data type, by entry index.
    Gpt(u32),
    /// The whole device, without a partition table.
    Whole,
}

/// A sector range of the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Partition {
    pub scheme: Scheme,
    /// First sector.
    pub start: u64,
    /// Length in sectors.
    pub sectors: u64,
}

/// MBR partition types of FAT12, FAT16, FAT32 and exFAT volumes (0x07 is
/// shared by exFAT and NTFS; the boot sector tells them apart).
const FAT_TYPES: [u8; 7] = [0x01, 0x04, 0x06, 0x07, 0x0B, 0x0C, 0x0E];

/// GPT protective MBR partition type.
const PROTECTIVE: u8 = 0xEE;

/// Basic Data Partition type GUID EBD0A0A2-B9E5-4433-87C0-68B6B72699C7 in
/// on-disk byte order.
const BASIC_DATA: [u8; 16] = [
    0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7,
];

pub(crate) fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

pub(crate) fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

pub(crate) fn le64(b: &[u8], at: usize) -> u64 {
    u64::from(le32(b, at)) | u64::from(le32(b, at + 4)) << 32
}

/// CRC-32 (IEEE 802.3, reflected), as GPT headers and entry arrays use it.
pub(crate) fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    crc
}

/// The partition to mount from the partition table in `sector0`, the
/// device's first sector: the first MBR entry with a FAT or exFAT type, or
/// with a protective MBR the first GPT Basic Data partition. `None` when
/// the device has no valid partition table or no such partition.
pub(crate) async fn find<D: BlockDevice>(
    dev: &mut D,
    sector0: &[u8; SECTOR_SIZE],
) -> Result<Option<Partition>, Error<D::Error>> {
    if sector0[510..512] != [0x55, 0xAA] {
        return Ok(None);
    }
    let total = dev.sectors();
    let entries = || (0..4).map(|i| &sector0[446 + 16 * i..462 + 16 * i]);
    // Every entry has a valid boot indicator; boot code of a volume boot
    // sector at these offsets rarely does.
    if entries().any(|e| e[0] != 0x00 && e[0] != 0x80) {
        return Ok(None);
    }
    for e in entries() {
        let kind = e[4];
        let start = u64::from(le32(e, 8));
        let sectors = u64::from(le32(e, 12));
        if kind == 0 || sectors == 0 {
            continue;
        }
        if kind == PROTECTIVE {
            return gpt(dev).await;
        }
        if start == 0 || start >= total {
            return Ok(None);
        }
        if FAT_TYPES.contains(&kind) {
            return Ok(Some(Partition {
                scheme: Scheme::Mbr(kind),
                start,
                sectors: sectors.min(total - start),
            }));
        }
    }
    Ok(None)
}

/// The first Basic Data partition of the GPT whose header is at LBA 1.
async fn gpt<D: BlockDevice>(dev: &mut D) -> Result<Option<Partition>, Error<D::Error>> {
    let total = dev.sectors();
    let mut buf = [0u8; SECTOR_SIZE];
    dev.read(1, &mut buf).await?;
    if &buf[0..8] != b"EFI PART" {
        return Ok(None);
    }
    let header_size = le32(&buf, 12) as usize;
    if !(92..=SECTOR_SIZE).contains(&header_size) {
        return Ok(None);
    }
    let header_crc = le32(&buf, 16);
    let mut copy = buf;
    copy[16..20].fill(0);
    if crc32_update(!0, &copy[..header_size]) ^ !0 != header_crc {
        return Ok(None);
    }
    let entries_lba = le64(&buf, 72);
    let count = le32(&buf, 80);
    let entry_size = le32(&buf, 84) as usize;
    let entries_crc = le32(&buf, 88);
    if entry_size < 128 || !entry_size.is_power_of_two() || entry_size > SECTOR_SIZE {
        return Ok(None);
    }
    let per_sector = SECTOR_SIZE / entry_size;
    let array_sectors = (count as usize).div_ceil(per_sector) as u64;
    if count == 0 || entries_lba < 2 || entries_lba + array_sectors > total {
        return Ok(None);
    }
    let mut crc = !0u32;
    let mut found: Option<Partition> = None;
    for s in 0..array_sectors {
        dev.read(entries_lba + s, &mut buf).await?;
        for k in 0..per_sector {
            let index = s as usize * per_sector + k;
            if index >= count as usize {
                break;
            }
            let e = &buf[k * entry_size..(k + 1) * entry_size];
            crc = crc32_update(crc, e);
            if found.is_none() && e[0..16] == BASIC_DATA {
                let first = le64(e, 32);
                let last = le64(e, 40);
                if first != 0 && first <= last && last < total {
                    found = Some(Partition {
                        scheme: Scheme::Gpt(index as u32),
                        start: first,
                        sectors: last - first + 1,
                    });
                }
            }
        }
    }
    if crc ^ !0 != entries_crc {
        return Ok(None);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_check_value() {
        assert_eq!(crc32_update(!0, b"123456789") ^ !0, 0xCBF4_3926);
    }
}
