//! SASI controller personalities (`docs/requirements/sasi-acsi.md`
//! SAS-2, SAS-3, SAS-9 to SAS-17): the command set of each controller,
//! the status and sense formats it selects in the target engine, and the
//! drive geometry a host sets with the controller's parameter command.

use scsi_target::{CommandSet, CoreQuirks};
pub use spork_config::settings::SasiController;

/// What a personality does with an operation code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// The disk's or the engine's standard behaviour.
    Standard,
    /// Readiness, then GOOD (RECALIBRATE, diagnostics).
    Ready,
    /// Readiness and the address check, then GOOD (track formats,
    /// RE-ASSIGN BLOCK, READ VERIFY).
    Track,
    /// FORMAT DRIVE without a data phase (SAS-9).
    Format,
    /// Receives this many bytes and discards them; with `track` after the
    /// address check (FORMAT TRACKS of the S1420).
    Discard { len: usize, track: bool },
    /// Sends this many zero bytes (READ ECC BURST ERROR LENGTH).
    Zeros(usize),
    /// Receives into the transfer buffer: one block, or `Some(len)` bytes.
    BufferOut(Option<usize>),
    /// Sends from the transfer buffer: one block, or `Some(len)` bytes.
    BufferIn(Option<usize>),
    /// The parameter command of SAS-3.
    SetGeometry,
    /// READ INITIALIZE DATA of the S1420 (SAS-3).
    GetGeometry,
    /// MODE SELECT in the ACB-4000 layout (SAS-3).
    AcbModeSelect,
    /// MODE SENSE in the ACB-4000 layout (SAS-3).
    AcbModeSense,
}

/// Bytes of the ACB-4000 buffer commands (SAS-17).
const ACB_BUFFER: usize = 1024;

/// The command `opcode` stands for on `c`, `None` outside its command set
/// (SAS-9 to SAS-17).
pub fn command(c: SasiController, opcode: u8) -> Option<Command> {
    use Command::*;
    use SasiController::*;
    // SAS-9: every personality.
    match opcode {
        0x00 | 0x03 | 0x08 | 0x0A | 0x0B => return Some(Standard),
        0x01 => return Some(Ready),
        0x04 if matches!(c, Generic | Acb4000) => return Some(Standard),
        0x04 => return Some(Format),
        _ => {}
    }
    let track_formats = matches!(
        c,
        XebecS1410 | XebecS1420 | Omti5000 | Dtc510 | Sa1400 | Wd1002Shd
    );
    match (c, opcode) {
        (XebecS1420, 0x06) => Some(Discard {
            len: 2,
            track: true,
        }),
        (_, 0x05..=0x07) if track_formats => Some(Track),
        (Generic, 0x07) => Some(Track),
        (Generic, 0x12 | 0x15..=0x17 | 0x1A..=0x1D) => Some(Standard),
        (Generic | Acb4000, 0x1B | 0x25 | 0x28 | 0x2A | 0x2E | 0x2F) => Some(Standard),
        (XebecS1420, 0x09) => Some(Track),
        (XebecS1410 | Wd1002Shd, 0x0C) => Some(SetGeometry),
        (XebecS1410 | XebecS1420 | Wd1002Shd, 0x0D) => Some(Zeros(1)),
        (XebecS1410 | XebecS1420 | Wd1002Shd, 0x0E) => Some(Discard {
            len: 3,
            track: false,
        }),
        (XebecS1410 | XebecS1420 | Wd1002Shd, 0x0F) => Some(BufferOut(None)),
        (XebecS1410 | XebecS1420 | Wd1002Shd, 0x10) => Some(BufferIn(None)),
        (XebecS1420, 0x11) => Some(SetGeometry),
        (XebecS1420, 0x12) => Some(GetGeometry),
        (XebecS1410 | XebecS1420 | Wd1002Shd, 0xE0 | 0xE3 | 0xE4) => Some(Ready),
        (Omti5000, 0x0E) => Some(Discard {
            len: 4,
            track: false,
        }),
        (Omti5000, 0xC0 | 0xE0) => Some(Ready),
        (Omti5000, 0xC2) => Some(SetGeometry),
        (Omti5000, 0xEC) => Some(BufferIn(None)),
        (Omti5000, 0xEF) => Some(BufferOut(None)),
        (Dtc510 | Sa1400, 0xE0 | 0xE3) => Some(Ready),
        (Acb4000, 0x13) => Some(BufferOut(Some(ACB_BUFFER))),
        (Acb4000, 0x14) => Some(BufferIn(Some(ACB_BUFFER))),
        (Acb4000, 0x15) => Some(AcbModeSelect),
        (Acb4000, 0x1A) => Some(AcbModeSense),
        _ => None,
    }
}

