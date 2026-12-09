//! Sense data (SCSI-2 8.2.14).

/// Sense key, the coarse error class in byte 2 of fixed-format sense data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[repr(u8)]
pub enum SenseKey {
    NoSense = 0x0,
    RecoveredError = 0x1,
    NotReady = 0x2,
    MediumError = 0x3,
    HardwareError = 0x4,
    IllegalRequest = 0x5,
    UnitAttention = 0x6,
    DataProtect = 0x7,
    BlankCheck = 0x8,
    VendorSpecific = 0x9,
    CopyAborted = 0xA,
    AbortedCommand = 0xB,
    Equal = 0xC,
    VolumeOverflow = 0xD,
    Miscompare = 0xE,
}

impl SenseKey {
    /// The key reports a fault of the device, the medium or the transfer,
    /// rather than a condition of normal operation (filemark, end of
    /// medium, incorrect length, not ready, unit attention, a refused
    /// request, blank check).
    pub const fn is_fault(self) -> bool {
        matches!(
            self,
            SenseKey::MediumError
                | SenseKey::HardwareError
                | SenseKey::CopyAborted
                | SenseKey::AbortedCommand
                | SenseKey::VolumeOverflow
                | SenseKey::Miscompare
        )
    }
}

/// Additional sense code and qualifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Asc {
    pub asc: u8,
    pub ascq: u8,
}

impl Asc {
    pub const fn new(asc: u8, ascq: u8) -> Self {
        Self { asc, ascq }
    }
}

/// Additional sense codes used by the emulated devices.
pub mod asc {
    use super::Asc;

    pub const NO_ADDITIONAL_SENSE: Asc = Asc::new(0x00, 0x00);
    pub const FILEMARK_DETECTED: Asc = Asc::new(0x00, 0x01);
    pub const END_OF_PARTITION_MEDIUM_DETECTED: Asc = Asc::new(0x00, 0x02);
    pub const SETMARK_DETECTED: Asc = Asc::new(0x00, 0x03);
    pub const BEGINNING_OF_PARTITION_MEDIUM_DETECTED: Asc = Asc::new(0x00, 0x04);
    pub const END_OF_DATA_DETECTED: Asc = Asc::new(0x00, 0x05);
    pub const NO_SEEK_COMPLETE: Asc = Asc::new(0x02, 0x00);
    pub const LUN_NOT_READY_CAUSE_NOT_REPORTABLE: Asc = Asc::new(0x04, 0x00);
    pub const LUN_NOT_READY_INITIALIZING_COMMAND_REQUIRED: Asc = Asc::new(0x04, 0x02);
    pub const WRITE_ERROR: Asc = Asc::new(0x0C, 0x00);
    pub const WRITE_ERROR_AUTO_REALLOCATION_FAILED: Asc = Asc::new(0x0C, 0x02);
    pub const UNRECOVERED_READ_ERROR: Asc = Asc::new(0x11, 0x00);
    pub const PARAMETER_LIST_LENGTH_ERROR: Asc = Asc::new(0x1A, 0x00);
    pub const MISCOMPARE_DURING_VERIFY: Asc = Asc::new(0x1D, 0x00);
    pub const INVALID_COMMAND_OPERATION_CODE: Asc = Asc::new(0x20, 0x00);
    pub const LBA_OUT_OF_RANGE: Asc = Asc::new(0x21, 0x00);
    pub const INVALID_FIELD_IN_CDB: Asc = Asc::new(0x24, 0x00);
    pub const LOGICAL_UNIT_NOT_SUPPORTED: Asc = Asc::new(0x25, 0x00);
    pub const INVALID_FIELD_IN_PARAMETER_LIST: Asc = Asc::new(0x26, 0x00);
    pub const WRITE_PROTECTED: Asc = Asc::new(0x27, 0x00);
    pub const NOT_READY_TO_READY_CHANGE: Asc = Asc::new(0x28, 0x00);
    pub const POWER_ON_RESET_OR_BUS_DEVICE_RESET: Asc = Asc::new(0x29, 0x00);
    pub const POWER_ON_OCCURRED: Asc = Asc::new(0x29, 0x01);
    pub const SCSI_BUS_RESET_OCCURRED: Asc = Asc::new(0x29, 0x02);
    pub const BUS_DEVICE_RESET_FUNCTION_OCCURRED: Asc = Asc::new(0x29, 0x03);
    pub const PARAMETERS_CHANGED: Asc = Asc::new(0x2A, 0x00);
    pub const MODE_PARAMETERS_CHANGED: Asc = Asc::new(0x2A, 0x01);
    pub const INCOMPATIBLE_MEDIUM_INSTALLED: Asc = Asc::new(0x30, 0x00);
    pub const SAVING_PARAMETERS_NOT_SUPPORTED: Asc = Asc::new(0x39, 0x00);
    pub const MEDIUM_NOT_PRESENT: Asc = Asc::new(0x3A, 0x00);
    pub const SCSI_PARITY_ERROR: Asc = Asc::new(0x47, 0x00);
    pub const INITIATOR_DETECTED_ERROR_MESSAGE_RECEIVED: Asc = Asc::new(0x48, 0x00);
    pub const INVALID_MESSAGE_ERROR: Asc = Asc::new(0x49, 0x00);
    pub const COMMAND_PHASE_ERROR: Asc = Asc::new(0x4A, 0x00);
    pub const DATA_PHASE_ERROR: Asc = Asc::new(0x4B, 0x00);
    pub const MEDIUM_REMOVAL_PREVENTED: Asc = Asc::new(0x53, 0x02);
}

