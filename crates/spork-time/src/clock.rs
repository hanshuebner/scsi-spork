//! The clock (PLT-190, PLT-191): UTC as an offset to the monotonic count,
//! set by the most preferred source seen since start-up.

/// Where the time came from, most preferred first (PLT-191).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Ntp,
    Browser,
    Rtc,
    /// Kept across a restart without power loss.
    Kept,
    /// Estimated from the SD card (PLT-191b).
    Estimate,
}

impl Source {
    /// The name in log lines and on the status page (PLT-195, PLT-199).
    pub const fn name(self) -> &'static str {
        match self {
            Source::Ntp => "NTP",
            Source::Browser => "browser",
            Source::Rtc => "RTC",
            Source::Kept => "kept across the restart",
            Source::Estimate => "estimated from the SD card",
        }
    }
}

/// What offering a time did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The clock had no time, or a less preferred source had set it.
    Set,
    /// The same source corrected the time by this many milliseconds.
    Corrected(i64),
    /// Kept: a more preferred source set the time, or the change was
    /// below the source's threshold.
    Kept,
}

/// The time of day as an offset to a monotonic microsecond count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    /// UTC microseconds minus the monotonic count.
    offset_us: i64,
    source: Option<Source>,
}

impl Clock {
    pub const fn new() -> Clock {
        Clock {
            offset_us: 0,
            source: None,
        }
    }

    /// The source of the time; `None` while there is none.
    pub const fn source(&self) -> Option<Source> {
        self.source
    }

    /// UTC microseconds at monotonic count `mono_us`, while set.
    pub const fn utc_us(&self, mono_us: u64) -> Option<i64> {
        match self.source {
            Some(_) => Some(mono_us as i64 + self.offset_us),
            None => None,
        }
    }

    /// Offers `utc_us` from `source`, measured at monotonic count
    /// `mono_us`. A less preferred source than the one that set the time
    /// is ignored; a browser time changes a browser time only by more
    /// than 2 s (PLT-191a); NTP corrects itself at any size (PLT-195);
    /// an estimate applies only to a clock without a time (PLT-191b).
    pub fn offer(&mut self, source: Source, utc_us: i64, mono_us: u64) -> Outcome {
        let offset = utc_us - mono_us as i64;
        let step_ms = (offset - self.offset_us) / 1000;
        let outcome = match self.source {
            None => Outcome::Set,
            Some(cur) if source > cur => return Outcome::Kept,
            Some(cur) if source < cur => Outcome::Set,
            Some(_) if source == Source::Estimate => return Outcome::Kept,
            Some(_) if source == Source::Browser && step_ms.abs() <= 2000 => return Outcome::Kept,
            Some(_) => Outcome::Corrected(step_ms),
        };
        self.offset_us = offset;
        self.source = Some(source);
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_796_823_312_000_000;

    #[test]
    fn plt_190_offset_to_the_monotonic_count() {
        let mut c = Clock::new();
        assert_eq!(c.utc_us(5), None);
        assert_eq!(c.offer(Source::Browser, T, 1_000_000), Outcome::Set);
        assert_eq!(c.utc_us(3_000_000), Some(T + 2_000_000));
        assert_eq!(c.source(), Some(Source::Browser));
    }

    #[test]
    fn plt_191_preference_and_thresholds() {
        let mut c = Clock::new();
        assert_eq!(
            c.offer(Source::Estimate, T - 3_600_000_000, 0),
            Outcome::Set
        );
        // A second estimate (the next card load) leaves it.
        assert_eq!(c.offer(Source::Estimate, T, 0), Outcome::Kept);
        // The browser replaces the estimate.
        assert_eq!(c.offer(Source::Browser, T, 0), Outcome::Set);
        // Another estimate no longer applies.
        assert_eq!(c.offer(Source::Estimate, T + 99, 0), Outcome::Kept);
        // A browser time within 2 s changes nothing; beyond, it corrects.
        assert_eq!(c.offer(Source::Browser, T + 1_500_000, 0), Outcome::Kept);
        assert_eq!(
            c.offer(Source::Browser, T + 3_000_000, 0),
            Outcome::Corrected(3000)
        );
        // NTP wins, and the browser no longer applies.
        assert_eq!(c.offer(Source::Ntp, T + 10, 0), Outcome::Set);
        assert_eq!(c.offer(Source::Browser, T + 9_000_000, 0), Outcome::Kept);
        assert_eq!(c.offer(Source::Ntp, T + 20_010, 0), Outcome::Corrected(20));
        assert_eq!(c.utc_us(0), Some(T + 20_010));
    }
}
