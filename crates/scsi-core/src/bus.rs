//! Data bus signal levels.
//!
//! The single-ended SCSI bus is active low: an asserted line is at the low
//! level. A bus word holds the line levels of DB0–DB7 in bits 0–7 and DBP in
//! bit 8, with 1 meaning high (negated), as a non-inverting transceiver
//! presents them to the MCU. DBP carries odd parity over DB0–DB7 and DBP
//! (SCSI-2 5.2.1).

/// DB0–DB7 and DBP.
pub const WORD_MASK: u16 = 0x1FF;

/// DBP level: whether DBP is asserted for `byte`, i.e. DB0–DB7 carry an
/// even number of ones.
pub const fn parity(byte: u8) -> bool {
    byte.count_ones() % 2 == 0
}

/// Line levels that transmit `byte` with its parity bit.
pub const fn to_levels(byte: u8) -> u16 {
    let asserted = byte as u16 | (parity(byte) as u16) << 8;
    !asserted & WORD_MASK
}

/// [`to_levels`] for every byte, indexed by the byte.
pub const LEVELS: [u16; 256] = {
    let mut t = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = to_levels(i as u8);
        i += 1;
    }
    t
};

/// The byte on DB0–DB7, without looking at DBP.
pub const fn byte_of(levels: u16) -> u8 {
    !levels as u8
}

/// Whether DB0–DB7 and DBP in `levels` carry odd parity.
pub const fn parity_ok(levels: u16) -> bool {
    (!levels & WORD_MASK).count_ones() % 2 == 1
}

/// [`parity_ok`] for every bus word, indexed by its bits 0–8; a table
/// lookup in place of a bit count, for receiving at bus speed.
pub const PARITY_OK: [bool; 512] = {
    let mut t = [false; 512];
    let mut i = 0;
    while i < 512 {
        t[i] = parity_ok(i as u16);
        i += 1;
    }
    t
};

/// 1 for every bus word (bits 0–8) that fails the parity check, 0 for one
/// that passes: parity errors of many words collect with a bitwise OR.
pub const PARITY_BAD: [u8; 512] = {
    let mut t = [0u8; 512];
    let mut i = 0;
    while i < 512 {
        t[i] = !parity_ok(i as u16) as u8;
        i += 1;
    }
    t
};

/// The byte on DB0–DB7, or `None` when the parity check fails.
pub const fn from_levels(levels: u16) -> Option<u8> {
    if parity_ok(levels) {
        Some(byte_of(levels))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tgt_25_levels_are_active_low_with_odd_parity() {
        // 0x00: no data line asserted, so DBP is asserted to make the count odd.
        assert_eq!(to_levels(0x00), 0x0FF);
        // 0x01: one line asserted, DBP negated.
        assert_eq!(to_levels(0x01), 0x1FE);
        assert_eq!(to_levels(0xFF), 0x000);
        for b in 0..=255u8 {
            assert_eq!(LEVELS[usize::from(b)], to_levels(b));
            assert!(parity_ok(to_levels(b)));
        }
    }

    #[test]
    fn tgt_26_parity_tables_match_parity_ok() {
        for levels in 0..512u16 {
            assert_eq!(PARITY_OK[usize::from(levels)], parity_ok(levels));
            assert_eq!(PARITY_BAD[usize::from(levels)] == 0, parity_ok(levels));
        }
    }

    #[test]
    fn tgt_26_received_byte_and_parity() {
        for b in 0..=255u8 {
            assert_eq!(from_levels(to_levels(b)), Some(b));
            // Any single flipped line breaks parity.
            for bit in 0..9 {
                let bad = to_levels(b) ^ (1 << bit);
                assert_eq!(from_levels(bad), None);
            }
        }
        // Bits above DBP do not take part.
        assert_eq!(from_levels(to_levels(0x5A) | 0xFE00), Some(0x5A));
        assert_eq!(byte_of(to_levels(0x81) ^ 0x100), 0x81);
    }
}
