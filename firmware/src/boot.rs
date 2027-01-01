//! Start-up: the SD card, the configuration (`spork.toml` or
//! `bluescsi.ini`), image discovery and the targets. Runs once; its code stays in flash (`memory/rp2350.x`).

use core::cell::RefCell;

use embassy_rp::Peri;
use embassy_rp::peripherals::{DMA_CH2, DMA_CH3, DMA_CH4, PIO1};
use embassy_rp::pio;
use scsi_target::{BusDelays, CoreQuirks, Target, TargetConfig};
use spork_cdrom::CdConfig;
use spork_config::board::{CardLines, CardWifi, RamDisk};
use spork_config::convert;
use spork_config::discovery::{self, Discovery, Event, Hardware, Slot, Source};
use spork_config::identity::identity;
use spork_config::ini::Ini;
use spork_config::quirks::{Quirk, QuirkSet};
use spork_config::rom_drive::{self, Activation, Header};
use spork_config::settings::{DevicePreset, SystemPreset};
use spork_config::toml::Document;
use spork_config::{Board, DeviceType, Diagnostic, Settings};
use spork_disk::vhd::{self, Vhd};
use spork_disk::{Disk, DiskConfig, Geometry, ImageStore as _};
use spork_fs::{BlockDevice, CardFs, FileStore, RawStore, Volume};
use spork_log::Text;
use spork_tape::TapeConfig;
use static_cell::StaticCell;

use crate::Irqs;
use crate::phy;
use crate::ram_image::{RamImage, TimerDelay};
use crate::sd_card;
use crate::sdio::{SdPins, Sdio};
use crate::storage::{CardState, EXTENTS, Image, SdHandle, SharedBuffer, SharedCard, carve};
use crate::textlog::{self, log_info, log_warn};
use crate::unit::{MediaSlots, Unit};

static CARD: StaticCell<SharedCard> = StaticCell::new();
/// The targets, taken once by [`start`]; in place, since they are 15 KiB.
static TARGETS: crate::cell::Core0Once<heapless::Vec<Target<Unit>, 8>> =
    crate::cell::Core0Once::new(heapless::Vec::new());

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
        // QRK-301 per ID: `quirks` in a device table can drop it.
        report_unit_attention: !settings.devices[usize::from(id)]
            .quirks
            .contains(Quirk::NoUnitAttention),
        delays: BusDelays {
            bus_free: system.bus_free_delay_us,
            phase_change: system.phase_change_delay_us,
            data_phase: system.data_phase_delay_us,
            ..BusDelays::default()
        },
    }
}

/// The peripherals of the SD card.
pub struct SdPeripherals {
    pub pio: Peri<'static, PIO1>,
    pub pwm: Peri<'static, crate::board::current::sd::Pwm>,
    pub pins: SdPins<'static>,
    pub dma: (
        Peri<'static, DMA_CH2>,
        Peri<'static, DMA_CH3>,
        Peri<'static, DMA_CH4>,
    ),
}

/// The quirks of the target core for a device's quirk set (`quirks.md`).
pub fn core_quirks(q: QuirkSet) -> CoreQuirks {
    CoreQuirks {
        reset_ascq: q.contains(Quirk::ResetAscq),
        inquiry_scsi2_features: q.contains(Quirk::InquiryScsi2Features),
        lenient_mode_select: q.contains(Quirk::LenientModeSelect),
        mode_saved_current: q.contains(Quirk::ModeSavedCurrent),
        icd_prefix: q.contains(Quirk::IcdPrefix),
        xebec_sense: q.contains(Quirk::XebecSense),
        omti_sense: q.contains(Quirk::OmtiSense),
        omti_status_id: q.contains(Quirk::OmtiStatusId),
        omti_link: q.contains(Quirk::OmtiLink),
        xebec_status: q.contains(Quirk::XebecStatus),
        xebec_no_atn: q.contains(Quirk::XebecNoAtn),
        x68000_tur: q.contains(Quirk::X68000Tur),
        ewsd_status_delay: q.contains(Quirk::EwsdStatusDelay),
        ewsd_unit_attention: q.contains(Quirk::EwsdUnitAttention),
        sense_22: q.contains(Quirk::Sense22),
        wdtr_keeps_sync: q.contains(Quirk::WdtrKeepsSync),
    }
}

/// How the board answers selections, from `[system]` (TGT-12, TGT-13,
/// TGT-16a).
#[derive(Clone, Copy, Debug)]
pub struct BusQuirks {
    /// `SelectionDelay` in ms; 255 is automatic.
    pub selection_delay: u8,
    /// Quirk `scsi1-selection-delay` (QRK-202).
    pub scsi1_delay: bool,
    /// Quirk `late-selection` (QRK-201).
    pub late_selection: bool,
    /// Quirk `xebec-selection` (QRK-103, TGT-120): 1 ms selection delay,
    /// late selection, SEL held up to 10 ms after BSY.
    pub xebec: bool,
    /// `EnableParity`: selections with bad parity get no answer.
    pub parity: bool,
}

impl BusQuirks {
    fn of(system: &spork_config::settings::SystemSettings<'_>) -> Self {
        BusQuirks {
            selection_delay: system.selection_delay,
            scsi1_delay: system.quirk_set.contains(Quirk::Scsi1SelectionDelay),
            late_selection: system.quirk_set.contains(Quirk::LateSelection),
            xebec: system.quirk_set.contains(Quirk::XebecSelection),
            parity: system.enable_parity,
        }
    }
}

/// The targets and the IDs they answer, in the same order.
pub struct Targets {
    pub targets: &'static mut heapless::Vec<Target<Unit>, 8>,
    pub ids: heapless::Vec<u8, 8>,
    pub scsi2: bool,
    /// Selection handling of the bus.
    pub bus: BusQuirks,
    /// Core quirks per ID.
    core: [CoreQuirks; 16],
    /// IDs with the VMS quirk `inquiry-254` (TGT-99, TGT-123).
    vms: u16,
    /// IDs with the AS/400 quirk (TGT-55).
    as400: u16,
    /// IDs in SASI target mode (SAS-1, SAS-6, SAS-8).
    sasi: u16,
    /// `MapLunsToIDs` (TGT-68).
    map_luns: bool,
    /// The ID and LUN of each target after the IDs' own, in order: LUNs 1
    /// to 7 served by targets of their own (TGT-2, SCF-71).
    pub luns: heapless::Vec<(u8, u8), 8>,
    /// The slots of the tape and CD-ROM targets.
    media: MediaSlots,
    /// The eject buttons of each ID (bit 0 button 1, bit 1 button 2;
    /// DSK-84), and whether the board reads its buttons (PLT-090b).
    pub buttons: [u8; 8],
    pub buttons_on: bool,
    /// The IDs whose image the image switch selects (DSK-120), and those
    /// of them that follow it at a bus reset (DSK-123).
    pub switched: u8,
    pub switch_reset: u8,
    /// The RAM disk being served (BCF-40).
    ram: Option<RamDisk>,
    /// The RAM disk buffer, `crate::RAMDISK_BYTES` long; null while WiFi
    /// holds it (BCF-48).
    ram_buf: *mut u8,
    /// Per ID the CRC-32 of the image path of its target, so an apply
    /// keeps the targets whose image and settings stay (WEB-132).
    images: [u32; 8],
    /// The ID of the ROM drive being served (DSK-45).
    rom: Option<u8>,
}

impl Targets {
    pub fn id_mask(&self) -> u8 {
        self.ids.iter().fold(0, |m, &id| m | 1 << id)
    }

    /// TGT-68: with `MapLunsToIDs`, LUN n of every target runs on target
    /// ID n; set once every target is in place.
    fn map_luns(&mut self) {
        let ids = if self.map_luns {
            u16::from(self.id_mask())
        } else {
            0
        };
        for t in self.targets.iter_mut() {
            t.set_lun_map(ids);
        }
    }

    /// A ROM drive or a RAM disk is served, which needs no card
    /// (PLT-058).
    pub fn serves_without_card(&self) -> bool {
        self.ram.is_some() || self.rom.is_some()
    }

    fn make(&self, target: TargetConfig, unit: Unit) -> Target<Unit> {
        let id = target.id;
        let mut target = Target::new(target, unit);
        target.set_quirks(self.core[usize::from(id & 0x0F)]);
        target.set_vms_quirk(self.vms & 1 << id != 0);
        target.set_as400_quirk(self.as400 & 1 << id != 0);
        target.set_sasi(self.sasi & 1 << id != 0);
        // TGT-42a: an initiator keeps its agreement with the ID when the
        // target is built anew.
        if let Some(a) = crate::agreements::restore(id) {
            target.restore_agreements(&a);
        }
        target
    }

    /// Adds the target of an ID's LUN 0, before the targets of LUNs 1
    /// to 7.
    fn push(&mut self, target: TargetConfig, unit: Unit) {
        let id = target.id;
        let target = self.make(target, unit);
        let at = self.ids.len();
        if self.targets.insert(at, target).is_ok() {
            let _ = self.ids.push(id);
        }
        crate::tapes::set_disks(self.targets);
    }

