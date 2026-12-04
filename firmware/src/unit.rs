//! The logical unit of a target: a disk, or a tape in one of the tape
//! slots. Its methods run on every command, so the module stays in RAM;
//! the tape personality and the calls into it (`tapes`) run from the
//! flash (`memory/rp2350.x`).

use scsi_core::inquiry::StandardInquiry;
use scsi_core::{Asc, Cdb, Sense};
use scsi_target::mode::{ModeParameters, ModeSelect};
use scsi_target::{
    CommandError, Context, DataPhase, HostMode, LogicalUnit, SENSE_DATA_MAX, Target,
};
use spork_disk::Disk;
use spork_fs::CardTape;
use spork_tape::Tape;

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

/// Tapes served at the same time; each has a slot in RAM.
pub const TAPE_SLOTS: usize = 1;

/// The tape slots. A slot belongs to at most one target (see
/// [`TapeSlots`]).
static mut TAPES: [Option<TapeUnit>; TAPE_SLOTS] = [const { None }; TAPE_SLOTS];

/// Hands out the tape slots to tape targets.
pub struct TapeSlots {
    used: usize,
}

impl TapeSlots {
    /// # Safety
    ///
    /// Created once.
    pub const unsafe fn new() -> Self {
        TapeSlots { used: 0 }
    }

    /// Lets `fill` put a tape into a free slot and hands it out when
    /// `fill` returns `true`; `None` when all slots are taken or `fill`
    /// fails.
    pub fn fill(
        &mut self,
        fill: impl FnOnce(&mut Option<TapeUnit>) -> bool,
    ) -> Option<&'static mut TapeUnit> {
        if self.used == TAPE_SLOTS {
            return None;
        }
        // SAFETY: slots below `used` belong to targets; this one belongs
        // to no target until `release`, and only this owner of the slots
        // hands it out.
        let slot = unsafe { &mut *(&raw mut TAPES).cast::<Option<TapeUnit>>().add(self.used) };
        *slot = None;
        if !fill(slot) {
            *slot = None;
            return None;
        }
        self.used += 1;
        slot.as_mut()
    }

    pub fn full(&self) -> bool {
        self.used == TAPE_SLOTS
    }

    /// Frees all slots; the targets holding them are gone.
    pub fn release(&mut self) {
        self.used = 0;
    }
}

#[allow(
    clippy::large_enum_variant,
    reason = "in the static targets; tapes sit in their slots"
)]
pub enum Unit {
    Disk(DiskUnit),
    Tape(&'static mut TapeUnit),
}

impl Unit {
    /// Acts on what happened in a tape during the last command.
    pub fn after_command(&mut self, id: u8) {
        if let Unit::Tape(t) = self {
            tapes::after_command(t, id);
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
    ($self:expr, $u:ident => $disk:expr, $tape:expr) => {
        match $self {
            Unit::Disk($u) => $disk,
            Unit::Tape($u) => $tape,
        }
    };
}

impl LogicalUnit for Unit {
    fn inquiry(&self) -> StandardInquiry<'_> {
        each!(self, u => u.inquiry(), tapes::inquiry(u))
    }

    fn inquiry_for(&self, mode: HostMode) -> StandardInquiry<'_> {
        each!(self, u => u.inquiry_for(mode), tapes::inquiry_for(u, mode))
    }

    fn after_inquiry(&mut self) {
        each!(self, u => u.after_inquiry(), u.after_inquiry())
    }

    fn take_unit_attention(&mut self) -> Option<Asc> {
        each!(self, u => u.take_unit_attention(), tapes::take_unit_attention(u))
    }

    fn ready(&mut self) -> Result<(), Sense> {
        each!(self, u => u.ready(), tapes::ready(u))
    }

    fn vendor_cdb_length(&self, opcode: u8) -> Option<usize> {
        each!(self, u => u.vendor_cdb_length(opcode), u.vendor_cdb_length(opcode))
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
        }
    }

    fn reset(&mut self) {
        each!(self, u => u.reset(), u.reset())
    }

    fn device_reset(&mut self) {
        each!(self, u => u.device_reset(), tapes::device_reset(u))
    }

    fn mode_parameters(&self) -> Option<ModeParameters> {
        each!(self, u => u.mode_parameters(), tapes::mode_parameters(u))
    }

    fn mode_page(&self, ctx: &Context, code: u8, out: &mut [u8]) -> usize {
        each!(self, u => u.mode_page(ctx, code, out), tapes::mode_page(u, ctx, code, out))
    }

    fn mode_page_for(&self, ctx: &Context, code: u8, pc: u8, out: &mut [u8]) -> usize {
        each!(self, u => u.mode_page_for(ctx, code, pc, out), tapes::mode_page_for(u, ctx, code, pc, out))
    }

    fn check_mode_page(&self, page: &[u8]) -> Result<(), Sense> {
        each!(self, u => u.check_mode_page(page), u.check_mode_page(page))
    }

    fn check_mode_select(&self, select: &ModeSelect<'_>) -> Result<(), Sense> {
        each!(self, u => u.check_mode_select(select), tapes::check_mode_select(u, select))
    }

    fn sense_data(
        &mut self,
        ctx: &Context,
        sense: &Sense,
        out: &mut [u8; SENSE_DATA_MAX],
    ) -> Option<usize> {
        each!(self, u => u.sense_data(ctx, sense, out), tapes::sense_data(u, ctx, sense, out))
    }

    fn apply_mode_select(&mut self, select: &ModeSelect<'_>) {
        each!(self, u => u.apply_mode_select(select), tapes::apply_mode_select(u, select))
    }

    fn data_buffer(&mut self) -> Option<&mut [u8]> {
        each!(self, u => u.data_buffer(), u.data_buffer())
    }
}
