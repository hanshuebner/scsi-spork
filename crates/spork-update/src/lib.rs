//! Firmware images for the update of PLT-110 to PLT-119 and WEB-172:
//!
//! - [`record`]: the identification record every image carries in its
//!   first 4 KiB (PLT-114a).
//! - [`sig`]: the release signature block after the image (PLT-114b).
//! - [`check`]: the check of an image as it arrives in pieces: record,
//!   size, start, vector table, SHA-256 and signature (PLT-114,
//!   WEB-172f), without holding the image.
//! - [`session`]: one upload from its first piece to the verdict, with
//!   the signature checked a step at a time and the check's JSON answer.
//!
//! The image is the main firmware region from its start (PLT-120) up to
//! the end the record names; a release appends the signature block.

#![no_std]

pub mod check;
pub mod ed25519;
pub mod record;
pub mod session;
pub mod sha;
pub mod sig;

pub use check::{Check, Expect, Problem, Signed, Verdict};
pub use record::Record;
pub use session::Session;
