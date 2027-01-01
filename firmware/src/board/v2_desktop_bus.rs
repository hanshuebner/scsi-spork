//! The v2 Desktop's bus lines around the PIO programs (`crate::phy`):
//! BSY, the role it switches, the phase lines, the data transceiver's
//! direction and the SEL and RST sensing, jumpered for target mode (J10
//! on SEL, J11 open).
//!
//! Board behavior this module depends on (from the netlist):
//!
//! - Asserting BSY (GPIO 27 low) enables the MSG, C/D, I/O and REQ drivers
//!   and the ACK and ATN receivers, and disables the MSG, C/D, I/O and REQ
//!   receivers.
//! - The BSY and SEL receivers are always enabled. They feed GPIO 20 (MSG
//!   driver input) and GPIO 18 (C/D driver input) through 1 kΩ, so GPIO 20 is
//!   driven before BSY is asserted, and GPIO 18 stays an input until SEL is
//!   released: C/D follows SEL in that interval, and GPIO 18 shows when SEL
//!   goes away (TGT-14).
//! - The RST receiver output drives the SEL driver on GPIO 21 (see
//!   [`ResetSense`]).

use embassy_rp::Peri;
use embassy_rp::gpio::{Flex, Input, Level, Output, Pull};
use embassy_rp::pac;
use embassy_rp::peripherals::{
    PIN_0, PIN_1, PIN_2, PIN_3, PIN_4, PIN_5, PIN_6, PIN_7, PIN_8, PIN_9, PIN_17, PIN_18, PIN_19,
    PIN_20, PIN_21, PIN_22, PIN_26, PIN_27, PIN_28, PIO0,
};
use embassy_rp::pio::{Common, Pin};

use super::*;

/// REQ, ACK and ATN as GPIO bank 0 reads them during a connection.
pub const REQ_GPIO: u8 = OREQ_IREQ;
pub const ACK_GPIO: u8 = OACK_IACK;
pub const ATN_GPIO: u8 = IATN_IMSG;
/// SEL and RST as the free bus shows them: GPIO 18 and GPIO 21.
pub const SEL_GPIO: usize = 18;
pub const RST_GPIO: usize = 21;

const PHASE_LINES: u32 = 1 << OCD_ISEL | 1 << OMSG_IBSY | 1 << OIO_IIO;

/// How the board senses bus reset (BRD-1a, `docs/hardware/mixed-initiator-target.md`).
pub enum ResetSense<'d> {
    /// GPIO 21 is an input and reads the RST receiver. A bus reset also
    /// asserts SEL through the shared SEL driver.
    Shared,
    /// The RST receiver is wired to GPIO 17; GPIO 21 holds SEL negated.
    Gpio17(Peri<'d, PIN_17>),
    /// GPIO 21 holds SEL negated and bus resets go unseen.
    Off,
}

/// DB0–DB7 and DBP.
pub type DataPins<'d> = (
    Peri<'d, PIN_0>,
    Peri<'d, PIN_1>,
    Peri<'d, PIN_2>,
    Peri<'d, PIN_3>,
    Peri<'d, PIN_4>,
    Peri<'d, PIN_5>,
    Peri<'d, PIN_6>,
    Peri<'d, PIN_7>,
    Peri<'d, PIN_8>,
);

/// The board pins the PHY uses.
pub struct Pins<'d> {
    pub db: DataPins<'d>,
    pub data_dir: Peri<'d, PIN_9>,
    pub cd_sel: Peri<'d, PIN_18>,
    pub req: Peri<'d, PIN_19>,
    pub msg_bsy: Peri<'d, PIN_20>,
    pub sel_rst: Peri<'d, PIN_21>,
    pub io: Peri<'d, PIN_22>,
    pub ack: Peri<'d, PIN_26>,
    pub bsy: Peri<'d, PIN_27>,
    pub atn_msg: Peri<'d, PIN_28>,
    pub reset: ResetSense<'d>,
}

/// What [`split`] gives.
pub type Split<'d> = (
    [Pin<'d, PIO0>; 9],
    Pin<'d, PIO0>,
    Lines<'d>,
    // The RST receiver and its GPIO.
    Option<(Flex<'d>, usize)>,
);

/// The lines the CPU owns.
pub struct Lines<'d> {
    dir: Output<'d>,
    bsy: Output<'d>,
    cd: Flex<'d>,
    msg: Flex<'d>,
    io: Flex<'d>,
    ack: Input<'d>,
    atn: Input<'d>,
    /// GPIO 21 held high, when it does not sense RST.
    _sel_negated: Option<Output<'d>>,
}

