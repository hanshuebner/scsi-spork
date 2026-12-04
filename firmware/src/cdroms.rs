//! CD-ROM targets: opening the disc of an image path on the card, the
//! next disc after an eject and the first after a reset, the calls from
//! [`Unit`] into the CD-ROM personality, and the log lines of its events.
//! The module runs from the flash with the personality
//! (`memory/rp2350.x`); the calls are kept out of line so their code stays
//! here.
//!
//! [`Unit`]: crate::unit::Unit

use embassy_futures::block_on;
use scsi_core::inquiry::StandardInquiry;
use scsi_core::{Asc, Sense};
use scsi_target::mode::{ModeParameters, ModeSelect};
use scsi_target::{Context, HostMode, LogicalUnit, SENSE_DATA_MAX};
use spork_cdrom::{CdConfig, CdRom, Disc, Layout};
use spork_config::discovery::Slot;
use spork_fs::{CdError, CdKind, CueRejected, Volume, open_cd};
use spork_log::Text;

use crate::ram_image::TimerDelay;
use crate::storage::{EXTENTS, SdHandle, SharedBuffer};
use crate::textlog::{log_info, log_warn};
use crate::unit::{CD_FILES, CdFiles, CdUnit, Held};

/// Logs why a cue sheet was passed over.
fn log_rejected(path: &[u8], r: CueRejected) {
    match r {
        CueRejected::Sheet(e) => log_warn!(
            "---- Cue sheet for {} rejected: {:?} in line {}",
            Text(path),
            e.kind,
            e.line
        ),
        CueRejected::Name => log_warn!(
            "---- Cue sheet for {} rejected: its first FILE does not name the image",
            Text(path)
        ),
        CueRejected::Read => log_warn!("---- Cue sheet for {} could not be read", Text(path)),
    }
}

/// The disc at `path` (CDR-1 to CDR-7), logged; `None` when there is
/// none. Runs to completion in place.
#[inline(never)]
fn disc(vol: &Volume, card: SdHandle, path: &[u8]) -> Option<Disc<CdFiles>> {
    let opened = match block_on(open_cd::<_, EXTENTS, CD_FILES>(vol, card, path)) {
        Ok(o) => o,
        Err(CdError::Cue(r)) => {
            log_rejected(path, r);
            return None;
        }
        Err(CdError::NoCue) => {
            log_warn!("---- Folder {} holds no cue sheet", Text(path));
            return None;
        }
        Err(CdError::Fs(e)) => {
            log_warn!("---- Could not open {}: {:?}", Text(path), e);
            return None;
        }
    };
    if let Some(r) = opened.rejected {
        log_rejected(path, r);
    }
    match (&opened.disc.layout, opened.kind) {
        (Layout::Plain, _) => log_info!(
            "---- CD image of {} bytes, one data track",
            spork_cdrom::CdFiles::size(&opened.disc.files, 0)
        ),
        (Layout::Cue(sheet), kind) => {
            log_info!(
                "---- Cue sheet{}: {} tracks in {} files, lead-out at LBA {}",
                match kind {
                    CdKind::Folder => " of the folder",
                    CdKind::Pair => " beside the image",
                    _ => "",
                },
                sheet.tracks().len(),
                sheet.files(),
                sheet.lead_out()
            );
            if sheet.has_unsupported() {
                log_warn!(
                    "---- The cue sheet has track modes or file types that are not supported"
                );
            }
        }
    }
    Some(opened.disc)
}

/// Opens the disc of `slot` and puts a new CD-ROM unit with it into `out`.
pub fn open(vol: &Volume, card: SdHandle, slot: &Slot, config: CdConfig, out: &mut Held) -> bool {
    let Some(disc) = disc(vol, card, &slot.path) else {
        return false;
    };
    // SAFETY: the targets run one command at a time in this task.
    let buf = unsafe { SharedBuffer::new() };
    *out = Held::Cd(CdRom::with_buffer(config, Some(disc), TimerDelay, buf));
    true
}

