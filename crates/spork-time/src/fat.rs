//! FAT and exFAT timestamps (PLT-197, PLT-198): the local date and time
//! in two 16-bit words, 10 ms units up to two seconds, and on exFAT the
//! offset from UTC in 15-minute steps.

use crate::civil::{DateTime, days_from_civil};
use crate::tz::Tz;

/// A directory entry's timestamp as the card stores it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct FatStamp {
    /// Bits 15–9 year since 1980, 8–5 month, 4–0 day.
    pub date: u16,
    /// Bits 15–11 hour, 10–5 minute, 4–0 seconds / 2.
    pub time: u16,
    /// 10 ms units, 0–199, on top of the even seconds of `time`.
    pub centis: u8,
    /// exFAT UTC offset field: bit 7 set when valid, bits 6–0 the offset
    /// in 15-minute steps as a 7-bit two's complement number. 0 on FAT.
    pub utc: u8,
}

/// The stamp of an entry without one (FAT epoch 1980-01-01 00:00).
pub const UNSET: FatStamp = FatStamp {
    date: (1 << 5) | 1,
    time: 0,
    centis: 0,
    utc: 0,
};

impl FatStamp {
    /// The stamp of `utc_ms` in zone `tz`; `None` outside 1980–2107.
    pub fn of(tz: &Tz, utc_ms: i64) -> Option<FatStamp> {
        let off = tz.offset_at(utc_ms.div_euclid(1000));
        let d = DateTime::from_unix_ms(utc_ms + i64::from(off) * 1000);
        if !(1980..=2107).contains(&d.year) {
            return None;
        }
        let quarters = off / 900;
        Some(FatStamp {
            date: ((d.year - 1980) as u16) << 9 | u16::from(d.month) << 5 | u16::from(d.day),
            time: u16::from(d.hour) << 11 | u16::from(d.minute) << 5 | u16::from(d.second / 2),
            centis: (d.second % 2) * 100 + (d.millis / 10) as u8,
            utc: 0x80 | (quarters as u8 & 0x7F),
        })
    }

    /// The UTC milliseconds of the stamp: with its exFAT UTC offset where
    /// valid, else read as local time in `tz`. `None` for an impossible
    /// date or the unset stamp.
    pub fn utc_ms(&self, tz: &Tz) -> Option<i64> {
        let (y, m, d) = (
            1980 + i64::from(self.date >> 9),
            u32::from(self.date >> 5 & 0x0F),
            u32::from(self.date & 0x1F),
        );
        let (h, min, s) = (
            i64::from(self.time >> 11),
            i64::from(self.time >> 5 & 0x3F),
            i64::from(self.time & 0x1F) * 2,
        );
        if !(1..=12).contains(&m)
            || d == 0
            || d > crate::civil::month_days(y, m)
            || h > 23
            || min > 59
            || s > 59
        {
            return None;
        }
        if *self == UNSET {
            return None;
        }
        let local = days_from_civil(y, m, d) * 86_400 + h * 3600 + min * 60 + s;
        let off = if self.utc & 0x80 != 0 {
            // Sign-extend the 7-bit field.
            i64::from(((self.utc << 1) as i8) >> 1) * 900
        } else {
            i64::from(tz.offset_at(local))
        };
        Some((local - off) * 1000 + i64::from(self.centis.min(199)) * 10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_198_stamp_of_a_berlin_winter_time() {
        let tz = Tz::parse(b"CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        // 2026-12-09 13:35:13.345 UTC: 14:35:13 local.
        let ms = 1_796_823_313_345;
        let s = FatStamp::of(&tz, ms).unwrap();
        assert_eq!(s.date, (46 << 9) | (12 << 5) | 9);
        assert_eq!(s.time, (14 << 11) | (35 << 5) | 6);
        assert_eq!(s.centis, 134);
        assert_eq!(s.utc, 0x80 | 4);
        assert_eq!(s.utc_ms(&Tz::UTC), Some(ms - 5));
        // Without the exFAT offset the zone gives it.
        let fat = FatStamp { utc: 0, ..s };
        assert_eq!(fat.utc_ms(&tz), Some(ms - 5));
    }

    #[test]
    fn plt_198_negative_offsets_and_limits() {
        let ny = Tz::parse(b"EST5EDT,M3.2.0,M11.1.0").unwrap();
        let s = FatStamp::of(&ny, 1_796_823_312_000).unwrap();
        // -5 h is -20 quarters: 0x6C in 7 bits.
        assert_eq!(s.utc, 0x80 | 0x6C);
        assert_eq!(s.utc_ms(&Tz::UTC), Some(1_796_823_312_000));
        assert_eq!(FatStamp::of(&Tz::UTC, 0), None);
        assert_eq!(UNSET.utc_ms(&Tz::UTC), None);
        assert_eq!(FatStamp { date: 0, ..UNSET }.utc_ms(&Tz::UTC), None);
    }
}
