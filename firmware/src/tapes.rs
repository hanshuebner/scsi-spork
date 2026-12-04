//! Tape targets: opening a tape on the card, the volume that follows an
//! unload, the disks COPY reaches, the calls from [`Unit`] into the tape
//! personality, and the log lines of its events. The module runs
//! from the flash with the tape personality (`memory/rp2350.x`); the
//! calls are kept out of line so their code stays here.
//!
//! [`Unit`]: crate::unit::Unit

use scsi_core::Sense;
use scsi_core::inquiry::StandardInquiry;
use scsi_target::mode::{ModeParameters, ModeSelect};
use scsi_target::{Context, HostMode, LogicalUnit, SENSE_DATA_MAX, Target};
use spork_config::discovery::{Path, Slot, following_image, split_path};
use spork_disk::{ImageStore, StoreError};
use spork_fs::{CardFs, CardTape, Volume};
use spork_log::Text;
use spork_tape::{
    CopyDisk, CopyPeers, Extension, Format, NextVolume, Tape, TapeConfig, TapeFolder, next_volume,
};

use crate::ram_image::TimerDelay;
use crate::storage::{SdHandle, SharedBuffer};
use crate::textlog::{log_info, log_warn};
use crate::unit::{DiskUnit, TAPE_SLOTS, TapeFiles, TapeUnit, Unit};

/// Where the tape of a target comes from: its SCSI ID, the image it has
/// loaded and how that was found, and the card it is on. The volume after
/// an unload follows from it (TAP-11, TAP-98).
struct Loaded {
    id: u8,
    slot: Slot,
    vol: Volume,
    card: SdHandle,
}

/// The loaded image of each tape slot's target.
static mut LOADED: [Option<Loaded>; TAPE_SLOTS] = [const { None }; TAPE_SLOTS];

/// The table of loaded images.
fn table() -> &'static mut [Option<Loaded>; TAPE_SLOTS] {
    // SAFETY: the targets task is the only user of the table, one command
    // or start-up step at a time, and holds no reference across calls.
    unsafe { &mut *(&raw mut LOADED).cast::<[Option<Loaded>; TAPE_SLOTS]>() }
}

/// The loaded image of the tape at SCSI ID `id`.
fn loaded(id: u8) -> Option<&'static mut Loaded> {
    table().iter_mut().flatten().find(|l| l.id == id)
}

/// Records the image a tape target loaded at start-up.
fn remember(loaded: Loaded) {
    if let Some(entry) = table()
        .iter_mut()
        .find(|e| e.as_ref().is_none_or(|l| l.id == loaded.id))
    {
        *entry = Some(loaded);
    }
}

/// Forgets the loaded images; their targets are gone.
pub fn forget() {
    table().fill_with(|| None);
}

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
    card: SdHandle,
    slot: &Slot,
    config: TapeConfig,
    out: &mut Option<TapeUnit>,
) -> bool {
    // SAFETY: the targets run one command at a time in this task.
    let buf = unsafe { SharedBuffer::new() };
    let tape = out.insert(Tape::with_buffer(config, DiskPeers, TimerDelay, buf));
    if !load(vol, card, &slot.path, tape) {
        return false;
    }
    remember(Loaded {
        id: config.id,
        slot: slot.clone(),
        vol: *vol,
        card,
    });
    true
}

/// Loads the image at `path`, a single image file or a folder tape, into
/// `tape` (TAP-10) and logs what it is.
#[inline(never)]
fn load(vol: &Volume, mut card: SdHandle, path: &[u8], tape: &mut TapeUnit) -> bool {
    use embassy_futures::block_on;
    let entry = match block_on(vol.lookup(&mut card, path)) {
        Ok(Some(e)) => e,
        Ok(None) | Err(_) => {
            log_warn!("---- Could not open {}", Text(path));
            return false;
        }
    };
    let files: TapeFiles = if entry.attributes.is_dir() {
        match block_on(CardTape::folder(vol, card, path)) {
            Ok(f) => f,
            Err(e) => {
                log_warn!("---- Could not read folder tape {}: {:?}", Text(path), e);
                return false;
            }
        }
    } else {
        CardTape::single(vol, card, entry)
    };
    let folder = files.is_folder();
    let (_, name) = split_path(path);
    if block_on(tape.insert(files, Extension::of(name))).is_err() {
        log_warn!("---- Could not load the tape {}", Text(path));
        return false;
    }
    let format = match tape.framing().map(|f| f.format) {
        None => "raw",
        Some(Format::Tpc) => "TPC",
        Some(Format::Tap) => "SIMH TAP",
    };
    let block_size = tape.config().block_size;
    if folder {
        // Counted after loading: an empty folder tape gets its first file.
        let count = tape.raw_folder().map_or(0, |f| f.count());
        log_info!(
            "---- Folder tape, {} tape files, {}-byte blocks",
            count,
            block_size
        );
    } else {
        log_info!(
            "---- Tape image of {} bytes, {} format, {}-byte blocks",
            entry.size,
            format,
            block_size
        );
    }
    true
}

/// Unloads the tape of `id` and chooses the next volume (TAP-11, TAP-98):
/// the next image of its directory, or a new empty image named after a
/// full last volume, or the first image again. `None` without a loaded
/// image on record.
#[inline(never)]
fn next_tape(t: &mut TapeUnit, id: u8) -> Option<Path> {
    let l = loaded(id)?;
    let create = t.config().create_volumes && t.is_full() && !t.is_folder();
    embassy_futures::block_on(t.remove());
    let mut fs = CardFs::new(l.card, l.vol);
    let path = match next_volume(&mut fs, &l.slot, false, create) {
        NextVolume::Load(path) => path,
        NextVolume::Keep => l.slot.path.clone(),
        NextVolume::Create(path) => {
            let (dir, name) = split_path(&path);
            match embassy_futures::block_on(l.vol.create_file(&mut l.card, dir, name, 0)) {
                Ok(_) => {
                    log_info!("SCSI ID {}: created the tape volume {}", id, Text(&path));
                    path
                }
                Err(e) => {
                    log_warn!(
                        "SCSI ID {}: could not create the tape volume {}: {:?}",
                        id,
                        Text(&path),
                        e
                    );
                    following_image(&mut fs, &l.slot, false, true)
                        .unwrap_or_else(|| l.slot.path.clone())
                }
            }
        }
    };
    Some(path)
}

/// Loads the volume at `path` into the tape of `id`.
#[inline(never)]
fn load_next(t: &mut TapeUnit, id: u8, path: Path) {
    let Some(l) = loaded(id) else { return };
    log_info!("SCSI ID {}: loading the tape {}", id, Text(&path));
    if load(&l.vol, l.card, &path, t) {
        l.slot.path = path;
    }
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
            "SCSI ID {}: {} filemarks not stored, the raw tape image cannot hold them (tape-raw-filemarks)",
            id,
            events.filemarks_dropped
        );
    }
    if events.ejected {
        log_info!("SCSI ID {}: tape unloaded", id);
        // Each step gets the whole idle stack.
        let next = crate::boot::on_idle_stack(Some("Choosing the next tape"), || next_tape(t, id));
        if let Some(path) = next {
            crate::boot::on_idle_stack(Some("Loading the next tape"), || load_next(t, id, path));
        }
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
pub fn mode_page_for(t: &TapeUnit, ctx: &Context, code: u8, pc: u8, out: &mut [u8]) -> usize {
    t.mode_page_for(ctx, code, pc, out)
}

#[inline(never)]
pub fn take_unit_attention(t: &mut TapeUnit) -> Option<scsi_core::Asc> {
    t.take_unit_attention()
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
