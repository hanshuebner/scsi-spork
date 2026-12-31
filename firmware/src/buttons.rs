//! The eject buttons of the v2 board from 2023_09a on: button 1 on
//! GPIO17, button 2 on GPIO16, active low with pull-ups, read while
//! `DisableI2C` is set (PLT-090, PLT-090b). Button 1 is absent while bus
//! reset sensing takes GPIO17. The main loop samples them between
//! commands; a press found during a command is acted on after it
//! (DSK-84). GPIO16 is also the input of the image switch (DSK-120),
//! which connects it to ground while closed.

use core::sync::atomic::{AtomicU8, Ordering};

use embassy_rp::Peri;
use embassy_rp::gpio::{Input, Pull};
use embassy_rp::peripherals::{PIN_16, PIN_17};
use embassy_time::{Duration, Instant};
use spork_disk::eject::{Button, Press};

/// Time between samples; the debounce time is five of them.
const PERIOD: Duration = Duration::from_millis(10);

/// The image switch as last read: 0 without its input, 1 open, 2 closed.
static SWITCH: AtomicU8 = AtomicU8::new(0);

/// Whether the image switch is closed (DSK-120); `None` on a board or
/// build without its input.
pub fn image_switch() -> Option<bool> {
    match SWITCH.load(Ordering::Relaxed) {
        0 => None,
        s => Some(s == 2),
    }
}

pub struct Buttons {
    pins: [Option<Input<'static>>; 2],
    state: [Button; 2],
    next: Instant,
    /// A press of button 2 that completed with one of button 1.
    pending: Option<(u8, Press)>,
}

impl Buttons {
    /// `button2` is absent while GPIO16 carries the UART log of a board
    /// before 2023_09a (PLT-011).
    pub fn new(
        button1: Option<Peri<'static, PIN_17>>,
        button2: Option<Peri<'static, PIN_16>>,
    ) -> Self {
        Buttons {
            pins: [
                button1.map(|p| Input::new(p, Pull::Up)),
                button2.map(|p| Input::new(p, Pull::Up)),
            ],
            state: [Button::new(); 2],
            next: Instant::now(),
            pending: None,
        }
    }

    /// Reads the image switch for [`image_switch`].
    pub fn read_switch(&self) {
        let state = self.pins[1]
            .as_ref()
            .map_or(0, |p| if p.is_low() { 2 } else { 1 });
        SWITCH.store(state, Ordering::Relaxed);
    }

    /// Samples the buttons when a sample is due and `on`: button 1 or 2 and
    /// its press when one completes. With `switched` the pin of button 2
    /// belongs to the image switch (DSK-124).
    #[inline(never)]
    pub fn poll(&mut self, on: bool, switched: bool) -> Option<(u8, Press)> {
        if let Some(p) = self.pending.take() {
            return Some(p);
        }
        let now = Instant::now();
        if !on || now < self.next {
            return None;
        }
        self.next = now + PERIOD;
        let ms = now.as_millis() as u32;
        let mut press = None;
        for (i, (pin, state)) in self.pins.iter().zip(&mut self.state).enumerate() {
            if i == 1 && switched {
                continue;
            }
            if let Some(pin) = pin
                && let Some(p) = state.sample(pin.is_low(), ms)
            {
                if press.is_none() {
                    press = Some((1 << i, p));
                } else {
                    self.pending = Some((1 << i, p));
                }
            }
        }
        press
    }

    /// When the next sample is due; far ahead while the buttons are off.
    pub fn deadline(&self, on: bool) -> Instant {
        if on { self.next } else { Instant::MAX }
    }
}
