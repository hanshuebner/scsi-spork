//! The status LED (PLT-LED): blink codes (PLT-083), the eject pattern
//! (DSK-80), the network blinks (NET-14), polarity and off (PLT-083b),
//! and from these and the bus activity (PLT-082) the output to drive at
//! a given time. Times are milliseconds on the caller's clock.

#![no_std]

/// How the LED is driven (PLT-083b).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// Lit while selected and during a pattern's pulses.
    #[default]
    Normal,
    /// The output inverted: lit while idle.
    Inverted,
    /// Dark; the pin is released.
    Off,
}

impl Mode {
    /// The mode of `InvertStatusLED` and `DisableStatusLED`; off wins.
    pub const fn of(invert: bool, disable: bool) -> Mode {
        match (disable, invert) {
            (true, _) => Mode::Off,
            (false, true) => Mode::Inverted,
            (false, false) => Mode::Normal,
        }
    }
}

/// What to do with the LED's output.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Drive {
    /// Drive this level: `true` is high.
    Level(bool),
    /// Release the pin (input); a CYW43 GPIO is driven low.
    Release,
}

impl Drive {
    /// The level a CYW43 GPIO is set to.
    pub const fn high(self) -> bool {
        matches!(self, Drive::Level(true))
    }
}

/// A timed pattern: `lead` dark, `pulses` × (`on` lit, `off` dark),
/// `tail` dark. It overrides the activity while it runs (PLT-083).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pattern {
    lead: u16,
    on: u16,
    off: u16,
    pulses: u16,
    tail: u16,
}

impl Pattern {
    /// Blink code `n` (PLT-083): 250 ms dark, `n` × (250 ms lit, 250 ms
    /// dark), 1250 ms dark.
    pub const fn code(n: u8) -> Pattern {
        Pattern {
            lead: 250,
            on: 250,
            off: 250,
            pulses: n as u16,
            tail: 1250,
        }
    }

    /// The eject pattern (DSK-80): `times` pulses of half the period lit
    /// and half dark; at least 1 ms each.
    pub fn eject(times: u32, period_ms: u32) -> Pattern {
        let half = (period_ms / 2).clamp(1, u32::from(u16::MAX)) as u16;
        Pattern {
            lead: 0,
            on: half,
            off: half,
            pulses: times.min(u32::from(u16::MAX)) as u16,
            tail: 0,
        }
    }

    /// NET-14: one long blink at network init.
    pub const NET_INIT: Pattern = Pattern::pulses(1, 200);
    /// NET-14: one short blink when a join starts.
    pub const NET_JOIN: Pattern = Pattern::pulses(1, 75);
    /// NET-14: three short blinks on connection.
    pub const NET_JOINED: Pattern = Pattern::pulses(3, 75);

    const fn pulses(pulses: u16, ms: u16) -> Pattern {
        Pattern {
            lead: 0,
            on: ms,
            off: ms,
            pulses,
            tail: 0,
        }
    }

    /// Its length in milliseconds.
    pub const fn len_ms(&self) -> u32 {
        self.lead as u32
            + self.pulses as u32 * (self.on as u32 + self.off as u32)
            + self.tail as u32
    }

    /// Lit at `t` ms after its start, and the time after its start of
    /// the next change; `None` from its end on.
    pub fn at(&self, t: u32) -> Option<(bool, u32)> {
        let lead = u32::from(self.lead);
        let on = u32::from(self.on);
        let period = on + u32::from(self.off);
        let pulses_end = lead + u32::from(self.pulses) * period;
        let end = self.len_ms();
        if t >= end {
            None
        } else if t < lead {
            Some((false, lead))
        } else if t < pulses_end {
            let k = (t - lead) / period;
            let start = lead + k * period;
            if t - start < on {
                Some((true, start + on))
            } else {
                Some((false, start + period))
            }
        } else {
            Some((false, end))
        }
    }
}

/// The LED's state: its mode, the running pattern with its start, and
/// one pattern queued behind it. Times are on a millisecond clock that
/// wraps; the callers read it under the same lock as the state, so no
/// time is before a pattern's start.
#[derive(Clone, Copy, Debug, Default)]
pub struct Led {
    mode: Mode,
    current: Option<(Pattern, u32)>,
    next: Option<Pattern>,
}

