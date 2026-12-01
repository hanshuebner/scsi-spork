//! SCSI protocol vocabulary shared by targets, initiators and the trace
//! decoder: status codes, sense data, command descriptor blocks, messages
//! and INQUIRY data.
//!
//! References are to ANSI X3.131-1994 (SCSI-2) unless stated otherwise.

#![no_std]

pub mod bus;
pub mod cdb;
pub mod inquiry;
pub mod message;
pub mod opcode;
pub mod sense;
pub mod status;

pub use cdb::{BlockRange, Cdb, CdbError};
pub use sense::{Asc, Sense, SenseKey};
pub use status::Status;

/// Reads a big-endian unsigned integer of up to 8 bytes.
pub(crate) fn be(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b))
}
