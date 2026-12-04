//! MODE SENSE and MODE SELECT framework (TGT-131 to TGT-144, DSK-87 to
//! DSK-95).
//!
//! The framework builds the parameter header, the block descriptor and the
//! common pages of the TGT-136 table. The logical unit supplies what is
//! device-specific through [`ModeParameters`] and its device pages
//! ([`LogicalUnit::mode_page`](crate::LogicalUnit::mode_page)), and applies
//! the validated result of a MODE SELECT.

use scsi_core::inquiry::device_type;
use scsi_core::sense::asc;
use scsi_core::{Asc, Cdb, Sense, SenseKey};

use crate::HostMode;

/// Block sizes MODE SELECT accepts (TGT-142, OQ-DSK-1).
pub const BLOCK_SIZES: core::ops::RangeInclusive<u32> = 64..=8192;

/// Largest MODE SENSE response the framework builds.
pub const SENSE_BUFFER: usize = 512;

/// Largest MODE SELECT parameter list the framework accepts.
pub const SELECT_BUFFER: usize = 512;

/// Order of the pages in an all-pages (3Fh) response (TGT-136, DSK-91).
pub const ALL_PAGES_ORDER: [u8; 16] = [
    0x01, 0x02, 0x03, 0x04, 0x05, 0x07, 0x08, 0x0A, 0x0C, 0x0D, 0x0E, 0x2F, 0x10, 0x2A, 0x30, 0x00,
];

/// Cylinder geometry reported in pages 03h and 04h.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ModeGeometry {
    pub heads: u8,
    pub sectors_per_track: u16,
}

impl ModeGeometry {
    /// Cylinders for a capacity of `blocks` (DSK-51), rounded down.
    pub fn cylinders(&self, blocks: u64) -> u64 {
        let per_cylinder = u64::from(self.heads) * u64::from(self.sectors_per_track);
        blocks.checked_div(per_cylinder).unwrap_or(0)
    }
}

/// Host quirks and options that select common pages (TGT-115, TGT-128 to
/// TGT-130, TGT-136).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ModeOptions {
    /// Apple quirk: vendor page 30h.
    pub apple: bool,
    /// PC-9801-55 quirk: reduced page set, block count in the descriptor,
    /// page 03h variations.
    pub pc98: bool,
    /// Removable medium: page 03h reports RMB as INQUIRY does (DSK-92).
    pub removable: bool,
    /// CD-ROM: pages 01h and 07h have the CD-ROM length 06h in SCSI-2
    /// mode (DSK-92).
    pub cd: bool,
    /// Quirk QRK-503: page 03h with PS and byte 20 = C0h, CD-ROM pages 01h
    /// and 07h with the disk length 0Ah (DSK-95a).
    pub original_pages: bool,
}

/// Device-specific values of the mode parameters, as the unit reports them
/// at command time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ModeParameters {
    /// Peripheral device type for page 00h.
    pub peripheral_type: u8,
    /// Medium type in the header (TGT-133).
    pub medium_type: u8,
    /// Device-specific parameter in the header (WP bit 80h, tape buffered
    /// mode).
    pub device_specific: u8,
    /// Density code of the block descriptor.
    pub density: u8,
    /// Current block size for the block descriptor and page 03h.
    pub block_size: u32,
    /// Capacity in blocks of `block_size`.
    pub blocks: u64,
    /// Geometry for pages 03h and 04h; `None` leaves them out (optical).
    pub geometry: Option<ModeGeometry>,
    /// Report the notch page 0Ch in SCSI-2 mode (not optical, not tape).
    pub notch_page: bool,
    /// A block descriptor block length of 0 selects variable-block mode
    /// (tape, TGT-142).
    pub variable_blocks: bool,
    pub options: ModeOptions,
}

/// A validated MODE SELECT parameter list, handed to the unit to apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeSelect<'a> {
    /// Device-specific parameter of the header.
    pub device_specific: u8,
    /// Density code of the block descriptor, when one was sent.
    pub density: Option<u8>,
    /// New block size from the block descriptor or page 03h; 0 selects
    /// variable-block mode on a tape.
    pub block_size: Option<u32>,
    /// The page area, up to a page code 00h or the end of the list.
    pub pages: &'a [u8],
}

impl<'a> ModeSelect<'a> {
    /// The pages of the list, each including its 2-byte header.
    pub fn pages(&self) -> Pages<'a> {
        Pages { rest: self.pages }
    }
}