/// How the engine treats `opcode` on `c` (SAS-2).
pub fn command_set(c: SasiController, opcode: u8) -> CommandSet {
    match command(c, opcode) {
        None => CommandSet::Invalid,
        Some(Command::Standard) => CommandSet::Standard,
        Some(_) => CommandSet::Unit,
    }
}

/// The engine's status and sense formats for `c` (SAS-2 table), over the
/// quirks `q` of the ID.
pub fn core_quirks(c: SasiController, mut q: CoreQuirks) -> CoreQuirks {
    use SasiController::*;
    let xebec = matches!(c, XebecS1410 | XebecS1420);
    let omti = c == Omti5000;
    q.xebec_status = xebec || matches!(c, Dtc510 | Sa1400 | Wd1002Shd);
    q.xebec_sense = xebec;
    q.xebec_no_atn = xebec;
    q.omti_status_id = omti;
    q.omti_link = omti;
    q.omti_sense = omti;
    q.sense_22 = false;
    q
}

/// Data bytes of the parameter command of `c` (SAS-3).
pub fn parameter_len(c: SasiController) -> usize {
    match c {
        SasiController::XebecS1410 | SasiController::Wd1002Shd => 8,
        _ => 10,
    }
}

/// Sectors per track for a block size, as the controller manuals give
/// them (SAS-3).
pub fn sectors_for(block_size: u32) -> u8 {
    match block_size {
        256 => 32,
        1024 => 9,
        _ => 17,
    }
}

/// Why a parameter list was refused (SAS-3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterError {
    /// A value outside the manual's range.
    Invalid,
}

/// The drive geometry a host set with the controller's parameter command
/// (SAS-3), as stored with the image (SAS-3a).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostGeometry {
    pub cylinders: u16,
    pub heads: u8,
    /// Sectors per track.
    pub sectors: u8,
    /// Starting reduced write current cylinder.
    pub reduced_write: u16,
    /// Starting write precompensation cylinder.
    pub precomp: u16,
    pub ecc_burst: u8,
    /// Step option or step code.
    pub step: u8,
}

fn be16(b: &[u8], i: usize) -> u16 {
    u16::from_be_bytes([b[i], b[i + 1]])
}

impl HostGeometry {
    /// Blocks the geometry addresses on `c`: one cylinder fewer on the
    /// S1420, whose cylinder 0 holds the parameters (SAS-3).
    pub fn blocks(&self, c: SasiController) -> u64 {
        let cylinders = match c {
            SasiController::XebecS1420 => self.cylinders.saturating_sub(1),
            _ => self.cylinders,
        };
        u64::from(cylinders) * u64::from(self.heads) * u64::from(self.sectors)
    }

    /// Decodes the parameter list of `c`'s parameter command (SAS-3) for a
    /// unit with `block_size`.
    pub fn from_parameters(
        c: SasiController,
        p: &[u8],
        block_size: u32,
    ) -> Result<HostGeometry, ParameterError> {
        use SasiController::*;
        let g = match c {
            XebecS1410 | Wd1002Shd => {
                let g = HostGeometry {
                    cylinders: be16(p, 0),
                    heads: p[2] & 0x0F,
                    sectors: sectors_for(block_size),
                    reduced_write: be16(p, 3),
                    precomp: be16(p, 5),
                    ecc_burst: p[7] & 0x0F,
                    step: 0,
                };
                if !(1..=1024).contains(&g.cylinders) || !(1..=8).contains(&g.heads) {
                    return Err(ParameterError::Invalid);
                }
                g
            }
            XebecS1420 => {
                let sectors = match p[4] & 0x03 {
                    0b01 => 32,
                    0b10 => 17,
                    _ => return Err(ParameterError::Invalid),
                };
                let g = HostGeometry {
                    cylinders: be16(p, 0),
                    heads: p[2] & 0x07,
                    sectors,
                    reduced_write: be16(p, 5),
                    precomp: be16(p, 7),
                    ecc_burst: p[9] & 0x0F,
                    step: p[3],
                };
                if g.cylinders < 2 || g.heads == 0 {
                    return Err(ParameterError::Invalid);
                }
                g
            }
            Omti5000 => {
                if p[3] > 0x0F {
                    return Err(ParameterError::Invalid);
                }
                HostGeometry {
                    cylinders: be16(p, 4).saturating_add(1),
                    heads: p[3] + 1,
                    sectors: match p[8] {
                        0 => sectors_for(block_size),
                        n => n.saturating_add(1),
                    },
                    reduced_write: 0,
                    precomp: u16::from(p[6]) | u16::from(p[7] & 0x03) << 8,
                    ecc_burst: 0,
                    step: p[1],
                }
            }
            Acb4000 => {
                let g = HostGeometry {
                    cylinders: be16(p, 13),
                    heads: p[15],
                    sectors: sectors_for(block_size),
                    reduced_write: be16(p, 16),
                    precomp: be16(p, 18),
                    ecc_burst: 0,
                    step: p[21],
                };
                if !(1..=2048).contains(&g.cylinders) || !(1..=16).contains(&g.heads) {
                    return Err(ParameterError::Invalid);
                }
                g
            }
            Generic | Dtc510 | Sa1400 => return Err(ParameterError::Invalid),
        };
        Ok(g)
    }

