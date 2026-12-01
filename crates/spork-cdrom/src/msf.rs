//! Minute/second/frame addresses (75 frames per second) and their LBA
//! forms (CDR-23).

/// Frames per second.
pub const FRAMES_PER_SECOND: u32 = 75;
/// Frames per minute.
pub const FRAMES_PER_MINUTE: u32 = 60 * FRAMES_PER_SECOND;
/// LBA 0 lies at MSF 00:02:00 (CDR-23).
pub const LBA_OFFSET: u32 = 150;

/// Minutes, seconds and frames of a frame count, in binary; minutes
/// saturate at 255.
pub fn msf(frames: u32) -> [u8; 3] {
    let m = frames / FRAMES_PER_MINUTE;
    let s = frames / FRAMES_PER_SECOND % 60;
    let f = frames % FRAMES_PER_SECOND;
    [m.min(255) as u8, s as u8, f as u8]
}

/// The MSF address of `lba`, binary (LBA + 150 frames).
pub fn lba_to_msf(lba: u32) -> [u8; 3] {
    msf(lba.saturating_add(LBA_OFFSET))
}

/// The frame count of a binary MSF address.
pub fn frames(m: u8, s: u8, f: u8) -> u32 {
    u32::from(m) * FRAMES_PER_MINUTE + u32::from(s) * FRAMES_PER_SECOND + u32::from(f)
}

/// The LBA of a binary MSF address; addresses before 00:02:00 give
/// negative values.
pub fn msf_to_lba(m: u8, s: u8, f: u8) -> i64 {
    i64::from(frames(m, s, f)) - i64::from(LBA_OFFSET)
}

/// Binary to BCD for values below 100.
pub fn bcd(v: u8) -> u8 {
    ((v / 10) << 4) | (v % 10)
}

/// An MSF address in BCD.
pub fn to_bcd(msf: [u8; 3]) -> [u8; 3] {
    [bcd(msf[0]), bcd(msf[1]), bcd(msf[2])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdr_23_lba_zero_is_two_seconds() {
        assert_eq!(lba_to_msf(0), [0, 2, 0]);
        assert_eq!(lba_to_msf(4350), [1, 0, 0]);
        assert_eq!(lba_to_msf(74), [0, 2, 74]);
        assert_eq!(msf_to_lba(0, 2, 0), 0);
        assert_eq!(msf_to_lba(0, 0, 0), -150);
        assert_eq!(msf_to_lba(79, 59, 74), 359_849);
    }

    #[test]
    fn cdr_29_bcd() {
        assert_eq!(bcd(59), 0x59);
        assert_eq!(to_bcd([12, 34, 56]), [0x12, 0x34, 0x56]);
    }
}
