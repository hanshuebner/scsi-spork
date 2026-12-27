//! The SD card as a block device for the file system, and the start-up
//! report of PLT-056.

use embassy_time::Instant;
use spork_fs::{BlockDevice, NAME_BUF_LEN, Volume};
use spork_log::{Hex8, Hex32, Text};
use spork_sd::card::{Card, Error, SECTOR};
use spork_sd::reg::manufacturer_name;

use crate::sdio::{MAX_BLOCKS, Sdio};
use crate::textlog::{log_debug, log_info, log_warn};

pub struct SdCard<'d>(pub Card<Sdio<'d>>);

/// The SD bus moves data by word DMA, so buffers start on a word.
fn aligned(buf: &[u8]) -> bool {
    buf.as_ptr() as usize % 4 == 0
}

/// The flash's window in the address space.
const FLASH: core::ops::Range<usize> = 0x1000_0000..0x1100_0000;

/// Whether DMA can feed the card from `data` itself: on a word, and in
/// RAM. The flash answers DMA too slowly while the other core runs from
/// it, and the card's clock runs on (PLT-059).
fn sendable(data: &[u8]) -> bool {
    aligned(data) && !FLASH.contains(&(data.as_ptr() as usize))
}

/// A sector buffer in RAM on a word, for transfers of buffers that are
/// not.
static mut BOUNCE: [u32; SECTOR / 4] = [0; SECTOR / 4];

fn bounce() -> &'static mut [u8] {
    // SAFETY: the card handles one transfer at a time, from the one task
    // that uses the card; each use ends before the next sector's.
    unsafe { core::slice::from_raw_parts_mut((&raw mut BOUNCE).cast::<u8>(), SECTOR) }
}

impl BlockDevice for SdCard<'_> {
    type Error = Error;

    fn sectors(&self) -> u64 {
        self.0.info().sectors
    }

    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        if !aligned(buf) {
            for (i, sector) in buf.chunks_mut(SECTOR).enumerate() {
                let b = bounce();
                self.0.read(lba + i as u64, b).await?;
                sector.copy_from_slice(b);
            }
            return Ok(());
        }
        let max = MAX_BLOCKS * SECTOR;
        for (i, piece) in buf.chunks_mut(max).enumerate() {
            self.0.read(lba + (i * MAX_BLOCKS) as u64, piece).await?;
        }
        Ok(())
    }

    async fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), Error> {
        if !sendable(data) {
            for (i, sector) in data.chunks(SECTOR).enumerate() {
                let b = bounce();
                b.copy_from_slice(sector);
                self.0.write(lba + i as u64, b).await?;
            }
            return Ok(());
        }
        let max = MAX_BLOCKS * SECTOR;
        for (i, piece) in data.chunks(max).enumerate() {
            self.0.write(lba + (i * MAX_BLOCKS) as u64, piece).await?;
        }
        Ok(())
    }
    async fn flush(&mut self) -> Result<(), Error> {
        self.0.flush().await
    }
}

/// Logs the card (PLT-056).
pub fn log_card(card: &Card<Sdio<'_>>) {
    let i = card.info();
    let c = &i.cid;
    log_info!("=== SD Card Info ===");
    log_info!(
        "Card {} rev {}.{}, manufacturer {} ({}), OEM {}",
        Text(&c.name),
        c.revision >> 4,
        c.revision & 0xF,
        Hex8(c.manufacturer),
        manufacturer_name(c.manufacturer).unwrap_or("unknown"),
        Text(&c.oem)
    );
    log_info!(
        "{} MB, {}, {} kHz, speed class {}, UHS grade {}",
        i.sectors / 2048,
        if i.high_speed {
            "high speed"
        } else {
            "default speed"
        },
        i.clock_hz / 1000,
        i.speed_class,
        i.uhs_grade
    );
    log_debug!(
        "Manufactured {}-{:02}, serial {}",
        c.year,
        c.month,
        Hex32(c.serial)
    );
    if i.speed_class < 10 {
        log_warn!("SD card speed class is below 10; Class 10 or better is recommended");
    }
}

/// Logs the volume and the root directory and measures reads of
/// `buf`'s size (at most 32 KiB); `buf` is scratch space.
pub async fn probe(card: &mut SdCard<'_>, buf: &mut [u8]) {
    match Volume::mount(card).await {
        Ok(vol) => {
            log_info!(
                "File system {}, {} MB",
                vol.fs_type().name(),
                vol.size_bytes() / 1_000_000
            );
            let mut it = vol.root().iter();
            let mut name = [0u8; NAME_BUF_LEN];
            for _ in 0..20 {
                match it.next(&vol, card, &mut name).await {
                    Ok(Some(e)) => log_info!(
                        "  {}{} {} bytes",
                        Text(&name[..e.name_len]),
                        if e.attributes.is_dir() { "/" } else { "" },
                        e.size
                    ),
                    Ok(None) => break,
                    Err(e) => {
                        log_warn!("directory: {:?}", e);
                        break;
                    }
                }
            }
        }
        Err(e) => log_warn!("SD card without filesystem! ({:?})", e),
    }
    let piece = buf.len().min(32768);
    measure_reads(card, &mut buf[..piece]).await;
}

async fn measure_reads(card: &mut SdCard<'_>, buf: &mut [u8]) {
    let rounds = 64;
    let start = Instant::now();
    let mut lba = 0;
    for _ in 0..rounds {
        if let Err(e) = card.read(lba, buf).await {
            log_warn!("SD read at {} failed: {:?}", lba, e);
            return;
        }
        lba += (buf.len() / SECTOR) as u64;
    }
    let us = start.elapsed().as_micros().max(1);
    log_info!(
        "SD read: {} x {} bytes in {} us, {} kB/s",
        rounds,
        buf.len(),
        us,
        (rounds * buf.len()) as u64 * 1000 / us
    );
}