    /// Adds the target of LUN `lun` (1 to 7) of an ID that serves LUN 0
    /// (TGT-2, SCF-71); `false` without a free target slot.
    fn push_lun(&mut self, target: TargetConfig, lun: u8, unit: Unit) -> bool {
        let id = target.id;
        let Some(zero) = self.ids.iter().position(|&x| x == id) else {
            return false;
        };
        let mut t = self.make(target, unit);
        t.set_lun(lun);
        if self.targets.push(t).is_err() {
            return false;
        }
        let _ = self.luns.push((id, lun));
        let served = self
            .luns
            .iter()
            .filter(|l| l.0 == id)
            .fold(0u8, |m, l| m | 1 << l.1);
        // Every target of the ID knows its LUNs: REPORT LUNS lists the
        // same from each (TGT-112); a handed-on command is not handed on
        // again (TGT-2a).
        self.targets[zero].set_luns(served);
        let base = self.ids.len();
        for (i, l) in self.luns.iter().enumerate() {
            if l.0 == id {
                self.targets[base + i].set_luns(served);
            }
        }
        crate::tapes::set_disks(self.targets);
        true
    }

    /// The target of LUN `lun` of `id`: LUN 0 is the ID's own (TGT-2a,
    /// TGT-68).
    pub fn target_of(&mut self, id: u8, lun: u8) -> Option<&mut Target<Unit>> {
        let i = if lun == 0 {
            self.ids.iter().position(|&x| x == id)?
        } else {
            self.ids.len() + self.luns.iter().position(|&l| l == (id, lun))?
        };
        self.targets.get_mut(i)
    }

    fn push_disk(
        &mut self,
        target: TargetConfig,
        config: DiskConfig,
        img: Image,
        geometry: Option<spork_disk::HostGeometry>,
    ) {
        // SAFETY: the targets run one command at a time in this task.
        let buf = unsafe { SharedBuffer::new() };
        let mut unit = Disk::with_buffer(config, Some(img), TimerDelay, buf);
        unit.set_host_geometry(geometry);
        self.push(target, Unit::Disk(unit));
    }

    /// [`Targets::push_disk`] for LUN `lun` (1 to 7) of the ID.
    fn push_lun_disk(
        &mut self,
        target: TargetConfig,
        lun: u8,
        config: DiskConfig,
        img: Image,
        geometry: Option<spork_disk::HostGeometry>,
    ) -> bool {
        // SAFETY: the targets run one command at a time in this task.
        let buf = unsafe { SharedBuffer::new() };
        let mut unit = Disk::with_buffer(config, Some(img), TimerDelay, buf);
        unit.set_host_geometry(geometry);
        self.push_lun(target, lun, Unit::Disk(unit))
    }

    /// The RAM disk's ID.
    pub fn ram_id(&self) -> Option<u8> {
        self.ram.map(|r| r.id)
    }

    fn remove(&mut self, id: u8) {
        if let Some(i) = self.ids.iter().position(|&x| x == id) {
            self.ids.remove(i);
            self.targets.remove(i);
        }
        while let Some(k) = self.luns.iter().position(|l| l.0 == id) {
            self.luns.remove(k);
            self.targets.remove(self.ids.len() + k);
        }
    }

    /// Serves the RAM disk of the board configuration (BCF-40 to BCF-42):
    /// the disk keeps running, and its contents, while ID, size, type and
    /// block size stay; a change starts a zeroed disk.
    fn set_ramdisk(&mut self, plan: Option<(RamDisk, DiskConfig, TargetConfig)>) {
        let new = plan.as_ref().map(|p| p.0);
        if new.map(|r| r.shape()) == self.ram.map(|r| r.shape()) && self.ram.is_some() {
            return;
        }
        if let Some(old) = self.ram.take() {
            self.remove(old.id);
            log_info!("SCSI ID {}: RAM disk removed", old.id);
        }
        let Some((ram, config, target)) = plan else {
            return;
        };
        if self.ram_buf.is_null() {
            log_warn!(
                "SCSI ID {}: no RAM disk, {} holds its RAM until the next restart (BCF-48)",
                ram.id,
                crate::region::now().name()
            );
            return;
        }
        if ram.clamped {
            log_warn!(
                "[ramdisk] size is larger than the {}-byte buffer of this board, using the buffer",
                crate::RAMDISK_BYTES
            );
        }
        if ram.rounded {
            log_info!(
                "[ramdisk] size rounded down to whole {}-byte blocks",
                ram.block_size
            );
        }
        // An image of a card for this ID went with the card targets; the
        // RAM disk takes the ID (BCF-33).
        self.remove(ram.id);
        // SAFETY: the buffer is `RAMDISK_BYTES` long and the RAM disk
        // removed above was the one image using it.
        let data = unsafe { core::slice::from_raw_parts_mut(self.ram_buf, ram.bytes as usize) };
        // On the RP2040 the load runs on this buffer as its stack (PLT-057b);
        // `start` zeroes it after the load.
        #[cfg(feature = "rp2350")]
        data.fill(0);
        log_info!(
            "SCSI ID {}: RAM disk, {} bytes, {}-byte blocks, {}",
            ram.id,
            ram.bytes,
            ram.block_size,
            if ram.removable { "removable" } else { "fixed" }
        );
        self.ram = Some(ram);
        self.push_disk(target, config, Image::Ram(RamImage::new(data)), None);
    }

    /// Serves the ROM drive (DSK-45, DSK-46): the target keeps running
    /// while its ID and configuration stay.
    fn set_rom(&mut self, plan: Option<(u8, DiskConfig, TargetConfig)>) {
        let same = match (&plan, self.rom) {
            (Some((id, config, target)), Some(cur)) if *id == cur => {
                self.ids.iter().position(|&x| x == cur).is_some_and(|i| {
                    self.targets[i].config() == target
                        && matches!(self.targets[i].unit(), Unit::Disk(d) if d.config() == config)
                })
            }
            _ => false,
        };
        if same {
            return;
        }
        self.drop_rom();
        let Some((id, config, target)) = plan else {
            return;
        };
        let Some(img) = crate::romdrive::image() else {
            return;
        };
        self.remove(id);
        log_info!("SCSI ID {}: ROM drive, {} bytes, read-only", id, img.size());
        self.rom = Some(id);
        crate::romdrive::note_active(Some(id));
        self.push_disk(target, config, Image::Rom(img), None);
    }

    /// Takes the ROM drive off the bus (PLT-122).
    pub fn drop_rom(&mut self) {
        if let Some(old) = self.rom.take() {
            self.remove(old);
            crate::romdrive::note_active(None);
            log_info!("SCSI ID {}: ROM drive removed", old);
        }
    }

    /// Assigns the eject buttons to the targets with a removable medium:
    /// `EjectButton` per ID, else buttons 1 and 2 to the first two
    /// (DSK-84, DSK-85, PLT-092), and logs them (PLT-093). The board
    /// reads its buttons with `DisableI2C` (PLT-090b).
    fn assign_buttons(&mut self, eject: [u8; 8], disable_i2c: bool) {
        let ram = self.ram_id();
        let mut ejectable = 0u16;
        for t in self.targets.iter() {
            let removable = match t.unit() {
                Unit::Disk(d) => d.is_removable(),
                Unit::Tape(_) | Unit::Cd(_) => true,
                Unit::Printer(_) => false,
                #[cfg(feature = "rp2350")]
                Unit::Net(_) => false,
            };
            if removable && Some(t.id()) != ram && Some(t.id()) != self.rom {
                ejectable |= 1 << t.id();
            }
        }
        let mut masks = [0u8; 16];
        masks[..8].copy_from_slice(&eject);
        let (mut masks, auto) = spork_disk::eject::assign(masks, ejectable);
        // DSK-124: the image switch has the pin of button 2.
        if self.switched != 0 {
            masks.iter_mut().for_each(|m| *m &= !2);
        }
        self.buttons.copy_from_slice(&masks[..8]);
        self.buttons_on = disable_i2c;
        if !disable_i2c || ejectable == 0 {
            return;
        }
        for (id, &m) in self.buttons.iter().enumerate() {
            for b in [1u8, 2] {
                if m & b != 0 {
                    if auto {
                        log_info!("ID: {}, Eject button: #{}", id, b);
                    } else {
                        log_info!("SCSI ID {}: eject button {}", id, b);
                    }
                }
            }
        }
        let without = (0..8).filter(|&id| ejectable & 1 << id != 0 && self.buttons[id] == 0);
        if without.count() > 0 {
            log_info!("Removable devices without an eject button: set EjectButton to assign one");
        }
    }

