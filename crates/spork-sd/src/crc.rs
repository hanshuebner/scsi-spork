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
/// word: z^64 reduces to z^48 + z^20 + 1.
#[inline]
pub fn crc16x4_words(mut crc: u64, words: &[u32]) -> u64 {
    for &d in words {
        let t = ((crc >> 32) as u32 ^ d) as u64;
        let u = t >> 16;
        crc = (crc << 32) ^ ((t & 0xFFFF) << 48) ^ (t << 20) ^ t ^ (u << 48) ^ (u << 20) ^ u;
    }
    crc
}

/// The 4-line CRC of `bytes`, whose length is a multiple of 4.
pub fn crc16x4(bytes: &[u8]) -> u64 {
    debug_assert!(bytes.len() % 4 == 0);
    let mut crc = 0;
    for w in bytes.chunks_exact(4) {
        crc = crc16x4_words(crc, &[u32::from_be_bytes([w[0], w[1], w[2], w[3]])]);
    }
    crc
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
