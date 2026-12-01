//! Start-up: the SD card, `bluescsi.ini`, image discovery and the
//! targets. Runs once; its code stays in flash (`memory/rp2350.x`).

use core::cell::RefCell;

use embassy_rp::Peri;
use embassy_rp::peripherals::{DMA_CH2, DMA_CH3, DMA_CH4, PIO1, PWM_SLICE5};
use embassy_rp::pio;
use scsi_target::{BusDelays, Target, TargetConfig};
use spork_config::discovery::{self, Discovery, Event, Hardware, Slot, Source};
use spork_config::identity::identity;
use spork_config::ini::Ini;
use spork_config::settings::{DevicePreset, Quirks};
use spork_config::{Board, DeviceType, Settings};
use spork_disk::{Disk, DiskConfig};
use spork_fs::{BlockDevice, CardFs, FileStore, RawStore, Volume};
use spork_log::Text;
use spork_tape::TapeConfig;
use static_cell::StaticCell;

use crate::Irqs;
use crate::phy;
use crate::ram_image::{RamImage, TimerDelay};
use crate::sd_card;
use crate::sdio::{SdPins, Sdio};
use crate::storage::{CardState, EXTENTS, Image, SdHandle, SharedBuffer, SharedCard};
use crate::textlog::{self, log_info, log_warn};
use crate::unit::{TapeSlots, Unit};

static CARD: StaticCell<SharedCard> = StaticCell::new();
/// The targets, taken once by [`start`]. On the RP2350 they live in the
/// pinned XIP cache, which leaves room in the main RAM for the log's ring
/// buffer; that memory has no exclusive access, so the targets hold no
/// atomics and the cell is a plain static.
#[cfg_attr(feature = "rp2350", unsafe(link_section = ".fast_bss.targets"))]
static mut TARGETS: heapless::Vec<Target<Unit>, 8> = heapless::Vec::new();

/// Firmware build date as `MMDDYY`, INQUIRY bytes 45-50 of the TDC 3820
/// (TAP-101).
const BUILD_DATE: [u8; 6] = {
    let d = env!("SPORK_BUILD_DATE").as_bytes();
    [d[0], d[1], d[2], d[3], d[4], d[5]]
};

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

