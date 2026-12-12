//! Supply voltage monitoring (PLT-077): what the readings of the ADC's
//! temperature-sensor channel, used as a 0.7 V reference, put in the log.

/// The reference the temperature sensor gives the ADC, in millivolts.
const REFERENCE_MV: u32 = 700;
/// Below this the supply is low.
const LOW_MV: u32 = 2800;
/// A new minimum is reported when it is this far below the last one.
const STEP_MV: u32 = 50;
/// A drop is reported this long after it is seen, with the lowest reading
/// in that time.
const SETTLE_MS: u64 = 1000;

/// The supply voltage in millivolts from a 12-bit reading of the
/// reference: VDD = 0.7 V × 4096 / reading. `None` for a reading of 0.
pub fn millivolts(reading: u16) -> Option<u32> {
    (reading != 0).then(|| REFERENCE_MV * 4096 / u32::from(reading))
}

/// What a reading puts in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The first reading: `INFO: Pico Voltage: <v>V.`
    First(u32),
    /// A new minimum below 2.8 V: `WARNING: Detected supply voltage drop
    /// to <mV>mV. Verify power supply is adequate.`
    Drop(u32),
}

/// Follows the readings and reports the first one and each new low.
pub struct Monitor {
    started: bool,
    /// The last minimum reported; a drop is reported below it.
    reported: u32,
    /// A drop seen and not reported yet: its lowest reading and when it
    /// is reported.
    pending: Option<(u32, u64)>,
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}

impl Monitor {
    pub const fn new() -> Self {
        Self {
            started: false,
            reported: LOW_MV + STEP_MV,
            pending: None,
        }
    }

    /// A reading of `mv` millivolts at `now_ms`.
    pub fn sample(&mut self, mv: u32, now_ms: u64) -> Option<Event> {
        if !self.started {
            self.started = true;
            return Some(Event::First(mv));
        }
        if mv < LOW_MV && mv + STEP_MV <= self.reported {
            match &mut self.pending {
                Some((low, _)) => *low = (*low).min(mv),
                None => self.pending = Some((mv, now_ms + SETTLE_MS)),
            }
        }
        match self.pending {
            Some((low, due)) if now_ms >= due => {
                self.pending = None;
                self.reported = low;
                Some(Event::Drop(low))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_077_millivolts_from_the_reference() {
        // 0.7 V of 3.3 V reads 869.
        assert_eq!(millivolts(869), Some(3299));
        assert_eq!(millivolts(4095), Some(700));
        assert_eq!(millivolts(0), None);
    }

    #[test]
    fn plt_077_first_reading_is_reported() {
        let mut m = Monitor::new();
        assert_eq!(m.sample(3300, 0), Some(Event::First(3300)));
        assert_eq!(m.sample(3300, 10), None);
    }

    #[test]
    fn plt_077_drop_reported_after_a_second_with_its_lowest_reading() {
        let mut m = Monitor::new();
        m.sample(3300, 0);
        assert_eq!(m.sample(2790, 100), None);
        assert_eq!(m.sample(2700, 600), None);
        assert_eq!(m.sample(3300, 1099), None);
        assert_eq!(m.sample(3300, 1100), Some(Event::Drop(2700)));
        assert_eq!(m.sample(3300, 3000), None);
    }

    #[test]
    fn plt_077_only_new_minimums_50_mv_lower_are_reported() {
        let mut m = Monitor::new();
        m.sample(3300, 0);
        m.sample(2700, 10);
        assert_eq!(m.sample(2700, 1010), Some(Event::Drop(2700)));
        // 20 mV lower: not a new step.
        m.sample(2680, 2000);
        assert_eq!(m.sample(2680, 3500), None);
        m.sample(2650, 4000);
        assert_eq!(m.sample(3300, 5000), Some(Event::Drop(2650)));
    }

    #[test]
    fn plt_077_above_2_8_v_is_not_a_drop() {
        let mut m = Monitor::new();
        m.sample(3300, 0);
        assert_eq!(m.sample(2810, 10), None);
        assert_eq!(m.sample(2810, 5000), None);
    }
}
