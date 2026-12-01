//! The SD card as a block device for the file system, and the start-up
//! report of PLT-056.

use defmt::{info, warn};
use embassy_time::Instant;
use spork_fs::{BlockDevice, NAME_BUF_LEN, Volume};
use spork_sd::card::{Card, Error, SECTOR};
use spork_sd::reg::manufacturer_name;

use crate::sdio::{MAX_BLOCKS, Sdio};

pub struct SdCard<'d>(pub Card<Sdio<'d>>);

impl BlockDevice for SdCard<'_> {
    type Error = Error;

    fn sectors(&self) -> u64 {
        self.0.info().sectors
    }

    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Error> {
        let max = MAX_BLOCKS * SECTOR;
        for (i, piece) in buf.chunks_mut(max).enumerate() {
            self.0.read(lba + (i * MAX_BLOCKS) as u64, piece).await?;
        }
        Ok(())
    }

    async fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), Error> {
        let max = MAX_BLOCKS * SECTOR;
        for (i, piece) in data.chunks(max).enumerate() {
            self.0.write(lba + (i * MAX_BLOCKS) as u64, piece).await?;
        }
        Ok(())
    }
}

/// Logs the card (PLT-056).
pub fn log_card(card: &Card<Sdio<'_>>) {
    let i = card.info();
    let c = &i.cid;
    info!("=== SD Card Info ===");
    info!(
        "Card {=[u8]:a} rev {}.{}, manufacturer 0x{:02x} ({}), OEM {=[u8]:a}",
        c.name,
        c.revision >> 4,
        c.revision & 0xF,
        c.manufacturer,
        manufacturer_name(c.manufacturer).unwrap_or("unknown"),
        c.oem
    );
    info!(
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
    defmt::debug!(
        "Manufactured {}-{:02}, serial {:08x}",
        c.year,
        c.month,
        c.serial
    );
    if i.speed_class < 10 {
        warn!("SD card speed class is below 10; Class 10 or better is recommended");
    }
}

/// Logs the volume and the root directory, measures reads and runs the
/// write test; `buf` is scratch space.
pub async fn probe(card: &mut SdCard<'_>, buf: &mut [u8]) {
    match Volume::mount(card).await {
        Ok(vol) => {
            info!(
                "File system {}, {} MB",
                vol.fs_type().name(),
                vol.size_bytes() / 1_000_000
            );
            let mut it = vol.root().iter();
            let mut name = [0u8; NAME_BUF_LEN];
            for _ in 0..20 {
                match it.next(&vol, card, &mut name).await {
                    Ok(Some(e)) => info!(
                        "  {=[u8]:a}{} {} bytes",
                        &name[..e.name_len],
                        if e.attributes.is_dir() { "/" } else { "" },
                        e.size
                    ),
                    Ok(None) => break,
                    Err(e) => {
                        warn!("directory: {}", defmt::Debug2Format(&e));
                        break;
                    }
                }
            }
        }
        Err(e) => warn!("SD card without filesystem! ({})", defmt::Debug2Format(&e)),
    }
    let piece = (buf.len() / 8).min(32768);
    measure_reads(card, &mut buf[..piece]).await;
    write_test(card, buf).await;
}

async fn measure_reads(card: &mut SdCard<'_>, buf: &mut [u8]) {
    let rounds = 64;
    let start = Instant::now();
    let mut lba = 0;
    for _ in 0..rounds {
        if let Err(e) = card.read(lba, buf).await {
            warn!("SD read at {} failed: {}", lba, e);
            return;
        }
        lba += (buf.len() / SECTOR) as u64;
    }
    let us = start.elapsed().as_micros().max(1);
    info!(
        "SD read: {} x {} bytes in {} us, {} kB/s",
        rounds,
        buf.len(),
        us,
        (rounds * buf.len()) as u64 * 1000 / us
    );
}

/// Writes a pattern near the end of the card, reads it back and puts the
/// original contents back. `buf` holds the saved area, the pattern and
/// the read-back.
async fn write_test(card: &mut SdCard<'_>, buf: &mut [u8]) {
    let piece = (buf.len() / 8).min(32768);
    let area = (buf.len() / 2).min(4 * 32768);
    let lba = card.sectors() - 8192;
    let (saved, rest) = buf.split_at_mut(area);
    let (pattern, rest) = rest.split_at_mut(piece);
    let back = &mut rest[..piece];
    if let Err(e) = card.read(lba, saved).await {
        warn!("SD write test: saving failed: {}", e);
        return;
    }
    for (i, b) in pattern.iter_mut().enumerate() {
        *b = (i * 7 + i / 512) as u8;
    }
    let pieces = area / piece;
    let rounds = 16;
    crate::sdio::BUSY_US.store(0, core::sync::atomic::Ordering::Relaxed);
    crate::sdio::BUSY_WAITS.store(0, core::sync::atomic::Ordering::Relaxed);
    let start = Instant::now();
    let mut result = Ok(());
    for r in 0..rounds {
        let at = lba + ((r % pieces) * piece / SECTOR) as u64;
        result = card.write(at, pattern).await;
        if result.is_err() {
            break;
        }
    }
    let us = start.elapsed().as_micros().max(1);
    info!(
        "SD write: {} us busy in {} waits",
        crate::sdio::BUSY_US.load(core::sync::atomic::Ordering::Relaxed),
        crate::sdio::BUSY_WAITS.load(core::sync::atomic::Ordering::Relaxed)
    );
    let mut bad = 0;
    for p in 0..pieces {
        if card
            .read(lba + (p * piece / SECTOR) as u64, back)
            .await
            .is_err()
            || back != pattern
        {
            bad += 1;
        }
    }
    match result {
        Ok(()) => info!(
            "SD write: {} x {} bytes in {} us, {} kB/s; {} of {} pieces read back wrong",
            rounds,
            piece,
            us,
            (rounds * piece) as u64 * 1000 / us,
            bad,
            pieces
        ),
        Err(e) => warn!("SD write failed: {}", e),
    }
    if let Err(e) = card.write(lba, saved).await {
        warn!("SD write test: restoring failed: {}", e);
        return;
    }
    let mut restored = true;
    for p in 0..pieces {
        let at = lba + (p * piece / SECTOR) as u64;
        restored &=
            card.read(at, back).await.is_ok() && back[..] == saved[p * piece..(p + 1) * piece];
    }
    info!(
        "SD write test: original contents {}",
        if restored { "restored" } else { "NOT restored" }
    );
}
