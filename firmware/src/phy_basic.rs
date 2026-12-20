//! The SCSI bus PHY of the scsi-spork Basic board (HWB-3, HWB-5), first
//! stage: the bus GPIOs held at the levels that leave the bus alone
//! (`spork_pio::basic::SAFE_OUTPUTS`, `SAFE_HIGH`): both role transceivers
//! and the data transceiver receive, the BSY, SEL and RST drivers are
//! released, the arbitration decoder is off with address 0. The board
//! answers no selection yet: [`BasicTargetPhy::wait_selection`] never
//! returns, and the transfer calls end with a time-out. The target
//! programs of `spork_pio::basic::target` take over in a later stage.

use core::marker::PhantomData;

use embassy_rp::pac;
use scsi_target::{BusDelays, BusError, Phase, TargetPhy};

use crate::board::basic as pins;
use crate::profile::Profile;

const SIO_FUNC: u8 = pac::io::vals::Gpio0ctrlFuncsel::SIOB_PROC_0 as u8;

/// The bus GPIOs at their safe levels, outputs set before they are
/// enabled, every pad an input as well.
pub fn safe_levels() {
    let out = pac::SIO.gpio_out(0);
    out.value_set().write_value(pins::SAFE_HIGH);
    out.value_clr()
        .write_value(pins::SAFE_OUTPUTS & !pins::SAFE_HIGH);
    let (_, arb_mask) = pins::arb_address(0);
    pac::SIO.gpio_out(1).value_clr().write_value(arb_mask);
    let bus = (0..32).filter(|g| pins::BUS_PINS & 1 << g != 0);
    let arb = (32..48).filter(|g| arb_mask & 1 << (g - 32) != 0);
    for gpio in bus.chain(arb) {
        pac::PADS_BANK0.gpio(gpio).modify(|w| {
            w.set_ie(true);
            w.set_od(false);
            w.set_iso(false);
        });
        pac::IO_BANK0
            .gpio(gpio)
            .ctrl()
            .write(|w| w.set_funcsel(SIO_FUNC));
    }
    let oe = pac::SIO.gpio_oe(0);
    oe.value_clr()
        .write_value(pins::BUS_PINS & !pins::SAFE_OUTPUTS);
    oe.value_set().write_value(pins::SAFE_OUTPUTS);
    pac::SIO.gpio_oe(1).value_set().write_value(arb_mask);
}

/// The Basic board's PHY with the interface `main` uses on the v2
/// Desktop's (`phy::V2TargetPhy`).
pub struct BasicTargetPhy<'d> {
    /// The connection profile `main` reports (PLT-160).
    pub prof: Profile,
    _life: PhantomData<&'d ()>,
}

impl BasicTargetPhy<'_> {
    pub fn new() -> Self {
        safe_levels();
        Self {
            prof: Profile::new(),
            _life: PhantomData,
        }
    }

    /// No PIO instructions are free for the initiator; initiator mode does
    /// not run on this board yet.
    pub fn initiator_pio(&self) -> u32 {
        0
    }

    pub fn self_test(&mut self) {}

    pub fn set_parity_check(&mut self, _on: bool) {}

    pub async fn wait_selection(&mut self, _ids: u8) -> Result<u8, BusError> {
        core::future::pending().await
    }

    pub fn bus_wanted(&self) -> bool {
        false
    }

    pub fn arm_early(&mut self, _ids: u8, _delay_us: u32, _late: bool) {}

    pub fn disarm_early(&mut self) -> Option<(u8, bool)> {
        None
    }

    pub fn release_bus(&mut self) {
        safe_levels();
    }

    pub fn set_target(&mut self, _id: u8) {}

    pub async fn respond_after_early(&mut self, _xebec: bool) -> Result<(), BusError> {
        Err(BusError::Timeout)
    }

    pub async fn respond(
        &mut self,
        _delay_us: u32,
        _target: u8,
        _late: bool,
        _xebec: bool,
    ) -> Result<Option<bool>, BusError> {
        Err(BusError::Timeout)
    }
}

impl TargetPhy for BasicTargetPhy<'_> {
    async fn receive(&mut self, _phase: Phase, _buf: &mut [u8]) -> Result<(), BusError> {
        Err(BusError::Timeout)
    }

    async fn send(&mut self, _phase: Phase, _data: &[u8]) -> Result<(), BusError> {
        Err(BusError::Timeout)
    }

    fn atn(&self) -> bool {
        false
    }

    fn set_transfer_mode(&mut self, _period: u8, _offset: u8, _width_exponent: u8) {}

    fn set_delays(&mut self, _delays: BusDelays) {}

    async fn release(&mut self) {
        safe_levels();
    }
}
