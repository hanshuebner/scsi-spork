//! The RST input with a hardware measurement of how long RST is asserted
//! (TGT-31), so that a bus reset on the free bus counts also when it is
//! over before the CPU looks (a Philips P2000C pulses RST for 1.2 us, and
//! the wake-up through the executor takes over 5 us): a PWM slice counts
//! system clock cycles while its channel B pin, the RST input, is low,
//! and its wrap flag latches once the filter time is reached.
//!
//! The count adds up over several short pulses. Each falling edge wakes
//! the waiting task, which starts the count anew when it finds RST
//! released, so only pulses within one wake-up add up.

use embassy_rp::gpio::Flex;
use embassy_rp::pac;

/// The PWM function of a GPIO (RP2040 and RP2350 datasheets, GPIO
/// functions: F4).
const PWM_FUNC: u8 = 4;

#[derive(Clone, Copy)]
struct Meter {
    slice: usize,
}

/// The RST input, low while RST is asserted.
pub struct Rst<'d> {
    pin: Flex<'d>,
    meter: Option<Meter>,
}

impl<'d> Rst<'d> {
    /// `pin` is GPIO `gpio`, an input. A bus reset is RST asserted for
    /// `filter_cycles` system clock cycles. A GPIO on PWM channel A
    /// cannot gate a counter and works without the measurement.
    #[inline(never)]
    pub fn new(pin: Flex<'d>, gpio: usize, filter_cycles: u32) -> Self {
        let meter = (gpio % 2 == 1 && gpio < 30).then(|| Meter::start(gpio, filter_cycles));
        Rst { pin, meter }
    }

    #[inline(always)]
    pub fn asserted(&self) -> bool {
        // The meter inverts the pin's input, which the SIO reads too; the
        // edge and level bits of the GPIO interrupt show the pad.
        self.pin.is_low() != self.meter.is_some()
    }

    pub async fn wait_for_falling_edge(&mut self) {
        self.pin.wait_for_falling_edge().await;
    }

    pub async fn wait_for_low(&mut self) {
        self.pin.wait_for_low().await;
    }

    /// RST was asserted for the filter time since [`Rst::restart`].
    #[inline(never)]
    pub fn measured(&self) -> bool {
        self.meter
            .is_some_and(|m| pac::PWM.intr().read().0 & 1 << m.slice != 0)
    }

    /// Starts the measurement anew.
    #[inline(never)]
    pub fn restart(&self) {
        if let Some(m) = self.meter {
            m.restart();
        }
    }
}

impl Meter {
    fn start(gpio: usize, filter_cycles: u32) -> Self {
        let slice = gpio / 2 % 8;
        let ch = pac::PWM.ch(slice);
        // Written while the slice is off: a running one takes a new top
        // only at its next wrap.
        ch.csr()
            .write(|w| w.set_divmode(pac::pwm::vals::Divmode::LEVEL));
        ch.div().write(|w| w.set_int(1));
        ch.top().write(|w| w.set_top((filter_cycles - 1) as u16));
        // Channel B is an input in this mode: the pin stays undriven. The
        // counter runs while the input is high, so the input is inverted.
        pac::IO_BANK0.gpio(gpio).ctrl().modify(|w| {
            w.set_inover(pac::io::vals::Inover::INVERT);
            w.set_funcsel(PWM_FUNC);
        });
        let meter = Meter { slice };
        meter.restart();
        ch.csr().modify(|w| w.set_en(true));
        meter
    }

    fn restart(self) {
        pac::PWM.ch(self.slice).ctr().write(|w| w.set_ctr(0));
        pac::PWM
            .intr()
            .write_value(pac::pwm::regs::Intr(1 << self.slice));
    }
}