    /// Drops the targets of images on the card; the RAM disk and the ROM
    /// drive stay (PLT-058, DSK-46).
    fn drop_card_targets(&mut self) {
        let ram = self.ram_id();
        let mut i = 0;
        while i < self.ids.len() {
            if Some(self.ids[i]) == ram || Some(self.ids[i]) == self.rom {
                i += 1;
            } else {
                self.ids.remove(i);
                self.targets.remove(i);
            }
        }
        // The LUNs 1 to 7 are images on the card.
        self.targets.truncate(self.ids.len());
        self.luns.clear();
        self.media.release();
        #[cfg(feature = "rp2350")]
        crate::netdev::release();
        crate::media::retain(0);
        crate::media::set_card(None);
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

/// Bytes of the RAM disk buffer the start-up's SD measurement borrows.
pub const PROBE_BYTES: usize = crate::RAMDISK_BYTES / 8;

/// Brings up the card, reads the settings and opens the images; the RAM
/// disk `image` serves its ID. The SD measurement borrows the first
/// [`PROBE_BYTES`] of `image` first.
/// Without `ramdisk` the buffer is handed back for the other uses of the
/// region (BCF-48, WEB-25). Polled through `OutOfLine`, which keeps its
/// frame apart from the caller's.
pub async fn start(
    sd: SdPeripherals,
    image: &'static mut [u8],
    ramdisk: bool,
) -> (Card, Targets, Option<&'static mut [u8]>) {
    // A conversion that restarted the board to apply itself shows how it
    // ended, as before the restart.
    let mut sdio = Sdio::new(pio::Pio::new(sd.pio, Irqs), sd.pwm, sd.pins, sd.dma);
    // While the card answers, it is tried again until 2 s after reset
    // (PLT-057): it may power up with the board.
    let mut init = loop {
        match spork_sd::Card::init(sdio, crate::SD_MAX_HZ).await {
            Err((s, e))
                if (s.wrong.is_some()
                    || e != spork_sd::card::Error::Bus(spork_sd::card::BusError::Timeout))
                    && embassy_time::Instant::now().as_millis() < 2000 =>
            {
                sdio = s;
            }
            r => break r,
        }
    };
    let wrong = match &mut init {
        Ok(card) => card.bus().wrong,
        Err((s, _)) => s.wrong,
    };
    if let Some((index, resp, ms)) = wrong {
        log_warn!(
            "SD card: CMD{} answered {} at {} ms",
            index,
            spork_log::Bytes(&resp),
            ms
        );
    }
    let state = match init {
        Ok(card) => {
            sd_card::log_card(&card);
            let mut card = sd_card::SdCard(card);
            let probe = PROBE_BYTES.min(image.len());
            sd_card::probe(&mut card, &mut image[..probe]).await;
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
    let shared = CARD.init(RefCell::new(state));
    crate::bcf::set_card_handle(shared);
    let card = Card {
        shared,
        failures: 0,
        #[cfg(feature = "rp2350")]
        stack_low: usize::MAX,
    };
    let mut targets = Targets {
        targets: TARGETS.take(),
        ids: heapless::Vec::new(),
        scsi2: true,
        bus: BusQuirks {
            selection_delay: 255,
            scsi1_delay: false,
            late_selection: false,
            xebec: false,
            parity: true,
        },
        core: [CoreQuirks::default(); 16],
        vms: 0,
        as400: 0,
        sasi: 0,
        map_luns: false,
        luns: heapless::Vec::new(),
        // SAFETY: the one owner of the media slots.
        media: unsafe { MediaSlots::new() },
        buttons: [0; 8],
        buttons_on: false,
        switched: 0,
        switch_reset: 0,
        ram: None,
        ram_buf: core::ptr::null_mut(),
        images: [0; 8],
        rom: None,
    };
    if ramdisk {
        targets.ram_buf = image.as_mut_ptr();
    }
    // PLT-057b: on the RP2040 the card loads on the RAM region as its
    // stack, before the region goes to its use; the main stack then only
    // holds the paths of serving the bus.
    #[cfg(feature = "rp2040")]
    {
        crate::stack::fill(image);
        crate::stack::on_stack(image, || {
            conversion_at_load(card.shared);
            embassy_futures::block_on(run_load(card.shared, &mut targets))
        });
        textlog::log_debug!(
            "Card load: {} of {} stack bytes never used",
            crate::stack::untouched(image),
            image.len()
        );
        // The RAM disk starts empty, and the other uses get it zeroed.
        image.fill(0);
    }
    #[cfg(feature = "rp2350")]
    {
        conversion_at_load(card.shared);
        run_load(card.shared, &mut targets).await;
    }
    let spare = if ramdisk { None } else { Some(image) };
    (card, targets, spare)
}

/// The card answers a status query: card-reader mode's presence check
/// (PLT-104).
#[allow(
    clippy::await_holding_refcell_ref,
    reason = "card-reader mode's loop is the card's only user"
)]
pub async fn card_answers(shared: &'static SharedCard) -> bool {
    match &mut *shared.borrow_mut() {
        CardState::Ready(card) => card.0.status().await.is_ok(),
        CardState::Absent(_) => false,
    }
}

impl Card {
    /// The card, for work of the main task between commands.
    pub fn shared(&self) -> &'static SharedCard {
        self.shared
    }

    /// A card answers in the slot. Out of line, so it runs from the flash
    /// with the rest of this module (`memory/rp2350.x`).
    #[inline(never)]
    pub fn present(&self) -> bool {
        matches!(&*self.shared.borrow(), CardState::Ready(_))
    }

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
                crate::web::card_changed();
                count(3);
                textlog::detach();
                crate::bcf::set_card(None);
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
                        restart_to_load("the inserted card");
                    }
                    Err((sdio, _)) => *slot = Some(sdio),
                }
            }
        }
    }
}

/// Asks for a restart to load the card's configuration and images in the
/// start-up (PLT-057b): whatever would load them again while serving (a
/// card inserted, a configuration applied, a conversion or the ROM drive's
/// programming ended) comes here. The bus loop restarts once the step has
/// ended and the selection answer is off ([`restart_pending`]), so no
/// host is left in a connection the restart cuts. The transfer agreements
/// outlive the restart (TGT-42a).
pub fn restart_to_load(what: &str) {
    // Core 0's bus loop is the one caller (the Cortex-M0+ has no swap).
    if !RESTART_PENDING.load(core::sync::atomic::Ordering::Relaxed) {
        RESTART_PENDING.store(true, core::sync::atomic::Ordering::Relaxed);
        log_info!("Restarting to load {}", what);
    }
}

/// `init-pre-delay` and `init-post-delay` of the loaded settings, in ms
/// (TGT-34).
static START_DELAYS: [core::sync::atomic::AtomicU32; 2] = [
    core::sync::atomic::AtomicU32::new(0),
    core::sync::atomic::AtomicU32::new(0),
];

/// TGT-34: waits `init-pre-delay` (`post` false) or `init-post-delay`
/// (`post` true) of the loaded settings; no target answers before both
/// have passed.
pub async fn start_delay(post: bool) {
    let ms = START_DELAYS[usize::from(post)].load(core::sync::atomic::Ordering::Relaxed);
    if ms > 0 {
        log_info!(
            "Waiting {} ms {} SCSI initialization ({})",
            ms,
            if post { "after" } else { "before" },
            if post {
                "init-post-delay"
            } else {
                "init-pre-delay"
            }
        );
        embassy_time::Timer::after_millis(ms.into()).await;
    }
}

/// `use-fat-alloc-size` of the loaded settings (DSK-25).
static USE_FAT_ALLOC_SIZE: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

static RESTART_PENDING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// A restart [`restart_to_load`] asked for.
pub fn restart_pending() -> bool {
    RESTART_PENDING.load(core::sync::atomic::Ordering::Relaxed)
}

/// The CRC-32 of a slot's image path and source.
fn slot_crc(slot: &Slot) -> u32 {
    let crc = spork_config::board_flash::crc32(&slot.path);
    let source = match slot.source {
        Source::Directory(_) => 0,
        Source::List(_) => 1,
        Source::Scan => 0x40,
        Source::RawFallback => 0x41,
        Source::SectorRange => 0x42,
    };
    spork_config::board_flash::crc32_update(crc, &[source])
}

/// The configuration of the logical unit of an image.
#[derive(Clone, Copy)]
enum UnitConfig {
    Disk(DiskConfig),
    Tape(TapeConfig),
    Cd(CdConfig),
    /// A printer at `/PR<n>` (PRN-1).
    Printer,
    /// The DaynaPORT, or with `true` the Amiga network device (NET-2).
    Network(bool),
}

/// What the settings and discovery decided: per ID the unit and target
/// configuration, and the image slot for images on the card.
struct Plan {
    scsi2: bool,
    bus: BusQuirks,
    core: [CoreQuirks; 16],
    /// IDs with the VMS quirk `inquiry-254`.
    vms: u16,
    /// IDs with the AS/400 quirk.
    as400: u16,
    /// IDs in SASI target mode (SAS-1).
    sasi: u16,
    /// `MapLunsToIDs` (TGT-68).
    map_luns: bool,
    /// `Debug` and `DebugLogMask` (PLT-074).
    debug: (bool, u16),
    /// An image is a RAW mapping of the card (CFG-111).
    raw: bool,
    /// The card is not presented for lack of images (CFG-110).
    no_images: bool,
    ram: Option<(RamDisk, DiskConfig, TargetConfig)>,
    /// ID, LUN (0, or 1 to 7 for a disk, SCF-71), image and configuration.
    images: heapless::Vec<(u8, u8, Slot, UnitConfig, TargetConfig), 8>,
    /// The ROM drive to serve (DSK-45).
    rom: Option<(u8, DiskConfig, TargetConfig)>,
    /// A `.rom` file to program, with its header (CFG-077, DSK-44).
    rom_program: Option<(discovery::Path, Header)>,
    /// IDs that `enabled = false` takes off the bus (SCF-15).
    off: u16,
    /// `EjectButton` per ID (DSK-84).
    eject: [u8; 8],
    /// `DisableI2C`: GPIO16 and GPIO17 are buttons (PLT-090b).
    disable_i2c: bool,
    /// DSK-120, DSK-123.
    switched: u8,
    switch_reset: u8,
}

/// Mounts the card, reads the configuration (SCF-2), runs discovery and
/// adds a target per disk image, and the RAM disk of the board
/// configuration (BCF-40).
/// Watchdog scratch register 2: kiosk restore ran since power-up
/// (CFG-105, OQ-CFG-15). The board's restarts keep it; power-on clears it.
const KIOSK_DONE: u32 = 0x5EED_0105;

/// Kiosk restore is due: the first start since power-up; marks it done.
fn kiosk_due() -> bool {
    let r = embassy_rp::pac::WATCHDOG.scratch2();
    let due = r.read() != KIOSK_DONE;
    r.write_value(KIOSK_DONE);
    POWER_UP.store(due, core::sync::atomic::Ordering::Relaxed);
    due
}

