//! The eject buttons of the v2 board from 2023_09a on: button 1 on
//! GPIO17, button 2 on GPIO16, active low with pull-ups, read while
//! `DisableI2C` is set (PLT-090, PLT-090b). Button 1 is absent while bus
//! reset sensing takes GPIO17. The main loop samples them between
//! commands; a press found during a command is acted on after it
//! (DSK-84).

use embassy_rp::Peri;
use embassy_rp::gpio::{Input, Pull};
use embassy_rp::peripherals::{PIN_16, PIN_17};
use embassy_time::{Duration, Instant};
use spork_disk::eject::{Button, Press};

/// Time between samples; the debounce time is five of them.
const PERIOD: Duration = Duration::from_millis(10);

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

    /// Samples the buttons when a sample is due and `on`: button 1 or 2 and
    /// its press when one completes.
    #[inline(never)]
    pub fn poll(&mut self, on: bool) -> Option<(u8, Press)> {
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
