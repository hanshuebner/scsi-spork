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

/// A debug log line: the command trace (CDBs, sense, SDTR, MODE SELECT
/// data) hosts are diagnosed from. Goes to defmt with the `defmt`
/// feature; with `text-log`, also to the firmware's text log while debug
/// logging is active (PLT-074), the defmt format string rendered by
/// `spork_log::defmt_style`. Arguments are evaluated once per output.
macro_rules! trace {
    ($fmt:literal $(, $arg:expr)* $(,)?) => {{
        #[cfg(feature = "defmt")]
        defmt::debug!($fmt $(, $arg)*);
        #[cfg(feature = "text-log")]
        if spork_log::debug_active() {
            text_log!(Debug, $fmt $(, $arg)*);
        }
        #[cfg(not(any(feature = "defmt", feature = "text-log")))]
        {
            $(let _ = &$arg;)*
        }
    }};
}

/// A warning: to defmt with the `defmt` feature, and with `text-log` to
/// the firmware's text log as a normal line.
macro_rules! warning {
    ($fmt:literal $(, $arg:expr)* $(,)?) => {{
        #[cfg(feature = "defmt")]
        defmt::warn!($fmt $(, $arg)*);
        #[cfg(feature = "text-log")]
        text_log!(Warn, $fmt $(, $arg)*);
    }};
}

#[cfg(feature = "text-log")]
macro_rules! text_log {
    ($level:ident, $fmt:literal $(, $arg:expr)*) => {{
        #[allow(unused_imports)]
        use spork_log::defmt_style::{ViaBytes as _, ViaDebug as _};
        spork_log::hook::emit(
            spork_log::Level::$level,
            format_args!(
                "{}",
                spork_log::defmt_style::DefmtStyle::new(
                    $fmt,
                    &[$((&&spork_log::defmt_style::Wrap(&$arg)).arg()),*]
                )
            ),
        );
    }};
}

pub mod diag;
mod engine;
#[cfg(feature = "mock")]
pub mod mock;
pub mod mode;
mod parity;
mod phy;
mod stall;
mod unit;

pub use engine::{
    AGREEMENT_SLOTS, Activity, Agreements, CoreQuirks, Handoff, HostMode, SyncLimits, Target,
    TargetConfig,
};
pub use parity::ParityError;
pub use phy::{
    BusDelays, BusError, Phase, SELECTION_DELAY_AUTO, Selection, TargetPhy, XEBEC_SEL_HOLD_MS,
    XEBEC_SELECTION_DELAY_US, selection_delay_us, selection_valid,
};
pub use stall::Stall;
pub use unit::{CommandError, CommandSet, Context, DataPhase, LogicalUnit, SENSE_DATA_MAX};