/// One sense data record: what REQUEST SENSE reports after a CHECK CONDITION.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Sense {
    pub key: SenseKey,
    pub asc: Asc,
    /// Information field; `Some` sets the VALID bit.
    pub information: Option<u32>,
    pub filemark: bool,
    pub eom: bool,
    pub ili: bool,
    pub command_specific: u32,
    /// Sense-key specific bytes 15–17; `Some` sets the SKSV bit.
    pub sense_key_specific: Option<[u8; 3]>,
}

impl Sense {
    /// Length of fixed-format sense data with additional length 10.
    pub const FIXED_LEN: usize = 18;

    pub const NO_SENSE: Sense = Sense::new(SenseKey::NoSense, asc::NO_ADDITIONAL_SENSE);

    pub const fn new(key: SenseKey, asc: Asc) -> Self {
        Self {
            key,
            asc,
            information: None,
            filemark: false,
            eom: false,
            ili: false,
            command_specific: 0,
            sense_key_specific: None,
        }
    }

    pub const fn with_information(mut self, information: u32) -> Self {
        self.information = Some(information);
        self
    }

    /// Encodes fixed-format (response code 70h) sense data.
    pub fn to_fixed(&self) -> [u8; Self::FIXED_LEN] {
        let mut b = [0u8; Self::FIXED_LEN];
        b[0] = 0x70 | if self.information.is_some() { 0x80 } else { 0 };
        b[2] = (self.key as u8)
            | if self.filemark { 0x80 } else { 0 }
            | if self.eom { 0x40 } else { 0 }
            | if self.ili { 0x20 } else { 0 };
        b[3..7].copy_from_slice(&self.information.unwrap_or(0).to_be_bytes());
        b[7] = (Self::FIXED_LEN - 8) as u8;
        b[8..12].copy_from_slice(&self.command_specific.to_be_bytes());
        b[12] = self.asc.asc;
        b[13] = self.asc.ascq;
        if let Some(sks) = self.sense_key_specific {
            b[15] = sks[0] | 0x80;
            b[16] = sks[1];
            b[17] = sks[2];
        }
        b
    }
}

/// Length of the OMTI sense data with the tape bytes (TGT-85).
pub const OMTI_TAPE_LEN: usize = 12;

impl Sense {
    /// The Xebec S1420 and SASI class/code error number (TGT-84).
    pub fn xebec_code(&self) -> u8 {
        use SenseKey::*;
        let a = (self.asc.asc, self.asc.ascq);
        match self.key {
            NoSense => 0x00,
            MediumError if a.0 == 0x02 => 0x02,
            MediumError if a == (0x0C, 0x02) => 0x03,
            IllegalRequest if a == (0x21, 0x00) => 0x21,
            IllegalRequest if a == (0x20, 0x00) => 0x20,
            IllegalRequest => 0x22,
            DataProtect if a == (0x27, 0x00) => 0x13,
            NotReady if a == (0x04, 0x02) => 0x0A,
            NotReady => 0x04,
            _ => 0x11,
        }
    }

