//! Mac image check (DSK-47): warnings for images that classic Mac OS
//! hosts do not boot from as SCSI disks.

use crate::store::{ImageStore, StoreError};

/// What the check found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct MacWarnings {
    /// A bare HFS volume without partition map: `BD` at byte 1024.
    pub bare_hfs: bool,
    /// The driver named by the driver descriptor map is LIDO (`CMS_` at
    /// offset 24 of the driver block).
    pub lido: bool,
}

/// The image starts with an HFS master directory block (signature `BD` at
/// byte offset 1024); `at_1024` holds the bytes from offset 1024.
pub fn is_bare_hfs(at_1024: &[u8]) -> bool {
    at_1024.starts_with(b"BD")
}

/// Byte offset of the first driver named by the driver descriptor map in
/// block 0 (signature `ER`, driver count at bytes 16–17, first driver's
/// start block at bytes 18–21 in units of the map's block size at bytes
/// 2–3, 512 when that is 0).
pub fn driver_offset(block0: &[u8]) -> Option<u64> {
    if block0.len() < 22 || &block0[0..2] != b"ER" {
        return None;
    }
    let count = u16::from_be_bytes([block0[16], block0[17]]);
    if count == 0 {
        return None;
    }
    let unit = match u16::from_be_bytes([block0[2], block0[3]]) {
        0 => 512,
        n => u64::from(n),
    };
    let block = u32::from_be_bytes([block0[18], block0[19], block0[20], block0[21]]);
    Some(u64::from(block) * unit)
}

/// The driver code is LIDO: `CMS_` at offset 24 of the driver block.
pub fn is_lido(driver: &[u8]) -> bool {
    driver.get(24..28) == Some(b"CMS_")
}

/// Runs both checks on an image. Parts of the image beyond its size read
/// as no match.
pub async fn check<S: ImageStore>(store: &mut S) -> Result<MacWarnings, StoreError> {
    let size = store.size();
    let mut w = MacWarnings::default();
    let mut buf = [0u8; 28];
    if size >= 1026 {
        store.read(1024, &mut buf[..2]).await?;
        w.bare_hfs = is_bare_hfs(&buf[..2]);
    }
    if size >= 22 {
        store.read(0, &mut buf[..22]).await?;
        if let Some(offset) = driver_offset(&buf[..22]) {
            if offset.checked_add(28).is_some_and(|end| end <= size) {
                store.read(offset, &mut buf).await?;
                w.lido = is_lido(&buf);
            }
        }
    }
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsk_47_bare_hfs() {
        assert!(is_bare_hfs(b"BD\x00\x01"));
        assert!(!is_bare_hfs(b"H+"));
    }

    #[test]
    fn dsk_47_driver_descriptor_map() {
        let mut b0 = [0u8; 512];
        b0[0..2].copy_from_slice(b"ER");
        b0[2..4].copy_from_slice(&512u16.to_be_bytes());
        b0[16..18].copy_from_slice(&1u16.to_be_bytes());
        b0[18..22].copy_from_slice(&64u32.to_be_bytes());
        assert_eq!(driver_offset(&b0), Some(64 * 512));
        b0[16..18].copy_from_slice(&0u16.to_be_bytes());
        assert_eq!(driver_offset(&b0), None);
        assert_eq!(driver_offset(&[0u8; 512]), None);
    }

    #[test]
    fn dsk_47_lido() {
        let mut d = [0u8; 64];
        d[24..28].copy_from_slice(b"CMS_");
        assert!(is_lido(&d));
        assert!(!is_lido(&d[..26]));
    }
}
