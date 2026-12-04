//! Synchronous transfer timing (TGT-28, TGT-38): the REQ pulse shape for a
//! negotiated transfer period at a given PIO clock.

/// Minimum signal times of a speed class, in picoseconds (TGT-28).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassTiming {
    /// Data valid before REQ is asserted.
    pub setup_ps: u32,
    /// REQ assertion period.
    pub assert_ps: u32,
    /// REQ negation period.
    pub negate_ps: u32,
    /// Data held after REQ is asserted. The program changes data with the
    /// negation of REQ, so the assertion lasts at least this long.
    pub hold_ps: u32,
}

/// The speed class of a transfer period factor (×4 ns): Fast-20 below
/// 100 ns, Fast-10 below 200 ns, otherwise the SCSI-2 Table 7 values
/// (TGT-28): setup is deskew plus cable skew, hold is deskew plus cable
/// skew plus hold time (SCSI-2 6.1.5.2).
pub fn class(period: u8) -> ClassTiming {
    match period {
        0..25 => ClassTiming {
            setup_ps: 11_500,
            assert_ps: 15_000,
            negate_ps: 15_000,
            hold_ps: 15_000,
        },
        25..50 => ClassTiming {
            setup_ps: 25_000,
            assert_ps: 30_000,
            negate_ps: 30_000,
            hold_ps: 35_000,
        },
        _ => ClassTiming {
            setup_ps: 55_000,
            assert_ps: 90_000,
            negate_ps: 90_000,
            hold_ps: 100_000,
        },
    }
}

/// Longest REQ half of the sync program, in PIO cycles: one instruction
/// with a 3-bit delay.
pub const MAX_HALF: u32 = 8;

/// REQ pulse shape of the sync program for one period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncTiming {
    /// PIO clock divider (integer, so every period has the same length).
    pub divider: u16,
    /// Cycles with REQ negated, starting with the data change.
    pub negate_cycles: u32,
    /// Cycles with REQ asserted.
    pub assert_cycles: u32,
}

impl SyncTiming {
    /// Cycles per byte at the divided clock.
    pub fn cycles(&self) -> u32 {
        self.negate_cycles + self.assert_cycles
    }

    /// Delay field of the instruction that negates REQ and puts out data.
    pub fn negate_delay(&self) -> u8 {
        (self.negate_cycles - 1) as u8
    }

    /// Delay field of the instruction that asserts REQ.
    pub fn assert_delay(&self) -> u8 {
        (self.assert_cycles - 1) as u8
    }
}

/// The REQ pulse shape for transfer period factor `period` (×4 ns) with the
/// PIO running at `pio_hz` before division: the smallest integer divider
/// whose cycles fit the period into two halves of at most [`MAX_HALF`]
/// cycles; the period rounded up to whole cycles; the assertion as long
/// as the class minimum or half the period, whichever is longer; the rest
/// negated. `None` when the clock is too slow for the class minimums.
pub fn sync_timing(period: u8, pio_hz: u32) -> Option<SyncTiming> {
    let c = class(period);
    let period_ps = u64::from(period) * 4_000;
    for divider in 1u16..=64 {
        let cycle_ps = u64::from(divider) * 1_000_000_000_000 / u64::from(pio_hz);
        let cycles = |ps: u64| ps.div_ceil(cycle_ps) as u32;
        let total = cycles(period_ps);
        let assert_min = cycles(u64::from(c.assert_ps.max(c.hold_ps)));
        let negate_min = cycles(u64::from(c.negate_ps.max(c.setup_ps)));
        if assert_min + negate_min > total {
            return None;
        }
        let assert_cycles = assert_min.max(total / 2);
        let negate_cycles = total - assert_cycles;
        if assert_cycles <= MAX_HALF && negate_cycles <= MAX_HALF {
            return Some(SyncTiming {
                divider,
                negate_cycles,
                assert_cycles,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: u32 = 150_000_000;

    fn check(period: u8) -> SyncTiming {
        let t = sync_timing(period, HZ).unwrap();
        let cycle_ps = u64::from(t.divider) * 1_000_000_000_000 / u64::from(HZ);
        let c = class(period);
        let ps = |n: u32| u64::from(n) * cycle_ps;
        assert!(
            ps(t.cycles()) >= u64::from(period) * 4_000,
            "period {period}"
        );
        assert!(ps(t.cycles()) < u64::from(period) * 4_000 + cycle_ps);
        assert!(ps(t.assert_cycles) >= u64::from(c.assert_ps));
        assert!(ps(t.assert_cycles) >= u64::from(c.hold_ps));
        assert!(ps(t.negate_cycles) >= u64::from(c.negate_ps));
        assert!(ps(t.negate_cycles) >= u64::from(c.setup_ps));
        assert!(t.assert_cycles <= MAX_HALF && t.negate_cycles <= MAX_HALF);
        t
    }

    #[test]
    fn tgt_28_tgt_38_every_period_from_60_ns_to_fast5() {
        for period in 15..=80 {
            check(period);
        }
    }

    #[test]
    fn tgt_28_tgt_38_scsi2_minimums_fit_every_platform_floor() {
        // The PIO clocks of TGT-38: RP2040 at 125 and 133 MHz, RP2350 at
        // 155.25 MHz, from the Fast-10 floor of the slowest up to Fast-5.
        for hz in [125_000_000, 133_000_000, 155_250_000] {
            for period in 30..=80 {
                let t = sync_timing(period, hz);
                assert!(t.is_some(), "period {period} at {hz} Hz");
            }
        }
    }

    #[test]
    fn tgt_28_tgt_38_fast20_floor_at_150_mhz() {
        // 84 ns: 13 cycles of 6.67 ns.
        let t = check(21);
        assert_eq!((t.divider, t.assert_cycles, t.negate_cycles), (1, 6, 7));
    }

    #[test]
    fn tgt_28_fast10_and_fast5_use_a_divider() {
        assert_eq!(check(26).divider, 1); // 104 ns = 16 cycles
        assert_eq!(check(50).divider, 2); // 200 ns = 15 cycles of 13.3 ns
        assert_eq!(check(80).divider, 3); // 320 ns = 16 cycles of 20 ns
    }

    #[test]
    fn tgt_28_too_short_periods_are_refused() {
        // 48 ns holds 15 ns asserted and 15 ns negated (3 + 4 cycles);
        // 20 ns does not.
        assert!(sync_timing(12, HZ).is_some());
        assert!(sync_timing(5, HZ).is_none());
    }
}