/// This start is the first with a card since power-up (CFG-105): kiosk
/// overlays are emptied (DSK-113).
static POWER_UP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Kiosk overlays are emptied in this start (DSK-113).
pub fn power_up() -> bool {
    POWER_UP.load(core::sync::atomic::Ordering::Relaxed)
}

/// The log lines and LED of a kiosk restore (CFG-105).
#[derive(Default)]
struct KioskLog {
    started: Option<embassy_time::Instant>,
    size: u64,
    led: bool,
}

impl spork_fs::CardHooks for KioskLog {
    fn create_progress(&mut self, _done: u64, _size: u64) {
        // The LED toggles with each piece written.
        self.led = !self.led;
        crate::led::active(self.led);
    }

    fn kiosk_started(&mut self, name: &[u8], size: u64) {
        self.started = Some(embassy_time::Instant::now());
        self.size = size;
        log_info!(
            "Kiosk restore: {} from {}.ori, {} bytes",
            spork_log::Text(name),
            spork_log::Text(name),
            size
        );
    }

    fn kiosk_progress(&mut self, done: u64, size: u64) {
        if done < size {
            log_info!("Kiosk restore: {} MB of {} MB", done >> 20, size >> 20);
        }
    }

    fn kiosk_retry_wait(&mut self) {
        embassy_time::block_for(embassy_time::Duration::from_millis(100));
    }

    fn kiosk_finished(&mut self, name: &[u8], ok: bool) {
        crate::led::active(false);
        let ms = self.started.map_or(0, |t| t.elapsed().as_millis()).max(1);
        if ok {
            log_info!(
                "Kiosk restore of {} done in {} ms, {} kB/s",
                spork_log::Text(name),
                ms,
                self.size / ms
            );
        } else {
            log_warn!(
                "Kiosk restore of {} failed after {} ms",
                spork_log::Text(name),
                ms
            );
        }
    }
}

/// Before the load reads the card (SCF-86, SCF-81, SCF-85): completes a
/// conversion journal, then carries out a conversion requested before
/// the restart, its plan or its run, whose new configuration the load
/// then reads. Out of line, beside the load's frame (PLT-154).
#[inline(never)]
fn conversion_at_load(shared: &'static SharedCard) {
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return;
    }
    let mut handle = SdHandle(shared);
    let Ok(vol) = embassy_futures::block_on(Volume::mount(&mut handle)) else {
        return;
    };
    // SAFETY: no disk runs a command and no bus phase runs while the
    // card is loaded. On the RP2350 it runs on the chunk buffers as its
    // stack, with the transfer buffer behind them as its work area.
    #[cfg(feature = "rp2040")]
    let buf = unsafe { SharedBuffer::scratch() };
    #[cfg(feature = "rp2350")]
    let buf = unsafe { SharedBuffer::transfer_scratch() };
    on_idle_stack(None, || crate::convert::complete_at_load(vol, handle, buf));
    if !crate::convert::journal_stuck() {
        // The plan switches to its own stack (`convert::run_plan`).
        crate::convert::at_load(vol, handle);
        crate::overlays::at_load(vol, handle, buf);
    }
}

