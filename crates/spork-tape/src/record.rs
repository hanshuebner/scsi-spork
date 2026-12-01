//! Record-structured tape images: SIMH TAP and TPC (TAP-40 to TAP-47).
//!
//! A record image is a sequence of objects (data records and filemarks)
//! followed by end of data. The head is between two objects; its position
//! is the number of objects in front of it (TAP-46), its offset the byte
//! where the previous object ends.

use spork_disk::{ImageStore, StoreError};

use crate::name::Extension;
use crate::store::TapeImage;

/// SIMH TAP markers (TAP-42).
const TAP_FILEMARK: u32 = 0x0000_0000;
const TAP_END_OF_MEDIUM: u32 = 0xFFFF_FFFF;
const TAP_ERASE_GAP: u32 = 0xFFFE_FFFF;
/// TPC end of data (TAP-43).
const TPC_END_OF_DATA: u16 = 0xFFFF;

/// Objects examined when a file is classified (TAP-41).
const DETECT_OBJECTS: usize = 32;
/// Filemarks allowed in front of the first data record (TAP-41).
const DETECT_LEADING_FILEMARKS: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Format {
    /// SIMH TAP: 32-bit length words in front of and behind each record.
    Tap,
    /// TPC: a 16-bit length in front of each record.
    Tpc,
}

/// Format and padding variant of a record image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Framing {
    pub format: Format,
    /// Odd-length records carry one pad byte.
    pub padded: bool,
}

impl Framing {
    /// Longest data record (TAP-45).
    pub const fn max_record(&self) -> u32 {
        match self.format {
            Format::Tap => 0xFF_FFFF,
            Format::Tpc => 65_534,
        }
    }

    const fn length_bytes(&self) -> u64 {
        match self.format {
            Format::Tap => 4,
            Format::Tpc => 2,
        }
    }

    fn pad(&self, len: u32) -> u64 {
        u64::from(self.padded && len % 2 == 1)
    }

    /// Bytes a filemark takes in the image.
    pub const fn filemark_len(&self) -> u64 {
        self.length_bytes()
    }

    /// Bytes a data record of `len` bytes takes in the image (TAP-44).
    pub fn record_len(&self, len: u32) -> u64 {
        let trailer = match self.format {
            Format::Tap => 4,
            Format::Tpc => 0,
        };
        self.length_bytes() + u64::from(len) + self.pad(len) + trailer
    }
}

/// The object in front of the head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Object {
    /// A data record of `len` bytes starting at image offset `data`;
    /// `bad` for a SIMH record of class 8 (recorded with error).
    Record {
        len: u32,
        bad: bool,
        data: u64,
    },
    Filemark,
    /// End of data: end of the file, a SIMH end-of-medium marker or a TPC
    /// end-of-data length. The head does not pass it.
    EndOfData,
    /// The image is damaged here (TAP-42, TAP-43).
    Damage,
}

async fn read_le<S: ImageStore, const L: usize>(img: &mut S, off: u64) -> Result<u32, StoreError> {
    let mut b = [0u8; L];
    img.read(off, &mut b).await?;
    Ok(b.iter().rev().fold(0, |acc, &x| (acc << 8) | u32::from(x)))
}