/// The PIO pins (DB0–DB7 and DBP, REQ), the CPU's lines, all idle (BSY
/// released, transceiver receiving, phase lines reading the bus), and the
/// RST receiver when the board senses it.
pub fn split<'d>(common: &mut Common<'d, PIO0>, p: Pins<'d>) -> Split<'d> {
    let bsy = Output::new(p.bsy, Level::High);
    let dir = Output::new(p.data_dir, Level::Low);
    let mut cd = Flex::new(p.cd_sel);
    let mut msg = Flex::new(p.msg_bsy);
    let mut io = Flex::new(p.io);
    for f in [&mut cd, &mut msg, &mut io] {
        f.set_pull(Pull::None);
        f.set_as_input();
    }
    // PLT-023: ACK and ATN with pull-ups. GPIO 26 is also the input of
    // the ACK driver, enabled while BSY is released when J11 is fitted;
    // the pull-up holds ACK released then (docs/hardware).
    let ack = Input::new(p.ack, Pull::Up);
    let atn = Input::new(p.atn_msg, Pull::Up);
    let (rst, sel_negated) = match p.reset {
        ResetSense::Shared => {
            let mut f = Flex::new(p.sel_rst);
            f.set_pull(Pull::None);
            f.set_as_input();
            (Some((f, RST_GPIO)), None)
        }
        ResetSense::Gpio17(pin) => {
            let mut f = Flex::new(pin);
            f.set_pull(Pull::None);
            f.set_as_input();
            (Some((f, 17)), Some(Output::new(p.sel_rst, Level::High)))
        }
        ResetSense::Off => (None, Some(Output::new(p.sel_rst, Level::High))),
    };
    let (d0, d1, d2, d3, d4, d5, d6, d7, dp) = p.db;
    let data = [
        common.make_pio_pin(d0),
        common.make_pio_pin(d1),
        common.make_pio_pin(d2),
        common.make_pio_pin(d3),
        common.make_pio_pin(d4),
        common.make_pio_pin(d5),
        common.make_pio_pin(d6),
        common.make_pio_pin(d7),
        common.make_pio_pin(dp),
    ];
    let req = common.make_pio_pin(p.req);
    let lines = Lines {
        dir,
        bsy,
        cd,
        msg,
        io,
        ack,
        atn,
        _sel_negated: sel_negated,
    };
    (data, req, lines, rst)
}

impl Lines<'_> {
    /// SEL asserted: GPIO 18 while BSY is released and until SEL goes
    /// after a selection (TGT-14).
    pub fn sel(&self) -> bool {
        self.cd.is_low()
    }

    pub fn ack(&self) -> bool {
        self.ack.is_low()
    }

    pub fn atn(&self) -> bool {
        self.atn.is_low()
    }

    /// The answer to a selection after REQ is driven released: MSG and
    /// I/O driven released, then BSY asserted, which enables the target
    /// drivers. C/D follows when SEL is released ([`Lines::sel_released`]).
    pub fn assert_bsy(&mut self) {
        for f in [&mut self.msg, &mut self.io] {
            f.set_high();
            f.set_as_output();
        }
        self.bsy.set_low();
    }

    /// SEL went after BSY: GPIO 18 drives C/D from here on.
    pub fn sel_released(&mut self) {
        self.cd.set_high();
        self.cd.set_as_output();
    }

    /// The data transceiver drives the bus, or receives.
    pub fn drive_data(&mut self, drive: bool) {
        if drive {
            self.dir.set_high();
        } else {
            self.dir.set_low();
        }
    }

    /// BSY released and with it the control drivers; the transceiver
    /// receives, the phase lines read the bus. REQ is the PHY's.
    pub fn release(&mut self) {
        self.dir.set_low();
        self.bsy.set_high();
        for f in [&mut self.cd, &mut self.msg, &mut self.io] {
            f.set_high();
            f.set_as_input();
        }
    }
}

/// Drives MSG, C/D and I/O as asserted (bus level low) with one register
/// write (TGT-22).
pub fn set_phase_lines(msg: bool, cd: bool, io: bool) {
    let asserted =
        u32::from(msg) << OMSG_IBSY | u32::from(cd) << OCD_ISEL | u32::from(io) << OIO_IIO;
    let levels = !asserted & PHASE_LINES;
    let out = pac::SIO.gpio_out(0);
    let current = out.value().read();
    out.value_xor()
        .write_value((current ^ levels) & PHASE_LINES);
}

/// The interrupt's [`Lines::assert_bsy`], through the SIO registers alone.
pub fn assert_bsy_now() {
    let lines = 1u32 << OMSG_IBSY | 1u32 << OIO_IIO;
    pac::SIO.gpio_out(0).value_set().write_value(lines);
    pac::SIO.gpio_oe(0).value_set().write_value(lines);
    pac::SIO.gpio_out(0).value_clr().write_value(1u32 << OBSY);
}

/// SEL asserted in a GPIO bank 0 read, while BSY is released.
pub const fn sel_in(gpio_in: u32) -> bool {
    gpio_in & (1 << OCD_ISEL) == 0
}

/// Initiator mode's pins (INI-101), jumpered for it (J10 on C/D, J11
/// closed). Levels are active low.
pub mod ini {
    use super::super::{DATA_BASE, DATA_MASK};

    pub const DB0: u32 = DATA_BASE as u32;
    /// DB0–DB7 and DBP.
    pub const DB_MASK: u32 = DATA_MASK;
    /// High: the board drives the data bus.
    pub const DATA_DIR: u32 = 9;
    pub const CD: u32 = 18;
    pub const REQ: u32 = 19;
    pub const BSY_IN: u32 = 20;
    pub const SEL_OUT: u32 = 21;
    pub const IO: u32 = 22;
    pub const ACK_OUT: u32 = 26;
    pub const BSY_OUT: u32 = 27;
    pub const MSG: u32 = 28;
    /// Outputs held released (high) besides SEL, ACK and BSY: none.
    pub const HELD_HIGH: u32 = 0;
    /// Direction GPIOs: low first, high once the outputs hold their
    /// levels. The v2 Desktop has none; BSY released is its initiator role.
    pub const ROLE_LOW: u32 = 0;
    pub const ROLE_HIGH: u32 = 0;
}
