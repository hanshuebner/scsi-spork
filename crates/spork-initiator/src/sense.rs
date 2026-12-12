//! Sense data as the initiator reads it after a CHECK CONDITION
//! (INI-020): the extended format of SCSI-2 8.2.14 and the non-extended
//! one of SCSI-1 7.1.2.

pub use scsi_core::sense::SenseKey;

/// The allocation length of the REQUEST SENSE the initiator sends.
pub const LEN: usize = 18;

/// Sense data received from a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sense {
    /// The bytes received, zero beyond `len`.
    pub raw: [u8; LEN],
    pub len: usize,
}

impl Sense {
    pub fn new(raw: [u8; LEN], len: usize) -> Sense {
        Sense {
            raw,
            len: len.min(LEN),
        }
    }

    /// Response code 70h or 71h with at least 8 bytes: the extended
    /// format with a sense key.
    pub fn extended(&self) -> bool {
        self.len >= 8 && matches!(self.raw[0] & 0x7F, 0x70 | 0x71)
    }

    /// The sense key; `None` in the non-extended format, which has none.
    pub fn key(&self) -> Option<SenseKey> {
        if !self.extended() {
            return None;
        }
        Some(key_of(self.raw[2] & 0x0F))
    }

    pub fn filemark(&self) -> bool {
        self.extended() && self.raw[2] & 0x80 != 0
    }

    pub fn eom(&self) -> bool {
        self.extended() && self.raw[2] & 0x40 != 0
    }

    pub fn ili(&self) -> bool {
        self.extended() && self.raw[2] & 0x20 != 0
    }

    /// The information field, signed (a residue for tape, SCSI-2
    /// 8.2.14), when the VALID bit is set.
    pub fn information(&self) -> Option<i32> {
        (self.extended() && self.raw[0] & 0x80 != 0)
            .then(|| i32::from_be_bytes([self.raw[3], self.raw[4], self.raw[5], self.raw[6]]))
    }

    /// ASC and ASCQ when transferred (bytes 12 and 13).
    pub fn asc(&self) -> Option<(u8, u8)> {
        (self.extended() && self.len >= 14).then(|| (self.raw[12], self.raw[13]))
    }

    /// Error class and code of the non-extended format (byte 0).
    pub fn class_code(&self) -> u8 {
        self.raw[0] & 0x7F
    }
}

fn key_of(k: u8) -> SenseKey {
    match k {
        0x0 => SenseKey::NoSense,
        0x1 => SenseKey::RecoveredError,
        0x2 => SenseKey::NotReady,
        0x3 => SenseKey::MediumError,
        0x4 => SenseKey::HardwareError,
        0x5 => SenseKey::IllegalRequest,
        0x6 => SenseKey::UnitAttention,
        0x7 => SenseKey::DataProtect,
        0x8 => SenseKey::BlankCheck,
        0x9 => SenseKey::VendorSpecific,
        0xA => SenseKey::CopyAborted,
        0xB => SenseKey::AbortedCommand,
        0xC => SenseKey::Equal,
        0xD => SenseKey::VolumeOverflow,
        _ => SenseKey::Miscompare,
    }
}

/// The name of a sense key for log lines.
pub fn key_name(key: Option<SenseKey>) -> &'static str {
    match key {
        None => "non-extended sense",
        Some(SenseKey::NoSense) => "NO SENSE",
        Some(SenseKey::RecoveredError) => "RECOVERED ERROR",
        Some(SenseKey::NotReady) => "NOT READY",
        Some(SenseKey::MediumError) => "MEDIUM ERROR",
        Some(SenseKey::HardwareError) => "HARDWARE ERROR",
        Some(SenseKey::IllegalRequest) => "ILLEGAL REQUEST",
        Some(SenseKey::UnitAttention) => "UNIT ATTENTION",
        Some(SenseKey::DataProtect) => "DATA PROTECT",
        Some(SenseKey::BlankCheck) => "BLANK CHECK",
        Some(SenseKey::VendorSpecific) => "VENDOR SPECIFIC",
        Some(SenseKey::CopyAborted) => "COPY ABORTED",
        Some(SenseKey::AbortedCommand) => "ABORTED COMMAND",
        Some(SenseKey::Equal) => "EQUAL",
        Some(SenseKey::VolumeOverflow) => "VOLUME OVERFLOW",
        Some(SenseKey::Miscompare) => "MISCOMPARE",
    }
}
