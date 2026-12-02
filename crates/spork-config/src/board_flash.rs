//! The board configuration's place in flash (BCF-1 to BCF-6): two
//! sectors, each holding at most one copy, a 32-byte header and the
//! `spork-board.toml` text. Start-up uses the valid copy with the higher
//! sequence number; a save erases the other sector, programs the new copy
//! there and reads it back, so a power failure at any moment leaves the
//! previous or the new copy in use.
//!
//! The flash itself is behind [`BoardFlash`]; the firmware implements it
//! on the chip's flash, the tests on a simulated one that can lose power
//! at any step.

use core::fmt;

/// Bytes of one sector; the region is two of them.
pub const SECTOR: usize = 4096;
/// Bytes of the header (BCF-2).
pub const HEADER: usize = 32;
/// Largest payload (BCF-2).
pub const MAX_PAYLOAD: usize = SECTOR - HEADER;
/// The format version this firmware writes (BCF-2).
pub const VERSION: u16 = 1;
/// Bytes programmed at once: the flash page.
pub const PAGE: usize = 256;

const MAGIC: [u8; 4] = *b"SPBC";

/// CRC-32 with the PKZIP polynomial (reflected 0xEDB88320, initial and
/// final value all ones), as PLT-112.
pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(!0, data) ^ !0
}

/// Continues a CRC-32 over `data`; start with `!0`, finish with `^ !0`.
pub fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                crc >> 1 ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    crc
}

/// The two sectors of the region.
pub trait BoardFlash {
    type Error: fmt::Debug;
    /// Reads `buf.len()` bytes of sector `sector` (0 or 1) from `offset`.
    fn read(&mut self, sector: usize, offset: usize, buf: &mut [u8]) -> Result<(), Self::Error>;
    /// Erases sector `sector`: every byte becomes 0xFF.
    fn erase(&mut self, sector: usize) -> Result<(), Self::Error>;
    /// Programs `data` into the erased sector `sector` from `offset`; both
    /// are multiples of [`PAGE`].
    fn program(&mut self, sector: usize, offset: usize, data: &[u8]) -> Result<(), Self::Error>;
}

/// Why a sector holds no valid copy (BCF-3, BCF-5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Invalid {
    /// Erased: all bytes 0xFF.
    Empty,
    /// No `SPBC` at the start.
    Magic,
    /// The header length is not 32.
    HeaderLength,
    /// The header CRC does not match.
    HeaderCrc,
    /// The payload length is above [`MAX_PAYLOAD`].
    PayloadLength,
    /// The payload CRC does not match.
    PayloadCrc,
    /// The sector could not be read.
    Read,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Invalid::Empty => "empty",
            Invalid::Magic => "unknown magic",
            Invalid::HeaderLength => "wrong header length",
            Invalid::HeaderCrc => "header CRC error",
            Invalid::PayloadLength => "payload too long",
            Invalid::PayloadCrc => "payload CRC error",
            Invalid::Read => "read error",
        })
    }
}

/// A valid copy in a sector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Stored {
    pub sector: usize,
    pub sequence: u32,
    pub version: u16,
    pub len: usize,
}