pub fn target_config(id: u8, settings: &Settings<'_>) -> TargetConfig {
    let system = &settings.system;
    TargetConfig {
        id,
        // MaxSyncSpeed below 5, of the device or the system, keeps the ID
        // asynchronous: it answers SDTR with offset 0 (TGT-36).
        sync: (settings.max_sync_speed(id) >= 5).then_some(phy::SYNC_LIMITS),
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
    pub targets: &'static mut heapless::Vec<Target<Unit>, 8>,
    pub ids: heapless::Vec<u8, 8>,
    pub scsi2: bool,
    /// The VMS quirk (`Quirks = 8`) for every target (TGT-99, TGT-123).
    vms: bool,
    tapes: TapeSlots,
}

impl Targets {
    pub fn id_mask(&self) -> u8 {
        self.ids.iter().fold(0, |m, &id| m | 1 << id)
    }

    fn push(&mut self, target: TargetConfig, unit: Unit) {
        let id = target.id;
        let mut target = Target::new(target, unit);
        target.set_vms_quirk(self.vms);
        if self.targets.push(target).is_ok() {
            let _ = self.ids.push(id);
        }
        crate::tapes::set_disks(self.targets);
    }

    fn push_disk(&mut self, target: TargetConfig, config: DiskConfig, img: Image) {
        // SAFETY: the targets run one command at a time in this task.
        let buf = unsafe { SharedBuffer::new() };
        let unit = Disk::with_buffer(config, Some(img), TimerDelay, buf);
        self.push(target, Unit::Disk(unit));
    }

    /// Drops the targets of images on the card; the RAM disk stays.
    fn drop_card_targets(&mut self) {
        let mut i = 0;
        while i < self.ids.len() {
            if self.ids[i] == crate::RAMDISK_ID {
                i += 1;
            } else {
                self.ids.remove(i);
                self.targets.remove(i);
            }
        }
        self.tapes.release();
        crate::tapes::forget();
        crate::tapes::set_disks(self.targets);
    }
}

/// Counters of the slot checks, for reading over the debug probe (the
/// symbol keeps its name): checks, status answered, status failed,
/// removals, reinits, and the last card status word.
#[unsafe(no_mangle)]
pub static SPORK_SLOT_STATS: [portable_atomic::AtomicU32; 6] =
    [const { portable_atomic::AtomicU32::new(0) }; 6];

fn count(i: usize) {
    SPORK_SLOT_STATS[i].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}

/// The SD card slot, watched for removal and insertion while the bus is
/// free (PLT-058).
pub struct Card {
    shared: &'static SharedCard,
    failures: u8,
    /// Lowest free main stack seen, for the log.
    #[cfg(feature = "rp2350")]
    stack_low: usize,
}

/// Brings up the card, reads the settings and opens the images; the RAM
/// disk `image` serves its ID. The SD measurement borrows `image` first.
#[inline(never)]
pub async fn start(sd: SdPeripherals, image: &'static mut [u8]) -> (Card, Targets) {
    let sdio = Sdio::new(pio::Pio::new(sd.pio, Irqs), sd.pwm, sd.pins, sd.dma);
    let state = match spork_sd::Card::init(sdio, crate::SD_MAX_HZ).await {
        Ok(card) => {
            sd_card::log_card(&card);
            let mut card = sd_card::SdCard(card);
            sd_card::probe(&mut card, &mut image[..]).await;
            image.fill(0);
            CardState::Ready(card)
        }
        Err((sdio, e)) => {
            log_warn!(
                "No SD card detected, please check SD card slot to make sure it is in correctly ({:?})",
                e
            );
            CardState::Absent(Some(sdio))
        }
    };
    let card = Card {
        shared: CARD.init(RefCell::new(state)),
        failures: 0,
        #[cfg(feature = "rp2350")]
        stack_low: usize::MAX,
    };
    let mut targets = Targets {
        targets: {
            let p = &raw mut TARGETS;
            // SAFETY: `start` runs once, so this is the one reference.
            unsafe { &mut *p }
        },
        ids: heapless::Vec::new(),
        scsi2: true,
        vms: false,
        // SAFETY: the one owner of the tape slots.
        tapes: unsafe { TapeSlots::new() },
    };
    run_load(card.shared, &mut targets, Some(image)).await;
    (card, targets)
}

impl Card {
    /// Checks the slot: two failed status queries in a row mean the card
    /// was removed, and its images go; while no card answers, tries to
    /// bring one up and loads its settings and images (PLT-057, PLT-058).
    #[allow(
        clippy::await_holding_refcell_ref,
        reason = "one task uses the card, one command at a time"
    )]
    pub async fn poll(&mut self, targets: &mut Targets) {
        #[cfg(feature = "rp2350")]
        {
            let unused = crate::stack::unused();
            if unused < self.stack_low {
                self.stack_low = unused;
                textlog::log_debug!("Stack: {} bytes never used so far", unused);
            }
        }
        count(0);
        let mut state = self.shared.borrow_mut();
        match &mut *state {
            CardState::Ready(card) => {
                if let Ok(status) = card.0.status().await {
                    count(1);
                    SPORK_SLOT_STATS[5].store(status, core::sync::atomic::Ordering::Relaxed);
                    self.failures = 0;
                    return;
                }
                count(2);
                self.failures += 1;
                if self.failures < 2 {
                    return;
                }
                log_warn!("SD card removed, trying to reinit");
                count(3);
                textlog::detach();
                targets.drop_card_targets();
                if let CardState::Ready(card) =
                    core::mem::replace(&mut *state, CardState::Absent(None))
                {
                    *state = CardState::Absent(Some(card.0.into_bus()));
                }
            }
            CardState::Absent(slot) => {
                let Some(sdio) = slot.take() else { return };
                match spork_sd::Card::init(sdio, crate::SD_MAX_HZ).await {
                    Ok(card) => {
                        log_info!("SD card reinit succeeded");
                        count(4);
                        sd_card::log_card(&card);
                        *state = CardState::Ready(sd_card::SdCard(card));
                        self.failures = 0;
                        drop(state);
                        run_load(self.shared, targets, None).await;
                    }
                    Err((sdio, _)) => *slot = Some(sdio),
                }
            }
        }
    }
}

/// The configuration of the logical unit of an image.
#[allow(clippy::large_enum_variant, reason = "a few, on the stack once")]
enum UnitConfig {
    Disk(DiskConfig),
    Tape(TapeConfig),
}

/// What the settings and discovery decided: per ID the unit and target
/// configuration, and the image slot for images on the card.
struct Plan {
    scsi2: bool,
    /// The VMS quirk (`Quirks = 8`).
    vms: bool,
    /// `Debug` and `DebugLogMask` (PLT-074).
    debug: (bool, u16),
    /// An image is a RAW mapping of the card (CFG-111).
    raw: bool,
    ram: Option<(DiskConfig, TargetConfig)>,
    images: heapless::Vec<(u8, Slot, UnitConfig, TargetConfig), 8>,
}

