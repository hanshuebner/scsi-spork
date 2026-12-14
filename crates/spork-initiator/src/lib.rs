//! Initiator mode (`docs/requirements/initiator.md`): the board as the
//! initiator on the SCSI bus, imaging the targets it finds to image
//! files.
//!
//! - [`bus`]: the phase-level bus a board implements ([`InitiatorBus`]):
//!   selection, phases, handshakes, reset (INI-010 to INI-019).
//! - [`command`]: one command with its messages, the data pointer and
//!   the sense that follows a CHECK CONDITION (INI-017, INI-020,
//!   INI-021).
//! - [`probe`]: what answers on an ID, readied and measured (INI-031 to
//!   INI-037).
//! - [`image`]: output names and the copy loop with its retries (INI-040
//!   to INI-055, INI-070, INI-071).
//! - [`tape`]: tape imaging into a SIMH TAP image (INI-090).
//! - [`vhd`]: the fixed-disk VHD footer (INI-075, INI-076).
//! - [`imaging`]: the loop over the IDs (INI-030, INI-053).
//!
//! Everything here is independent of the board; the firmware supplies
//! the bus, the files, the clock and the log.

#![no_std]
#![allow(async_fn_in_trait)]

pub mod bus;
pub mod command;
pub mod image;
pub mod imaging;
pub mod log;
pub mod probe;
pub mod sense;
pub mod tape;
pub mod vhd;

pub use bus::{InitiatorBus, Next};
pub use command::{Config, Data, Failure, Outcome};
pub use log::{JobEnd, Log, Seen};
pub use sense::Sense;
