//! BlueSCSI v2 Desktop 50-pin board: pin table and PIO programs in
//! `spork_pio::v2_desktop`.

pub use spork_pio::v2_desktop::*;

/// The 50-pin board has no SCA connector (WEB-108b).
pub const SCA: bool = false;