/// The header of a copy with sequence number `sequence` and `payload`.
pub fn header(sequence: u32, payload: &[u8]) -> [u8; HEADER] {
    let mut h = [0u8; HEADER];
    h[0..4].copy_from_slice(&MAGIC);
    h[4..6].copy_from_slice(&VERSION.to_le_bytes());
    h[6..8].copy_from_slice(&(HEADER as u16).to_le_bytes());
    h[8..12].copy_from_slice(&sequence.to_le_bytes());
    h[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    h[16..20].copy_from_slice(&crc32(payload).to_le_bytes());
    let c = crc32(&h[..28]);
    h[28..32].copy_from_slice(&c.to_le_bytes());
    h
}

/// The whole sector image of a copy: header, payload, the rest 0xFF.
/// `None` when the payload is longer than [`MAX_PAYLOAD`].
pub fn sector_image(sequence: u32, payload: &[u8]) -> Option<[u8; SECTOR]> {
    if payload.len() > MAX_PAYLOAD {
        return None;
    }
    let mut s = [0xFF; SECTOR];
    s[..HEADER].copy_from_slice(&header(sequence, payload));
    s[HEADER..HEADER + payload.len()].copy_from_slice(payload);
    Some(s)
}

fn le16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Checks the header of `sector` and the CRC of its payload (BCF-3).
pub fn check<F: BoardFlash>(flash: &mut F, sector: usize) -> Result<Stored, Invalid> {
    let mut h = [0u8; HEADER];
    flash.read(sector, 0, &mut h).map_err(|_| Invalid::Read)?;
    if h.iter().all(|&b| b == 0xFF) {
        return Err(Invalid::Empty);
    }
    if h[0..4] != MAGIC {
        return Err(Invalid::Magic);
    }
    if usize::from(le16(&h[6..8])) != HEADER {
        return Err(Invalid::HeaderLength);
    }
    if crc32(&h[..28]) != le32(&h[28..32]) {
        return Err(Invalid::HeaderCrc);
    }
    let len = le32(&h[12..16]) as usize;
    if len > MAX_PAYLOAD {
        return Err(Invalid::PayloadLength);
    }
    let mut crc = !0;
    let mut chunk = [0u8; 64];
    let mut at = 0;
    while at < len {
        let n = (len - at).min(chunk.len());
        flash
            .read(sector, HEADER + at, &mut chunk[..n])
            .map_err(|_| Invalid::Read)?;
        crc = crc32_update(crc, &chunk[..n]);
        at += n;
    }
    if crc ^ !0 != le32(&h[16..20]) {
        return Err(Invalid::PayloadCrc);
    }
    Ok(Stored {
        sector,
        sequence: le32(&h[8..12]),
        version: le16(&h[4..6]),
        len,
    })
}

/// `a` comes after `b` in serial-number arithmetic, so the counter may
/// wrap (BCF-3).
pub fn newer(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

/// What start-up finds in the region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Found {
    /// The copy in use.
    Valid(Stored),
    /// Both sectors erased.
    Empty,
    /// No valid copy; the reason of the sector that is not empty.
    Invalid(Invalid),
}

/// Finds the copy in use: the valid one with the higher sequence number
/// (BCF-3).
pub fn find<F: BoardFlash>(flash: &mut F) -> Found {
    let a = check(flash, 0);
    let b = check(flash, 1);
    match (a, b) {
        (Ok(a), Ok(b)) => Found::Valid(if newer(b.sequence, a.sequence) { b } else { a }),
        (Ok(c), Err(_)) | (Err(_), Ok(c)) => Found::Valid(c),
        (Err(Invalid::Empty), Err(Invalid::Empty)) => Found::Empty,
        (Err(Invalid::Empty), Err(e)) | (Err(e), Err(_)) => Found::Invalid(e),
    }
}

/// Reads the payload of `copy` into `buf`; the payload bytes.
pub fn read_payload<'b, F: BoardFlash>(
    flash: &mut F,
    copy: &Stored,
    buf: &'b mut [u8],
) -> Result<&'b mut [u8], F::Error> {
    let n = copy.len.min(buf.len());
    flash.read(copy.sector, HEADER, &mut buf[..n])?;
    Ok(&mut buf[..n])
}

/// Why a save failed (BCF-4); the previous copy stays in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum SaveError {
    /// The payload is longer than [`MAX_PAYLOAD`].
    TooLong,
    Erase,
    Program,
    /// The copy read back differs or does not check out.
    ReadBack,
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SaveError::TooLong => "the configuration is longer than 4064 bytes",
            SaveError::Erase => "erasing the sector failed",
            SaveError::Program => "programming the sector failed",
            SaveError::ReadBack => "the copy read back differs",
        })
    }
}

