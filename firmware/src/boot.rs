//! Start-up: the SD card, `bluescsi.ini`, image discovery and the
//! targets. Runs once; its code stays in flash (`memory/rp2350.x`).

use core::cell::RefCell;

use defmt::{info, warn};
use embassy_rp::Peri;
use embassy_rp::peripherals::{DMA_CH2, DMA_CH3, DMA_CH4, PIO1, PWM_SLICE5};
use embassy_rp::pio;
use scsi_target::{BusDelays, Target, TargetConfig};
use spork_config::discovery::{self, Discovery, Event, Hardware, Slot, Source};
use spork_config::identity::identity;
use spork_config::ini::Ini;
use spork_config::settings::SystemSettings;
use spork_config::{Board, DeviceType, Settings};
use spork_disk::{Disk, DiskConfig};
use spork_fs::{BlockDevice, CardFs, FileStore, RawStore, Volume};
use static_cell::StaticCell;

use crate::Irqs;
use crate::phy;
use crate::ram_image::{RamImage, TimerDelay};
use crate::sd_card;
use crate::sdio::{SdPins, Sdio};
use crate::storage::{EXTENTS, Image, SdHandle, SharedBuffer, SharedCard};

static CARD: StaticCell<SharedCard> = StaticCell::new();
static TARGETS: StaticCell<heapless::Vec<Target<DiskUnit>, 8>> = StaticCell::new();

pub type DiskUnit = Disk<Image, TimerDelay, SharedBuffer>;

/// The disk types this firmware serves.
fn is_disk(t: DeviceType) -> bool {
    matches!(
        t,
        DeviceType::Fixed
            | DeviceType::Removable
            | DeviceType::Floppy
            | DeviceType::MagnetoOptical
            | DeviceType::Zip100
    )
}

pub fn target_config(id: u8, system: &SystemSettings<'_>) -> TargetConfig {
    TargetConfig {
        id,
        // MaxSyncSpeed below 5 keeps transfers asynchronous (TGT-36).
        sync: (system.max_sync_speed >= 5).then_some(phy::SYNC_LIMITS),
        scsi2: system.enable_scsi2,
        report_unit_attention: system.enable_unit_attention,
        delays: BusDelays {
            bus_free: system.bus_free_delay_us,
            phase_change: system.phase_change_delay_us,
            data_phase: system.data_phase_delay_us,
        },
    }
}

/// The peripherals of the SD card.
pub struct SdPeripherals {
    pub pio: Peri<'static, PIO1>,
    pub pwm: Peri<'static, PWM_SLICE5>,
    pub pins: SdPins<'static>,
    pub dma: (
        Peri<'static, DMA_CH2>,
        Peri<'static, DMA_CH3>,
        Peri<'static, DMA_CH4>,
    ),
}

/// The targets and the IDs they answer, in the same order.
pub struct Targets {
    pub targets: &'static mut heapless::Vec<Target<DiskUnit>, 8>,
    pub ids: heapless::Vec<u8, 8>,
    pub scsi2: bool,
}

/// Brings up the card, reads the settings and opens the images; the RAM
/// disk `image` serves its ID. The SD measurement borrows `image` first.
#[inline(never)]
pub async fn targets(sd: SdPeripherals, image: &'static mut [u8]) -> Targets {
    // The SD measurement at start-up borrows the RAM disk buffer.
    let sdio = Sdio::new(pio::Pio::new(sd.pio, Irqs), sd.pwm, sd.pins, sd.dma);
    let mut card_fs: Option<(SdHandle, Volume)> = None;
    match spork_sd::Card::init(sdio, crate::SD_MAX_HZ).await {
        Ok(card) => {
            sd_card::log_card(&card);
            let mut card = sd_card::SdCard(card);
            sd_card::probe(&mut card, &mut image[..]).await;
            image.fill(0);
            let mut handle = SdHandle(CARD.init(RefCell::new(card)));
            match Volume::mount(&mut handle).await {
                Ok(vol) => card_fs = Some((handle, vol)),
                Err(e) => warn!("SD card without filesystem! ({})", defmt::Debug2Format(&e)),
            }
        }
        Err((_, e)) => warn!(
            "No SD card detected, please check SD card slot to make sure it is in correctly ({})",
            e
        ),
    }

    // bluescsi.ini from the card, or the built-in defaults (CFG-002).
    let text: &'static [u8] = match card_fs {
        // SAFETY: no disk runs a command before start-up ends, and the
        // settings that borrow the text end with it.
        Some((handle, vol)) => read_ini(&vol, handle, unsafe { SharedBuffer::scratch() }).await,
        None => &[],
    };
    let ini = Ini::new(text);
    let settings = settings(&ini, crate::BOARD);
    let system = &settings.system;
    let hw = Hardware {
        wide: false,
        ids: crate::BOARD.ids,
        wifi: false,
    };
    // Discovery takes more stack than the main stack has; on the RP2350 it
    // runs on the RAM disk buffer, which holds no data yet.
    let found = card_fs.map(|(handle, vol)| {
        #[cfg(feature = "rp2350")]
        let found = crate::stack::on_stack(image, || discover(vol, handle, &settings, hw));
        #[cfg(feature = "rp2040")]
        let found = discover(vol, handle, &settings, hw);
        found
    });
    image.fill(0);

    let mut ram = Some(image);
    let targets = TARGETS.init(heapless::Vec::new());
    let mut ids: heapless::Vec<u8, 8> = heapless::Vec::new();
    for id in 0..crate::BOARD.ids {
        let device = &settings.devices[usize::from(id)];
        let disk = if let Some(data) = ram.take_if(|_| id == crate::RAMDISK_ID) {
            let config = DiskConfig::from_settings(
                system,
                device,
                DeviceType::Fixed,
                512,
                identity(
                    device,
                    DeviceType::Fixed,
                    system.quirks,
                    crate::PLATFORM,
                    b"RAMDISK",
                ),
                crate::FIRMWARE_ID,
            );
            info!("SCSI ID {}: RAM disk, {} bytes", id, crate::RAMDISK_BYTES);
            Some((config, Image::Ram(RamImage::new(data))))
        } else {
            match (
                card_fs,
                found
                    .as_ref()
                    .and_then(|f| f.slots[usize::from(id)].as_ref()),
            ) {
                (Some((handle, vol)), Some(slot)) if is_disk(slot.device_type) => {
                    let name = slot.path.rsplit(|&b| b == b'/').next().unwrap_or(&[]);
                    info!(
                        "SCSI ID {}: {=[u8]:a}, {}, {}-byte blocks",
                        id,
                        &slot.path[..],
                        defmt::Debug2Format(&slot.device_type),
                        slot.block_size
                    );
                    open(&vol, handle, slot).await.map(|img| {
                        let config = DiskConfig::from_settings(
                            system,
                            device,
                            slot.device_type,
                            slot.block_size,
                            identity(
                                device,
                                slot.device_type,
                                system.quirks,
                                crate::PLATFORM,
                                name,
                            ),
                            crate::FIRMWARE_ID,
                        );
                        (config, img)
                    })
                }
                (_, Some(slot)) => {
                    info!(
                        "SCSI ID {}: {=[u8]:a} is a {} device, not served yet",
                        id,
                        &slot.path[..],
                        defmt::Debug2Format(&slot.device_type)
                    );
                    None
                }
                _ => None,
            }
        };
        if let Some((config, img)) = disk {
            // SAFETY: the targets run one command at a time in this task.
            let buf = unsafe { SharedBuffer::new() };
            let unit = Disk::with_buffer(config, Some(img), TimerDelay, buf);
            let _ = targets.push(Target::new(target_config(id, system), unit));
            let _ = ids.push(id);
        }
    }
    Targets {
        targets,
        ids,
        scsi2: system.enable_scsi2,
    }
}

