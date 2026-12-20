//! scsi-spork Basic board (RP2350B, `hardware/scsi-spork-basic`): pin
//! table and PIO programs in `spork_pio::basic`.

pub use spork_pio::basic::*;

/// The bus lines around the PIO programs (`crate::phy`).
#[path = "basic_bus.rs"]
pub mod bus;

/// The board's name in the log and the status.
pub const NAME: &str = "scsi-spork Basic";

/// The board has a 50-pin connector, no SCA (WEB-108b).
pub const SCA: bool = false;

/// The status LED (HWB-51), low: on.
pub type LedPin = embassy_rp::peripherals::PIN_37;
pub const LED_GPIO: u32 = LED_STATUS_N as u32;
pub const LED_ACTIVE_LOW: bool = true;

/// The SD card (HWB-20): CLK on GPIO25 from PWM slice 4, channel B.
pub mod sd {
    pub use embassy_rp::peripherals::{
        PIN_25 as Clk, PIN_26 as Cmd, PIN_27 as D0, PIN_28 as D1, PIN_29 as D2, PIN_30 as D3,
        PWM_SLICE4 as Pwm,
    };
    pub const PWM_SLICE: usize = 4;
    pub const PWM_CHANNEL_B: bool = true;

    /// The PWM slice driving CLK.
    pub fn pwm<'d>(
        slice: embassy_rp::Peri<'d, Pwm>,
        clk: embassy_rp::Peri<'d, Clk>,
    ) -> embassy_rp::pwm::Pwm<'d> {
        embassy_rp::pwm::Pwm::new_output_b(slice, clk, embassy_rp::pwm::Config::default())
    }
}

/// The update feed's board family (PLT-114a).
pub const FAMILY: &str = "basic";

/// The RM2 radio module when fitted (HWB-30): GPIO 40 to 43, the same
/// lines as on Luxus with WL_ON on GPIO43. PIO 2 drives it with its GPIO
/// base at 16; PIO 0 holds the bus programs on GPIO 0 to 24.
pub mod radio {
    pub use embassy_rp::interrupt::PIO2_IRQ_0 as IRQ;
    pub use embassy_rp::peripherals::{
        PIN_40 as Dio, PIN_41 as Cs, PIN_42 as Clk, PIN_43 as Pwr, PIO2 as Pio,
    };
    pub const SM: usize = 0;
    pub const NAME: &str = "PIO 2 state machine 0";
}
