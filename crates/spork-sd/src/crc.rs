//! The SD CRCs: CRC7 on the CMD line and CRC16 on each data line.
//!
//! On the 4-bit bus each byte goes out high nibble first, bit 3 of a nibble
//! on DAT3, and every line carries its own CRC16 (x^16 + x^12 + x^5 + 1).
//! Read as one bit stream, MSB first, the four lines interleave every
//! fourth bit, so the four CRCs together are one CRC of the byte stream with
//! the polynomial in z = x^(1/4): z^64 + z^48 + z^20 + 1. Its 64-bit
//! remainder holds the four line CRCs interleaved in the order they go out,
//! and sent as 8 bytes, big-endian, it is the trailer of the block.

/// CRC7 (x^7 + x^3 + 1) of `bytes`, MSB first, in bits 6..0.
pub fn crc7(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in bytes {
        for i in (0..8).rev() {
            let bit = (b >> i) & 1;
            let top = (crc >> 6) & 1;
            crc = (crc << 1) & 0x7F;
            if bit ^ top != 0 {
                crc ^= 0x09;
            }
        }
    }
    crc
}

/// CRC16 (x^16 + x^12 + x^5 + 1, initial value 0) of the bit stream of
/// `bytes`, MSB first: the CRC of a single data line.
pub fn crc16(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in bytes {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Continues the 4-line CRC `crc` over `words`, each the next four bytes of
/// the stream read big-endian (first byte in bits 31..24). A few shifts per
/// word: z^64 reduces to z^48 + z^20 + 1. The 64-bit state goes as two
/// 32-bit halves, which the Cortex-M0+ shifts in one instruction each.
#[inline]
pub fn crc16x4_words(crc: u64, words: &[u32]) -> u64 {
    let (mut hi, mut lo) = ((crc >> 32) as u32, crc as u32);
    for &d in words {
        (hi, lo) = step(hi, lo, d);
    }
    u64::from(hi) << 32 | u64::from(lo)
}

/// One word of [`crc16x4_words`]: with `t = hi ^ d` and `u = t >> 16`,
/// `(crc << 32) ^ (t & 0xFFFF) << 48 ^ t << 20 ^ t ^ u << 48 ^ u << 20 ^ u`
/// split into its halves.
#[inline(always)]
fn step(hi: u32, lo: u32, d: u32) -> (u32, u32) {
    let t = hi ^ d;
    let u = t >> 16;
    (
        lo ^ (t << 16) ^ (t & 0xFFFF_0000) ^ (t >> 12) ^ (u >> 12),
        (t << 20) ^ t ^ (u << 20) ^ u,
    )
}

/// The 4-line CRC of `bytes`, whose length is a multiple of 4.
pub fn crc16x4(bytes: &[u8]) -> u64 {
    debug_assert!(bytes.len() % 4 == 0);
    let (mut hi, mut lo) = (0u32, 0u32);
    for w in bytes.chunks_exact(4) {
        (hi, lo) = step(hi, lo, u32::from_be_bytes([w[0], w[1], w[2], w[3]]));
    }
    u64::from(hi) << 32 | u64::from(lo)
}

/// The CRC16 of line `line` (0 = DAT0) from a 4-line CRC.
pub fn line_crc(crc: u64, line: u8) -> u16 {
    let mut out = 0u16;
    for i in 0..16 {
        out |= (((crc >> (4 * i + u32::from(line))) & 1) as u16) << i;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bits of line `line` of `bytes` on the 4-bit bus, packed MSB first.
    fn line_bytes(bytes: &[u8], line: u8) -> [u8; 128] {
        let mut out = [0u8; 128];
        let mut n = 0;
        for &b in bytes {
            for nibble in [b >> 4, b & 0xF] {
                out[n / 8] |= ((nibble >> line) & 1) << (7 - n % 8);
                n += 1;
            }
        }
        out
    }

    /// The 64-bit form the halves of [`step`] come from.
    fn reference(mut crc: u64, words: &[u32]) -> u64 {
        for &d in words {
            let t = ((crc >> 32) as u32 ^ d) as u64;
            let u = t >> 16;
            crc = (crc << 32) ^ ((t & 0xFFFF) << 48) ^ (t << 20) ^ t ^ (u << 48) ^ (u << 20) ^ u;
        }
        crc
    }

    #[test]
    fn plt_050_4_line_crc_in_32_bit_halves_matches_the_64_bit_form() {
        let mut x = 0x9E37_79B9u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        for _ in 0..200 {
            let seed = u64::from(next()) << 32 | u64::from(next());
            let mut words = [0u32; 130];
            for w in words.iter_mut() {
                *w = next();
            }
            assert_eq!(crc16x4_words(seed, &words), reference(seed, &words));
            let mut bytes = [0u8; 520];
            for (b, w) in bytes.chunks_exact_mut(4).zip(&words) {
                b.copy_from_slice(&w.to_be_bytes());
            }
            assert_eq!(crc16x4(&bytes), reference(0, &words));
        }
    }

    #[test]
    fn plt_051_crc7_of_cmd0_and_cmd8() {
        assert_eq!(crc7(&[0x40, 0, 0, 0, 0]), 0x4A);
        assert_eq!(crc7(&[0x48, 0, 0, 0x01, 0xAA]), 0x43);
    }

    #[test]
    fn plt_050_crc16_of_a_block_of_ff() {
        assert_eq!(crc16(&[0xFF; 512]), 0x7FA1);
    }

    #[test]
    fn plt_050_4_line_crc_holds_each_line_crc() {
        let mut data = [0u8; 512];
        let mut x = 0x1234_5678u32;
        for b in data.iter_mut() {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *b = (x >> 24) as u8;
        }
        let crc = crc16x4(&data);
        for line in 0..4 {
            assert_eq!(
                line_crc(crc, line),
                crc16(&line_bytes(&data, line)),
                "line {line}"
            );
        }
        // The block with its trailer leaves no remainder.
        let mut block = [0u8; 520];
        block[..512].copy_from_slice(&data);
        block[512..].copy_from_slice(&crc.to_be_bytes());
        assert_eq!(crc16x4(&block), 0);
    }
}