async fn run_load(shared: &'static SharedCard, targets: &mut Targets) {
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
    // The board configuration's reset and import files come first
    // (BCF-63, BCF-70); then nothing of the card is presented yet.
    crate::bcf::set_raw(false);
    if let Some(vol) = &vol {
        on_idle_stack(Some("Board configuration files"), || {
            embassy_futures::block_on(crate::bcf::files::at_init(vol, handle))
        });
    }
    // CFG-105: kiosk restore, at the first start after power-up, before
    // the settings and images are read.
    if let Some(vol) = vol.filter(|_| kiosk_due()) {
        // SAFETY: no disk runs a command while the card is loaded.
        let buf = unsafe { SharedBuffer::transfer_scratch() };
        // On the idle stack, so its frame is not part of the main task's.
        on_idle_stack(Some("Kiosk restore"), || {
            let mut fs = CardFs::new(handle, vol)
                .with_fill_buffer(buf)
                .with_hooks(KioskLog::default());
            embassy_futures::block_on(fs.kiosk_restore())
        });
    }
    // The transfer buffer is idle until a command runs: the configuration
    // text goes into its start, `bluescsi.ini` after it. Settings and
    // discovery need more stack than the main stack has; on the RP2350
    // they run on the rest of the buffer.
    // SAFETY: no disk runs a command while this runs, and the settings
    // that borrow the text end with `plan`.
    let scratch = unsafe { SharedBuffer::scratch() };
    CONFIG_MESSAGES.store(0, core::sync::atomic::Ordering::Relaxed);
    let (text, rest) = scratch.split_at_mut(CONFIG_BYTES);
    let (ini, rest) = rest.split_at_mut(INI_BYTES);
    let (work, stack) = rest.split_at_mut(PLAN_WORK_BYTES);
    let config = match vol {
        Some(vol) => read_config(&vol, handle, text, ini).await,
        None => Config::Defaults,
    };
    // The plan is written in place, so no frame on the way holds it.
    let mut decided = core::mem::MaybeUninit::<Plan>::uninit();
    #[cfg(feature = "rp2350")]
    {
        crate::stack::fill(stack);
        crate::stack::on_stack(stack, || {
            let area = PlanArea { text, ini, work };
            plan(area, config, vol, handle, ready, &mut decided)
        });
        textlog::log_debug!(
            "Settings and discovery: {} of {} stack bytes never used",
            crate::stack::untouched(stack),
            stack.len()
        );
    }
    #[cfg(feature = "rp2040")]
    {
        let _ = stack;
        let area = PlanArea { text, ini, work };
        plan(area, config, vol, handle, ready, &mut decided);
    }
    // SAFETY: `plan` wrote it.
    let plan = unsafe { decided.assume_init_mut() };
    targets.scsi2 = plan.scsi2;
    targets.bus = plan.bus;
    targets.core = plan.core;
    targets.vms = plan.vms;
    targets.as400 = plan.as400;
    targets.sasi = plan.sasi;
    targets.map_luns = plan.map_luns;
    spork_log::configure(plan.debug.0, plan.debug.1);
    crate::bcf::set_raw(plan.raw);
    crate::web::note_load(
        CONFIG_MESSAGES.load(core::sync::atomic::Ordering::Relaxed),
        plan.no_images,
    );
    targets.set_ramdisk(plan.ram);
    // CFG-077: a `.rom` file found by its name is programmed, one sector
    // per step between commands (PLT-122).
    if let (Some((path, h)), Some(vol)) = (&plan.rom_program, vol)
        && !crate::romdrive::busy()
        && let Err(e) =
            crate::romdrive::start(vol, handle, path, |_, size| Header { size, ..*h }, true).await
    {
        log_warn!("ROM drive: {}", e);
    }
    if let Some(vol) = vol {
        // PLT-191b: before the log rotation renames log.txt.
        let mut h = handle;
        on_idle_stack(Some("Estimating the time"), || {
            embassy_futures::block_on(crate::clock::estimate(&vol, &mut h))
        });
        textlog::attach(vol, handle, plan.raw);
        // PLT-116: the update's image file after an installation.
        let mut h = handle;
        on_idle_stack(Some("Firmware update file"), || {
            embassy_futures::block_on(crate::update::startup(&vol, &mut h))
        });
    }
    crate::media::set_card(vol.map(|v| (v, handle)));
    targets.set_rom(if crate::romdrive::busy() {
        None
    } else {
        plan.rom
    });
    // The page shows the images of this load only (WEB-104).
    crate::web::keep_images(plan.images.iter().fold(plan.off, |m, i| m | 1 << i.0));
    // Tapes and CD-ROMs without a free media slot stay shown (WEB-104e).
    let mut no_room = 0u16;
    for (id, lun, slot, config, target) in plan.images.iter() {
        let (id, lun, config, target) = (*id, *lun, *config, *target);
        if lun != 0 {
            on_idle_stack(Some("Serving a LUN"), || {
                serve_lun(targets, vol, handle, id, lun, slot, config, target)
            });
            continue;
        }
        let image = slot_crc(slot);
        targets.images[usize::from(id) & 7] = image;
        crate::web::note_image(id, slot);
        log_info!(
            "SCSI ID {}: {}, {:?}, {}-byte blocks",
            id,
            Text(&slot.path),
            slot.device_type,
            slot.block_size
        );
        crate::media::remember(id, slot);
        match config {
            UnitConfig::Disk(config) => {
                if config.prefetch_bytes == 0 {
                    log_info!("---- Read prefetch disabled");
                }
                let opened = on_idle_stack(Some("Opening a disk"), || {
                    embassy_futures::block_on(open_disk(vol.as_ref(), handle, slot))
                });
                if let Some((img, vhd)) = opened {
                    let mut config = config;
                    if let Some(v) = vhd {
                        apply_vhd(&mut config, &v);
                    }
                    let img = with_overlay(vol.as_ref(), handle, slot, img, &config);
                    // SAS-3a: the geometry the host set before.
                    let geometry = match (config.sasi, vol) {
                        (Some(_), Some(v)) => crate::media::load_geometry(v, handle, &slot.path),
                        _ => None,
                    };
                    targets.push_disk(target, config, img, geometry);
                }
            }
            UnitConfig::Printer => {
                let Some(vol) = vol else { continue };
                let dir = crate::printers::dir_char(id);
                on_idle_stack(Some("Preparing a printer"), || {
                    crate::printers::prepare(handle.0, &vol, dir)
                });
                // SAFETY: the targets run one command at a time in this task.
                let buf = unsafe { SharedBuffer::new() };
                let unit = spork_printer::Printer::new(
                    id,
                    crate::printers::CardSpool,
                    buf,
                    crate::printers::PrinterLog,
                );
                targets.push(target, Unit::Printer(unit));
            }
            UnitConfig::Network(_amiga) => {
                #[cfg(feature = "rp2350")]
                {
                    if !crate::netdev::register() {
                        log_warn!("---- Not served: only one network device is served (NET-55)");
                        continue;
                    }
                    // SAFETY: the targets run one command at a time in this task.
                    let buf = unsafe { SharedBuffer::new() };
                    let (link, delay, log) = (
                        crate::netdev::WifiLink::new(),
                        crate::ram_image::TimerDelay,
                        crate::netdev::NetLog,
                    );
                    let unit = if _amiga {
                        spork_net::NetDevice::Amiga(spork_net::AmigaNet::new(
                            id,
                            link,
                            buf,
                            delay,
                            log,
                            crate::firmware_id(),
                        ))
                    } else {
                        spork_net::NetDevice::Dayna(spork_net::DaynaPort::new(
                            id, link, buf, delay, log,
                        ))
                    };
                    targets.push(target, Unit::Net(unit));
                }
            }
            UnitConfig::Tape(_) | UnitConfig::Cd(_) => {
                if targets.media.full() {
                    log_warn!(
                        "---- Not served: not enough system RAM for another tape or CD-ROM; this board serves {} at a time",
                        crate::unit::MEDIA_SLOTS
                    );
                    crate::web::note_no_room(id, matches!(config, UnitConfig::Tape(_)));
                    no_room |= 1 << id;
                    continue;
                }
                let Some(vol) = vol else { continue };
                let opened = targets.media.fill(|out| match config {
                    UnitConfig::Tape(config) => on_idle_stack(Some("Opening a tape"), || {
                        crate::tapes::open(&vol, handle, slot, config, out)
                    }),
                    UnitConfig::Cd(config) => on_idle_stack(Some("Opening a CD"), || {
                        crate::cdroms::open(&vol, handle, slot, config, out)
                    }),
                    UnitConfig::Disk(_) | UnitConfig::Printer | UnitConfig::Network(_) => false,
                });
                if let Some(unit) = opened.and_then(Unit::of) {
                    targets.push(target, unit);
                }
            }
        }
    }
    // An image whose target did not come up is not open (WEB-104, WEB-165).
    crate::web::keep_images(
        targets
            .ids
            .iter()
            .fold(no_room | plan.off, |m, &id| m | 1 << id),
    );
    targets.switched = plan.switched;
    targets.switch_reset = plan.switch_reset;
    targets.assign_buttons(plan.eject, plan.disable_i2c);
    targets.map_luns();
    if ready {
        crate::led::loaded(plan.no_images);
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

/// The parts of the idle region [`plan`] works in: `spork.toml` in
/// `text`, `bluescsi.ini` in `ini`, and `work` ([`PLAN_WORK_BYTES`]) for
/// the settings and the discovery's result.
struct PlanArea<'a> {
    text: &'a mut [u8],
    ini: &'a [u8],
    work: &'a mut [u8],
}

/// Parses the settings, runs discovery on `vol` and decides the
/// configuration of each target into `out`. A `bluescsi.ini` is converted
/// into the text first (SCF-2, SCF-30). The settings and the discovery's
/// result are built in the area's work part, apart from the frame. Kept
/// out of line, so its frame exists only while it runs.
#[inline(never)]
fn plan(
    area: PlanArea<'_>,
    config: Config,
    vol: Option<Volume>,
    handle: SdHandle,
    card_ready: bool,
    out: &mut core::mem::MaybeUninit<Plan>,
) {
    let PlanArea { text, ini, work } = area;
    let len = match config {
        Config::Toml(len) => len,
        Config::Ini(len) => {
            let ini = Ini::new(&ini[..len]);
            match convert::convert(&ini, text, true, |n| log_info!("bluescsi.ini: {}", n)) {
                Ok(n) => {
                    log_info!("bluescsi.ini converted to spork.toml settings in RAM");
                    n
                }
                Err(_) => {
                    log_warn!(
                        "bluescsi.ini takes more than {} bytes converted, using defaults",
                        text.len()
                    );
                    0
                }
            }
        }
        Config::Defaults => 0,
    };
    let converted = matches!(config, Config::Ini(_));
    let mut reports = 0;
    let doc = Document::parse(&mut text[..len], |e| {
        report(converted, None, &mut reports, &Diagnostic::Syntax(e))
    });
    let (settings_at, work) =
        carve::<Settings<'_>>(work).expect("PLAN_WORK_BYTES holds the settings");
    let (found_at, _) = carve::<Discovery>(work).expect("PLAN_WORK_BYTES holds a discovery");
    // SAFETY: both places are aligned, inside the work area, apart from the
    // text and from each other, and initialized here; nothing else uses the
    // work area while `plan` runs.
    let (settings, found) = unsafe {
        settings_at.write(settings(&doc, converted, crate::BOARD));
        Discovery::init_at(found_at);
        (&*settings_at, &mut *found_at)
    };
    crate::convert::note_load(
        settings.system.card_mode,
        match config {
            Config::Toml(_) => crate::convert::Source::Toml,
            Config::Ini(_) => crate::convert::Source::Ini,
            Config::Defaults => crate::convert::Source::Defaults,
        },
    );
    let file = match config {
        Config::Toml(_) => Some("spork.toml"),
        Config::Ini(_) => Some("bluescsi.ini"),
        Config::Defaults => None,
    };
    crate::bcf::set_card(file.map(|file| crate::bcf::CardInfo {
        file,
        lines: CardLines::from_doc(&doc),
        wifi: CardWifi::from_doc(&doc, crate::HW),
    }));
    if !crate::bcf::board().has_wifi() && !settings.system.wifi_ssid.is_empty() {
        log_info!(
            "WiFi settings taken from the SD card; store them on the board with :wifi-from-card"
        );
    }
    let system = &settings.system;
    // PLT-040a: the card's grade is named, the board's applies.
    crate::speed::check_card(system.speed_grade);
    let vms = (0..crate::BOARD.ids)
        .filter(|&id| {
            settings.devices[usize::from(id)]
                .quirks
                .contains(Quirk::Inquiry254)
        })
        .fold(0u16, |m, id| m | 1 << id);
    let as400 = (0..crate::BOARD.ids)
        .filter(|&id| {
            settings.devices[usize::from(id)]
                .quirks
                .contains(Quirk::As400)
        })
        .fold(0u16, |m, id| m | 1 << id);
    let hw = Hardware {
        wide: false,
        ids: crate::BOARD.ids,
        // NET-1: network devices on modules with a WiFi chip.
        wifi: crate::wifi::MODULE.load(core::sync::atomic::Ordering::Relaxed),
    };
    let mut core = [CoreQuirks::default(); 16];
    for (c, d) in core.iter_mut().zip(&settings.devices) {
        *c = core_quirks(d.quirks);
        // SAS-2: a SASI personality brings its status and sense formats.
        if let Some(sasi) = d.preset.and_then(DevicePreset::sasi) {
            *c = spork_disk::sasi::core_quirks(sasi, *c);
        }
    }
    // SAS-1a: the X68000-SASI preset selects SASI target mode for every ID
    // (SAS-6), a SASI device preset for its own (SAS-8).
    let sasi = if system.preset == Some(SystemPreset::X68000Sasi) {
        u16::MAX
    } else {
        (0..crate::BOARD.ids)
            .filter(|&id| {
                settings.devices[usize::from(id)]
                    .preset
                    .and_then(DevicePreset::sasi)
                    .is_some()
            })
            .fold(0u16, |m, id| m | 1 << id)
    };
    // PLT-083b, DSK-80: the LED's mode and each ID's eject pattern.
    crate::led::configure(system.invert_status_led, system.disable_status_led);
    for (id, d) in settings.devices.iter().enumerate() {
        crate::led::set_eject(id, d.eject_blink_times, d.eject_blink_period_ms);
    }
    // DSK-120: the IDs with an image switch, on a board with its input.
    let ids_with = |f: &dyn Fn(&spork_config::settings::DeviceSettings<'_>) -> bool| {
        (0..8u8)
            .filter(|&id| f(&settings.devices[usize::from(id)]))
            .fold(0u8, |m, id| m | 1 << id)
    };
    let mut switched = (0..8u8)
        .filter(|&id| settings.switch_pair(id).is_some())
        .fold(0u8, |m, id| m | 1 << id);
    if switched != 0 {
        match crate::buttons::image_switch() {
            Some(closed) => log_info!("Image switch {}", if closed { "closed" } else { "open" }),
            None => {
                log_warn!("This board has no input for an image switch; switch-image is not used");
                switched = 0;
            }
        }
    }
    crate::media::set_switched(switched);
    let plan = out.write(Plan {
        scsi2: system.enable_scsi2,
        bus: BusQuirks::of(system),
        core,
        vms,
        as400,
        sasi,
        debug: (system.debug, system.debug_log_mask),
        map_luns: system.map_luns_to_ids,
        raw: false,
        no_images: false,
        ram: None,
        images: heapless::Vec::new(),
        rom: None,
        rom_program: None,
        off: 0,
        eject: core::array::from_fn(|id| settings.devices[id].eject_button),
        disable_i2c: system.disable_i2c,
        switched,
        switch_reset: ids_with(&|d| d.switch_on_reset) & switched,
    });
    let board = crate::bcf::board();
    if let Some(ram) = board.ramdisk(crate::HW) {
        let device = &settings.devices[usize::from(ram.id)];
        let t = if ram.removable {
            DeviceType::Removable
        } else {
            DeviceType::Fixed
        };
        let config = DiskConfig::from_settings(
            system,
            device,
            t,
            ram.block_size,
            identity(device, t, device.profile(), crate::PLATFORM, b"RAMDISK"),
            crate::firmware_id(),
        );
        plan.ram = Some((ram, config, target_config(ram.id, settings)));
    }
    let passthrough = board.passthrough(crate::HW);
    let ram_id = plan.ram.as_ref().map(|r| r.0.id);
    // INI-001, INI-002: initiator mode configures no targets and no RAW
    // fallback; the imaging loop takes the bus instead of the targets.
    let initiator = system.initiator.mode && crate::initiator::request(settings);
    crate::cardreader::note_settings(system);
    START_DELAYS[0].store(
        system.init_pre_delay_ms,
        core::sync::atomic::Ordering::Relaxed,
    );
    START_DELAYS[1].store(
        system.init_post_delay_ms,
        core::sync::atomic::Ordering::Relaxed,
    );
    USE_FAT_ALLOC_SIZE.store(
        system.use_fat_alloc_size,
        core::sync::atomic::Ordering::Relaxed,
    );
    match vol.filter(|_| !initiator) {
        Some(vol) => {
            let opts = discovery::Options {
                initiator: false,
                ramdisk: ram_id,
                passthrough: passthrough.enabled.then_some(passthrough.id),
                volume: Some((vol.partition().start, vol.partition().sectors)),
                switch_closed: crate::buttons::image_switch() == Some(true),
            };
            if discover(found, vol, handle, settings, hw, opts) {
                log_not_presented(settings, config);
                plan.no_images = true;
            }
        }
        // A card without a usable file system is presented whole with
        // passthrough on (BCF-47, PLT-055).
        None if card_ready && !initiator => {
            if !passthrough.enabled {
                log_info!(
                    "SD card without filesystem, SD card passthrough is off (board configuration: passthrough.enabled)"
                );
            } else if ram_id == Some(passthrough.id) {
                log_event(&Event::PassthroughOnRamDisk(passthrough.id));
            } else {
                log_info!("SD card without filesystem, presenting the whole card (passthrough)");
                found.slots[usize::from(passthrough.id)] = Some(discovery::raw_fallback());
            }
        }
        None => {}
    }
    // IDs the card's images take, for the ROM drive (DSK-45).
    let taken = found
        .slots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.as_ref().is_some_and(|s| !s.rom))
        .fold(0u16, |m, (id, _)| m | 1 << id);
    let mut rom_table = None;
    plan.raw = found.slots.iter().flatten().any(|slot| {
        // A sector range lies clear of the file system (SCF-95), so
        // the card's files stay writable beside it.
        slot.source == Source::RawFallback
            || (slot.path.starts_with(b"RAW:") && slot.source != Source::SectorRange)
    });
    crate::convert::note_sector_format(
        found
            .slots
            .iter()
            .flatten()
            .any(|slot| slot.source == Source::SectorRange),
    );
    // The image lists stay for moving to the next image on eject
    // (CFG-095).
    let lists = crate::media::lists();
    lists.clear();
    for (id, slot) in found.slots.iter().enumerate() {
        if let Some(slot) = slot
            && matches!(slot.source, Source::List(_))
            && !lists.record(settings, id as u8)
        {
            log_warn!(
                "SCSI ID {}: the image list is longer than the {} bytes kept, eject keeps the image",
                id,
                discovery::LIST_BYTES
            );
        }
    }
    for (id, slot) in found
        .slots
        .iter_mut()
        .enumerate()
        .take(usize::from(crate::BOARD.ids))
    {
        let Some(slot) = slot.take() else { continue };
        let id = id as u8;
        // SCF-15: the ID stays off the bus; discovery kept its image so
        // that no other image takes the ID.
        if !settings.devices[usize::from(id)].enabled {
            log_info!("SCSI ID {}: off the bus (enabled = false)", id);
            crate::web::note_off(id, &slot);
            plan.off |= 1 << id;
            continue;
        }
        if slot.rom {
            if slot.path.as_slice() == b"ROM:" {
                rom_table = Some((id, slot.device_type, slot.block_size));
            } else if plan.rom_program.is_none() {
                let header = Header {
                    id: i32::from(id),
                    size: 0,
                    block_size: slot.block_size,
                    device_type: slot.device_type,
                };
                plan.rom_program = Some((slot.path.clone(), header));
            }
            continue;
        }
        let device = &settings.devices[usize::from(id)];
        let name = slot.path.rsplit(|&b| b == b'/').next().unwrap_or(&[]);
        log_info!("SCSI ID {}: quirks {}", id, device.quirks);
        let ident = identity(
            device,
            slot.device_type,
            device.profile(),
            crate::PLATFORM,
            name,
        );
        let target = target_config(id, settings);
        if slot.device_type == DeviceType::Tape {
            let mut config = TapeConfig::from_settings(
                id,
                system,
                device,
                slot.block_size,
                ident,
                crate::firmware_id(),
            );
            if device.preset == Some(DevicePreset::Tdc3820) {
                config = config.tdc3820(device.tape_density, BUILD_DATE);
            }
            let _ = plan
                .images
                .push((id, 0, slot, UnitConfig::Tape(config), target));
            continue;
        }
        if slot.device_type == DeviceType::Optical {
            // CD audio plays where the build has an output (CDR-41).
            #[cfg(feature = "rp2350")]
            let audio = {
                crate::audio::set_max_volume(system.max_volume);
                crate::audio::present()
            };
            #[cfg(feature = "rp2040")]
            let audio = false;
            let config = CdConfig::from_settings(
                system,
                device,
                slot.block_size,
                ident,
                crate::firmware_id(),
                audio,
            );
            let _ = plan
                .images
                .push((id, 0, slot, UnitConfig::Cd(config), target));
            continue;
        }
        if slot.device_type == DeviceType::Printer {
            let _ = plan.images.push((id, 0, slot, UnitConfig::Printer, target));
            continue;
        }
        if matches!(
            slot.device_type,
            DeviceType::Network | DeviceType::AmigaNetwork
        ) {
            if cfg!(feature = "rp2040") {
                // NET-54: the receive queue does not fit beside WiFi.
                log_info!(
                    "SCSI ID {}: {} is a network device; network devices need a Pico 2 W",
                    id,
                    Text(&slot.path)
                );
                continue;
            }
            let amiga = slot.device_type == DeviceType::AmigaNetwork;
            let _ = plan
                .images
                .push((id, 0, slot, UnitConfig::Network(amiga), target));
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
            crate::firmware_id(),
        );
        let _ = plan
            .images
            .push((id, 0, slot, UnitConfig::Disk(config), target));
    }
    crate::romdrive::note_table(rom_table);
    if plan.rom_program.is_none() {
        let card = vol.is_some() || card_ready;
        plan.rom = rom_plan(settings, taken, ram_id, rom_table, card);
    }
    plan_luns(plan, found, settings);
}

