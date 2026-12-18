//! The logical unit of a target: a disk, or a tape or CD-ROM in one of
//! the media slots. Its methods run on every command, so the module stays
//! in RAM; the tape and CD-ROM personalities and the calls into them
//! (`tapes`, `cdroms`) run from the flash (`memory/rp2350.x`).

use scsi_core::inquiry::StandardInquiry;
use scsi_core::{Asc, Cdb, Sense};
use scsi_target::mode::{ModeParameters, ModeSelect};
use scsi_target::{
    CommandError, Context, DataPhase, HostMode, LogicalUnit, SENSE_DATA_MAX, Target,
};
use spork_cdrom::CdRom;
use spork_disk::Disk;
use spork_fs::{CardCd, CardTape};
use spork_tape::Tape;

use crate::cdroms;
use crate::ram_image::TimerDelay;
use crate::storage::{Image, SdHandle, SharedBuffer};
use crate::tapes::{self, DiskPeers};

pub type DiskUnit = Disk<Image, TimerDelay, SharedBuffer>;

/// Extents a tape file may have while it is open.
pub const TAPE_EXTENTS: usize = crate::storage::EXTENTS;
/// Tape files a folder tape may hold.
pub const TAPE_FILES: usize = 16;

pub type TapeFiles = CardTape<SdHandle, TAPE_EXTENTS, TAPE_FILES>;
pub type TapeUnit = Tape<TapeFiles, DiskPeers, TimerDelay, SharedBuffer>;

/// Data files a CD may have: one per track of a full cue sheet (CDR-7).
pub const CD_FILES: usize = spork_cdrom::cue::MAX_FILES;

pub type CdFiles = CardCd<SdHandle, { crate::storage::EXTENTS }, CD_FILES>;
pub type CdUnit = CdRom<CdFiles, TimerDelay, SharedBuffer>;

/// Tapes and CD-ROMs served at the same time; each has a slot in RAM
/// (PLT-155). The RP2350's main stack has no room for a second one.
#[cfg(feature = "rp2040")]
pub const MEDIA_SLOTS: usize = 2;
#[cfg(not(feature = "rp2040"))]
pub const MEDIA_SLOTS: usize = 1;

/// What a media slot holds.
#[allow(
    clippy::large_enum_variant,
    reason = "in the static slots, one unit each"
)]
pub enum Held {
    Empty,
    Tape(TapeUnit),
    Cd(CdUnit),
}

/// The media slots. A slot belongs to at most one target (see
/// [`MediaSlots`]).
static mut SLOTS: [Held; MEDIA_SLOTS] = [const { Held::Empty }; MEDIA_SLOTS];

/// Hands out the media slots to tape and CD-ROM targets.
pub struct MediaSlots {
    /// One bit per slot that belongs to a target.
    used: u8,
}

const ALL_SLOTS: u8 = (1 << MEDIA_SLOTS) - 1;

impl MediaSlots {
    /// # Safety
    ///
    /// Created once.
    pub const unsafe fn new() -> Self {
        MediaSlots { used: 0 }
    }

    /// Lets `fill` put a unit into a free slot and hands the slot out when
    /// `fill` returns `true`; `None` when all slots are taken or `fill`
    /// fails.
    pub fn fill(&mut self, fill: impl FnOnce(&mut Held) -> bool) -> Option<&'static mut Held> {
        let i = (0..MEDIA_SLOTS).find(|&i| self.used & 1 << i == 0)?;
        // SAFETY: the slots whose bit is set belong to targets; this one
        // belongs to no target until it is freed, and only this owner of
        // the slots hands it out.
        let slot = unsafe { &mut *(&raw mut SLOTS).cast::<Held>().add(i) };
        *slot = Held::Empty;
        if !fill(slot) {
            *slot = Held::Empty;
            return None;
        }
        self.used |= 1 << i;
        Some(slot)
    }

    pub fn full(&self) -> bool {
        self.used == ALL_SLOTS
    }

    /// Frees all slots; the targets holding them are gone.
    pub fn release(&mut self) {
        self.used = 0;
    }
}