/// Iterator over the pages of a validated parameter list.
pub struct Pages<'a> {
    rest: &'a [u8],
}

impl<'a> Iterator for Pages<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        if self.rest.len() < 2 {
            return None;
        }
        let len = 2 + usize::from(self.rest[1]);
        let (page, rest) = self.rest.split_at(len.min(self.rest.len()));
        self.rest = rest;
        Some(page)
    }
}

fn illegal(a: Asc) -> Sense {
    Sense::new(SenseKey::IllegalRequest, a)
}

/// Fields of a MODE SENSE CDB (TGT-131).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SenseRequest {
    pub ten: bool,
    pub dbd: bool,
    /// Page control: 0 current, 1 changeable, 2 default, 3 saved.
    pub pc: u8,
    pub page: u8,
    pub allocation: usize,
}

impl SenseRequest {
    pub fn parse(cdb: &Cdb<'_>) -> Result<Self, Sense> {
        let ten = cdb.opcode() == scsi_core::opcode::MODE_SENSE_10;
        if cdb.field(3, 1) != 0 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let b2 = cdb.field(2, 1) as u8;
        Ok(Self {
            ten,
            dbd: cdb.field(1, 1) & 0x08 != 0,
            pc: b2 >> 6,
            page: b2 & 0x3F,
            allocation: if ten {
                cdb.field(7, 2) as usize
            } else {
                cdb.field(4, 1) as usize
            },
        })
    }
}

/// Builds a MODE SENSE response into `out` and returns its full length
/// before allocation-length truncation (TGT-132 to TGT-137).
///
/// `device_page` writes a device-specific page into its buffer, with the
/// values of the requested page control, and returns the length, 0 when
/// the unit has no such page.
/// `unit_attention` is `EnableUnitAttention` for page 00h.
pub fn mode_sense(
    req: &SenseRequest,
    p: &ModeParameters,
    mode: HostMode,
    unit_attention: bool,
    out: &mut [u8; SENSE_BUFFER],
    mut device_page: impl FnMut(u8, &mut [u8]) -> usize,
) -> Result<usize, Sense> {
    out.fill(0);
    let header = if req.ten { 8 } else { 4 };
    let mut n = header;
    if !req.dbd {
        let d = &mut out[n..n + 8];
        d[0] = p.density;
        if p.options.pc98 {
            let blocks = p.blocks.min(0xFF_FFFF) as u32;
            d[1..4].copy_from_slice(&blocks.to_be_bytes()[1..]);
        }
        d[5..8].copy_from_slice(&p.block_size.min(0xFF_FFFF).to_be_bytes()[1..]);
        n += 8;
    }
    let mut emit = |code: u8, out: &mut [u8; SENSE_BUFFER], n: &mut usize| -> bool {
        let room = &mut out[*n..];
        let len = page(
            code,
            req.pc,
            p,
            mode,
            unit_attention,
            room,
            &mut device_page,
        );
        *n += len;
        len != 0
    };
    if req.page == 0x3F {
        for code in ALL_PAGES_ORDER {
            if p.options.pc98 && matches!(code, 0x00 | 0x02 | 0x07 | 0x08 | 0x0A | 0x0C) {
                continue;
            }
            emit(code, out, &mut n);
        }
    } else if (p.options.pc98 && matches!(req.page, 0x00 | 0x02)) || !emit(req.page, out, &mut n) {
        return Err(illegal(asc::INVALID_FIELD_IN_CDB));
    }

    if req.ten {
        out[0..2].copy_from_slice(&((n - 2) as u16).to_be_bytes());
        out[2] = p.medium_type;
        out[3] = p.device_specific;
        out[7] = if req.dbd { 0 } else { 8 };
    } else {
        out[0] = (n - 1).min(0xFF) as u8;
        out[1] = p.medium_type;
        out[2] = p.device_specific;
        out[3] = if req.dbd { 0 } else { 8 };
    }
    Ok(n)
}

/// Writes page `code` for page control `pc` into `out` and returns its
/// length including the header, 0 when the page does not apply: the
/// common pages of TGT-136 with the changeable values of TGT-135, else
/// the unit's `device_page`.
pub fn page(
    code: u8,
    pc: u8,
    p: &ModeParameters,
    mode: HostMode,
    unit_attention: bool,
    out: &mut [u8],
    mut device_page: impl FnMut(u8, &mut [u8]) -> usize,
) -> usize {
    let (len, common) = match common_page(code, p, mode, unit_attention, out) {
        Some(len) => (len, true),
        None => (device_page(code, out), false),
    };
    if pc == 1 && common && len > 2 {
        out[2..len].fill(0);
        if code == 0x03 {
            out[12] = 0xFF;
            out[13] = 0xFF;
        }
    }
    len
}