/// SCF-71: the LUNs 1 to 7 of discovery, beside their ID's LUN 0 and in
/// the target slots the IDs, the RAM disk and the ROM drive leave.
#[inline(never)]
fn plan_luns(plan: &mut Plan, found: &mut Discovery, settings: &Settings<'_>) {
    let system = &settings.system;
    for l in found.luns.iter_mut() {
        let Some(l) = l.take() else { continue };
        let not_served = |reason: discovery::LunReason| {
            log_event(&Event::LunNotServed {
                id: l.id,
                lun: l.lun,
                reason,
            })
        };
        if !plan
            .images
            .iter()
            .any(|e| e.0 == l.id && e.1 == 0 && matches!(e.3, UnitConfig::Disk(_)))
        {
            // The ID's LUN 0 is off, not a disk or not served.
            if plan.off & 1 << l.id == 0 {
                not_served(discovery::LunReason::NoLunZero);
            }
            continue;
        }
        let used =
            plan.images.len() + usize::from(plan.ram.is_some()) + usize::from(plan.rom.is_some());
        if used >= 8 {
            not_served(discovery::LunReason::Slots);
            continue;
        }
        let device = settings
            .lun(l.id, l.lun)
            .unwrap_or(&settings.devices[usize::from(l.id)]);
        let name = l.slot.path.rsplit(|&b| b == b'/').next().unwrap_or(&[]);
        let ident = identity(
            device,
            l.slot.device_type,
            device.profile(),
            crate::PLATFORM,
            name,
        );
        let config = DiskConfig::from_settings(
            system,
            device,
            l.slot.device_type,
            l.slot.block_size,
            ident,
            crate::firmware_id(),
        );
        let target = target_config(l.id, settings);
        let _ = plan
            .images
            .push((l.id, l.lun, l.slot, UnitConfig::Disk(config), target));
    }
}

/// The image of a LUN with its overlay and stored geometry; `config`
/// takes the VHD's identity. Out of line: the image passes through its
/// frame, not the caller's.
#[inline(never)]
fn open_lun(
    vol: Option<Volume>,
    handle: SdHandle,
    slot: &Slot,
    config: &mut DiskConfig,
) -> Option<(Image, Option<spork_disk::HostGeometry>)> {
    // On the idle stack already (`serve_lun`'s caller).
    if let Some(v) = vol.as_ref().filter(|_| config.overlay) {
        crate::overlays::prepare(v, handle, slot, config.kiosk);
    }
    let (img, vhd) = embassy_futures::block_on(open_disk(vol.as_ref(), handle, slot))?;
    if let Some(v) = vhd {
        apply_vhd(config, &v);
    }
    let img = match vol.as_ref() {
        Some(v) if config.overlay => crate::overlays::attach(v, handle, slot, img, config),
        _ => img,
    };
    let geometry = match (config.sasi, vol) {
        (Some(_), Some(v)) => crate::media::load_geometry(v, handle, &slot.path),
        _ => None,
    };
    Some((img, geometry))
}