/// Mounts the card, reads `bluescsi.ini` (or uses the defaults, CFG-002),
/// runs discovery and adds a target per disk image; with `ram`, the RAM
/// disk too.
async fn run_load(
    shared: &'static SharedCard,
    targets: &mut Targets,
    ram: Option<&'static mut [u8]>,
) {
    let mut handle = SdHandle(shared);
    let ready = matches!(&*shared.borrow(), CardState::Ready(_));
    let vol = if ready {
        match Volume::mount(&mut handle).await {
            Ok(vol) => Some(vol),
            Err(e) => {
                log_warn!("SD card without filesystem! ({:?})", e);
                None
            }
        }
    } else {
        None
    };
    // The transfer buffer is idle until a command runs: the ini text goes
    // into its start. Settings and discovery need more stack than the main
    // stack has; on the RP2350 they run on the rest of the buffer.
    // SAFETY: no disk runs a command while this runs, and the settings
    // that borrow the text end with `plan`.
    let scratch = unsafe { SharedBuffer::scratch() };
    let (text_buf, stack) = scratch.split_at_mut(4096);
    let text: &[u8] = match vol {
        Some(vol) => read_ini(&vol, handle, text_buf).await,
        None => &[],
    };
    let with_ram = ram.is_some();
    #[cfg(feature = "rp2350")]
    let plan = {
        crate::stack::fill(stack);
        let plan = crate::stack::on_stack(stack, || plan(text, vol, handle, with_ram));
        textlog::log_debug!(
            "Settings and discovery: {} of {} stack bytes never used",
            crate::stack::untouched(stack),
            stack.len()
        );
        plan
    };
    #[cfg(feature = "rp2040")]
    let plan = {
        let _ = stack;
        plan(text, vol, handle, with_ram)
    };
    targets.scsi2 = plan.scsi2;
    targets.vms = plan.vms;
    spork_log::configure(plan.debug.0, plan.debug.1);
    if let (Some(data), Some((config, target))) = (ram, plan.ram) {
        log_info!(
            "SCSI ID {}: RAM disk, {} bytes",
            crate::RAMDISK_ID,
            crate::RAMDISK_BYTES
        );
        targets.push_disk(target, config, Image::Ram(RamImage::new(data)));
    }
    let Some(vol) = vol else { return };
    textlog::attach(vol, handle, plan.raw);
    for (id, slot, config, target) in plan.images {
        log_info!(
            "SCSI ID {}: {}, {:?}, {}-byte blocks",
            id,
            Text(&slot.path),
            slot.device_type,
            slot.block_size
        );
        match config {
            UnitConfig::Disk(config) => {
                if let Some(img) = open(&vol, handle, &slot).await {
                    targets.push_disk(target, config, img);
                }
            }
            UnitConfig::Tape(config) => {
                if targets.tapes.full() {
                    log_warn!(
                        "---- No room for another tape, {} at a time",
                        crate::unit::TAPE_SLOTS
                    );
                    continue;
                }
                let opened = targets.tapes.fill(|out| {
                    on_idle_stack(Some("Opening a tape"), || {
                        crate::tapes::open(&vol, handle, &slot, config, out)
                    })
                });
                if let Some(tape) = opened {
                    targets.push(target, Unit::Tape(tape));
                }
            }
        }
    }
}

/// Runs `f` on the PHY's chunk buffers as its stack (RP2350): opening a
/// tape or writing the log takes more stack than the main stack has. No
/// bus phase runs meanwhile. With `what`, logs the stack `f` left unused.
pub fn on_idle_stack<R>(what: Option<&str>, f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "rp2350")]
    {
        // SAFETY: called between commands, while the bus is free.
        let stack = unsafe { SharedBuffer::chunk_scratch() };
        if what.is_none() {
            return crate::stack::on_stack(stack, f);
        }
        crate::stack::fill(stack);
        let r = crate::stack::on_stack(stack, f);
        textlog::log_debug!(
            "{}: {} of {} stack bytes never used",
            what.unwrap_or(""),
            crate::stack::untouched(stack),
            stack.len()
        );
        r
    }
    #[cfg(feature = "rp2040")]
    {
        let _ = what;
        f()
    }
}