/// Checks a MODE SELECT page against the page MODE SENSE reports
/// (TGT-143, SCSI-2 8.2.8): `report(pc, out)` writes the page for page
/// control 0 (current) or 1 (changeable) and returns its length. A page
/// the target does not report, a different page length, or a change
/// outside the changeable bits is INVALID FIELD IN PARAMETER LIST. Bit 7
/// of byte 0 (PS) is reserved in MODE SELECT and not compared.
pub fn check_page_against(
    sent: &[u8],
    mut report: impl FnMut(u8, &mut [u8]) -> usize,
) -> Result<(), Sense> {
    let invalid = || illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST);
    let mut current = [0u8; 256];
    let n = report(0, &mut current);
    if n < 2 || n != sent.len() {
        return Err(invalid());
    }
    let mut changeable = [0u8; 256];
    if report(1, &mut changeable) != n {
        return Err(invalid());
    }
    let fixed = sent[2..n]
        .iter()
        .zip(&current[2..n])
        .zip(&changeable[2..n])
        .any(|((s, c), m)| (s ^ c) & !m != 0);
    if fixed { Err(invalid()) } else { Ok(()) }
}

/// Whether page `sent` differs from the current values `report` writes
/// (PS not compared).
pub fn page_changes(sent: &[u8], mut report: impl FnMut(&mut [u8]) -> usize) -> bool {
    let mut current = [0u8; 256];
    let n = report(&mut current);
    n != sent.len()
        || sent.len() > 1 && (sent[0] ^ current[0]) & 0x7F != 0
        || sent[1..] != current[1..n]
}