/// Saves `payload` as the next copy (BCF-4): erases the sector that does
/// not hold `current`, programs header and payload with the next
/// sequence number page by page and reads the copy back. Returns the new
/// copy, which is then the one in use.
pub fn save<F: BoardFlash>(
    flash: &mut F,
    current: Option<Stored>,
    payload: &[u8],
) -> Result<Stored, SaveError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(SaveError::TooLong);
    }
    let (sector, sequence) = match current {
        Some(c) => (1 - c.sector, c.sequence.wrapping_add(1)),
        None => (0, 1),
    };
    flash.erase(sector).map_err(|_| SaveError::Erase)?;
    let h = header(sequence, payload);
    let total = HEADER + payload.len();
    let mut page = [0xFFu8; PAGE];
    let mut at = 0;
    while at < total {
        for (i, b) in page.iter_mut().enumerate() {
            let p = at + i;
            *b = if p < HEADER {
                h[p]
            } else if p < total {
                payload[p - HEADER]
            } else {
                0xFF
            };
        }
        flash
            .program(sector, at, &page)
            .map_err(|_| SaveError::Program)?;
        at += PAGE;
    }
    let copy = check(flash, sector).map_err(|_| SaveError::ReadBack)?;
    if copy.sequence != sequence || copy.len != payload.len() {
        return Err(SaveError::ReadBack);
    }
    let mut chunk = [0u8; 64];
    for (i, want) in payload.chunks(chunk.len()).enumerate() {
        let got = &mut chunk[..want.len()];
        flash
            .read(sector, HEADER + i * 64, got)
            .map_err(|_| SaveError::ReadBack)?;
        if got != want {
            return Err(SaveError::ReadBack);
        }
    }
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A NOR flash: erase sets bytes to 0xFF, programming clears bits.
    /// With `budget` set, power fails after that many byte operations;
    /// the operation in progress stops part way.
    #[derive(Clone)]
    struct SimFlash {
        sectors: [[u8; SECTOR]; 2],
        budget: Option<usize>,
        /// Byte operations so far.
        steps: usize,
        erases: [u32; 2],
    }

    #[derive(Debug)]
    struct PowerFail;

    impl SimFlash {
        fn new() -> Self {
            SimFlash {
                sectors: [[0xFF; SECTOR]; 2],
                budget: None,
                steps: 0,
                erases: [0; 2],
            }
        }

        fn tick(&mut self) -> Result<(), PowerFail> {
            if self.budget.is_some_and(|b| self.steps >= b) {
                return Err(PowerFail);
            }
            self.steps += 1;
            Ok(())
        }
    }

    impl BoardFlash for SimFlash {
        type Error = PowerFail;

        fn read(&mut self, sector: usize, offset: usize, buf: &mut [u8]) -> Result<(), PowerFail> {
            buf.copy_from_slice(&self.sectors[sector][offset..offset + buf.len()]);
            Ok(())
        }

        fn erase(&mut self, sector: usize) -> Result<(), PowerFail> {
            self.erases[sector] += 1;
            // An erase in progress leaves the sector partly erased, in
            // 256-byte steps.
            for p in 0..SECTOR / PAGE {
                self.tick()?;
                self.sectors[sector][p * PAGE..(p + 1) * PAGE].fill(0xFF);
            }
            Ok(())
        }

        fn program(&mut self, sector: usize, offset: usize, data: &[u8]) -> Result<(), PowerFail> {
            assert_eq!(offset % PAGE, 0);
            assert_eq!(data.len() % PAGE, 0);
            for (i, &b) in data.iter().enumerate() {
                self.tick()?;
                self.sectors[sector][offset + i] &= b;
            }
            Ok(())
        }
    }

    fn text(flash: &mut SimFlash) -> Option<Vec<u8>> {
        match find(flash) {
            Found::Valid(c) => {
                let mut buf = [0u8; MAX_PAYLOAD];
                Some(read_payload(flash, &c, &mut buf).unwrap().to_vec())
            }
            _ => None,
        }
    }

    #[test]
    fn bcf_2_crc32_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn bcf_2_header_layout() {
        let h = header(7, b"[ramdisk]\nid = 3\n");
        assert_eq!(&h[0..4], b"SPBC");
        assert_eq!(le16(&h[4..6]), 1);
        assert_eq!(le16(&h[6..8]), 32);
        assert_eq!(le32(&h[8..12]), 7);
        assert_eq!(le32(&h[12..16]), 17);
        assert_eq!(le32(&h[16..20]), crc32(b"[ramdisk]\nid = 3\n"));
        assert_eq!(&h[20..28], &[0; 8]);
        assert_eq!(le32(&h[28..32]), crc32(&h[..28]));
    }

    #[test]
    fn bcf_5_empty_flash_is_empty() {
        let mut f = SimFlash::new();
        assert_eq!(find(&mut f), Found::Empty);
    }

    #[test]
    fn bcf_3_save_and_find() {
        let mut f = SimFlash::new();
        let c = save(&mut f, None, b"a = 1\n").unwrap();
        assert_eq!((c.sector, c.sequence, c.len), (0, 1, 6));
        assert_eq!(find(&mut f), Found::Valid(c));
        assert_eq!(text(&mut f).unwrap(), b"a = 1\n");
    }

    #[test]
    fn bcf_6_saves_alternate_sectors() {
        let mut f = SimFlash::new();
        let mut cur = None;
        for i in 0..10u32 {
            let payload = format!("n = {i}\n");
            let c = save(&mut f, cur, payload.as_bytes()).unwrap();
            assert_eq!(c.sequence, i + 1);
            assert_eq!(c.sector, i as usize % 2);
            cur = Some(c);
            assert_eq!(text(&mut f).unwrap(), payload.as_bytes());
        }
        assert_eq!(f.erases, [5, 5]);
    }

    #[test]
    fn bcf_3_sequence_wraps() {
        let mut f = SimFlash::new();
        f.sectors[0] = sector_image(u32::MAX, b"old").unwrap();
        f.sectors[1] = sector_image(0, b"new").unwrap();
        assert_eq!(text(&mut f).unwrap(), b"new");
        assert!(newer(0, u32::MAX));
        assert!(newer(5, 4));
        assert!(!newer(4, 5));
        let c = match find(&mut f) {
            Found::Valid(c) => c,
            other => panic!("{other:?}"),
        };
        let n = save(&mut f, Some(c), b"next").unwrap();
        assert_eq!((n.sector, n.sequence), (0, 1));
    }

    #[test]
    fn bcf_3_corrupt_copies() {
        let good = sector_image(3, b"good").unwrap();
        let newer_copy = sector_image(4, b"newer").unwrap();
        let cases: [(usize, Invalid); 5] = [
            (0, Invalid::Magic),
            (6, Invalid::HeaderLength),
            (10, Invalid::HeaderCrc),
            (30, Invalid::HeaderCrc),
            (HEADER + 1, Invalid::PayloadCrc),
        ];
        for (byte, reason) in cases {
            let mut f = SimFlash::new();
            f.sectors[0] = good;
            f.sectors[1] = newer_copy;
            f.sectors[1][byte] ^= 0x01;
            assert_eq!(check(&mut f, 1), Err(reason), "byte {byte}");
            // The older valid copy is used.
            assert_eq!(text(&mut f).unwrap(), b"good", "byte {byte}");
            // Alone, the corrupt copy gives the reason (BCF-5).
            f.sectors[0] = [0xFF; SECTOR];
            assert_eq!(find(&mut f), Found::Invalid(reason));
        }
        // A length beyond the sector with a matching header CRC.
        let mut f = SimFlash::new();
        let mut s = sector_image(1, b"x").unwrap();
        s[12..16].copy_from_slice(&5000u32.to_le_bytes());
        let c = crc32(&s[..28]);
        s[28..32].copy_from_slice(&c.to_le_bytes());
        f.sectors[1] = s;
        assert_eq!(find(&mut f), Found::Invalid(Invalid::PayloadLength));
    }

    #[test]
    fn bcf_3_higher_version_is_read() {
        let mut f = SimFlash::new();
        let mut s = sector_image(1, b"x = 1").unwrap();
        s[4] = 2;
        let c = crc32(&s[..28]);
        s[28..32].copy_from_slice(&c.to_le_bytes());
        f.sectors[0] = s;
        match find(&mut f) {
            Found::Valid(c) => assert_eq!(c.version, 2),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn bcf_4_too_long_is_refused_without_erasing() {
        let mut f = SimFlash::new();
        let c = save(&mut f, None, b"a").unwrap();
        assert_eq!(
            save(&mut f, Some(c), &[b'x'; MAX_PAYLOAD + 1]),
            Err(SaveError::TooLong)
        );
        assert_eq!(f.erases, [1, 0]);
        assert!(save(&mut f, Some(c), &[b'x'; MAX_PAYLOAD]).is_ok());
    }

    /// BCF-4: power fails at every byte operation of a save; afterwards
    /// the old or the new copy is in use, never anything else, and the
    /// other sector keeps its copy.
    #[test]
    fn bcf_4_power_fail_at_every_step() {
        let old: &[u8] = b"[ramdisk]\nid = 3\n";
        let new: Vec<u8> = b"[ramdisk]\nid = 5\n# padding\n"
            .iter()
            .copied()
            .cycle()
            .take(700)
            .collect();
        for first_save in [false, true] {
            // `first_save`: the region was empty, the save is the first.
            let mut base = SimFlash::new();
            let mut cur = None;
            if !first_save {
                // Two earlier saves, so both sectors hold copies.
                cur = Some(save(&mut base, None, b"older").unwrap());
                cur = Some(save(&mut base, cur, old).unwrap());
            }
            let mut full = base.clone();
            full.steps = 0;
            save(&mut full, cur, &new).unwrap();
            let total = full.steps;
            assert!(total > SECTOR / PAGE + new.len());
            for budget in 0..total {
                let mut f = base.clone();
                f.steps = 0;
                f.budget = Some(budget);
                assert!(save(&mut f, cur, &new).is_err());
                f.budget = None;
                let got = text(&mut f);
                // The save ends with padding pages, so power may fail
                // after the new copy is complete.
                let before = if first_save { None } else { Some(old) };
                assert!(
                    got.as_deref() == before || got.as_deref() == Some(&new[..]),
                    "budget {budget}"
                );
                if budget < total - PAGE {
                    assert_eq!(got.as_deref(), before, "budget {budget}");
                }
                // A later save after power returns works and is used.
                let found = match find(&mut f) {
                    Found::Valid(c) => Some(c),
                    _ => None,
                };
                save(&mut f, found, b"after").unwrap();
                assert_eq!(text(&mut f).unwrap(), b"after", "budget {budget}");
            }
        }
    }

    /// BCF-4: a save into a sector that does not take the data (a worn
    /// cell) fails the read-back, and the previous copy stays in use.
    #[test]
    fn bcf_4_read_back_failure_keeps_previous_copy() {
        struct Stuck(SimFlash);
        impl BoardFlash for Stuck {
            type Error = PowerFail;
            fn read(&mut self, s: usize, o: usize, b: &mut [u8]) -> Result<(), PowerFail> {
                self.0.read(s, o, b)
            }
            fn erase(&mut self, s: usize) -> Result<(), PowerFail> {
                self.0.erase(s)
            }
            fn program(&mut self, s: usize, o: usize, d: &[u8]) -> Result<(), PowerFail> {
                self.0.program(s, o, d)?;
                // Byte 40 of sector 1 stays erased.
                if s == 1 && o == 0 {
                    self.0.sectors[1][40] = 0xFF;
                }
                Ok(())
            }
        }
        let mut f = Stuck(SimFlash::new());
        let c = save(&mut f, None, b"first config").unwrap();
        assert_eq!(
            save(&mut f, Some(c), b"second config"),
            Err(SaveError::ReadBack)
        );
        assert_eq!(text(&mut f.0).unwrap(), b"first config");
    }
}
