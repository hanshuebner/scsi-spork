//! The Basic board's bus lines around the PIO programs (`crate::phy`):
//! the role and data directions, the BSY driver, the phase lines and the
//! SEL and RST receivers (HWB-3, HWB-5).
//!
//! Unlike the v2 Desktop, BSY switches no role: [`TGT_DIR`] high makes
//! IO, CD, MSG and REQ drive the bus from their GPIOs, which hold the
//! released level before it goes high (the transceiver drives both
//! levels). SEL, BSY and RST have receivers of their own, always enabled,
//! so C/D is a line like the others and RST is always sensed. The
//! initiator half (ACK, ATN) receives throughout ([`INI_DIR`] low), the
//! SEL and RST drivers stay released and the arbitration decoder off.

use embassy_rp::Peri;
use embassy_rp::gpio::{Flex, Input, Level, Output, Pull};
use embassy_rp::pac;
use embassy_rp::peripherals::{
    PIN_0, PIN_1, PIN_2, PIN_3, PIN_4, PIN_5, PIN_6, PIN_7, PIN_8, PIN_9, PIN_10, PIN_11, PIN_12,
    PIN_13, PIN_14, PIN_15, PIN_16, PIN_17, PIN_18, PIN_19, PIN_20, PIN_21, PIN_22, PIN_23, PIN_24,
    PIO0,
};
use embassy_rp::pio::{Common, Pin};

use super::*;

/// REQ, ACK and ATN as GPIO bank 0 reads them.
pub const REQ_GPIO: u8 = REQ;
pub const ACK_GPIO: u8 = ACK;
pub const ATN_GPIO: u8 = ATN;
/// SEL and RST as their receivers show them.
pub const SEL_GPIO: usize = SEL_IN as usize;
pub const RST_GPIO: usize = RST_IN as usize;

const PHASE_LINES: u32 = 1 << CD | 1 << MSG | 1 << IO;

/// DB0–DB7 and DBP.
pub type DataPins<'d> = (
    Peri<'d, PIN_16>,
    Peri<'d, PIN_17>,
    Peri<'d, PIN_18>,
    Peri<'d, PIN_19>,
    Peri<'d, PIN_20>,
    Peri<'d, PIN_21>,
    Peri<'d, PIN_22>,
    Peri<'d, PIN_23>,
    Peri<'d, PIN_24>,
);

/// The board pins the PHY uses: GPIO 0 to 24.
pub struct Pins<'d> {
    pub db: DataPins<'d>,
    pub tgt_dir: Peri<'d, PIN_0>,
    pub io: Peri<'d, PIN_1>,
    pub cd: Peri<'d, PIN_2>,
    pub msg: Peri<'d, PIN_3>,
    pub req: Peri<'d, PIN_4>,
    pub ack: Peri<'d, PIN_5>,
    pub atn: Peri<'d, PIN_6>,
    pub ini_dir: Peri<'d, PIN_7>,
    pub rst_in: Peri<'d, PIN_8>,
    pub sel_in: Peri<'d, PIN_9>,
    pub bsy_in: Peri<'d, PIN_10>,
    pub rst_out: Peri<'d, PIN_11>,
    pub sel_out: Peri<'d, PIN_12>,
    pub bsy_out: Peri<'d, PIN_13>,
    pub arb_en: Peri<'d, PIN_14>,
    pub db_dir: Peri<'d, PIN_15>,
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
    tgt_dir: Output<'d>,
    db_dir: Output<'d>,
    bsy: Output<'d>,
    cd: Flex<'d>,
    msg: Flex<'d>,
    io: Flex<'d>,
    ack: Input<'d>,
    atn: Input<'d>,
    sel: Input<'d>,
    /// Read by the selection program as its jump pin.
    _bsy_in: Input<'d>,
    /// Held at their safe levels: the initiator half receiving, the SEL
    /// and RST drivers released, the arbitration decoder off.
    _held: [Output<'d>; 4],
}

/// The PIO pins (DB0–DB7 and DBP, REQ), the CPU's lines, all idle (every
/// direction receiving, BSY released), and the RST receiver.
pub fn split<'d>(common: &mut Common<'d, PIO0>, p: Pins<'d>) -> Split<'d> {
    // The arbitration address on bank 1 at 0; ARB_EN low keeps it off.
    let (_, arb_mask) = arb_address(0);
    pac::SIO.gpio_out(1).value_clr().write_value(arb_mask);
    pac::SIO.gpio_oe(1).value_set().write_value(arb_mask);
    for gpio in (32..48).filter(|g| arb_mask & 1 << (g - 32) != 0) {
        pac::PADS_BANK0.gpio(gpio).modify(|w| {
            w.set_od(false);
            w.set_iso(false);
        });
        pac::IO_BANK0
            .gpio(gpio)
            .ctrl()
            .write(|w| w.set_funcsel(pac::io::vals::Gpio0ctrlFuncsel::SIOB_PROC_0 as u8));
    }
    let held = [
        Output::new(p.ini_dir, Level::Low),
        Output::new(p.arb_en, Level::Low),
        Output::new(p.sel_out, Level::High),
        Output::new(p.rst_out, Level::High),
    ];
    let tgt_dir = Output::new(p.tgt_dir, Level::Low);
    let db_dir = Output::new(p.db_dir, Level::Low);
    let bsy = Output::new(p.bsy_out, Level::High);
    let mut cd = Flex::new(p.cd);
    let mut msg = Flex::new(p.msg);
    let mut io = Flex::new(p.io);
    for f in [&mut cd, &mut msg, &mut io] {
        f.set_pull(Pull::None);
        f.set_as_input();
    }
    let ack = Input::new(p.ack, Pull::None);
    let atn = Input::new(p.atn, Pull::None);
    let sel = Input::new(p.sel_in, Pull::None);
    let bsy_in = Input::new(p.bsy_in, Pull::None);
    let mut rst = Flex::new(p.rst_in);
    rst.set_pull(Pull::None);
    rst.set_as_input();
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
        tgt_dir,
        db_dir,
        bsy,
        cd,
        msg,
        io,
        ack,
        atn,
        sel,
        _bsy_in: bsy_in,
        _held: held,
    };
    (data, req, lines, Some((rst, RST_GPIO)))
}

