//! POSIX TZ strings (PLT-197): `std offset [dst [offset] [,start[/time],end[/time]]]`.
//!
//! Offsets in the string count west of Greenwich (`CET-1` is one hour
//! east); [`Tz::offset_at`] returns seconds east of UTC.

use crate::civil::{days_from_civil, month_days, weekday};

/// When daylight saving time starts or ends in a year.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// `Jn`: day 1–365, February 29 never counted.
    Julian1(u16),
    /// `n`: day 0–365, February 29 counted in leap years.
    Julian0(u16),
    /// `Mm.w.d`: day `d` (0 Sunday) of week `w` (1–4, 5 the last) of
    /// month `m`.
    Month { m: u8, w: u8, d: u8 },
}

impl Rule {
    /// The day of the rule in year `y`, as days since 1970-01-01.
    fn day(self, y: i64) -> i64 {
        let jan1 = days_from_civil(y, 1, 1);
        match self {
            Rule::Julian1(n) => {
                let n = i64::from(n);
                let leap_shift = if crate::civil::is_leap(y) && n >= 60 {
                    1
                } else {
                    0
                };
                jan1 + n - 1 + leap_shift
            }
            Rule::Julian0(n) => jan1 + i64::from(n),
            Rule::Month { m, w, d } => {
                let first = days_from_civil(y, u32::from(m), 1);
                let wd = weekday(first) as i64;
                let mut day = first + (i64::from(d) - wd).rem_euclid(7) + (i64::from(w) - 1) * 7;
                let last = first + i64::from(month_days(y, u32::from(m))) - 1;
                while day > last {
                    day -= 7;
                }
                day
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dst {
    /// Seconds east of UTC while daylight saving time applies.
    offset: i32,
    start: Rule,
    /// Local standard time of day of the change, seconds.
    start_time: i32,
    end: Rule,
    /// Local daylight saving time of day of the change, seconds.
    end_time: i32,
}

/// A time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tz {
    /// Seconds east of UTC outside daylight saving time.
    std: i32,
    dst: Option<Dst>,
}

impl Tz {
    pub const UTC: Tz = Tz { std: 0, dst: None };

    /// The zone of a POSIX TZ string; `None` when it is not one.
    pub fn parse(s: &[u8]) -> Option<Tz> {
        let mut p = Parser { s, at: 0 };
        p.name()?;
        let std = -p.offset()?;
        if p.done() {
            return Some(Tz { std, dst: None });
        }
        p.name()?;
        let offset = if p.peek().is_some_and(|c| c != b',') {
            -p.offset()?
        } else {
            std + 3600
        };
        // Without rules the US rules of 2007 apply, as many C libraries do.
        let (start, start_time, end, end_time) = if p.done() {
            (
                Rule::Month { m: 3, w: 2, d: 0 },
                7200,
                Rule::Month { m: 11, w: 1, d: 0 },
                7200,
            )
        } else {
            p.expect(b',')?;
            let start = p.rule()?;
            let start_time = p.time_after_slash()?;
            p.expect(b',')?;
            let end = p.rule()?;
            let end_time = p.time_after_slash()?;
            (start, start_time, end, end_time)
        };
        if !p.done() {
            return None;
        }
        Some(Tz {
            std,
            dst: Some(Dst {
                offset,
                start,
                start_time,
                end,
                end_time,
            }),
        })
    }

    /// Seconds east of UTC at `utc` (seconds since 1970-01-01).
    pub fn offset_at(&self, utc: i64) -> i32 {
        let Some(d) = self.dst else {
            return self.std;
        };
        let year = crate::civil::civil_from_days((utc + i64::from(self.std)).div_euclid(86_400)).0;
        // The changes as UTC: the start in standard time, the end in
        // daylight saving time.
        let start = d.start.day(year) * 86_400 + i64::from(d.start_time) - i64::from(self.std);
        let end = d.end.day(year) * 86_400 + i64::from(d.end_time) - i64::from(d.offset);
        let in_dst = if start <= end {
            utc >= start && utc < end
        } else {
            utc >= start || utc < end
        };
        if in_dst { d.offset } else { self.std }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    fn done(&self) -> bool {
        self.at == self.s.len()
    }

    fn expect(&mut self, c: u8) -> Option<()> {
        (self.peek()? == c).then(|| self.at += 1)
    }

    /// A zone name: three or more letters, or any text in `<…>`.
    fn name(&mut self) -> Option<()> {
        if self.peek()? == b'<' {
            let end = self.s[self.at..].iter().position(|&c| c == b'>')?;
            if end < 4 {
                return None;
            }
            self.at += end + 1;
            return Some(());
        }
        let n = self.s[self.at..]
            .iter()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        if n < 3 {
            return None;
        }
        self.at += n;
        Some(())
    }

    fn number(&mut self, max: u32) -> Option<u32> {
        let n = self.s[self.at..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if n == 0 || n > 3 {
            return None;
        }
        let v = self.s[self.at..self.at + n]
            .iter()
            .fold(0u32, |v, &c| v * 10 + u32::from(c - b'0'));
        self.at += n;
        (v <= max).then_some(v)
    }

    /// `[+-]hh[:mm[:ss]]` in seconds, west positive as written.
    fn signed_hms(&mut self, max_hours: u32) -> Option<i32> {
        let sign = match self.peek() {
            Some(b'-') => {
                self.at += 1;
                -1
            }
            Some(b'+') => {
                self.at += 1;
                1
            }
            _ => 1,
        };
        let mut secs = self.number(max_hours)? * 3600;
        for unit in [60, 1] {
            if self.peek() != Some(b':') {
                break;
            }
            self.at += 1;
            secs += self.number(59)? * unit;
        }
        Some(sign * secs as i32)
    }

    fn offset(&mut self) -> Option<i32> {
        self.signed_hms(24)
    }

    fn time_after_slash(&mut self) -> Option<i32> {
        if self.peek() == Some(b'/') {
            self.at += 1;
            self.signed_hms(167)
        } else {
            Some(7200)
        }
    }

    fn rule(&mut self) -> Option<Rule> {
        match self.peek()? {
            b'J' => {
                self.at += 1;
                let n = self.number(365)?;
                (n >= 1).then_some(Rule::Julian1(n as u16))
            }
            b'M' => {
                self.at += 1;
                let m = self.number(12)?;
                self.expect(b'.')?;
                let w = self.number(5)?;
                self.expect(b'.')?;
                let d = self.number(6)?;
                (m >= 1 && w >= 1).then_some(Rule::Month {
                    m: m as u8,
                    w: w as u8,
                    d: d as u8,
                })
            }
            _ => Some(Rule::Julian0(self.number(365)? as u16)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i64, m: u32, d: u32, h: i64, min: i64) -> i64 {
        days_from_civil(y, m, d) * 86_400 + h * 3600 + min * 60
    }

    #[test]
    fn plt_197_central_europe() {
        let tz = Tz::parse(b"CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        // 2026: last Sunday of March is the 29th, of October the 25th.
        assert_eq!(tz.offset_at(at(2026, 3, 29, 0, 59)), 3600);
        assert_eq!(tz.offset_at(at(2026, 3, 29, 1, 0)), 7200);
        assert_eq!(tz.offset_at(at(2026, 10, 25, 0, 59)), 7200);
        assert_eq!(tz.offset_at(at(2026, 10, 25, 1, 0)), 3600);
        assert_eq!(tz.offset_at(at(2026, 12, 9, 13, 0)), 3600);
    }

    #[test]
    fn plt_197_us_and_southern_hemisphere_and_fixed_zones() {
        let ny = Tz::parse(b"EST5EDT,M3.2.0,M11.1.0").unwrap();
        assert_eq!(ny.offset_at(at(2026, 7, 1, 12, 0)), -4 * 3600);
        assert_eq!(ny.offset_at(at(2026, 1, 1, 12, 0)), -5 * 3600);
        // Without rules: the same US rules.
        assert_eq!(Tz::parse(b"EST5EDT").unwrap(), ny);
        let syd = Tz::parse(b"AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(syd.offset_at(at(2026, 1, 15, 0, 0)), 11 * 3600);
        assert_eq!(syd.offset_at(at(2026, 6, 15, 0, 0)), 10 * 3600);
        let india = Tz::parse(b"<+0530>-5:30").unwrap();
        assert_eq!(india.offset_at(0), 5 * 3600 + 1800);
        assert_eq!(Tz::parse(b"UTC0").unwrap(), Tz::UTC);
    }

    /// Strings the web page derives from the browser's zone (WEB-158a):
    /// changes with a time beyond 24 h or below 0, offsets with minutes,
    /// and a daylight saving time of half an hour.
    #[test]
    fn plt_197_web_158a_rules_the_page_derives() {
        let jerusalem = Tz::parse(b"<+02>-2<+03>,M3.4.4/26,M10.5.0").unwrap();
        // 2026: Friday March 27 02:00 local, Sunday October 25 02:00 local.
        assert_eq!(jerusalem.offset_at(at(2026, 3, 26, 23, 59)), 2 * 3600);
        assert_eq!(jerusalem.offset_at(at(2026, 3, 27, 0, 0)), 3 * 3600);
        assert_eq!(jerusalem.offset_at(at(2026, 10, 24, 22, 59)), 3 * 3600);
        assert_eq!(jerusalem.offset_at(at(2026, 10, 24, 23, 0)), 2 * 3600);
        // 2028: the last Sunday of March is the 26th, the Friday before the 24th.
        assert_eq!(jerusalem.offset_at(at(2028, 3, 24, 0, 0)), 3 * 3600);
        let nuuk = Tz::parse(b"<-02>2<-01>,M3.5.0/-1,M10.5.0/0").unwrap();
        // Saturday March 28 23:00 local, 01:00 UTC as in the EU.
        assert_eq!(nuuk.offset_at(at(2026, 3, 29, 0, 59)), -2 * 3600);
        assert_eq!(nuuk.offset_at(at(2026, 3, 29, 1, 0)), -3600);
        assert_eq!(nuuk.offset_at(at(2026, 10, 25, 0, 59)), -3600);
        assert_eq!(nuuk.offset_at(at(2026, 10, 25, 1, 0)), -2 * 3600);
        let santiago = Tz::parse(b"<-04>4<-03>,M9.1.6/24,M4.1.6/24").unwrap();
        // Saturday September 5 24:00 local; Saturday April 4 24:00 local.
        assert_eq!(santiago.offset_at(at(2026, 9, 6, 3, 59)), -4 * 3600);
        assert_eq!(santiago.offset_at(at(2026, 9, 6, 4, 0)), -3 * 3600);
        assert_eq!(santiago.offset_at(at(2026, 4, 5, 2, 59)), -3 * 3600);
        assert_eq!(santiago.offset_at(at(2026, 4, 5, 3, 0)), -4 * 3600);
        let chatham = Tz::parse(b"<+1245>-12:45<+1345>,M9.5.0/2:45,M4.1.0/3:45").unwrap();
        assert_eq!(chatham.offset_at(at(2026, 1, 1, 0, 0)), 13 * 3600 + 2700);
        assert_eq!(chatham.offset_at(at(2026, 6, 1, 0, 0)), 12 * 3600 + 2700);
        let lord_howe = Tz::parse(b"<+1030>-10:30<+11>-11,M10.1.0,M4.1.0").unwrap();
        assert_eq!(lord_howe.offset_at(at(2026, 1, 1, 0, 0)), 11 * 3600);
        assert_eq!(lord_howe.offset_at(at(2026, 6, 1, 0, 0)), 10 * 3600 + 1800);
    }

    #[test]
    fn plt_197_invalid_strings_are_refused() {
        for s in [
            &b""[..],
            b"CET",
            b"C-1",
            b"CET-1CEST,M3.5.0",
            b"CET-1CEST,M13.1.0,M10.5.0",
            b"CET-1x",
        ] {
            assert_eq!(Tz::parse(s), None, "{}", core::str::from_utf8(s).unwrap());
        }
    }
}