    /// The OMTI 5000 sense code (TGT-85); `tape` for a sequential-access
    /// device.
    pub fn omti_code(&self, tape: bool) -> u8 {
        use SenseKey::*;
        let a = (self.asc.asc, self.asc.ascq);
        match self.key {
            _ if tape && self.filemark => 0x10,
            NoSense => 0x00,
            UnitAttention if tape => 0x10,
            IllegalRequest if a == (0x21, 0x00) => {
                if tape {
                    0x10
                } else {
                    0x21
                }
            }
            IllegalRequest if a == (0x20, 0x00) => 0x20,
            IllegalRequest => 0x21,
            DataProtect => 0x17,
            NotReady => 0x04,
            BlankCheck => 0x10,
            _ => 0x11,
        }
    }

    /// The 4-byte Xebec S1420 layout (TGT-84): `cdb1` is byte 1 of the
    /// failing command, `address` its address (TGT-84a).
    pub fn to_xebec(&self, cdb1: u8, address: Option<u32>) -> [u8; 4] {
        four_byte(self.xebec_code(), cdb1 & 0x60, address)
    }

    /// The 4-byte non-extended SASI layout (SAS-1): the class/code of
    /// TGT-84 and the LUN in byte 1 bits 7-5.
    pub fn to_sasi(&self, cdb1: u8, address: Option<u32>) -> [u8; 4] {
        four_byte(self.xebec_code(), cdb1 & 0xE0, address)
    }

    /// The OMTI 5000 layout (TGT-85), with the tape bytes 4–11 on a
    /// sequential-access device.
    pub fn to_omti(&self, cdb1: u8, address: Option<u32>, tape: bool) -> [u8; OMTI_TAPE_LEN] {
        let mut b = [0u8; OMTI_TAPE_LEN];
        b[..4].copy_from_slice(&four_byte(self.omti_code(tape), cdb1 & 0x60, address));
        if tape {
            let a = (self.asc.asc, self.asc.ascq);
            match self.key {
                SenseKey::BlankCheck => b[11] = 0x88,
                SenseKey::UnitAttention => b[5] = 0x81,
                SenseKey::IllegalRequest if a == (0x21, 0x00) => b[4] = 0x81,
                _ => {}
            }
            if self.filemark {
                b[4] = 0x81;
            }
        }
        b
    }
}