    /// The 10 bytes of READ INITIALIZE DATA (S1420, SAS-3).
    pub fn s1420_parameters(&self) -> [u8; 10] {
        let c = self.cylinders.to_be_bytes();
        let r = self.reduced_write.to_be_bytes();
        let p = self.precomp.to_be_bytes();
        let code = if self.sectors == 32 { 0b01 } else { 0b10 };
        [
            c[0],
            c[1],
            self.heads & 0x07,
            self.step,
            code,
            r[0],
            r[1],
            p[0],
            p[1],
            self.ecc_burst & 0x0F,
        ]
    }

    /// Writes the text of SAS-3a into `out` and returns its length; `out`
    /// holds at least [`TEXT_MAX`] bytes.
    pub fn to_text(&self, out: &mut [u8]) -> usize {
        let fields: [(&str, u16); 7] = [
            ("cylinders", self.cylinders),
            ("heads", self.heads.into()),
            ("sectors", self.sectors.into()),
            ("reduced-write", self.reduced_write),
            ("precomp", self.precomp),
            ("ecc-burst", self.ecc_burst.into()),
            ("step", self.step.into()),
        ];
        let mut n = 0;
        let mut put = |b: &[u8]| {
            out[n..n + b.len()].copy_from_slice(b);
            n += b.len();
        };
        for (key, value) in fields {
            put(key.as_bytes());
            put(b" = ");
            let mut digits = [0u8; 5];
            let mut i = digits.len();
            let mut v = value;
            loop {
                i -= 1;
                digits[i] = b'0' + (v % 10) as u8;
                v /= 10;
                if v == 0 {
                    break;
                }
            }
            put(&digits[i..]);
            put(b"\n");
        }
        n
    }

    /// Reads the text of SAS-3a; `None` without positive cylinders, heads
    /// and sectors. Unknown keys and malformed lines are skipped.
    pub fn from_text(text: &[u8]) -> Option<HostGeometry> {
        let mut g = HostGeometry::default();
        for line in text.split(|&b| b == b'\n') {
            let Some(eq) = line.iter().position(|&b| b == b'=') else {
                continue;
            };
            let key = line[..eq].trim_ascii();
            let Some(value) = parse_decimal(line[eq + 1..].trim_ascii()) else {
                continue;
            };
            let byte = u8::try_from(value).ok();
            match key {
                b"cylinders" => g.cylinders = value,
                b"heads" => g.heads = byte?,
                b"sectors" => g.sectors = byte?,
                b"reduced-write" => g.reduced_write = value,
                b"precomp" => g.precomp = value,
                b"ecc-burst" => g.ecc_burst = byte?,
                b"step" => g.step = byte?,
                _ => {}
            }
        }
        (g.cylinders > 0 && g.heads > 0 && g.sectors > 0).then_some(g)
    }
}

/// Longest text of [`HostGeometry::to_text`].
pub const TEXT_MAX: usize = 128;

fn parse_decimal(s: &[u8]) -> Option<u16> {
    if s.is_empty() || s.len() > 5 {
        return None;
    }
    let mut v: u32 = 0;
    for &b in s {
        if !b.is_ascii_digit() {
            return None;
        }
        v = v * 10 + u32::from(b - b'0');
    }
    u16::try_from(v).ok()
}

