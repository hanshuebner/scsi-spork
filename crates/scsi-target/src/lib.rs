//! SCSI target engine.
//!
//! The engine runs one selection at a time on top of a [`TargetPhy`], which
//! performs whole bus phases. It handles MESSAGE OUT, receives the command,
//! applies the generic rules of the requirements (unit attention, LUN checks,
//! INQUIRY, REQUEST SENSE, TEST UNIT READY) and hands every other command to
//! the addressed [`LogicalUnit`].

#![no_std]
#![allow(async_fn_in_trait)]

mod engine;
mod phy;
mod unit;

pub use engine::{HostMode, SyncLimits, Target, TargetConfig};
pub use phy::{
    BusDelays, BusError, Phase, SELECTION_DELAY_AUTO, Selection, TargetPhy, selection_delay_us,
};
pub use unit::{CommandError, Context, DataPhase, LogicalUnit};