/// Parses the settings from `text`, runs discovery on `vol` and decides
/// the configuration of each target.
fn plan(text: &[u8], vol: Option<Volume>, handle: SdHandle, with_ram: bool) -> Plan {
    let ini = Ini::new(text);
    let settings = settings(&ini, crate::BOARD);
    let system = &settings.system;
    let hw = Hardware {
        wide: false,
        ids: crate::BOARD.ids,
        wifi: false,
    };
    let mut plan = Plan {
        scsi2: system.enable_scsi2,
        vms: system.quirks == Quirks::Vms,
        debug: (system.debug, system.debug_log_mask),
        raw: false,
        ram: None,
        images: heapless::Vec::new(),
    };
    if with_ram {
        let id = crate::RAMDISK_ID;
        let device = &settings.devices[usize::from(id)];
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
        plan.ram = Some((config, target_config(id, &settings)));
    }
    let Some(vol) = vol else { return plan };
    let found = discover(vol, handle, &settings, hw);
    plan.raw = found
        .slots
        .iter()
        .flatten()
        .any(|slot| slot.source == Source::RawFallback || slot.path.starts_with(b"RAW:"));
    for (id, slot) in found
        .slots
        .into_iter()
        .enumerate()
        .take(usize::from(crate::BOARD.ids))
    {
        let Some(slot) = slot else { continue };
        let id = id as u8;
        if id == crate::RAMDISK_ID {
            log_info!(
                "SCSI ID {}: {} skipped, the RAM disk has this ID",
                id,
                Text(&slot.path)
            );
            continue;
        }
        let device = &settings.devices[usize::from(id)];
        let name = slot.path.rsplit(|&b| b == b'/').next().unwrap_or(&[]);
        let ident = identity(
            device,
            slot.device_type,
            system.quirks,
            crate::PLATFORM,
            name,
        );
        let target = target_config(id, &settings);
        if slot.device_type == DeviceType::Tape {
            let mut config = TapeConfig::from_settings(
                id,
                system,
                device,
                slot.block_size,
                ident,
                crate::FIRMWARE_ID,
            );
            if device.preset == Some(DevicePreset::Tdc3820) {
                config = config.tdc3820(device.tape_density, BUILD_DATE);
            }
            let _ = plan
                .images
                .push((id, slot, UnitConfig::Tape(config), target));
            continue;
        }
        if !is_disk(slot.device_type) {
            log_info!(
                "SCSI ID {}: {} is a {:?} device, not served yet",
                id,
                Text(&slot.path),
                slot.device_type
            );
            continue;
        }
        let config = DiskConfig::from_settings(
            system,
            device,
            slot.device_type,
            slot.block_size,
            ident,
            crate::FIRMWARE_ID,
        );
        let _ = plan
            .images
            .push((id, slot, UnitConfig::Disk(config), target));
    }
    plan
}

/// Reads `bluescsi.ini` from the root into `buf`; the text, empty when the
/// file is missing (CFG-002).
pub async fn read_ini<'b>(vol: &Volume, mut card: SdHandle, buf: &'b mut [u8]) -> &'b [u8] {
    let file = match vol.open_file::<_, 4>(&mut card, b"bluescsi.ini").await {
        Ok(f) => f,
        Err(_) => {
            log_info!("No bluescsi.ini, using defaults");
            return &[];
        }
    };
    let len = (file.size() as usize).min(buf.len());
    if len < file.size() as usize {
        log_warn!(
            "bluescsi.ini is longer than {} bytes; reading the start",
            buf.len()
        );
    }
    if let Err(e) = file.read(&mut card, 0, &mut buf[..len]).await {
        log_warn!("Reading bluescsi.ini failed: {:?}", e);
        return &[];
    }
    log_info!("Read {} bytes of bluescsi.ini", len);
    &buf[..len]
}

/// Settings from the ini file, with its diagnostics logged (CFG-010).
pub fn settings<'a>(ini: &'a Ini<'a>, board: Board) -> Settings<'a> {
    Settings::from_ini(ini, board, |d| log_info!("bluescsi.ini: {:?}", d))
}

/// Runs image discovery on the card (CFG-060).
pub fn discover(vol: Volume, card: SdHandle, settings: &Settings<'_>, hw: Hardware) -> Discovery {
    let mut fs = CardFs::new(card, vol);
    discovery::discover(&mut fs, settings, hw, false, |e| log_event(&e))
}

fn log_event(e: &Event<'_>) {
    match e {
        Event::IdInUse { path, id } => log_info!(
            "-- Ignoring {}, SCSI ID {} is already in use!",
            Text(path),
            id
        ),
        Event::RawFallback => log_info!("No images found, enabling RAW fallback partition"),
        Event::CouldNotOpenDir(d) => log_info!("Could not open directory: {}", Text(d)),
        Event::Empty(n) => log_info!("---- Error: image file {} is empty", Text(n)),
        other => log_info!("{:?}", other),
    }
}

/// Opens the image of `slot`.
pub async fn open(vol: &Volume, mut card: SdHandle, slot: &Slot) -> Option<Image> {
    if slot.source == Source::RawFallback || slot.path.starts_with(b"RAW:") {
        let (first, last) = discovery::parse_raw(&slot.path).unwrap_or((0, card.sectors() - 1));
        let store = RawStore::new(card, first, last);
        log_info!(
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
                log_info!("---- Image is contiguous, SD sectors {} to {}", first, last);
            } else {
                log_info!("---- Image is fragmented into {} pieces", file.fragments());
            }
            Some(Image::File(FileStore::new(card, file)))
        }
        Err(e) => {
            log_warn!("---- Could not open {}: {:?}", Text(&slot.path), e);
            None
        }
    }
}