/// Mounts the disc of `slot` in `cd`: a newly selected image (CDR-64)
/// with `selected`, else the next of its set after an eject (CDR-61) or
/// the first after a reset (CDR-66). `false` when it cannot be opened;
/// the drive keeps its disc.
#[inline(never)]
pub fn mount(cd: &mut CdUnit, id: u8, slot: &Slot, selected: bool) -> bool {
    let Some((vol, card)) = crate::media::card() else {
        return false;
    };
    // The disc and the futures that move it stay on the idle stack.
    crate::boot::on_idle_stack(Some("Opening a CD"), || {
        let Some(disc) = disc(&vol, card, &slot.path) else {
            return false;
        };
        log_info!("SCSI ID {}: disc {}", id, Text(&slot.path));
        if selected {
            block_on(cd.switch_disc(disc));
        } else {
            block_on(cd.replace_disc(Some(disc)));
        }
        true
    })
}

/// Acts on what happened in the drive during the last command or reset
/// (CDR-37, CDR-56, CDR-61, CDR-66, DSK-84).
#[inline(never)]
pub fn after_command(cd: &mut CdUnit, id: u8) {
    let events = cd.take_events();
    if events.eject_prevented {
        log_info!("ID {}: eject prevented by the host", id);
    }
    if events.empty_capacity {
        log_warn!("SCSI ID {}: READ CAPACITY of a disc without sectors", id);
    }
    if events.sub_sector_type {
        log_info!(
            "SCSI ID {}: READ CD-DA with a sub-sector type other than 0",
            id
        );
    }
    // One drive at a time plays: the media slots hold one CD-ROM (CDR-50).
    if events.ejected {
        log_info!("SCSI ID {}: disc ejected", id);
        let next =
            crate::boot::on_idle_stack(Some("Choosing the next CD"), || crate::media::next(id));
        if let Some(m) = next
            && mount(cd, id, &m.slot, false)
        {
            crate::media::moved(id, &m.slot, m.first);
        }
    }
    if events.reset {
        let first =
            crate::boot::on_idle_stack(Some("Choosing the first CD"), || crate::media::first(id));
        if let Some(slot) = first
            && mount(cd, id, &slot, false)
        {
            crate::media::moved(id, &slot, true);
        }
    }
}

#[inline(never)]
pub fn inquiry(c: &CdUnit) -> StandardInquiry<'_> {
    c.inquiry()
}

#[inline(never)]
pub fn inquiry_for(c: &CdUnit, mode: HostMode) -> StandardInquiry<'_> {
    c.inquiry_for(mode)
}

#[inline(never)]
pub fn after_inquiry(c: &mut CdUnit) {
    c.after_inquiry()
}

#[inline(never)]
pub fn take_unit_attention(c: &mut CdUnit) -> Option<Asc> {
    c.take_unit_attention()
}

#[inline(never)]
pub fn ready(c: &mut CdUnit) -> Result<(), Sense> {
    c.ready()
}

#[inline(never)]
pub fn vendor_cdb_length(c: &CdUnit, opcode: u8) -> Option<usize> {
    c.vendor_cdb_length(opcode)
}

#[inline(never)]
pub fn reset(c: &mut CdUnit) {
    c.reset()
}

#[inline(never)]
pub fn device_reset(c: &mut CdUnit) {
    c.device_reset()
}

#[inline(never)]
pub fn mode_parameters(c: &CdUnit) -> Option<ModeParameters> {
    c.mode_parameters()
}

#[inline(never)]
pub fn mode_page(c: &CdUnit, ctx: &Context, code: u8, out: &mut [u8]) -> usize {
    c.mode_page(ctx, code, out)
}

#[inline(never)]
pub fn mode_page_for(c: &CdUnit, ctx: &Context, code: u8, pc: u8, out: &mut [u8]) -> usize {
    c.mode_page_for(ctx, code, pc, out)
}

#[inline(never)]
pub fn check_mode_page(c: &CdUnit, page: &[u8]) -> Result<(), Sense> {
    c.check_mode_page(page)
}

#[inline(never)]
pub fn check_mode_select(c: &CdUnit, select: &ModeSelect<'_>) -> Result<(), Sense> {
    c.check_mode_select(select)
}

#[inline(never)]
pub fn sense_data(
    c: &mut CdUnit,
    ctx: &Context,
    sense: &Sense,
    out: &mut [u8; SENSE_DATA_MAX],
) -> Option<usize> {
    c.sense_data(ctx, sense, out)
}

#[inline(never)]
pub fn apply_mode_select(c: &mut CdUnit, select: &ModeSelect<'_>) {
    c.apply_mode_select(select)
}

#[inline(never)]
pub fn data_buffer(c: &mut CdUnit) -> Option<&mut [u8]> {
    c.data_buffer()
}
