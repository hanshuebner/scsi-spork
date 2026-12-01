//! Byte-addressed reads and writes over a mapping of sectors to device
//! sectors.

use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::error::Error;

const SECTOR: u64 = SECTOR_SIZE as u64;

/// Where the sectors of a file or sector range lie on the device.
pub(crate) trait SectorMap {
    /// The device sector of `sector` and the number of consecutive device
    /// sectors from there; `None` past the end.
    fn locate(&self, sector: u64) -> Option<(u64, u64)>;
}

/// Reads `buf.len()` bytes from byte `offset`. Whole sectors go straight
/// into `buf`, as many per device call as are consecutive; partial sectors
/// at either end pass through a sector buffer.
pub(crate) async fn read<D: BlockDevice, M: SectorMap>(
    dev: &mut D,
    map: &M,
    offset: u64,
    buf: &mut [u8],
) -> Result<(), Error<D::Error>> {
    let mut pos = offset;
    let mut done = 0;
    let mut bounce = [0u8; SECTOR_SIZE];
    while done < buf.len() {
        let left = buf.len() - done;
        let within = (pos % SECTOR) as usize;
        let (lba, run) = map.locate(pos / SECTOR).ok_or(Error::Corrupt)?;
        let n = if within == 0 && left >= SECTOR_SIZE {
            let n =
                (left / SECTOR_SIZE).min(usize::try_from(run).unwrap_or(usize::MAX)) * SECTOR_SIZE;
            dev.read(lba, &mut buf[done..done + n]).await?;
            n
        } else {
            dev.read(lba, &mut bounce).await?;
            let n = (SECTOR_SIZE - within).min(left);
            buf[done..done + n].copy_from_slice(&bounce[within..within + n]);
            n
        };
        done += n;
        pos += n as u64;
    }
    Ok(())
}

/// Writes `data` at byte `offset`; partial sectors are read, patched and
/// written back.
pub(crate) async fn write<D: BlockDevice, M: SectorMap>(
    dev: &mut D,
    map: &M,
    offset: u64,
    data: &[u8],
) -> Result<(), Error<D::Error>> {
    let mut pos = offset;
    let mut done = 0;
    let mut bounce = [0u8; SECTOR_SIZE];
    while done < data.len() {
        let left = data.len() - done;
        let within = (pos % SECTOR) as usize;
        let (lba, run) = map.locate(pos / SECTOR).ok_or(Error::Corrupt)?;
        let n = if within == 0 && left >= SECTOR_SIZE {
            let n =
                (left / SECTOR_SIZE).min(usize::try_from(run).unwrap_or(usize::MAX)) * SECTOR_SIZE;
            dev.write(lba, &data[done..done + n]).await?;
            n
        } else {
            dev.read(lba, &mut bounce).await?;
            let n = (SECTOR_SIZE - within).min(left);
            bounce[within..within + n].copy_from_slice(&data[done..done + n]);
            dev.write(lba, &bounce).await?;
            n
        };
        done += n;
        pos += n as u64;
    }
    Ok(())
}
