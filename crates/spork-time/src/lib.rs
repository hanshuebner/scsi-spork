//! Time of day (PLT-TIM): the clock with its sources and their preference
//! (PLT-190, PLT-191), the calendar, POSIX time zones (PLT-197), the
//! text forms of log lines and messages (PLT-071, PLT-195), and FAT and
//! exFAT timestamps (PLT-198, PLT-191b).
//!
//! Times are UTC microseconds or milliseconds since 1970-01-01. The
//! firmware keeps a [`Clock`] next to its monotonic count and asks it for
//! the time; everything here is plain arithmetic, tested on the host.

#![no_std]

#[cfg(test)]
extern crate std;

mod civil;
mod clock;
pub mod dns;
mod fat;
pub mod sntp;
mod tz;

pub use civil::{DateTime, days_from_civil};
pub use clock::{Clock, Outcome, Source};
pub use fat::{FatStamp, UNSET as UNSET_STAMP};
pub use tz::Tz;

use core::fmt;

/// `2026-12-09 14:35:12.345`: local time with milliseconds (PLT-071).
pub struct Local(pub DateTime);

impl fmt::Display for Local {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let d = &self.0;
        write!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            d.year, d.month, d.day, d.hour, d.minute, d.second, d.millis
        )
    }
}

/// `2026-12-09T13:35:12Z`: UTC in ISO 8601, whole seconds (PLT-195).
pub struct IsoUtc(pub DateTime);

impl fmt::Display for IsoUtc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let d = &self.0;
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            d.year, d.month, d.day, d.hour, d.minute, d.second
        )
    }
}

/// Local time of `utc_ms` in zone `tz`.
pub fn local(tz: &Tz, utc_ms: i64) -> DateTime {
    let off = tz.offset_at(utc_ms.div_euclid(1000));
    DateTime::from_unix_ms(utc_ms + i64::from(off) * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::format;

    #[test]
    fn plt_071_local_text_with_milliseconds() {
        let tz = Tz::parse(b"CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        // 2026-12-09 13:35:12.345 UTC is 14:35 in Berlin (winter).
        let ms = 1_796_823_312_345;
        assert_eq!(
            format!("{}", Local(local(&tz, ms))),
            "2026-12-09 14:35:12.345"
        );
        assert_eq!(
            format!("{}", IsoUtc(DateTime::from_unix_ms(ms))),
            "2026-12-09T13:35:12Z"
        );
    }
}
