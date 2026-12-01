//! SCSI target engine.
//!
//! The engine runs one selection at a time on top of a [`TargetPhy`], which
//! performs whole bus phases. It handles MESSAGE OUT, receives the command,
//! applies the generic rules of the requirements (unit attention, LUN checks,
//! INQUIRY, REQUEST SENSE, MODE SENSE/SELECT, TEST UNIT READY) and hands
//! every other command to the addressed [`LogicalUnit`].

#![no_std]
#![allow(async_fn_in_trait)]

#[cfg(feature = "mock")]
extern crate std;

/// A debug log line through defmt when the `defmt` feature is on: the
/// command trace (CDBs, sense, SDTR, MODE SELECT data) hosts are diagnosed
/// from.
macro_rules! trace {
    ($($arg:tt)*) => {{
        #[cfg(feature = "defmt")]
        defmt::debug!($($arg)*);
    }};
}

/// A warning through defmt when the `defmt` feature is on.
macro_rules! warning {
    ($($arg:tt)*) => {{
        #[cfg(feature = "defmt")]
        defmt::warn!($($arg)*);
    }};
}

pub mod diag;
mod engine;
#[cfg(feature = "mock")]
pub mod mock;
pub mod mode;
mod phy;
mod unit;

pub use engine::{HostMode, SyncLimits, Target, TargetConfig};
pub use phy::{
    BusDelays, BusError, Phase, SELECTION_DELAY_AUTO, Selection, TargetPhy, selection_delay_us,
};
pub use unit::{CommandError, Context, DataPhase, LogicalUnit, SENSE_DATA_MAX};
