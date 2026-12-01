//! PIO programs of the bus PHYs and the state machine settings they run
//! with. The firmware loads them on the RP2040/RP2350; the host tests run
//! them in `pio-sim` against a simulated initiator.

#![no_std]

pub mod v2_desktop;

pub use pio::Program;

/// Maximum PIO program length.
pub const PROGRAM_SIZE: usize = 32;

/// Highest PIO clock the program delays are written for; the firmware
/// divides the system clock down to at most this.
pub const PIO_MAX_HZ: u32 = 150_000_000;

/// Shift register settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shift {
    /// Autopush/autopull threshold in bits, 1–32.
    pub threshold: u8,
    /// Shift towards bit 0.
    pub right: bool,
    /// Autopush (ISR) or autopull (OSR).
    pub auto: bool,
}

impl Shift {
    /// The reset state: threshold 32, shifting right, no autopush/autopull.
    pub const DEFAULT: Shift = Shift {
        threshold: 32,
        right: true,
        auto: false,
    };
}

/// A program with the state machine settings it needs. Pin numbers are
/// GPIO numbers.
#[derive(Debug)]
pub struct SmProgram {
    pub program: Program<PROGRAM_SIZE>,
    /// First pin and pin count of `out pins`.
    pub out_pins: Option<(u8, u8)>,
    /// First pin of `in pins`.
    pub in_base: u8,
    /// First side-set pin.
    pub side_set_base: Option<u8>,
    /// Pin tested by `jmp pin`.
    pub jmp_pin: Option<u8>,
    pub shift_in: Shift,
    pub shift_out: Shift,
}
