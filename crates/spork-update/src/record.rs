//! The identification record (PLT-114a): 72 bytes, aligned to 16, in
//! the image's first 4 KiB.
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 8 | magic `SPORKFW1` |
//! | 8 | 8 | chip, `rp2040` or `rp2350`, NUL-padded |
//! | 16 | 16 | board family (PLT-001), NUL-padded |
//! | 32 | 32 | version (PLT-001a), NUL-padded |
//! | 64 | 4 | start address of the image in flash, little-endian |
//! | 68 | 4 | length of the image in bytes, little-endian |
//!
//! The firmware builds it as a static in the section `.spork_id`, which
//! the link places after the vector table; the length is a linker
//! symbol.

pub const MAGIC: [u8; 8] = *b"SPORKFW1";
pub const SIZE: usize = 72;
/// The record lies within this many bytes from the image's start.
pub const SEARCH: usize = 4096;
pub const ALIGN: usize = 16;

/// A text field of `N` bytes, NUL-padded; text longer than the field is
/// cut, for a `const` record.
pub const fn field<const N: usize>(s: &str) -> [u8; N] {
    let b = s.as_bytes();
    let mut out = [0u8; N];
    let mut i = 0;
    while i < N && i < b.len() {
        out[i] = b[i];
        i += 1;
    }
    out
}

/// A record read from an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record {
    chip: [u8; 8],
    family: [u8; 16],
    version: [u8; 32],
    pub start: u32,
    pub len: u32,
}

fn text(b: &[u8]) -> &str {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    core::str::from_utf8(&b[..n]).unwrap_or("")
}

impl Record {
    pub fn chip(&self) -> &str {
        text(&self.chip)
    }

    pub fn family(&self) -> &str {
        text(&self.family)
    }

    pub fn version(&self) -> &str {
        text(&self.version)
    }

    /// The address after the image's last byte.
    pub fn end(&self) -> u32 {
        self.start.saturating_add(self.len)
    }

    /// The record at `b`'s start, if it is one: the magic, text fields
    /// of UTF-8 and a length that is not zero.
    pub fn parse(b: &[u8]) -> Option<Record> {
        if b.len() < SIZE || b[..8] != MAGIC {
            return None;
        }
        let word = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        let mut r = Record {
            chip: [0; 8],
            family: [0; 16],
            version: [0; 32],
            start: word(64),
            len: word(68),
        };
        r.chip.copy_from_slice(&b[8..16]);
        r.family.copy_from_slice(&b[16..32]);
        r.version.copy_from_slice(&b[32..64]);
        let utf8 = |f: &[u8]| {
            let n = f.iter().position(|&c| c == 0).unwrap_or(f.len());
            core::str::from_utf8(&f[..n]).is_ok()
        };
        (utf8(&r.chip) && utf8(&r.family) && utf8(&r.version) && r.len > 0).then_some(r)
    }

    /// The first record in `head`, the image's first bytes, at a
    /// 16-byte boundary within [`SEARCH`] bytes.
    pub fn find(head: &[u8]) -> Option<Record> {
        let n = head.len().min(SEARCH);
        (0..n.saturating_sub(SIZE - 1))
            .step_by(ALIGN)
            .find_map(|at| Record::parse(&head[at..n]))
    }

    /// The record as bytes, for tests and tools.
    pub fn bytes(chip: &str, family: &str, version: &str, start: u32, len: u32) -> [u8; SIZE] {
        let mut out = [0u8; SIZE];
        out[..8].copy_from_slice(&MAGIC);
        out[8..16].copy_from_slice(&field::<8>(chip));
        out[16..32].copy_from_slice(&field::<16>(family));
        out[32..64].copy_from_slice(&field::<32>(version));
        out[64..68].copy_from_slice(&start.to_le_bytes());
        out[68..72].copy_from_slice(&len.to_le_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_114a_record_is_found_at_a_16_byte_boundary() {
        let mut head = [0xFFu8; 4096];
        let r = Record::bytes("rp2040", "v2", "0.1.5", 0x1000_0000, 0x17_0000);
        head[0x1C0..0x1C0 + SIZE].copy_from_slice(&r);
        let f = Record::find(&head).unwrap();
        assert_eq!(
            (f.chip(), f.family(), f.version(), f.len),
            ("rp2040", "v2", "0.1.5", 0x17_0000)
        );
        // Not at a boundary: not found.
        let mut off = [0xFFu8; 4096];
        off[0x1C4..0x1C4 + SIZE].copy_from_slice(&r);
        assert_eq!(Record::find(&off), None);
        // Beyond the first 4 KiB: not found.
        let mut far = [0xFFu8; 8192];
        far[4096..4096 + SIZE].copy_from_slice(&r);
        assert_eq!(Record::find(&far), None);
    }

    #[test]
    fn plt_114a_record_needs_a_length() {
        let r = Record::bytes("rp2040", "v2", "0.1.5", 0x1000_0000, 0);
        assert_eq!(Record::parse(&r), None);
    }
}