/// Parses the object at `off` and returns it with the offset behind it
/// (`off` itself for end of data and damage). SIMH erase gaps are
/// skipped.
pub async fn parse<S: ImageStore>(
    img: &mut S,
    framing: Framing,
    mut off: u64,
) -> Result<(Object, u64), StoreError> {
    let start = off;
    let size = img.size();
    match framing.format {
        Format::Tap => loop {
            if off == size {
                return Ok((Object::EndOfData, start));
            }
            if off + 4 > size {
                return Ok((Object::Damage, start));
            }
            let marker = read_le::<S, 4>(img, off).await?;
            match marker {
                TAP_FILEMARK => return Ok((Object::Filemark, off + 4)),
                TAP_END_OF_MEDIUM => return Ok((Object::EndOfData, start)),
                TAP_ERASE_GAP => {
                    off += 4;
                    continue;
                }
                _ => {}
            }
            let class = marker >> 28;
            let len = marker & 0x0FFF_FFFF;
            if class != 0 && class != 8 {
                return Ok((Object::Damage, start));
            }
            let data = off + 4;
            let trailer = data + u64::from(len) + framing.pad(len);
            if trailer + 4 > size || read_le::<S, 4>(img, trailer).await? != marker {
                return Ok((Object::Damage, start));
            }
            let record = Object::Record {
                len,
                bad: class == 8,
                data,
            };
            return Ok((record, trailer + 4));
        },
        Format::Tpc => {
            if off == size {
                return Ok((Object::EndOfData, start));
            }
            if off + 2 > size {
                return Ok((Object::Damage, start));
            }
            let len = read_le::<S, 2>(img, off).await? as u16;
            match len {
                0 => Ok((Object::Filemark, off + 2)),
                TPC_END_OF_DATA => Ok((Object::EndOfData, start)),
                _ => {
                    let data = off + 2;
                    let end = data + u64::from(len);
                    if end > size {
                        return Ok((Object::Damage, start));
                    }
                    // A missing pad byte at the end of the file is tolerated.
                    let end = (end + framing.pad(u32::from(len))).min(size);
                    let record = Object::Record {
                        len: u32::from(len),
                        bad: false,
                        data,
                    };
                    Ok((record, end))
                }
            }
        }
    }
}

/// Walks the start of the image with `framing` (TAP-41).
pub async fn detect<S: ImageStore>(img: &mut S, framing: Framing) -> Result<bool, StoreError> {
    let mut off = 0;
    let mut filemarks = 0;
    let mut records = 0;
    for _ in 0..DETECT_OBJECTS {
        let (object, end) = parse(img, framing, off).await?;
        match object {
            Object::EndOfData => return Ok(filemarks + records > 0),
            Object::Damage => return Ok(false),
            Object::Filemark => {
                filemarks += 1;
                if records == 0 && filemarks > DETECT_LEADING_FILEMARKS {
                    return Ok(false);
                }
            }
            Object::Record { .. } => records += 1,
        }
        off = end;
    }
    Ok(records > 0)
}

/// Classifies a single tape image file as SIMH TAP, TPC (`Some`) or raw
/// (`None`) (TAP-40, TAP-41).
pub async fn classify<S: ImageStore>(
    img: &mut S,
    ext: Extension,
) -> Result<Option<Framing>, StoreError> {
    let tap = |padded| Framing {
        format: Format::Tap,
        padded,
    };
    let tpc = |padded| Framing {
        format: Format::Tpc,
        padded,
    };
    if img.size() == 0 {
        return Ok(match ext {
            Extension::Tap => Some(tap(true)),
            Extension::Tpc => Some(tpc(true)),
            Extension::Other => None,
        });
    }
    let mut candidates = [Some(tap(true)), Some(tap(false)), None, None];
    if ext == Extension::Tpc {
        candidates[2] = Some(tpc(true));
        candidates[3] = Some(tpc(false));
    }
    for framing in candidates.into_iter().flatten() {
        if detect(img, framing).await? {
            return Ok(Some(framing));
        }
    }
    Ok(None)
}

const MARKS: usize = 64;
const WINDOW: usize = 32;

/// Known object starts for reverse motion (TAP-46): checkpoints every
/// `stride` positions from beginning of tape, with the stride doubled when
/// they run out, and a window of consecutive recent positions. Reverse
/// motion takes a position from the window, or scans forward from the
/// nearest checkpoint and refills the window.
#[derive(Clone, Debug)]
struct Positions {
    marks: [u64; MARKS],
    marks_len: usize,
    stride: u64,
    window: [u64; WINDOW],
    window_start: u64,
    window_len: usize,
}

impl Positions {
    fn new() -> Self {
        Self {
            marks: [0; MARKS],
            marks_len: 1,
            stride: 1,
            window: [0; WINDOW],
            window_start: 0,
            window_len: 1,
        }
    }

