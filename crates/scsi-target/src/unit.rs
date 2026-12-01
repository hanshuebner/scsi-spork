//! Logical units: the device personalities behind a target.

use scsi_core::inquiry::StandardInquiry;
use scsi_core::{Cdb, Sense, Status};

use crate::phy::BusError;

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

/// Data phases offered to a logical unit while it executes a command.
pub trait DataPhase {
    async fn data_in(&mut self, data: &[u8]) -> Result<(), BusError>;
    async fn data_out(&mut self, buf: &mut [u8]) -> Result<(), BusError>;
}

/// A device personality.
pub trait LogicalUnit {
    /// Standard INQUIRY data.
    fn inquiry(&self) -> StandardInquiry<'_>;

    /// Readiness for TEST UNIT READY and media access (TGT-75).
    fn ready(&mut self) -> Result<(), Sense>;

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
}