#[allow(
    clippy::large_enum_variant,
    reason = "in the static targets; tapes and CD-ROMs sit in their slots"
)]
pub enum Unit {
    Disk(DiskUnit),
    Tape(&'static mut TapeUnit),
    Cd(&'static mut CdUnit),
    Printer(PrinterUnit),
    /// The network device (NET-17 to NET-37).
    #[cfg(feature = "rp2350")]
    Net(NetUnit),
}

/// The DaynaPORT or the Amiga network device on the WiFi link (NET-).
#[cfg(feature = "rp2350")]
pub type NetUnit =
    spork_net::NetDevice<crate::netdev::WifiLink, SharedBuffer, TimerDelay, crate::netdev::NetLog>;

/// A printer recording into the shared spool slot (PRN-1 to PRN-13).
pub type PrinterUnit =
    spork_printer::Printer<crate::printers::CardSpool, SharedBuffer, crate::printers::PrinterLog>;

impl Unit {
    /// The unit of a filled media slot.
    pub fn of(held: &'static mut Held) -> Option<Unit> {
        match held {
            Held::Empty => None,
            Held::Tape(t) => Some(Unit::Tape(t)),
            Held::Cd(c) => Some(Unit::Cd(c)),
        }
    }

    /// Acts on what happened in the unit during the last command or
    /// reset: the next image after an eject, the first after a reset,
    /// and the log lines of its events.
    #[inline(never)]
    pub fn after_command(&mut self, id: u8, lun: u8) {
        match self {
            Unit::Disk(d) => {
                let events = d.take_events();
                if events != spork_disk::Events::default() {
                    crate::media::disk_events(d, id, lun, events);
                }
                // The overlay file's room changes no block: the read-ahead
                // stays (DSK-99).
                if let Some(img) = d.image_same_blocks() {
                    crate::overlays::keep_room(img);
                }
            }
            Unit::Tape(t) => tapes::after_command(t, id),
            Unit::Cd(c) => cdroms::after_command(c, id),
            Unit::Printer(_) => {}
            #[cfg(feature = "rp2350")]
            Unit::Net(_) => {}
        }
    }
}

/// Reads the next piece of the pending read-ahead of a disk (DSK-99);
/// `false` when no disk has one pending. The caller runs it while the bus
/// is free, one piece at a time. A piece takes about a millisecond of SD
/// transfer and completes in place, so its code runs from the flash on the
/// RP2350 (`memory/rp2350.x`) and its state stays out of the main task.
#[inline(never)]
pub fn read_ahead(targets: &mut [Target<Unit>]) -> bool {
    for t in targets {
        if let Unit::Disk(d) = t.unit_mut()
            && d.wants_read_ahead()
        {
            embassy_futures::block_on(d.read_ahead());
            return true;
        }
    }
    false
}

macro_rules! each {
    ($self:expr, $u:ident => $disk:expr, $tape:expr, $cd:expr) => {
        match $self {
            Unit::Disk($u) => $disk,
            Unit::Tape($u) => $tape,
            Unit::Cd($u) => $cd,
            // The disk's expression calls the unit's own LogicalUnit
            // methods, which the printer has as well.
            Unit::Printer($u) => $disk,
            #[cfg(feature = "rp2350")]
            Unit::Net($u) => $disk,
        }
    };
}

impl LogicalUnit for Unit {
    fn inquiry(&self) -> StandardInquiry<'_> {
        each!(self, u => u.inquiry(), tapes::inquiry(u), cdroms::inquiry(u))
    }

    fn inquiry_for(&self, mode: HostMode) -> StandardInquiry<'_> {
        each!(self, u => u.inquiry_for(mode), tapes::inquiry_for(u, mode), cdroms::inquiry_for(u, mode))
    }

    fn after_inquiry(&mut self) {
        each!(self, u => u.after_inquiry(), u.after_inquiry(), cdroms::after_inquiry(u))
    }

    fn take_unit_attention(&mut self) -> Option<Asc> {
        each!(self, u => u.take_unit_attention(), tapes::take_unit_attention(u), cdroms::take_unit_attention(u))
    }

    fn ready(&mut self) -> Result<(), Sense> {
        each!(self, u => u.ready(), tapes::ready(u), cdroms::ready(u))
    }

    fn vendor_cdb_length(&self, opcode: u8) -> Option<usize> {
        each!(self, u => u.vendor_cdb_length(opcode), u.vendor_cdb_length(opcode), cdroms::vendor_cdb_length(u, opcode))
    }

    async fn execute<D: DataPhase>(
        &mut self,
        ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        match self {
            Unit::Disk(u) => u.execute(ctx, cdb, data).await,
            Unit::Tape(u) => u.execute(ctx, cdb, data).await,
            Unit::Cd(u) => u.execute(ctx, cdb, data).await,
            // Out of line, so its code stays out of the engine's dispatch,
            // which runs from SRAM on the RP2350 (`memory/rp2350.x`).
            Unit::Printer(u) => crate::OutOfLine::new(u.execute(ctx, cdb, data)).await,
            #[cfg(feature = "rp2350")]
            Unit::Net(u) => crate::OutOfLine::new(u.execute(ctx, cdb, data)).await,
        }
    }

    fn reset(&mut self) {
        each!(self, u => u.reset(), u.reset(), cdroms::reset(u))
    }

    fn device_reset(&mut self) {
        each!(self, u => u.device_reset(), tapes::device_reset(u), cdroms::device_reset(u))
    }

    fn mode_parameters(&self) -> Option<ModeParameters> {
        each!(self, u => u.mode_parameters(), tapes::mode_parameters(u), cdroms::mode_parameters(u))
    }

    fn mode_page(&self, ctx: &Context, code: u8, out: &mut [u8]) -> usize {
        each!(self, u => u.mode_page(ctx, code, out), tapes::mode_page(u, ctx, code, out), cdroms::mode_page(u, ctx, code, out))
    }

    fn mode_page_for(&self, ctx: &Context, code: u8, pc: u8, out: &mut [u8]) -> usize {
        each!(self, u => u.mode_page_for(ctx, code, pc, out), tapes::mode_page_for(u, ctx, code, pc, out), cdroms::mode_page_for(u, ctx, code, pc, out))
    }

    fn check_mode_page(&self, page: &[u8]) -> Result<(), Sense> {
        each!(self, u => u.check_mode_page(page), u.check_mode_page(page), cdroms::check_mode_page(u, page))
    }

    fn check_mode_select(&self, select: &ModeSelect<'_>) -> Result<(), Sense> {
        each!(self, u => u.check_mode_select(select), tapes::check_mode_select(u, select), cdroms::check_mode_select(u, select))
    }

    fn sense_data(
        &mut self,
        ctx: &Context,
        sense: &Sense,
        out: &mut [u8; SENSE_DATA_MAX],
    ) -> Option<usize> {
        each!(self, u => u.sense_data(ctx, sense, out), tapes::sense_data(u, ctx, sense, out), cdroms::sense_data(u, ctx, sense, out))
    }

    fn apply_mode_select(&mut self, select: &ModeSelect<'_>) {
        each!(self, u => u.apply_mode_select(select), tapes::apply_mode_select(u, select), cdroms::apply_mode_select(u, select))
    }

    fn data_buffer(&mut self) -> Option<&mut [u8]> {
        each!(self, u => u.data_buffer(), u.data_buffer(), cdroms::data_buffer(u))
    }
}
