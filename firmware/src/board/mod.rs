//! Board definitions: the board the firmware is built for. The feature
//! `basic` builds for the scsi-spork Basic board (RP2350B); every other
//! build is for the BlueSCSI v2 Desktop. The v2 Desktop's pin table is in
//! every build: the v2 PHY and initiator compile against it, and the Basic
//! build does not start them.

#[cfg(feature = "basic")]
pub mod basic;
pub mod v2_desktop;

#[cfg(feature = "basic")]
pub use basic as current;
#[cfg(not(feature = "basic"))]
pub use v2_desktop as current;
