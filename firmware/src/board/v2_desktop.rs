//! BlueSCSI v2 Desktop 50-pin board: pin table and PIO programs in
//! `spork_pio::v2_desktop`.

pub use spork_pio::v2_desktop::*;

/// The bus lines around the PIO programs (`crate::phy`).
#[path = "v2_desktop_bus.rs"]
pub mod bus;

/// The board's name in the log and the status.
pub const NAME: &str = "BlueSCSI v2 Desktop";

/// The 50-pin board has no SCA connector (WEB-108b).
pub const SCA: bool = false;

/// The module LED's GPIO on modules without WiFi (PLT-080), high: on.
#[cfg(not(feature = "basic"))]
pub type LedPin = embassy_rp::peripherals::PIN_25;
pub const LED_GPIO: u32 = 25;
pub const LED_ACTIVE_LOW: bool = false;

/// The SD card (PLT-050): CLK from PWM slice 5, channel A.
#[cfg(not(feature = "basic"))]
pub mod sd {
    pub use embassy_rp::peripherals::{
        PIN_10 as Clk, PIN_11 as Cmd, PIN_12 as D0, PIN_13 as D1, PIN_14 as D2, PIN_15 as D3,
        PWM_SLICE5 as Pwm,
    };
    pub const PWM_SLICE: usize = 5;
    pub const PWM_CHANNEL_B: bool = false;

    /// The PWM slice driving CLK.
    pub fn pwm<'d>(
        slice: embassy_rp::Peri<'d, Pwm>,
        clk: embassy_rp::Peri<'d, Clk>,
    ) -> embassy_rp::pwm::Pwm<'d> {
        embassy_rp::pwm::Pwm::new_output_a(slice, clk, embassy_rp::pwm::Config::default())
    }
}

/// The update feed's board family (PLT-114a).
pub const FAMILY: &str = "v2";

/// The CYW43439 of a W module (PLT-010, PLT-152): PIO 0 state machine 3,
/// beside the bus programs.
pub mod radio {
    pub use embassy_rp::interrupt::PIO0_IRQ_0 as IRQ;
    pub use embassy_rp::peripherals::{
        PIN_23 as Pwr, PIN_24 as Dio, PIN_25 as Cs, PIN_29 as Clk, PIO0 as Pio,
    };
    pub const SM: usize = 3;
    pub const NAME: &str = "PIO 0 state machine 3";
}