impl Led {
    pub const fn new() -> Led {
        Led {
            mode: Mode::Normal,
            current: None,
            next: None,
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Starts `p` at `now`, replacing a running or queued pattern
    /// (PLT-083).
    pub fn show(&mut self, p: Pattern, now: u32) {
        self.current = (p.len_ms() > 0).then_some((p, now));
        self.next = None;
    }

    /// Starts `p` when the running pattern ends, at once when none runs.
    pub fn queue(&mut self, p: Pattern, now: u32) {
        if self.running(now) {
            self.next = Some(p);
        } else {
            self.show(p, now);
        }
    }

    /// Ends the patterns that are over at `now` and starts the queued one
    /// at the end of the one before. Out of line, as is [`Led::output`]:
    /// the firmware's flash is tight and every query calls them.
    #[inline(never)]
    fn advance(&mut self, now: u32) {
        while let Some((p, start)) = self.current {
            let len = p.len_ms();
            if now.wrapping_sub(start) < len {
                return;
            }
            self.current = self.next.take().map(|n| (n, start.wrapping_add(len)));
        }
    }

    /// A pattern runs at `now`.
    pub fn running(&mut self, now: u32) -> bool {
        self.advance(now);
        self.current.is_some()
    }

    /// Milliseconds until the running and the queued pattern have ended.
    pub fn remaining(&mut self, now: u32) -> u32 {
        self.advance(now);
        match self.current {
            Some((p, start)) => {
                p.len_ms() - now.wrapping_sub(start) + self.next.map_or(0, |n| n.len_ms())
            }
            None => 0,
        }
    }

    /// The output at `now` with the bus `active` (PLT-082), and the
    /// milliseconds until its next change while the activity stays;
    /// `u32::MAX` when none is due.
    #[inline(never)]
    pub fn output(&mut self, active: bool, now: u32) -> (Drive, u32) {
        self.advance(now);
        let (lit, wait) = match self.current {
            Some((p, start)) => {
                let t = now.wrapping_sub(start);
                match p.at(t) {
                    Some((lit, at)) => (lit, at - t),
                    None => (active, u32::MAX),
                }
            }
            None => (active, u32::MAX),
        };
        let drive = match self.mode {
            Mode::Normal => Drive::Level(lit),
            Mode::Inverted => Drive::Level(!lit),
            Mode::Off => Drive::Release,
        };
        (drive, wait)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec::Vec;

    use super::*;

    /// The lit level of `p` each 50 ms from its start.
    fn trace(p: Pattern) -> Vec<bool> {
        (0..p.len_ms())
            .step_by(50)
            .map(|t| p.at(t).unwrap().0)
            .collect()
    }

    #[test]
    fn plt_083_blink_code_has_lead_pulses_and_tail() {
        let p = Pattern::code(2);
        assert_eq!(p.len_ms(), 2 * 500 + 1500);
        let lit: Vec<u32> = (0..p.len_ms()).filter(|&t| p.at(t).unwrap().0).collect();
        assert_eq!(lit.first(), Some(&250));
        assert_eq!(lit.len(), 500);
        assert!(p.at(499).unwrap().0 && !p.at(500).unwrap().0);
        assert!(p.at(750).unwrap().0 && !p.at(1000).unwrap().0);
        assert_eq!(p.at(1000), Some((false, 1250)));
        assert_eq!(p.at(1250), Some((false, 2500)));
        assert_eq!(p.at(2500), None);
    }

    #[test]
    fn plt_083_next_change_is_the_next_edge() {
        let p = Pattern::code(1);
        assert_eq!(p.at(0), Some((false, 250)));
        assert_eq!(p.at(300), Some((true, 500)));
        assert_eq!(p.at(500), Some((false, 750)));
        assert_eq!(p.at(800), Some((false, 2000)));
    }

    #[test]
    fn dsk_80_eject_blinks_times_with_half_period() {
        let p = Pattern::eject(20, 50);
        assert_eq!(p.len_ms(), 1000);
        let lit: Vec<u32> = (0..1000).filter(|&t| p.at(t).unwrap().0).collect();
        assert_eq!(lit.len(), 500);
        assert_eq!(p.at(0), Some((true, 25)));
        assert_eq!(p.at(25), Some((false, 50)));
        assert_eq!(p.at(975), Some((false, 1000)));
        let p = Pattern::eject(3, 400);
        assert_eq!(
            trace(p),
            [true, true, true, true, false, false, false, false].repeat(3)
        );
    }

    #[test]
    fn dsk_80_eject_with_tiny_period_or_no_blinks() {
        assert_eq!(Pattern::eject(4, 1).len_ms(), 8);
        let mut led = Led::new();
        led.show(Pattern::eject(0, 50), 0);
        assert!(!led.running(0));
    }

    #[test]
    fn net_14_network_blinks() {
        assert_eq!(Pattern::NET_INIT.at(199), Some((true, 200)));
        assert_eq!(Pattern::NET_JOIN.at(0), Some((true, 75)));
        assert_eq!(Pattern::NET_JOINED.len_ms(), 450);
        let lit = (0..450)
            .filter(|&t| Pattern::NET_JOINED.at(t).unwrap().0)
            .count();
        assert_eq!(lit, 225);
    }

    #[test]
    fn plt_082_activity_shows_when_no_pattern_runs() {
        let mut led = Led::new();
        assert_eq!(led.output(false, 10), (Drive::Level(false), u32::MAX));
        assert_eq!(led.output(true, 10), (Drive::Level(true), u32::MAX));
    }

    #[test]
    fn plt_083_pattern_overrides_activity_until_it_ends() {
        let mut led = Led::new();
        led.show(Pattern::code(1), 1000);
        assert_eq!(led.output(true, 1000), (Drive::Level(false), 250));
        assert_eq!(led.output(false, 1300), (Drive::Level(true), 200));
        assert!(led.running(2999));
        assert_eq!(led.output(true, 3000), (Drive::Level(true), u32::MAX));
        assert!(!led.running(3000));
    }

    #[test]
    fn plt_083_new_pattern_replaces_the_running_one() {
        let mut led = Led::new();
        led.show(Pattern::code(5), 0);
        led.queue(Pattern::NET_INIT, 0);
        led.show(Pattern::eject(2, 100), 300);
        assert_eq!(led.output(false, 300), (Drive::Level(true), 50));
        assert!(!led.running(500));
    }

    #[test]
    fn net_14_queued_pattern_follows_the_running_one() {
        let mut led = Led::new();
        led.show(Pattern::code(1), 0);
        led.queue(Pattern::NET_INIT, 100);
        assert_eq!(led.remaining(100), 1900 + 400);
        assert_eq!(led.output(false, 2000), (Drive::Level(true), 200));
        assert_eq!(led.output(false, 2399), (Drive::Level(false), 1));
        assert!(!led.running(2400));
        led.queue(Pattern::NET_JOIN, 5000);
        assert_eq!(led.output(false, 5000), (Drive::Level(true), 75));
    }

    #[test]
    fn net_14_queued_patterns_long_over_are_skipped() {
        let mut led = Led::new();
        led.show(Pattern::code(1), 0);
        led.queue(Pattern::NET_JOIN, 0);
        assert_eq!(led.output(true, 10_000), (Drive::Level(true), u32::MAX));
        assert_eq!(led.remaining(10_000), 0);
    }

    #[test]
    fn plt_083_times_wrap_around_the_clock() {
        let mut led = Led::new();
        let start = u32::MAX - 100;
        led.show(Pattern::code(1), start);
        assert_eq!(
            led.output(false, start.wrapping_add(300)),
            (Drive::Level(true), 200)
        );
        assert_eq!(led.remaining(start.wrapping_add(300)), 1700);
        assert!(!led.running(start.wrapping_add(2000)));
    }

    #[test]
    fn plt_083b_inverted_lights_while_idle() {
        let mut led = Led::new();
        led.set_mode(Mode::of(true, false));
        assert_eq!(led.output(false, 0).0, Drive::Level(true));
        assert_eq!(led.output(true, 0).0, Drive::Level(false));
        led.show(Pattern::code(1), 0);
        assert_eq!(led.output(false, 300).0, Drive::Level(false));
        assert_eq!(led.output(false, 600).0, Drive::Level(true));
    }

    #[test]
    fn plt_083b_off_releases_the_pin_and_wins_over_invert() {
        assert_eq!(Mode::of(true, true), Mode::Off);
        let mut led = Led::new();
        led.set_mode(Mode::Off);
        assert_eq!(led.output(true, 0).0, Drive::Release);
        led.show(Pattern::code(3), 0);
        assert_eq!(led.output(false, 300).0, Drive::Release);
        assert!(!Drive::Release.high());
    }
}
