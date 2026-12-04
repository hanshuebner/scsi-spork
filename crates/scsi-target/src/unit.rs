//! Logical units: the device personalities behind a target.

use scsi_core::inquiry::StandardInquiry;
use scsi_core::{Asc, Cdb, Sense, Status};

use crate::HostMode;
use crate::mode::{ModeParameters, ModeSelect};
use crate::phy::BusError;

/// Largest sense data a unit encodes in [`LogicalUnit::sense_data`].
pub const SENSE_DATA_MAX: usize = 64;

/// How a command failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CommandError {
    /// CHECK CONDITION with this sense data.
    Check(Sense),
    /// End with this status and no sense data (BUSY, RESERVATION CONFLICT).
    Status(Status),
    /// The bus failed during a data phase.
    Bus(BusError),
    /// The unit has no handler for this command; the engine continues with
    /// the generic rules of TGT-73 (MODE SENSE/SELECT, TEST UNIT READY,
    /// INVALID COMMAND OPERATION CODE).
    Unsupported,
}

impl From<Sense> for CommandError {
    fn from(s: Sense) -> Self {
        CommandError::Check(s)
    }
}

impl From<BusError> for CommandError {
    fn from(e: BusError) -> Self {
        CommandError::Bus(e)
    }
}

/// The connection a command arrives on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Context {
    /// Initiator ID; `None` for an unidentified initiator (TGT-16).
    pub initiator: Option<u8>,
    /// Host mode of the selection (TGT-20).
    pub mode: crate::HostMode,
}

/// How a unit's command set treats an operation code (SAS-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CommandSet {
    /// The rules of TGT-73: the engine's own commands, then the unit.
    Standard,
    /// The unit executes it, also where the engine has a command of that
    /// code (INQUIRY, REPORT LUNS, MODE SENSE); the checks of TGT-73 rules
    /// 8 to 11 still come first.
    Unit,
    /// Not in the command set: INVALID COMMAND OPERATION CODE before
    /// every other rule but TGT-73 rules 1 and 2.
    Invalid,
}

/// Data phases offered to a logical unit while it executes a command.
pub trait DataPhase {
    async fn data_in(&mut self, data: &[u8]) -> Result<(), BusError>;
    async fn data_out(&mut self, buf: &mut [u8]) -> Result<(), BusError>;

    /// Announces that the following `data_out` calls of this command take
    /// `bytes` in all, so the PHY can receive ahead.
    fn expect_data_out(&mut self, _bytes: usize) {}
}

/// A device personality.
pub trait LogicalUnit {
    /// Standard INQUIRY data.
    fn inquiry(&self) -> StandardInquiry<'_>;