/// The ACB-4000 MODE SENSE data (SAS-3): header, extent descriptor with
/// `blocks` and `block_size`, and with `long` the drive parameters of `g`.
pub fn acb_mode_sense(
    g: &HostGeometry,
    blocks: u64,
    block_size: u32,
    long: bool,
) -> ([u8; 22], usize) {
    let mut d = [0u8; 22];
    d[3] = 0x08;
    let b = (blocks.min(0xFF_FFFF) as u32).to_be_bytes();
    d[5..8].copy_from_slice(&b[1..4]);
    d[9..12].copy_from_slice(&block_size.to_be_bytes()[1..4]);
    if !long {
        return (d, 12);
    }
    d[12] = 0x01;
    d[13..15].copy_from_slice(&g.cylinders.to_be_bytes());
    d[15] = g.heads;
    d[16..18].copy_from_slice(&g.reduced_write.to_be_bytes());
    d[18..20].copy_from_slice(&g.precomp.to_be_bytes());
    d[21] = g.step;
    (d, 22)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sas_3a_geometry_text_round_trip() {
        let g = HostGeometry {
            cylinders: 306,
            heads: 4,
            sectors: 17,
            reduced_write: 128,
            precomp: 64,
            ecc_burst: 11,
            step: 0,
        };
        let mut out = [0u8; TEXT_MAX];
        let n = g.to_text(&mut out);
        assert_eq!(
            &out[..n],
            b"cylinders = 306\nheads = 4\nsectors = 17\nreduced-write = 128\nprecomp = 64\necc-burst = 11\nstep = 0\n"
        );
        assert_eq!(HostGeometry::from_text(&out[..n]), Some(g));
        let max = HostGeometry {
            cylinders: u16::MAX,
            heads: u8::MAX,
            sectors: u8::MAX,
            reduced_write: u16::MAX,
            precomp: u16::MAX,
            ecc_burst: u8::MAX,
            step: u8::MAX,
        };
        assert!(max.to_text(&mut out) <= TEXT_MAX);
        // Unknown keys, blanks and CR are skipped; a missing head count
        // gives no geometry.
        let g2 =
            HostGeometry::from_text(b"# note\r\ncylinders=612\r\nheads = 2\nsectors = 32\nx = 1\n");
        assert_eq!(
            g2.map(|g| (g.cylinders, g.heads, g.sectors)),
            Some((612, 2, 32))
        );
        assert_eq!(
            HostGeometry::from_text(b"cylinders = 612\nsectors = 17\n"),
            None
        );
    }

    #[test]
    fn sas_3_parameter_layouts() {
        use SasiController::*;
        let p = [0x01, 0x32, 0x04, 0x00, 0x80, 0x00, 0x40, 0x0B];
        let g = HostGeometry::from_parameters(XebecS1410, &p, 512).unwrap();
        assert_eq!((g.cylinders, g.heads, g.sectors), (306, 4, 17));
        assert_eq!((g.reduced_write, g.precomp, g.ecc_burst), (128, 64, 11));
        assert_eq!(g.blocks(XebecS1410), 306 * 4 * 17);
        let s = [0x01, 0x32, 0x04, 0x00, 0x01, 0x00, 0x80, 0x00, 0x40, 0x0B];
        let g = HostGeometry::from_parameters(XebecS1420, &s, 512).unwrap();
        assert_eq!((g.cylinders, g.heads, g.sectors), (306, 4, 32));
        assert_eq!(g.blocks(XebecS1420), 305 * 4 * 32);
        assert_eq!(g.s1420_parameters(), s);
        let o = [9, 0x3C, 0, 3, 0x01, 0x31, 0x80, 0, 0, 0];
        let g = HostGeometry::from_parameters(Omti5000, &o, 512).unwrap();
        assert_eq!((g.cylinders, g.heads, g.sectors), (306, 4, 17));
        let mut a = [0u8; 22];
        a[3] = 8;
        a[10] = 0x02;
        a[12] = 1;
        a[13..15].copy_from_slice(&306u16.to_be_bytes());
        a[15] = 2;
        let g = HostGeometry::from_parameters(Acb4000, &a, 512).unwrap();
        assert_eq!((g.cylinders, g.heads, g.sectors), (306, 2, 17));
        assert_eq!(acb_mode_sense(&g, 10404, 512, true).0, {
            let mut e = a;
            e[7] = (10404 & 0xFF) as u8;
            e[6] = (10404 >> 8) as u8;
            e
        });
        // Out of range.
        let mut bad = p;
        bad[2] = 9;
        assert!(HostGeometry::from_parameters(Wd1002Shd, &bad, 512).is_err());
        let mut bad = s;
        bad[4] = 0;
        assert!(HostGeometry::from_parameters(XebecS1420, &bad, 512).is_err());
    }
}