    /// Position `pos` starts at offset `off`; reached by passing the
    /// object in front of it.
    fn note(&mut self, pos: u64, off: u64) {
        if pos == self.marks_len as u64 * self.stride {
            if self.marks_len == MARKS {
                for i in 0..MARKS / 2 {
                    self.marks[i] = self.marks[2 * i];
                }
                self.marks_len = MARKS / 2;
                self.stride *= 2;
            }
            if pos == self.marks_len as u64 * self.stride {
                self.marks[self.marks_len] = off;
                self.marks_len += 1;
            }
        }
        let end = self.window_start + self.window_len as u64;
        if pos == end {
            if self.window_len == WINDOW {
                self.window.copy_within(1.., 0);
                self.window_start += 1;
                self.window_len -= 1;
            }
            self.window[self.window_len] = off;
            self.window_len += 1;
        } else if pos < self.window_start || pos > end {
            self.window_start = pos;
            self.window[0] = off;
            self.window_len = 1;
        }
    }

    fn lookup(&self, pos: u64) -> Option<u64> {
        pos.checked_sub(self.window_start)
            .filter(|&i| i < self.window_len as u64)
            .map(|i| self.window[i as usize])
    }

    /// The checkpoint at or in front of `pos`.
    fn nearest_mark(&self, pos: u64) -> (u64, u64) {
        let k = ((pos / self.stride) as usize).min(self.marks_len - 1);
        (k as u64 * self.stride, self.marks[k])
    }

    /// The image was cut at position `pos`, offset `off`.
    fn cut(&mut self, pos: u64, off: u64) {
        self.marks_len = self.marks_len.min((pos / self.stride) as usize + 1);
        if pos >= self.window_start && pos < self.window_start + self.window_len as u64 {
            self.window_len = (pos - self.window_start) as usize + 1;
        } else {
            self.window_start = pos;
            self.window[0] = off;
            self.window_len = 1;
        }
    }
}

/// A SIMH TAP or TPC image with the head position.
pub struct RecordTape<S> {
    image: S,
    framing: Framing,
    pos: u64,
    off: u64,
    positions: Positions,
}

impl<S: TapeImage> RecordTape<S> {
    pub fn new(image: S, framing: Framing) -> Self {
        Self {
            image,
            framing,
            pos: 0,
            off: 0,
            positions: Positions::new(),
        }
    }

    pub fn framing(&self) -> Framing {
        self.framing
    }

    /// Objects in front of the head (TAP-46).
    pub fn position(&self) -> u64 {
        self.pos
    }

    /// Image offset of the head.
    pub fn offset(&self) -> u64 {
        self.off
    }

    pub fn image(&self) -> &S {
        &self.image
    }

    pub fn image_mut(&mut self) -> &mut S {
        &mut self.image
    }

    pub fn into_image(self) -> S {
        self.image
    }

    pub fn rewind(&mut self) {
        self.pos = 0;
        self.off = 0;
    }

    /// The object in front of the head and the offset behind it.
    pub async fn peek(&mut self) -> Result<(Object, u64), StoreError> {
        parse(&mut self.image, self.framing, self.off).await
    }

    /// Moves the head behind the object peeked, which ends at `end`.
    pub fn pass(&mut self, end: u64) {
        self.pos += 1;
        self.off = end;
        self.positions.note(self.pos, end);
    }

    /// Moves the head in front of the previous object and returns that
    /// object; `None` at beginning of tape.
    pub async fn back(&mut self) -> Result<Option<Object>, StoreError> {
        let Some(target) = self.pos.checked_sub(1) else {
            return Ok(None);
        };
        let off = match self.positions.lookup(target) {
            Some(off) => off,
            None => {
                let (mut pos, mut off) = self.positions.nearest_mark(target);
                self.positions.note(pos, off);
                while pos < target {
                    match parse(&mut self.image, self.framing, off).await? {
                        (Object::Record { .. } | Object::Filemark, end) => {
                            pos += 1;
                            off = end;
                            self.positions.note(pos, off);
                        }
                        _ => return Ok(Some(Object::Damage)),
                    }
                }
                off
            }
        };
        let (object, _) = parse(&mut self.image, self.framing, off).await?;
        if matches!(object, Object::Record { .. } | Object::Filemark) {
            self.pos = target;
            self.off = off;
        }
        Ok(Some(object))
    }