/// A page of the TGT-136 table that the framework owns: `Some(len)` with
/// the page written (`Some(0)` when it does not apply), `None` for a page
/// the unit supplies.
fn common_page(
    code: u8,
    p: &ModeParameters,
    mode: HostMode,
    unit_attention: bool,
    out: &mut [u8],
) -> Option<usize> {
    let scsi2 = mode == HostMode::Scsi2;
    let put = |out: &mut [u8], bytes: &[u8]| {
        out[..bytes.len()].copy_from_slice(bytes);
        bytes.len()
    };
    let cd_pages = p.options.cd && !p.options.original_pages;
    let len = match code {
        0x01 if scsi2 && cd_pages => put(out, &[0x01, 0x06, 0x26, 0, 0, 0, 0, 0]),
        0x01 if scsi2 => put(out, &[0x01, 0x0A, 0x26, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        0x01 => put(out, &[0x01, 0x06, 0x26, 0, 0, 0, 0, 0xFF]),
        0x02 if p.options.pc98 => 0,
        0x02 if scsi2 => put(
            out,
            &[0x02, 0x0E, 0, 0, 0, 0x0A, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ),
        0x02 => put(out, &[0x02, 0x0A, 0, 0, 0, 0x0A, 0, 0, 0, 0, 0, 0]),
        0x03 => match p.geometry {
            Some(g) => {
                let b = &mut out[..24];
                b.fill(0);
                // No page is savable (PS = 0, DSK-90); QRK-503 sets it.
                b[0] = if p.options.original_pages { 0x83 } else { 0x03 };
                b[1] = 0x16;
                if p.options.pc98 {
                    b[3] = g.heads;
                }
                b[10..12].copy_from_slice(&g.sectors_per_track.to_be_bytes());
                b[12..14].copy_from_slice(&(p.block_size.min(0xFFFF) as u16).to_be_bytes());
                b[15] = if p.options.pc98 { 0 } else { 1 };
                // SSEC: soft sectors; RMB mirrors the INQUIRY RMB bit
                // (DSK-92, SCSI-2 8.3.3.3).
                b[20] = if p.options.original_pages {
                    0xC0
                } else if p.options.removable {
                    0xA0
                } else {
                    0x80
                };
                24
            }
            None => 0,
        },
        0x04 => match p.geometry {
            Some(g) => {
                let cyl = g.cylinders(p.blocks).min(0xFF_FFFF) as u32;
                let cyl = &cyl.to_be_bytes()[1..];
                let len = if scsi2 { 24 } else { 20 };
                let b = &mut out[..len];
                b.fill(0);
                b[0] = 0x04;
                b[1] = (len - 2) as u8;
                b[2..5].copy_from_slice(cyl);
                b[5] = g.heads;
                b[6..9].copy_from_slice(cyl);
                b[9..12].copy_from_slice(cyl);
                b[13] = 0x01;
                if scsi2 {
                    b[20..22].copy_from_slice(&5400u16.to_be_bytes());
                }
                len
            }
            None => 0,
        },
        0x07 if scsi2 && cd_pages => put(out, &[0x07, 0x06, 0, 0x01, 0, 0, 0, 0]),
        // SCSI-2 table 199 reserves 07h and 08h for tapes (TAP-17).
        0x07 | 0x08 if p.peripheral_type == device_type::SEQUENTIAL_ACCESS => 0,
        0x07 if scsi2 => put(out, &[0x07, 0x0A, 0, 0x01, 0, 0, 0, 0, 0, 0, 0, 0]),
        0x08 if scsi2 => put(out, &[0x08, 0x0A, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        0x0A if scsi2 => put(out, &[0x0A, 0x06, 0, 0x01, 0, 0, 0, 0]),
        0x0C if scsi2 && p.notch_page => {
            out[..24].fill(0);
            out[0] = 0x0C;
            out[1] = 0x16;
            24
        }
        0x07 | 0x08 | 0x0A | 0x0C => 0,
        0x30 if p.options.apple => put(out, b"\x30\x16APPLE COMPUTER, INC   "),
        0x30 => 0,
        0x38 => {
            out[..16].fill(0);
            out[0] = 0x38;
            out[1] = 0x0E;
            16
        }
        0x00 if p.options.pc98 => 0,
        0x00 => put(
            out,
            &[
                0x00,
                0x02,
                if unit_attention { 0x80 } else { 0x90 },
                p.peripheral_type,
            ],
        ),
        _ => return None,
    };
    Some(len)
}

/// Fields of a MODE SELECT CDB (TGT-139).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectRequest {
    pub ten: bool,
    /// Page format (CDB byte 1 bit 4): the parameters after the block
    /// descriptors are mode pages (TGT-143).
    pub pf: bool,
    pub length: usize,
}

impl SelectRequest {
    pub fn parse(cdb: &Cdb<'_>) -> Self {
        let ten = cdb.opcode() == scsi_core::opcode::MODE_SELECT_10;
        Self {
            ten,
            pf: cdb.field(1, 1) & 0x10 != 0,
            length: if ten {
                cdb.field(7, 2) as usize
            } else {
                cdb.field(4, 1) as usize
            },
        }
    }
}

/// Validates a received MODE SELECT parameter list completely (TGT-139 to
/// TGT-143). `check_page` validates the pages the unit owns (CD audio
/// control 0Eh and others); every other page is accepted and ignored.
/// With `pf` clear the bytes after the block descriptors are vendor-specific
/// (X3.131-1986 9.11, SCSI-2 8.2.8): complete pages are parsed and trailing
/// bytes that form no complete page are ignored.
pub fn mode_select<'a>(
    ten: bool,
    pf: bool,
    list: &'a [u8],
    variable_blocks: bool,
    mut check_page: impl FnMut(&[u8]) -> Result<(), Sense>,
) -> Result<ModeSelect<'a>, Sense> {
    let length_error = || illegal(asc::PARAMETER_LIST_LENGTH_ERROR);
    let header = if ten { 8 } else { 4 };
    if list.len() < header {
        return Err(length_error());
    }
    let (device_specific, bd_len) = if ten {
        (list[3], usize::from(u16::from_be_bytes([list[6], list[7]])))
    } else {
        (list[2], usize::from(list[3]))
    };
    if header + bd_len > list.len() {
        return Err(length_error());
    }
    let block_size_ok = |size: u32| BLOCK_SIZES.contains(&size);
    let mut sel = ModeSelect {
        device_specific,
        density: None,
        block_size: None,
        pages: &[],
    };
    if bd_len >= 8 {
        let d = &list[header..header + 8];
        sel.density = Some(d[0]);
        let size = u32::from_be_bytes([0, d[5], d[6], d[7]]);
        if !(block_size_ok(size) || variable_blocks && size == 0) {
            return Err(illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST));
        }
        sel.block_size = Some(size);
    }

    let start = header + bd_len;
    let mut i = start;
    while i < list.len() {
        let code = list[i] & 0x3F;
        if code == 0 {
            break;
        }
        let end = if i + 2 > list.len() {
            None
        } else {
            Some(i + 2 + usize::from(list[i + 1])).filter(|&e| e <= list.len())
        };
        let Some(end) = end else {
            if pf {
                return Err(length_error());
            }
            break;
        };
        let len = end - i - 2;
        let page = &list[i..end];
        if code == 0x03 {
            if len != 0x16 {
                return Err(illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST));
            }
            let size = u32::from(u16::from_be_bytes([page[12], page[13]]));
            // A tape in variable-block mode reports 0 bytes per sector
            // (TGT-134); the page comes back unchanged and selects nothing.
            if variable_blocks && size == 0 {
                i = end;
                continue;
            }
            if !block_size_ok(size) {
                return Err(illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST));
            }
            sel.block_size = Some(size);
        } else {
            check_page(page)?;
        }
        i = end;
    }
    sel.pages = &list[start..i];
    Ok(sel)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec;
    use std::vec::Vec;

    fn disk() -> ModeParameters {
        ModeParameters {
            peripheral_type: 0,
            medium_type: 0,
            device_specific: 0,
            density: 0,
            block_size: 512,
            blocks: 2048,
            geometry: Some(ModeGeometry {
                heads: 16,
                sectors_per_track: 32,
            }),
            notch_page: true,
            variable_blocks: false,
            options: ModeOptions::default(),
        }
    }

    fn sense(page: u8, pc: u8, p: &ModeParameters, mode: HostMode) -> Result<Vec<u8>, Sense> {
        let req = SenseRequest {
            ten: false,
            dbd: true,
            pc,
            page,
            allocation: 255,
        };
        let mut out = [0u8; SENSE_BUFFER];
        let n = mode_sense(&req, p, mode, false, &mut out, |_, _| 0)?;
        Ok(out[..n].to_vec())
    }

    #[test]
    fn tgt_143_pf0_ignores_trailing_bytes_that_form_no_page() {
        // A block descriptor of 512-byte blocks, then one vendor byte.
        let mut list = vec![0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x02, 0x00];
        assert_eq!(
            mode_select(false, false, &list, false, |_| Ok(()))
                .unwrap()
                .block_size,
            Some(512)
        );
        list.push(0x01);
        let sel = mode_select(false, false, &list, false, |_| Ok(())).unwrap();
        assert_eq!(sel.block_size, Some(512));
        assert!(sel.pages.is_empty());
        let e = mode_select(false, true, &list, false, |_| Ok(())).unwrap_err();
        assert_eq!(e.asc, asc::PARAMETER_LIST_LENGTH_ERROR);
        // A page whose body runs past the data.
        list.truncate(12);
        list.extend_from_slice(&[0x0A, 0x0A, 0, 0]);
        assert!(mode_select(false, false, &list, false, |_| Ok(())).is_ok());
        // Complete pages are still checked with PF = 0.
        list.truncate(12);
        list.extend_from_slice(&[0x03, 0x02, 0, 0]);
        let e = mode_select(false, false, &list, false, |_| Ok(())).unwrap_err();
        assert_eq!(e.asc, asc::INVALID_FIELD_IN_PARAMETER_LIST);
    }

    #[test]
    fn tgt_136_page_04_cylinders() {
        let d = sense(0x04, 0, &disk(), HostMode::Scsi2).unwrap();
        assert_eq!(&d[4..10], &[0x04, 0x16, 0, 0, 4, 16]);
        assert_eq!(&d[24..26], &[0x15, 0x18]);
    }

    #[test]
    fn tgt_135_changeable_page_03() {
        let d = sense(0x03, 1, &disk(), HostMode::Scsi2).unwrap();
        assert_eq!(&d[4..6], &[0x03, 0x16]);
        assert!(d[6..16].iter().all(|&b| b == 0));
        assert_eq!(&d[16..18], &[0xFF, 0xFF]);
        assert!(d[18..].iter().all(|&b| b == 0));
    }

    #[test]
    fn tgt_143_pages_iterator_and_terminator() {
        let list = [0, 0, 0, 0, 0x01, 0x02, 0xAA, 0xBB, 0x00, 0x05];
        let sel = mode_select(false, true, &list, false, |_| Ok(())).unwrap();
        let pages: Vec<&[u8]> = sel.pages().collect();
        assert_eq!(pages, vec![&[0x01, 0x02, 0xAA, 0xBB][..]]);
    }
}
