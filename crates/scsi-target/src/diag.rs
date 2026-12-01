//! Diagnostic pages of SEND DIAGNOSTIC and RECEIVE DIAGNOSTIC RESULTS
//! (TGT-105, TGT-106; SCSI-2 8.3.1, 9.3.1).

use scsi_core::sense::asc;
use scsi_core::{Sense, SenseKey};

use crate::mode::ModeParameters;

/// Length of the translate address page.
pub const TRANSLATE_LEN: usize = 14;

/// Supported diagnostic pages page: 00h and 40h.
pub const SUPPORTED_PAGES: [u8; 6] = [0x00, 0x00, 0x00, 0x02, 0x00, 0x40];

/// Code of the translate address page.
pub const TRANSLATE_ADDRESS: u8 = 0x40;

/// Address formats of the translate address page.
const LOGICAL_BLOCK: u8 = 0;
const BYTES_FROM_INDEX: u8 = 4;
const PHYSICAL_SECTOR: u8 = 5;

fn invalid_parameter() -> Sense {
    Sense::new(
        SenseKey::IllegalRequest,
        asc::INVALID_FIELD_IN_PARAMETER_LIST,
    )
}

fn be(b: &[u8]) -> u64 {
    b.iter().fold(0, |acc, &x| (acc << 8) | u64::from(x))
}

/// The result page for a translate address page `sent` by SEND DIAGNOSTIC,
/// using the unit's geometry, block size and capacity (TGT-106).
pub fn translate(
    sent: &[u8; TRANSLATE_LEN],
    p: &ModeParameters,
) -> Result<[u8; TRANSLATE_LEN], Sense> {
    let g = p.geometry.ok_or_else(invalid_parameter)?;
    let heads = u64::from(g.heads);
    let sectors = u64::from(g.sectors_per_track);
    let block_size = u64::from(p.block_size);
    if heads == 0 || sectors == 0 || block_size == 0 {
        return Err(invalid_parameter());
    }
    let supplied = sent[4] & 0x07;
    let wanted = sent[5] & 0x07;
    let valid = |f: u8| matches!(f, LOGICAL_BLOCK | BYTES_FROM_INDEX | PHYSICAL_SECTOR);
    if !valid(supplied) || !valid(wanted) {
        return Err(invalid_parameter());
    }
    let address = &sent[6..14];
    let lba = if supplied == LOGICAL_BLOCK {
        be(&address[0..4])
    } else {
        let cylinder = be(&address[0..3]);
        let head = u64::from(address[3]);
        let position = be(&address[4..8]);
        let sector = if supplied == BYTES_FROM_INDEX {
            position / block_size
        } else {
            position
        };
        if head >= heads || sector >= sectors {
            return Err(invalid_parameter());
        }
        (cylinder * heads + head) * sectors + sector
    };
    if lba >= p.blocks {
        return Err(invalid_parameter());
    }

    let mut out = [0u8; TRANSLATE_LEN];
    out[0] = TRANSLATE_ADDRESS;
    out[3] = 0x0A;
    out[4] = supplied;
    out[5] = wanted;
    if wanted == LOGICAL_BLOCK {
        out[6..10].copy_from_slice(&(lba as u32).to_be_bytes());
    } else {
        let cylinder = lba / (heads * sectors);
        let head = (lba / sectors) % heads;
        let sector = lba % sectors;
        let position = if wanted == BYTES_FROM_INDEX {
            sector * block_size
        } else {
            sector
        };
        out[6..9].copy_from_slice(&(cylinder as u32).to_be_bytes()[1..]);
        out[9] = head as u8;
        out[10..14].copy_from_slice(&(position as u32).to_be_bytes());
    }
    Ok(out)
}