    /// Moves the head in front of object `target`; stops at end of data
    /// or damage and returns the object that stopped it, or `None` when
    /// the target was reached.
    pub async fn seek(&mut self, target: u64) -> Result<Option<Object>, StoreError> {
        if target < self.pos || self.positions.nearest_mark(target).0 > self.pos {
            let (pos, off) = self.positions.nearest_mark(target);
            self.pos = pos;
            self.off = off;
            self.positions.note(pos, off);
        }
        while self.pos < target {
            match self.peek().await? {
                (Object::Record { .. } | Object::Filemark, end) => self.pass(end),
                (stop, _) => return Ok(Some(stop)),
            }
        }
        Ok(None)
    }

    /// Discards everything behind the head (TAP-44).
    pub async fn cut(&mut self) -> Result<(), StoreError> {
        self.positions.cut(self.pos, self.off);
        self.image.truncate(self.off).await
    }

    /// Writes the leading length of a record of `len` bytes at the head
    /// and returns the offset of its data. The image must be cut at the
    /// head.
    pub async fn begin_record(&mut self, len: u32) -> Result<u64, StoreError> {
        let (bytes, n) = self.length_word(len);
        self.image.write(self.off, &bytes[..n]).await?;
        Ok(self.off + n as u64)
    }

    /// Writes the pad byte and the trailing length of a record whose data
    /// was written behind [`begin_record`](Self::begin_record), and moves
    /// the head behind it.
    pub async fn end_record(&mut self, len: u32) -> Result<(), StoreError> {
        let mut at = self.off + self.framing.length_bytes() + u64::from(len);
        if self.framing.pad(len) == 1 {
            self.image.write(at, &[0]).await?;
            at += 1;
        }
        if self.framing.format == Format::Tap {
            let (bytes, n) = self.length_word(len);
            self.image.write(at, &bytes[..n]).await?;
            at += n as u64;
        }
        self.pass(at);
        Ok(())
    }

    /// Writes a filemark at the head and moves behind it.
    pub async fn write_filemark(&mut self) -> Result<(), StoreError> {
        let n = self.framing.filemark_len();
        self.image.write(self.off, &[0u8; 4][..n as usize]).await?;
        self.pass(self.off + n);
        Ok(())
    }

    fn length_word(&self, len: u32) -> ([u8; 4], usize) {
        match self.framing.format {
            Format::Tap => (len.to_le_bytes(), 4),
            Format::Tpc => (len.to_le_bytes(), 2),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tap_46_positions_thin_out_and_cut() {
        let mut p = Positions::new();
        for pos in 1..=200u64 {
            p.note(pos, pos * 10);
        }
        assert!(p.stride >= 4);
        let (mpos, moff) = p.nearest_mark(150);
        assert!(mpos <= 150 && 150 - mpos < p.stride);
        assert_eq!(moff, mpos * 10);
        assert_eq!(p.lookup(200), Some(2000));
        assert_eq!(p.lookup(169), Some(1690));
        assert_eq!(p.lookup(168), None);
        p.cut(100, 1000);
        assert!(p.nearest_mark(199).0 <= 100);
        assert_eq!(p.lookup(100), Some(1000));
        assert_eq!(p.lookup(101), None);
    }

    #[test]
    fn tap_44_footprints() {
        let tap = Framing {
            format: Format::Tap,
            padded: true,
        };
        assert_eq!(tap.record_len(3), 4 + 3 + 1 + 4);
        let tpc = Framing {
            format: Format::Tpc,
            padded: false,
        };
        assert_eq!(tpc.record_len(3), 2 + 3);
        assert_eq!(tpc.filemark_len(), 2);
    }
}
