//! Command descriptor blocks (SCSI-2 7.2).

use crate::be;

/// Length of a CDB from its operation code group, for the standard groups.
/// Groups 3, 6 and 7 are reserved or vendor specific; their length is a
/// property of the device personality.
pub const fn standard_length(opcode: u8) -> Option<usize> {
    match opcode >> 5 {
        0 => Some(6),
        1 | 2 => Some(10),
        4 => Some(16),
        5 => Some(12),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CdbError {
    /// Fewer bytes than the command group requires.
    TooShort,
}

/// A range of logical blocks addressed by a READ/WRITE-style command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct BlockRange {
    pub lba: u64,
    pub blocks: u32,
}

/// A received command descriptor block.
#[derive(Clone, Copy, Debug)]
pub struct Cdb<'a> {
    bytes: &'a [u8],
}

impl<'a> Cdb<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self, CdbError> {
        let min = bytes
            .first()
            .map(|&op| standard_length(op).unwrap_or(6))
            .unwrap_or(6);
        if bytes.len() < min {
            return Err(CdbError::TooShort);
        }
        Ok(Self { bytes })
    }

    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn opcode(&self) -> u8 {
        self.bytes[0]
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Control byte, the last byte of the CDB.
    pub fn control(&self) -> u8 {
        self.bytes[self.bytes.len() - 1]
    }

    /// LINK bit of the control byte.
    pub fn link(&self) -> bool {
        self.control() & 0x01 != 0
    }

    /// FLAG bit of the control byte.
    pub fn flag(&self) -> bool {
        self.control() & 0x02 != 0
    }

    /// LUN in bits 7–5 of byte 1, as SCSI-1 and SCSI-2 hosts without
    /// IDENTIFY address logical units.
    pub fn cdb_lun(&self) -> u8 {
        self.bytes.get(1).map_or(0, |b| b >> 5)
    }

    /// Big-endian field of `len` bytes starting at `offset`; bytes past the
    /// end of the CDB read as zero.
    pub fn field(&self, offset: usize, len: usize) -> u64 {
        let end = (offset + len).min(self.bytes.len());
        let start = offset.min(end);
        be(&self.bytes[start..end]) << (8 * (offset + len - end))
    }

    /// Block range of READ(6)/WRITE(6): 21-bit LBA, transfer length 0 = 256.
    pub fn rw6(&self) -> BlockRange {
        let lba = self.field(1, 3) & 0x1F_FFFF;
        let len = self.field(4, 1) as u32;
        BlockRange {
            lba,
            blocks: if len == 0 { 256 } else { len },
        }
    }

    /// Block range of READ(10)/WRITE(10)/VERIFY(10).
    pub fn rw10(&self) -> BlockRange {
        BlockRange {
            lba: self.field(2, 4),
            blocks: self.field(7, 2) as u32,
        }
    }

    /// Block range of READ(12)/WRITE(12)/VERIFY(12).
    pub fn rw12(&self) -> BlockRange {
        BlockRange {
            lba: self.field(2, 4),
            blocks: self.field(6, 4) as u32,
        }
    }

    /// Block range of READ(16)/WRITE(16)/VERIFY(16).
    pub fn rw16(&self) -> BlockRange {
        BlockRange {
            lba: self.field(2, 8),
            blocks: self.field(10, 4) as u32,
        }
    }

    /// The logical block address of a direct-access command that carries
    /// one (TGT-84a): READ, WRITE, WRITE AND VERIFY, VERIFY, SEEK,
    /// PRE-FETCH, SYNCHRONIZE CACHE, WRITE SAME and ERASE in all their CDB
    /// lengths.
    pub fn block_address(&self) -> Option<u64> {
        use crate::opcode::*;
        match self.opcode() {
            READ_6 | WRITE_6 | SEEK_6 => Some(self.field(1, 3) & 0x1F_FFFF),
            READ_10 | WRITE_10 | SEEK_10 | ERASE_10 | WRITE_AND_VERIFY_10 | VERIFY_10
            | PRE_FETCH | SYNCHRONIZE_CACHE_10 | WRITE_SAME_10 | READ_12 | WRITE_12 | ERASE_12
            | WRITE_AND_VERIFY_12 | VERIFY_12 => Some(self.field(2, 4)),
            READ_16 | WRITE_16 | WRITE_AND_VERIFY_16 | VERIFY_16 => Some(self.field(2, 8)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tgt_84a_block_address() {
        let lba = |b: &[u8]| Cdb::new(b).unwrap().block_address();
        assert_eq!(lba(&[0x08, 0x3F, 0x12, 0x34, 1, 0]), Some(0x1F_1234));
        assert_eq!(lba(&[0x41, 0, 0, 1, 2, 3, 0, 0, 1, 0]), Some(0x10203));
        assert_eq!(lba(&[0x00, 0x3F, 0x12, 0x34, 1, 0]), None);
        assert_eq!(lba(&[0x04, 0x1F, 0x12, 0x34, 1, 0]), None);
    }

    #[test]
    fn group_lengths() {
        assert_eq!(standard_length(0x08), Some(6));
        assert_eq!(standard_length(0x28), Some(10));
        assert_eq!(standard_length(0x55), Some(10));
        assert_eq!(standard_length(0x88), Some(16));
        assert_eq!(standard_length(0xA8), Some(12));
        assert_eq!(standard_length(0x7F), None);
        assert_eq!(standard_length(0xD0), None);
    }

    #[test]
    fn too_short() {
        assert_eq!(Cdb::new(&[0x28, 0, 0]).err(), Some(CdbError::TooShort));
    }

    #[test]
    fn read6_zero_length_means_256() {
        let c = Cdb::new(&[0x08, 0x3F, 0xFF, 0xFF, 0x00, 0x00]).unwrap();
        assert_eq!(
            c.rw6(),
            BlockRange {
                lba: 0x1F_FFFF,
                blocks: 256
            }
        );
        assert_eq!(c.cdb_lun(), 1);
    }

    #[test]
    fn read10_and_control() {
        let c = Cdb::new(&[0x28, 0, 0x01, 0x02, 0x03, 0x04, 0, 0x00, 0x10, 0x03]).unwrap();
        assert_eq!(
            c.rw10(),
            BlockRange {
                lba: 0x0102_0304,
                blocks: 16
            }
        );
        assert!(c.link() && c.flag());
    }

    #[test]
    fn read16() {
        let mut b = [0u8; 16];
        b[0] = 0x88;
        b[2..10].copy_from_slice(&0x0000_0123_4567_89ABu64.to_be_bytes());
        b[10..14].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        let c = Cdb::new(&b).unwrap();
        assert_eq!(c.rw16().lba, 0x0123_4567_89AB);
        assert_eq!(c.rw16().blocks, 0x1_0000);
    }

    #[test]
    fn field_past_end_reads_zero() {
        let c = Cdb::new(&[0x00, 1, 2, 3, 4, 5]).unwrap();
        assert_eq!(c.field(4, 4), 0x0405_0000);
    }
}