impl Lines<'_> {
    pub fn sel(&self) -> bool {
        self.sel.is_low()
    }

    pub fn ack(&self) -> bool {
        self.ack.is_low()
    }

    pub fn atn(&self) -> bool {
        self.atn.is_low()
    }

    /// The answer to a selection after REQ is driven released: IO, CD and
    /// MSG hold the released level, the target half drives, then BSY is
    /// asserted.
    pub fn assert_bsy(&mut self) {
        for f in [&mut self.cd, &mut self.msg, &mut self.io] {
            f.set_high();
            f.set_as_output();
        }
        self.tgt_dir.set_high();
        self.bsy.set_low();
    }

    /// SEL went after BSY; C/D has been driven since BSY.
    pub fn sel_released(&mut self) {}

    /// The data transceiver drives the bus, or receives.
    pub fn drive_data(&mut self, drive: bool) {
        if drive {
            self.db_dir.set_high();
        } else {
            self.db_dir.set_low();
        }
    }

    /// Every direction receiving, BSY released; the phase lines read the
    /// bus. REQ is the PHY's.
    pub fn release(&mut self) {
        self.db_dir.set_low();
        self.tgt_dir.set_low();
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
    let asserted = u32::from(msg) << MSG | u32::from(cd) << CD | u32::from(io) << IO;
    let levels = !asserted & PHASE_LINES;
    let out = pac::SIO.gpio_out(0);
    let current = out.value().read();
    out.value_xor()
        .write_value((current ^ levels) & PHASE_LINES);
}

/// The interrupt's [`Lines::assert_bsy`], through the SIO registers alone.
pub fn assert_bsy_now() {
    pac::SIO.gpio_out(0).value_set().write_value(PHASE_LINES);
    pac::SIO.gpio_oe(0).value_set().write_value(PHASE_LINES);
    pac::SIO
        .gpio_out(0)
        .value_set()
        .write_value(1u32 << TGT_DIR);
    pac::SIO
        .gpio_out(0)
        .value_clr()
        .write_value(1u32 << BSY_OUT);
}

/// SEL asserted in a GPIO bank 0 read.
pub const fn sel_in(gpio_in: u32) -> bool {
    gpio_in & (1 << SEL_IN) == 0
}

/// Initiator mode's pins (INI-101): [`INI_DIR`] high drives ACK and ATN
/// from their GPIOs, [`TGT_DIR`] low receives IO, CD, MSG and REQ; BSY and
/// SEL through their own drivers and receivers. Levels are active low.
pub mod ini {
    use super::super::{
        ACK, ATN, BSY_OUT as BSY_DRIVER, CD as CD_LINE, DATA_BASE, DATA_MASK, DB_DIR, INI_DIR,
        IO as IO_LINE, MSG as MSG_LINE, REQ as REQ_LINE, SEL_OUT as SEL_DRIVER, TGT_DIR,
    };

    pub const DB0: u32 = DATA_BASE as u32;
    /// DB0–DB7 and DBP.
    pub const DB_MASK: u32 = DATA_MASK;
    /// High: the board drives the data bus.
    pub const DATA_DIR: u32 = DB_DIR as u32;
    pub const CD: u32 = CD_LINE as u32;
    pub const REQ: u32 = REQ_LINE as u32;
    pub const BSY_IN: u32 = super::super::BSY_IN as u32;
    pub const SEL_OUT: u32 = SEL_DRIVER as u32;
    pub const IO: u32 = IO_LINE as u32;
    pub const ACK_OUT: u32 = ACK as u32;
    pub const BSY_OUT: u32 = BSY_DRIVER as u32;
    pub const MSG: u32 = MSG_LINE as u32;
    /// ATN, driven released: initiator mode never asserts it.
    pub const HELD_HIGH: u32 = 1 << ATN;
    /// Direction GPIOs: the target half receives (low first), the
    /// initiator half drives once ACK and ATN hold their levels.
    pub const ROLE_LOW: u32 = 1 << TGT_DIR;
    pub const ROLE_HIGH: u32 = 1 << INI_DIR;
}
