//! Tape targets: opening a tape on the card, the disks COPY reaches, the
//! calls from [`Unit`] into the tape personality, and the log lines of its
//! events. The module runs
//! from the flash with the tape personality (`memory/rp2350.x`); the
//! calls are kept out of line so their code stays here.
//!
//! [`Unit`]: crate::unit::Unit

use scsi_core::Sense;
use scsi_core::inquiry::StandardInquiry;
use scsi_target::mode::{ModeParameters, ModeSelect};
use scsi_target::{Context, HostMode, LogicalUnit, SENSE_DATA_MAX, Target};
use spork_config::discovery::Slot;
use spork_disk::{ImageStore, StoreError};
use spork_fs::{CardTape, Volume};
use spork_log::Text;
use spork_tape::{CopyDisk, CopyPeers, Extension, Format, Tape, TapeConfig, TapeFolder};

use crate::ram_image::TimerDelay;
use crate::storage::{SdHandle, SharedBuffer};
use crate::textlog::{log_info, log_warn};
use crate::unit::{DiskUnit, TapeFiles, TapeUnit, Unit};

/// The disk targets of this device by SCSI ID, for COPY between a disk and
/// a tape (TAP-83). [`set_disks`] renews the table whenever the targets
/// change.
#[derive(Clone, Copy)]
struct Disks {
    ids: [u8; 8],
    units: [*mut DiskUnit; 8],
    len: usize,
}

static mut DISKS: Disks = Disks {
    ids: [0; 8],
    units: [core::ptr::null_mut(); 8],
    len: 0,
};

/// Lists the disk units of `targets` for COPY.
pub fn set_disks(targets: &mut [Target<Unit>]) {
    let mut d = Disks {
        ids: [0; 8],
        units: [core::ptr::null_mut(); 8],
        len: 0,
    };
    for t in targets.iter_mut().take(d.ids.len()) {
        let id = t.id();
        if let Unit::Disk(u) = t.unit_mut() {
            d.ids[d.len] = id;
            d.units[d.len] = u;
            d.len += 1;
        }
    }
    // SAFETY: the targets task is the only user of the table, and no
    // command runs while the targets change.
    unsafe { DISKS = d };
}

/// The disk targets as COPY peers of a tape (TAP-83 to TAP-86).
pub struct DiskPeers;

impl DiskPeers {
    fn unit(id: u8) -> Option<&'static mut DiskUnit> {
        // SAFETY: the table lists disk units of live targets (see
        // `set_disks`). A COPY runs in the tape's command, while no other
        // target runs one, so the disk unit has no other user meanwhile.
        let d = unsafe { (&raw const DISKS).read() };
        let i = d.ids[..d.len].iter().position(|&x| x == id)?;
        // SAFETY: see above.
        Some(unsafe { &mut *d.units[i] })
    }
}

impl CopyPeers for DiskPeers {
    fn disk(&mut self, id: u8) -> Option<CopyDisk> {
        let u = Self::unit(id)?;
        let read_only = u.image()?.read_only();
        Some(CopyDisk {
            block_size: u.block_size(),
            blocks: u.capacity(),
            read_only,
        })
    }

    async fn read(&mut self, id: u8, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        let image = Self::unit(id).and_then(|u| u.image_mut());
        image.ok_or(StoreError::Read)?.read(offset, buf).await
    }

    async fn write(&mut self, id: u8, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        let image = Self::unit(id).and_then(|u| u.image_mut());
        image.ok_or(StoreError::Write)?.write(offset, data).await
    }

    /// Flushes the disk image; the disks keep no read cache.
    async fn finish_write(&mut self, id: u8) -> Result<(), StoreError> {
        let image = Self::unit(id).and_then(|u| u.image_mut());
        image.ok_or(StoreError::Write)?.flush().await
    }
}