/// Byte 0: address valid and `code`; byte 1: `unit` bits and address bits
/// 20-16; bytes 2-3: address bits 15-0.
fn four_byte(code: u8, unit: u8, address: Option<u32>) -> [u8; 4] {
    let a = address.unwrap_or(0) & 0x1F_FFFF;
    [
        code | if address.is_some() { 0x80 } else { 0 },
        unit | (a >> 16) as u8,
        (a >> 8) as u8,
        a as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_84_fault_keys_are_faults_and_tape_conditions_are_not() {
        for k in [
            SenseKey::MediumError,
            SenseKey::HardwareError,
            SenseKey::CopyAborted,
            SenseKey::AbortedCommand,
            SenseKey::VolumeOverflow,
            SenseKey::Miscompare,
        ] {
            assert!(k.is_fault(), "{k:?}");
        }
        for k in [
            SenseKey::NoSense,
            SenseKey::RecoveredError,
            SenseKey::NotReady,
            SenseKey::IllegalRequest,
            SenseKey::UnitAttention,
            SenseKey::DataProtect,
            SenseKey::BlankCheck,
        ] {
            assert!(!k.is_fault(), "{k:?}");
        }
    }

    #[test]
    fn fixed_format_layout() {
        let s = Sense::new(SenseKey::IllegalRequest, asc::INVALID_FIELD_IN_CDB);
        let b = s.to_fixed();
        assert_eq!(b[0], 0x70);
        assert_eq!(b[2], 0x05);
        assert_eq!(b[7], 10);
        assert_eq!((b[12], b[13]), (0x24, 0x00));
    }

    #[test]
    fn valid_bit_and_information() {
        let s = Sense::new(SenseKey::MediumError, asc::UNRECOVERED_READ_ERROR)
            .with_information(0x0012_3456);
        let b = s.to_fixed();
        assert_eq!(b[0], 0xF0);
        assert_eq!(&b[3..7], &[0x00, 0x12, 0x34, 0x56]);
    }

    #[test]
    fn tape_flags() {
        let mut s = Sense::new(SenseKey::NoSense, asc::FILEMARK_DETECTED).with_information(3);
        s.filemark = true;
        s.ili = true;
        assert_eq!(s.to_fixed()[2], 0xA0);
    }

    #[test]
    fn sense_key_specific_sets_sksv() {
        let mut s = Sense::new(SenseKey::IllegalRequest, asc::INVALID_FIELD_IN_CDB);
        s.sense_key_specific = Some([0x40, 0x00, 0x02]);
        let b = s.to_fixed();
        assert_eq!(&b[15..18], &[0xC0, 0x00, 0x02]);
    }

    #[test]
    fn tgt_84_tgt_85_error_codes() {
        use SenseKey::*;
        for (key, a, xebec, omti_disk, omti_tape) in [
            (NoSense, asc::NO_ADDITIONAL_SENSE, 0x00, 0x00, 0x00),
            (MediumError, asc::NO_SEEK_COMPLETE, 0x02, 0x11, 0x11),
            (
                MediumError,
                asc::WRITE_ERROR_AUTO_REALLOCATION_FAILED,
                0x03,
                0x11,
                0x11,
            ),
            (MediumError, asc::UNRECOVERED_READ_ERROR, 0x11, 0x11, 0x11),
            (IllegalRequest, asc::LBA_OUT_OF_RANGE, 0x21, 0x21, 0x10),
            (
                IllegalRequest,
                asc::INVALID_COMMAND_OPERATION_CODE,
                0x20,
                0x20,
                0x20,
            ),
            (IllegalRequest, asc::INVALID_FIELD_IN_CDB, 0x22, 0x21, 0x21),
            (DataProtect, asc::WRITE_PROTECTED, 0x13, 0x17, 0x17),
            (
                NotReady,
                asc::LUN_NOT_READY_INITIALIZING_COMMAND_REQUIRED,
                0x0A,
                0x04,
                0x04,
            ),
            (NotReady, asc::MEDIUM_NOT_PRESENT, 0x04, 0x04, 0x04),
            (
                UnitAttention,
                asc::NOT_READY_TO_READY_CHANGE,
                0x11,
                0x11,
                0x10,
            ),
            (BlankCheck, asc::END_OF_DATA_DETECTED, 0x11, 0x10, 0x10),
            (AbortedCommand, asc::SCSI_PARITY_ERROR, 0x11, 0x11, 0x11),
        ] {
            let s = Sense::new(key, a);
            assert_eq!(s.xebec_code(), xebec, "{key:?} {a:?}");
            assert_eq!(s.omti_code(false), omti_disk, "{key:?} {a:?}");
            assert_eq!(s.omti_code(true), omti_tape, "{key:?} {a:?}");
        }
    }

    #[test]
    fn tgt_85_omti_tape_bytes() {
        let ua = Sense::new(SenseKey::UnitAttention, asc::NOT_READY_TO_READY_CHANGE);
        let b = ua.to_omti(0x20, None, true);
        assert_eq!((b[0], b[1], b[5]), (0x10, 0x20, 0x81));
        let lba = Sense::new(SenseKey::IllegalRequest, asc::LBA_OUT_OF_RANGE);
        assert_eq!(lba.to_omti(0, None, true)[4], 0x81);
        assert_eq!(
            lba.to_omti(0, Some(0x12_3456), false)[..4],
            [0xA1, 0x12, 0x34, 0x56]
        );
        assert!(lba.to_omti(0, None, false)[4..].iter().all(|&b| b == 0));
    }
}