    /// Standard INQUIRY data for a host in `mode`; units whose INQUIRY
    /// data depends on the host mode (TGT-97 byte 3) override this.
    fn inquiry_for(&self, _mode: HostMode) -> StandardInquiry<'_> {
        self.inquiry()
    }

    /// Called after a successful INQUIRY (TGT-103), e.g. to close the tray
    /// of an ejected medium (DSK-83).
    fn after_inquiry(&mut self) {}

    /// A unit attention the unit raised since the last call, e.g. a medium
    /// change (DSK-81). The engine queues it for every initiator before
    /// dispatching the next command.
    fn take_unit_attention(&mut self) -> Option<Asc> {
        None
    }

    /// Readiness for TEST UNIT READY and media access (TGT-75).
    fn ready(&mut self) -> Result<(), Sense>;

    /// How the unit's command set treats `opcode` (SAS-2); every code is
    /// [`CommandSet::Standard`] unless a personality says otherwise.
    /// REQUEST SENSE is always the engine's.
    fn command_set(&self, _opcode: u8) -> CommandSet {
        CommandSet::Standard
    }

    /// CDB length for operation codes outside the standard groups
    /// (groups 3, 6 and 7); `None` rejects the opcode.
    fn vendor_cdb_length(&self, _opcode: u8) -> Option<usize> {
        None
    }

    /// Executes a command the engine does not handle itself; returns
    /// [`CommandError::Unsupported`] for opcodes the unit has no handler for.
    async fn execute<D: DataPhase>(
        &mut self,
        ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError>;

    /// Abandons transfer state after ABORT, BUS DEVICE RESET or bus reset.
    fn reset(&mut self) {}

    /// Clears device state that a bus reset or BUS DEVICE RESET clears,
    /// such as medium removal locks (DSK-73a). Called after [`reset`].
    ///
    /// [`reset`]: LogicalUnit::reset
    fn device_reset(&mut self) {}

    /// Device-specific mode parameters (TGT-133, TGT-134); `None` leaves
    /// MODE SENSE and MODE SELECT to the unsupported-command rule.
    fn mode_parameters(&self) -> Option<ModeParameters> {
        None
    }

    /// The mode parameters at power-on, before any MODE SELECT, for
    /// MODE SENSE with PC = 2 (default values, TGT-135). The default
    /// reports the current values; units whose MODE SELECT changes
    /// [`mode_parameters`] override it.
    ///
    /// [`mode_parameters`]: LogicalUnit::mode_parameters
    fn default_mode_parameters(&self) -> Option<ModeParameters> {
        self.mode_parameters()
    }

    /// Writes the current values of the device-specific page `code`
    /// (05h floppy, 2Fh Zip, 0Dh/0Eh/2Ah optical, 10h tape) into `out`
    /// and returns its length including the 2-byte header, or 0 when the
    /// unit has no such page.
    fn mode_page(&self, _ctx: &Context, _code: u8, _out: &mut [u8]) -> usize {
        0
    }

    /// Writes the device-specific page `code` for page control `pc` (0
    /// current, 1 changeable, 2 default, 3 saved) into `out` and returns
    /// its length, 0 when the unit has no such page. The default reports
    /// [`mode_page`] for every page control, with all bytes after the page
    /// header zero for the changeable values (TGT-135); units with
    /// changeable fields or distinct default values override it (CDR-70).
    ///
    /// [`mode_page`]: LogicalUnit::mode_page
    fn mode_page_for(&self, ctx: &Context, code: u8, pc: u8, out: &mut [u8]) -> usize {
        let len = self.mode_page(ctx, code, out);
        if pc == 1 && len > 2 {
            out[2..len].fill(0);
        }
        len
    }

    /// Validates a MODE SELECT page the framework does not own; the
    /// default accepts and ignores it (TGT-143).
    fn check_mode_page(&self, _page: &[u8]) -> Result<(), Sense> {
        Ok(())
    }

    /// Validates a whole MODE SELECT parameter list after the framework's
    /// checks and before anything is applied (TGT-139), e.g. the density
    /// codes and the block length a device accepts (TAP-102, TAP-103).
    fn check_mode_select(&self, _select: &ModeSelect<'_>) -> Result<(), Sense> {
        Ok(())
    }

    /// Encodes the sense data REQUEST SENSE reports for `sense` into `out`
    /// and returns its full length, or `None` for the standard
    /// fixed format of TGT-80. Sequential devices report their own
    /// layouts (TGT-81, TAP-18, TAP-104).
    fn sense_data(
        &mut self,
        _ctx: &Context,
        _sense: &Sense,
        _out: &mut [u8; SENSE_DATA_MAX],
    ) -> Option<usize> {
        None
    }

    /// The data buffer of READ BUFFER and WRITE BUFFER (TGT-107): the
    /// transfer buffer the unit moves its data through. A unit that keeps
    /// data in it between commands drops that data here. `None` leaves
    /// both commands to the unsupported-command rule.
    fn data_buffer(&mut self) -> Option<&mut [u8]> {
        None
    }

    /// Applies a validated MODE SELECT parameter list (TGT-139): a new
    /// block size, tape buffered mode and density, device pages.
    fn apply_mode_select(&mut self, _select: &ModeSelect<'_>) {}
}