/// Opens the tape of `slot`, a single image file or a folder tape, and
/// loads it into a new tape unit in `out` (TAP-4, TAP-10, TAP-30,
/// TAP-40). Runs to completion in place, so the large futures of opening
/// a tape stay on the stack it runs on.
pub fn open(
    vol: &Volume,
    mut card: SdHandle,
    slot: &Slot,
    config: TapeConfig,
    out: &mut Option<TapeUnit>,
) -> bool {
    use embassy_futures::block_on;
    let entry = match block_on(vol.lookup(&mut card, &slot.path)) {
        Ok(Some(e)) => e,
        Ok(None) | Err(_) => {
            log_warn!("---- Could not open {}", Text(&slot.path));
            return false;
        }
    };
    let files: TapeFiles = if entry.attributes.is_dir() {
        match block_on(CardTape::folder(vol, card, &slot.path)) {
            Ok(f) => f,
            Err(e) => {
                log_warn!(
                    "---- Could not read folder tape {}: {:?}",
                    Text(&slot.path),
                    e
                );
                return false;
            }
        }
    } else {
        CardTape::single(vol, card, entry)
    };
    let folder = files.is_folder();
    let name = slot.path.rsplit(|&b| b == b'/').next().unwrap_or(&[]);
    // SAFETY: the targets run one command at a time in this task.
    let buf = unsafe { SharedBuffer::new() };
    let tape = out.insert(Tape::with_buffer(config, DiskPeers, TimerDelay, buf));
    if block_on(tape.insert(files, Extension::of(name))).is_err() {
        log_warn!("---- Could not load the tape {}", Text(&slot.path));
        return false;
    }
    let format = match tape.framing().map(|f| f.format) {
        None => "raw",
        Some(Format::Tpc) => "TPC",
        Some(Format::Tap) => "SIMH TAP",
    };
    if folder {
        // Counted after loading: an empty folder tape gets its first file.
        let count = tape.raw_folder().map_or(0, |f| f.count());
        log_info!(
            "---- Folder tape, {} tape files, {}-byte blocks",
            count,
            config.block_size
        );
    } else {
        log_info!(
            "---- Tape image of {} bytes, {} format, {}-byte blocks",
            entry.size,
            format,
            config.block_size
        );
    }
    true
}

/// Logs what happened in the tape during the last command (TAP-11,
/// TAP-34, TAP-52).
#[inline(never)]
pub fn after_command(t: &mut TapeUnit, id: u8) {
    let events = t.take_events();
    if events.single_file_extended {
        log_warn!(
            "SCSI ID {}: data written behind the last filemark extends the tape image",
            id
        );
    }
    if events.filemarks_dropped > 0 {
        log_info!(
            "SCSI ID {}: {} filemarks not stored, a single-file tape holds one",
            id,
            events.filemarks_dropped
        );
    }
    if events.ejected {
        log_info!("SCSI ID {}: tape ejected", id);
    }
}

#[inline(never)]
pub fn inquiry(t: &TapeUnit) -> StandardInquiry<'_> {
    t.inquiry()
}

#[inline(never)]
pub fn inquiry_for(t: &TapeUnit, mode: HostMode) -> StandardInquiry<'_> {
    t.inquiry_for(mode)
}

#[inline(never)]
pub fn ready(t: &mut TapeUnit) -> Result<(), Sense> {
    t.ready()
}

#[inline(never)]
pub fn device_reset(t: &mut TapeUnit) {
    t.device_reset()
}

#[inline(never)]
pub fn mode_parameters(t: &TapeUnit) -> Option<ModeParameters> {
    t.mode_parameters()
}

#[inline(never)]
pub fn mode_page(t: &TapeUnit, ctx: &Context, code: u8, out: &mut [u8]) -> usize {
    t.mode_page(ctx, code, out)
}

#[inline(never)]
pub fn check_mode_select(t: &TapeUnit, select: &ModeSelect<'_>) -> Result<(), Sense> {
    t.check_mode_select(select)
}

#[inline(never)]
pub fn sense_data(
    t: &mut TapeUnit,
    ctx: &Context,
    sense: &Sense,
    out: &mut [u8; SENSE_DATA_MAX],
) -> Option<usize> {
    t.sense_data(ctx, sense, out)
}

#[inline(never)]
pub fn apply_mode_select(t: &mut TapeUnit, select: &ModeSelect<'_>) {
    t.apply_mode_select(select)
}