/// Reads `bluescsi.ini` from the root into `buf`; the text, empty when the
/// file is missing (CFG-002).
pub async fn read_ini<'b>(vol: &Volume, mut card: SdHandle, buf: &'b mut [u8]) -> &'b [u8] {
    let file = match vol.open_file::<_, 4>(&mut card, b"bluescsi.ini").await {
        Ok(f) => f,
        Err(_) => {
            info!("No bluescsi.ini, using defaults");
            return &[];
        }
    };
    let len = (file.size() as usize).min(buf.len());
    if len < file.size() as usize {
        warn!(
            "bluescsi.ini is longer than {} bytes; reading the start",
            buf.len()
        );
    }
    if let Err(e) = file.read(&mut card, 0, &mut buf[..len]).await {
        warn!("Reading bluescsi.ini failed: {}", defmt::Debug2Format(&e));
        return &[];
    }
    info!("Read {} bytes of bluescsi.ini", len);
    &buf[..len]
}

/// Settings from the ini file, with its diagnostics logged (CFG-010).
pub fn settings<'a>(ini: &'a Ini<'a>, board: Board) -> Settings<'a> {
    Settings::from_ini(ini, board, |d| {
        info!("bluescsi.ini: {}", defmt::Debug2Format(&d))
    })
}

/// Runs image discovery on the card (CFG-060).
pub fn discover(vol: Volume, card: SdHandle, settings: &Settings<'_>, hw: Hardware) -> Discovery {
    let mut fs = CardFs::new(card, vol);
    discovery::discover(&mut fs, settings, hw, false, |e| log_event(&e))
}

fn log_event(e: &Event<'_>) {
    match e {
        Event::IdInUse { path, id } => info!(
            "-- Ignoring {=[u8]:a}, SCSI ID {} is already in use!",
            path, id
        ),
        Event::RawFallback => info!("No images found, enabling RAW fallback partition"),
        Event::CouldNotOpenDir(d) => info!("Could not open directory: {=[u8]:a}", d),
        Event::Empty(n) => info!("---- Error: image file {=[u8]:a} is empty", n),
        other => info!("{}", defmt::Debug2Format(other)),
    }
}

/// Opens the image of `slot`.
pub async fn open(vol: &Volume, mut card: SdHandle, slot: &Slot) -> Option<Image> {
    if slot.source == Source::RawFallback || slot.path.starts_with(b"RAW:") {
        let (first, last) = discovery::parse_raw(&slot.path).unwrap_or((0, card.sectors() - 1));
        let store = RawStore::new(card, first, last);
        info!(
            "---- Raw sectors {} to {}{}",
            store.range().0,
            store.range().1,
            if store.clamped() {
                " (clamped to the card)"
            } else {
                ""
            }
        );
        return Some(Image::Raw(store));
    }
    match vol.open_file::<_, EXTENTS>(&mut card, &slot.path).await {
        Ok(file) => {
            if file.is_contiguous() {
                let (first, last) = file.sector_range().unwrap_or((0, 0));
                info!("---- Image is contiguous, SD sectors {} to {}", first, last);
            } else {
                info!("---- Image is fragmented into {} pieces", file.fragments());
            }
            Some(Image::File(FileStore::new(card, file)))
        }
        Err(e) => {
            warn!(
                "---- Could not open {=[u8]:a}: {}",
                &slot.path[..],
                defmt::Debug2Format(&e)
            );
            None
        }
    }
}