/// Opens the image of LUN `lun` (1 to 7) of `id` and adds its target
/// (SCF-71). Synchronous and out of line, on the idle stack, so its state
/// is not part of the load's future.
#[allow(
    clippy::too_many_arguments,
    reason = "one call site, all inputs are distinct"
)]
#[inline(never)]
fn serve_lun(
    targets: &mut Targets,
    vol: Option<Volume>,
    handle: SdHandle,
    id: u8,
    lun: u8,
    slot: &Slot,
    config: UnitConfig,
    target: TargetConfig,
) {
    let UnitConfig::Disk(mut config) = config else {
        return;
    };
    log_info!(
        "SCSI ID {} LUN {}: {}, {:?}, {}-byte blocks",
        id,
        lun,
        Text(&slot.path),
        slot.device_type,
        slot.block_size
    );
    let Some((img, geometry)) = open_lun(vol, handle, slot, &mut config) else {
        return;
    };
    crate::media::remember_lun(id, lun, slot);
    if !targets.push_lun_disk(target, lun, config, img, geometry) {
        log_event(&Event::LunNotServed {
            id,
            lun,
            reason: discovery::LunReason::Slots,
        });
    }
}

/// Where and how the programmed ROM drive is served (CFG-060 step 3,
/// DSK-45, DSK-46): at the ID of a device table naming `ROM:` with its
/// type and block size, else, in compatible mode or without a card, at
/// `ROMDriveSCSIID` or the stored ID when that is free.
fn rom_plan(
    settings: &Settings<'_>,
    taken: u16,
    ram_id: Option<u8>,
    table: Option<(u8, DeviceType, u32)>,
    card: bool,
) -> Option<(u8, DiskConfig, TargetConfig)> {
    let system = &settings.system;
    let Some(h) = crate::romdrive::content() else {
        if let Some((id, ..)) = table {
            log_info!("SCSI ID {}: ROM: names the ROM drive, which is empty", id);
        }
        return None;
    };
    let native = system.card_mode.is_native() && card;
    let (id, t, block_size) = match table {
        Some(_) if system.disable_rom_drive => {
            log_info!("ROM drive off (DisableROMDrive)");
            return None;
        }
        Some(t) => t,
        None if native => return None,
        None => {
            let in_use = |id: u8| taken & 1 << id != 0 || ram_id == Some(id);
            match rom_drive::activation(
                &h,
                crate::BOARD.ids,
                system.rom_drive_scsi_id,
                system.disable_rom_drive,
                in_use,
            ) {
                Activation::Active(id) => (id, h.device_type, h.block_size),
                Activation::Disabled => {
                    log_info!("ROM drive off (DisableROMDrive)");
                    return None;
                }
                Activation::NoId => {
                    log_info!("ROM drive not activated: no SCSI ID; set ROMDriveSCSIID");
                    return None;
                }
                Activation::InUse(id) => {
                    log_info!("ROM drive not activated: SCSI ID {} is already in use", id);
                    return None;
                }
            }
        }
    };
    if !rom_drive::servable(t) {
        log_info!("SCSI ID {}: a {:?} device cannot be the ROM drive", id, t);
        return None;
    }
    if !card {
        log_info!("Enabled ROM drive without SD card");
    }
    let device = &settings.devices[usize::from(id)];
    let config = DiskConfig::from_settings(
        system,
        device,
        t,
        block_size,
        identity(device, t, device.profile(), crate::PLATFORM, b"ROMDRIVE"),
        crate::firmware_id(),
    );
    Some((id, config, target_config(id, settings)))
}

/// Bytes of `spork.toml` read (SCF-5).
const CONFIG_BYTES: usize = 16 * 1024;
/// Bytes of `bluescsi.ini` read (CFG-006).
const INI_BYTES: usize = 4096;
/// Bytes after the configuration texts that hold the settings and the
/// discovery's result while [`plan`] runs, apart from its frame.
const PLAN_WORK_BYTES: usize = 12 * 1024;
const _: () = assert!(
    core::mem::size_of::<Settings<'_>>() + core::mem::size_of::<Discovery>() + 16
        <= PLAN_WORK_BYTES
);

/// Where the settings come from (SCF-2).
#[derive(Clone, Copy)]
enum Config {
    /// `spork.toml`, this many bytes.
    Toml(usize),
    /// `bluescsi.ini`, this many bytes, converted in RAM (SCF-30).
    Ini(usize),
    /// Built-in defaults (CFG-002).
    Defaults,
}

/// Reads the configuration (SCF-2): `spork.toml` into `toml`, else
/// `bluescsi.ini` into `ini`. Neither file is ever written (SCF-3).
async fn read_config(vol: &Volume, mut card: SdHandle, toml: &mut [u8], ini: &mut [u8]) -> Config {
    if let Some(read) = read_file(vol, card, b"spork.toml", toml).await {
        if vol
            .open_file::<_, 8>(&mut card, b"bluescsi.ini")
            .await
            .is_ok()
        {
            log_info!("bluescsi.ini ignored, spork.toml is used");
        }
        return read.map_or(Config::Defaults, Config::Toml);
    }
    if let Some(read) = read_file(vol, card, b"bluescsi.ini", ini).await {
        return read.map_or(Config::Defaults, Config::Ini);
    }
    log_info!("bluescsi.ini not found, using defaults");
    for name in [&b"bluescsi.ini.txt"[..], b"bluescsi.ini.rtf"] {
        if vol.open_file::<_, 8>(&mut card, name).await.is_ok() {
            log_warn!(
                "Found {}: the configuration file needs the name bluescsi.ini",
                Text(name)
            );
        }
    }
    Config::Defaults
}

/// Reads file `name` from the root into `buf`: `None` when it is missing,
/// `Some(None)` when reading fails, else the bytes read.
async fn read_file(
    vol: &Volume,
    mut card: SdHandle,
    name: &[u8],
    buf: &mut [u8],
) -> Option<Option<usize>> {
    let file = vol.open_file::<_, 8>(&mut card, name).await.ok()?;
    let len = (file.size() as usize).min(buf.len());
    if len < file.size() as usize {
        log_warn!(
            "{} is longer than {} bytes; reading the start",
            Text(name),
            buf.len()
        );
    }
    if let Err(e) = file.read(&mut card, 0, &mut buf[..len]).await {
        log_warn!("Reading {} failed: {:?}, using defaults", Text(name), e);
        return Some(None);
    }
    log_info!("Read {} bytes of {}", len, Text(name));
    Some(Some(len))
}

/// Most configuration messages logged per load.
const MAX_REPORTS: u32 = 32;

/// Configuration problems of the last load, for the status page (SCF-10,
/// WEB-80).
static CONFIG_MESSAGES: portable_atomic::AtomicU32 = portable_atomic::AtomicU32::new(0);

/// Logs a configuration message (SCF-10) and counts it when it reports a
/// problem. For a converted `bluescsi.ini` the message names the original
/// line, which conversion keeps as a comment in `text`.
#[inline(never)]
fn report(converted: bool, text: Option<&[u8]>, count: &mut u32, d: &Diagnostic<'_>) {
    *count += 1;
    if d.is_problem() {
        CONFIG_MESSAGES.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }
    if *count > MAX_REPORTS {
        if *count == MAX_REPORTS + 1 {
            log_info!("Further configuration messages left out");
        }
        return;
    }
    if !converted {
        log_info!("spork.toml: {}", d);
        return;
    }
    let origin = text.zip(d.line()).and_then(|(t, l)| convert::origin(t, l));
    match origin {
        Some(line) => log_info!("bluescsi.ini: {}: {}", Text(line), d.without_line()),
        None => log_info!("bluescsi.ini: {}", d.without_line()),
    }
}

/// Settings from the configuration document, with its messages logged
/// (SCF-14). `converted`: the document is a converted `bluescsi.ini`.
#[inline(never)]
pub fn settings<'a>(doc: &Document<'a>, converted: bool, board: Board) -> Settings<'a> {
    let text = doc.text();
    let mut count = 0;
    Settings::from_toml_with(doc, board, crate::bcf::board(), crate::HW, |d| {
        report(converted, Some(text), &mut count, &d)
    })
}

/// Runs image discovery on the card into `found` (CFG-060); `true` when
/// the card is not presented for lack of images (CFG-110).
#[inline(never)]
pub fn discover(
    found: &mut Discovery,
    vol: Volume,
    card: SdHandle,
    settings: &Settings<'_>,
    hw: Hardware,
    opts: discovery::Options,
) -> bool {
    let mut fs = CardFs::new(card, vol).with_hooks(crate::romdrive::ClearHooks);
    let mut no_images = false;
    discovery::discover_in(found, &mut fs, settings, hw, opts, |e| {
        no_images |= e == Event::NoImages;
        log_event(&e)
    });
    no_images
}

/// The card is not presented (CFG-110): what discovery looked for.
#[inline(never)]
fn log_not_presented(settings: &Settings<'_>, config: Config) {
    log_info!("No images found on the SD card, the card is not presented on the SCSI bus");
    log_info!(
        "-- Looked for image names HD, CD, RE, MO, TP, FD, ZP with IDs 0 to {} in:",
        crate::BOARD.ids - 1
    );
    for dir in settings.system.dirs.iter().flatten() {
        log_info!("--   {}", Text(dir));
    }
    log_info!(
        "-- and in the image directories HD0 to ZP{}",
        crate::BOARD.ids - 1
    );
    log_info!(
        "-- Configuration: {}",
        match config {
            Config::Toml(_) => "spork.toml",
            Config::Ini(_) => "bluescsi.ini",
            Config::Defaults => "no configuration file",
        }
    );
    log_info!("SD card passthrough is off (board configuration: passthrough.enabled)");
}

