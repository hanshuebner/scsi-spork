//! The proleptic Gregorian calendar on day counts from 1970-01-01.

/// Days from 1970-01-01 to `y-m-d` (month 1–12, day 1–31).
pub const fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Year, month (1–12) and day (1–31) of day `z` since 1970-01-01.
pub const fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

/// Day of the week of day `z` since 1970-01-01: 0 Sunday to 6 Saturday.
pub const fn weekday(z: i64) -> u32 {
    (z + 4).rem_euclid(7) as u32
}

pub const fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

pub const fn month_days(y: i64, m: u32) -> u32 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A calendar date and time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub millis: u16,
}

impl DateTime {
    /// The date and time `ms` milliseconds after 1970-01-01 00:00.
    pub const fn from_unix_ms(ms: i64) -> DateTime {
        let days = ms.div_euclid(86_400_000);
        let rest = ms.rem_euclid(86_400_000);
        let (y, m, d) = civil_from_days(days);
        let s = rest / 1000;
        DateTime {
            year: y as i32,
            month: m as u8,
            day: d as u8,
            hour: (s / 3600) as u8,
            minute: (s / 60 % 60) as u8,
            second: (s % 60) as u8,
            millis: (rest % 1000) as u16,
        }
    }

    /// Seconds after 1970-01-01 00:00, the inverse of
    /// [`DateTime::from_unix_ms`] without the milliseconds.
    pub const fn unix_seconds(&self) -> i64 {
        days_from_civil(self.year as i64, self.month as u32, self.day as u32) * 86_400
            + self.hour as i64 * 3600
            + self.minute as i64 * 60
            + self.second as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_190_days_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(civil_from_days(11_017), (2000, 3, 1));
        for z in [
            -800_000, -1, 0, 59, 10_956, 20_000, 24_855, 49_710, 2_000_000,
        ] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
        // 1970-01-01 was a Thursday.
        assert_eq!(weekday(0), 4);
        assert_eq!(weekday(days_from_civil(2026, 12, 9)), 3);
    }

    #[test]
    fn plt_190_date_time_of_milliseconds() {
        let d = DateTime::from_unix_ms(1_796_823_312_345);
        assert_eq!(
            (d.year, d.month, d.day, d.hour, d.minute, d.second, d.millis),
            (2026, 12, 9, 13, 35, 12, 345)
        );
        assert_eq!(d.unix_seconds(), 1_796_823_312);
        let leap = DateTime::from_unix_ms(days_from_civil(2028, 2, 29) * 86_400_000);
        assert_eq!((leap.month, leap.day), (2, 29));
        assert_eq!(month_days(2100, 2), 28);
        assert_eq!(month_days(2000, 2), 29);
    }
}
