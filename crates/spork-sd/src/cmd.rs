//! Command frames and responses on the CMD line.

use crate::crc::crc7;

/// The response a command expects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Resp {
    None,
    /// 48 bits with CRC7: R1, R1b, R6, R7.
    Short,
    /// 48 bits whose CRC field is all ones: R3 (OCR).
    ShortNoCrc,
    /// 136 bits: R2 (CID, CSD).
    Long,
}

impl Resp {
    /// Bits on the CMD line, start bit included.
    pub const fn bits(self) -> usize {
        match self {
            Resp::None => 0,
            Resp::Short | Resp::ShortNoCrc => 48,
            Resp::Long => 136,
        }
    }
}

/// The 48-bit frame of command `index` with `arg`: start and transmission
/// bits, index, argument, CRC7 and end bit.
pub fn frame(index: u8, arg: u32) -> [u8; 6] {
    let a = arg.to_be_bytes();
    let mut f = [0x40 | (index & 0x3F), a[0], a[1], a[2], a[3], 0];
    f[5] = (crc7(&f[..5]) << 1) | 1;
    f
}

/// What is wrong with a response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum RespError {
    /// Start, transmission or end bit wrong.
    Framing,
    Crc,
    /// The response names another command.
    Index,
}

/// Checks a 48-bit response to command `index` and returns its 32-bit
/// field (card status, OCR, RCA and status, or R7 echo).
pub fn short(resp: &[u8; 6], index: u8, kind: Resp) -> Result<u32, RespError> {
    if resp[0] & 0xC0 != 0 || resp[5] & 1 != 1 {
        return Err(RespError::Framing);
    }
    if kind == Resp::Short {
        if resp[0] & 0x3F != index {
            return Err(RespError::Index);
        }
        if crc7(&resp[..5]) != resp[5] >> 1 {
            return Err(RespError::Crc);
        }
    }
    Ok(u32::from_be_bytes([resp[1], resp[2], resp[3], resp[4]]))
}

/// Checks a 136-bit response and returns the 128-bit register (CID or
/// CSD) with its CRC7 in the last byte, as it is stored on the card.
pub fn long(resp: &[u8; 17]) -> Result<[u8; 16], RespError> {
    if resp[0] != 0x3F || resp[16] & 1 != 1 {
        return Err(RespError::Framing);
    }
    if crc7(&resp[1..16]) != resp[16] >> 1 {
        return Err(RespError::Crc);
    }
    let mut reg = [0u8; 16];
    reg.copy_from_slice(&resp[1..17]);
    Ok(reg)
}

/// Card status bits of an R1 response.
pub mod status {
    /// All error bits.
    pub const ERRORS: u32 = 0xFDF9_8008;
    /// The command's address or a multi-block transfer was outside the card.
    pub const OUT_OF_RANGE: u32 = 1 << 31;
    pub const APP_CMD: u32 = 1 << 5;
    pub const READY_FOR_DATA: u32 = 1 << 8;
    /// CURRENT_STATE, bits 12..9.
    pub const fn state(status: u32) -> u8 {
        ((status >> 9) & 0xF) as u8
    }
    pub const STATE_TRAN: u8 = 4;
    pub const STATE_DATA: u8 = 5;
    pub const STATE_RCV: u8 = 6;
    pub const STATE_PRG: u8 = 7;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_051_cmd0_and_cmd8_frames() {
        assert_eq!(frame(0, 0), [0x40, 0, 0, 0, 0, 0x95]);
        assert_eq!(frame(8, 0x1AA), [0x48, 0, 0, 1, 0xAA, 0x87]);
    }

    #[test]
    fn plt_051_short_response_checks() {
        let mut r = frame(8, 0x1AA);
        r[0] &= 0x3F;
        r[5] = (crc7(&r[..5]) << 1) | 1;
        assert_eq!(short(&r, 8, Resp::Short), Ok(0x1AA));
        assert_eq!(short(&r, 9, Resp::Short), Err(RespError::Index));
        r[4] ^= 1;
        assert_eq!(short(&r, 8, Resp::Short), Err(RespError::Crc));
        let ocr = [0x3F, 0xC0, 0xFF, 0x80, 0x00, 0xFF];
        assert_eq!(short(&ocr, 41, Resp::ShortNoCrc), Ok(0xC0FF_8000));
    }
}