#[inline(never)]
fn log_event(e: &Event<'_>) {
    match e {
        Event::IdInUse { path, id } => log_info!(
            "-- Ignoring {}, SCSI ID {} is already in use!",
            Text(path),
            id
        ),
        Event::RawFallback => log_info!("No images found, enabling RAW fallback partition"),
        Event::SectorRange { id, first, last } => log_info!(
            "SCSI ID {}: card sectors {} to {} (SectorSDBegin, SectorSDEnd)",
            id,
            first,
            last
        ),
        Event::SectorRangeRefused {
            id,
            first,
            last,
            overlaps,
        } => log_warn!(
            "SCSI ID {}: card sectors {} to {} not presented: {}",
            id,
            first,
            last,
            if *overlaps {
                "the range overlaps the card's file system"
            } else {
                "the range ends before it begins"
            }
        ),
        Event::NoImages => {}
        Event::RamDiskId { path, id } => log_info!(
            "SCSI ID {}: {} skipped, the RAM disk has this ID",
            id,
            Text(path)
        ),
        Event::PassthroughOnRamDisk(id) => log_info!(
            "SD card passthrough at SCSI ID {} is not presented, the RAM disk has this ID",
            id
        ),
        Event::CouldNotOpenDir(d) => log_info!("Could not open directory: {}", Text(d)),
        Event::Empty(n) => log_info!("---- Error: image file {} is empty", Text(n)),
        Event::LunNotSupported { name, lun } => {
            log_info!("-- LUN {} in {} is not supported", lun, Text(name))
        }
        Event::LunFromName { name, lun } => {
            log_info!("{}: LUN {} (the name's LUN digit)", Text(name), lun)
        }
        Event::LunNotServed { id, lun, reason } => log_info!(
            "SCSI ID {} LUN {} configured, not served: {}",
            id,
            lun,
            reason.text()
        ),
        Event::Compressed(n) => log_info!("-- Ignoring compressed file {}", Text(n)),
        Event::NetworkUnsupported(n) => log_info!(
            "-- Ignoring {}, networking is not supported on this hardware",
            Text(n)
        ),
        Event::VhdRejected(n) => log_info!(
            "-- Ignoring {}: a .vhd is used only as a fixed disk with 512-byte blocks",
            Text(n)
        ),
        Event::IdAssigned { path, id } => {
            log_info!("-- {} has no ID in its name, using ID {}", Text(path), id)
        }
        Event::CreateFailed { name, error } => match error {
            Some(e) => log_info!("-- {}: no image created: {:?}", Text(name), e),
            None => log_info!("-- {}: no image created", Text(name)),
        },
        Event::ImageDirectory { id, dir } => {
            log_info!("SCSI{} using image directory '{}'", id, Text(dir))
        }
        Event::ImageDirectoryAlreadyFound(d) => log_info!(
            "-- Already found an image directory, skipping '{}'",
            Text(d)
        ),
        Event::ImageDirectoryEmpty(d) => log_info!("Image directory '{}' was empty", Text(d)),
        Event::HiddenSkipped(n) => log_info!("-- Skipping hidden entry {}", Text(n)),
        Event::PathTooLong(n) => log_info!(
            "-- Ignoring {}, the path is longer than {} characters",
            Text(n),
            discovery::PATH_MAX
        ),
    }
}

/// The footer's geometry, unless `SectorsPerTrack` and `HeadsPerCylinder`
/// set one (DSK-38), and its serial number (DSK-39).
fn apply_vhd(config: &mut DiskConfig, v: &Vhd) {
    if config.geometry.is_none() {
        config.geometry = v.geometry().map(|(heads, sectors)| Geometry {
            heads: heads.into(),
            sectors_per_track: sectors.into(),
        });
    }
    config.identity.serial = Some(v.serial);
}

/// `img` with its overlay when `config` asks for one (DSK-100), on the
/// idle stack.
pub fn with_overlay(
    vol: Option<&Volume>,
    handle: SdHandle,
    slot: &Slot,
    img: Image,
    config: &DiskConfig,
) -> Image {
    match vol {
        Some(v) if config.overlay => on_idle_stack(Some("Opening an overlay"), || {
            crate::overlays::prepare(v, handle, slot, config.kiosk);
            crate::overlays::attach(v, handle, slot, img, config)
        }),
        _ => img,
    }
}

/// Whether `path` names a VHD (DSK-35).
fn is_vhd(path: &[u8]) -> bool {
    path.len() >= 4 && path[path.len() - 4..].eq_ignore_ascii_case(b".vhd")
}

/// Opens the image of `slot`.
pub async fn open(vol: Option<&Volume>, card: SdHandle, slot: &Slot) -> Option<Image> {
    open_disk(vol, card, slot).await.map(|(img, _)| img)
}

/// Opens the image of `slot`; a `.vhd` file is checked from its footer and
/// served as its data area (DSK-35 to DSK-37).
pub async fn open_disk(
    vol: Option<&Volume>,
    card: SdHandle,
    slot: &Slot,
) -> Option<(Image, Option<Vhd>)> {
    let img = open_any(vol, card, slot).await?;
    let Image::File(store) = img else {
        return Some((img, None));
    };
    if !is_vhd(&slot.path) {
        return Some((Image::File(store), None));
    }
    if !vhd::accepted_for(slot.device_type, slot.block_size) {
        log_warn!(
            "---- VHD rejected: {:?} with {}-byte blocks, a VHD is a fixed disk with 512-byte blocks",
            slot.device_type,
            slot.block_size
        );
        return None;
    }
    let mut store = store;
    let size = store.size();
    let mut footer = [0u8; vhd::FOOTER_LEN];
    let checked = if size < vhd::FOOTER_LEN as u64 {
        vhd::parse_footer(&footer, size)
    } else if let Err(e) = store.read(size - vhd::FOOTER_LEN as u64, &mut footer).await {
        log_warn!("---- VHD rejected: the footer cannot be read: {:?}", e);
        return None;
    } else {
        vhd::parse_footer(&footer, size)
    };
    match checked {
        Ok(Some(v)) if v.dynamic.is_some() => open_dynamic(store, v),
        Ok(Some(v)) => {
            log_info!(
                "---- Fixed VHD, {} blocks of 512 bytes, serial {}",
                v.blocks(),
                Text(&v.serial)
            );
            Some((Image::File(store.with_size(v.size)), Some(v)))
        }
        // Raw data under the `.vhd` name (DSK-36a).
        Ok(None) => {
            log_info!("---- No VHD footer, served as a raw image");
            Some((Image::File(store), None))
        }
        Err(e) => {
            log_warn!("---- VHD rejected: {:?}", e);
            None
        }
    }
}

/// A dynamic VHD (DSK-36b): read through its block table, write-protected
/// while the firmware has no overlays (DSK-100).
/// Synchronous and out of line: the header read's state is on the stack
/// only during this call, not part of the load's future.
#[inline(never)]
fn open_dynamic(mut store: FileStore<SdHandle, EXTENTS>, v: Vhd) -> Option<(Image, Option<Vhd>)> {
    let h = embassy_futures::block_on(spork_disk::vhd::DynamicHeader::read(&mut store, &v));
    match h {
        Ok(h) => {
            let d = spork_disk::vhd::DynamicVhd::new(store, &v, h);
            log_info!(
                "---- Dynamic VHD, {} blocks of 512 bytes, serial {}",
                v.blocks(),
                Text(&v.serial)
            );
            log_info!("---- Dynamic VHD: read-only unless the ID has an overlay");
            Some((Image::Vhd(d), Some(v)))
        }
        Err(e) => {
            log_warn!("---- VHD rejected: {:?}", e);
            None
        }
    }
}

async fn open_any(vol: Option<&Volume>, mut card: SdHandle, slot: &Slot) -> Option<Image> {
    if slot.source == Source::RawFallback || slot.path.starts_with(b"RAW:") {
        let (first, last) = discovery::parse_raw(&slot.path).unwrap_or((0, card.sectors() - 1));
        let store = RawStore::new(card, first, last);
        let (first, sectors) = store.range();
        log_info!(
            "---- Raw sectors {} to {}{}",
            first,
            (first + sectors).saturating_sub(1),
            if store.clamped() {
                " (clamped to the card)"
            } else {
                ""
            }
        );
        // `[passthrough] read-only` protects the whole-card disk (BCF-21).
        let read_only = slot.source == Source::RawFallback
            && crate::bcf::board().passthrough(crate::HW).read_only;
        return Some(Image::Raw(store, read_only));
    }
    let vol = vol?;
    match vol.open_file::<_, EXTENTS>(&mut card, &slot.path).await {
        Ok(mut file) => {
            // DSK-25: a contiguous disk image reports the size the FAT
            // allocated; a VHD keeps its footer at the file's end.
            if USE_FAT_ALLOC_SIZE.load(core::sync::atomic::Ordering::Relaxed)
                && is_disk(slot.device_type)
                && !is_vhd(&slot.path)
                && let before = file.size()
                && let Some(size) = file.extend_to_allocation(u64::from(vol.cluster_sectors()))
                && size > before
            {
                log_info!(
                    "---- Size from the FAT allocation: {} bytes, the file holds {}",
                    size,
                    before
                );
            }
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
