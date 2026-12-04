//! Cue sheets (CDR-4 to CDR-8): track layout of a CD on one or more data
//! files.
//!
//! The parser takes the cue sheet in chunks of any size and keeps one line
//! at a time, so a sheet of 99 tracks parses completely whatever its size in
//! bytes (CDR-7). Each `FILE` statement is handed to the caller, which looks
//! the file up and answers with its size; the resulting [`CueSheet`] numbers
//! the files in statement order.
//!
//! Disc layout: every track owns a range of LBAs from its start to the next
//! track's start. A track begins with its unstored pregap (`PREGAP`,
//! silence), followed by the sectors stored in the file from the track's
//! start time on (a stored pregap between `INDEX 00` and `INDEX 01`, then
//! the track data), and ends with its unstored postgap (`POSTGAP`).
//! Unstored gaps shift every later LBA of the disc (OQ-CDR-1 to
//! OQ-CDR-3).

use crate::msf::FRAMES_PER_SECOND;

/// Red Book maximum of tracks on a disc (CDR-7).
pub const MAX_TRACKS: usize = 99;
/// Data files a cue sheet may reference.
pub const MAX_FILES: usize = MAX_TRACKS;
/// Longest statement line kept; a `FILE` line with a long file name (255
/// characters) fits.
pub const LINE_MAX: usize = 320;

/// Track modes of the `TRACK` statement (CDR-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum TrackMode {
    Audio,
    Cdg,
    Mode1_2048,
    Mode1_2352,
    Mode2_2048,
    Mode2_2324,
    Mode2_2336,
    Mode2_2352,
    Cdi2336,
    Cdi2352,
}

impl TrackMode {
    /// The mode named `word`, case-insensitively; `None` for an unknown
    /// name.
    pub fn from_name(word: &[u8]) -> Option<Self> {
        use TrackMode::*;
        const NAMES: [(&[u8], TrackMode); 10] = [
            (b"AUDIO", Audio),
            (b"CDG", Cdg),
            (b"MODE1/2048", Mode1_2048),
            (b"MODE1/2352", Mode1_2352),
            (b"MODE2/2048", Mode2_2048),
            (b"MODE2/2324", Mode2_2324),
            (b"MODE2/2336", Mode2_2336),
            (b"MODE2/2352", Mode2_2352),
            (b"CDI/2336", Cdi2336),
            (b"CDI/2352", Cdi2352),
        ];
        NAMES
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(word))
            .map(|&(_, m)| m)
    }

    /// Bytes per sector in the data file.
    pub fn sector_size(self) -> u32 {
        use TrackMode::*;
        match self {
            Audio | Mode1_2352 | Mode2_2352 | Cdi2352 => 2352,
            Cdg => 2448,
            Mode1_2048 | Mode2_2048 => 2048,
            Mode2_2324 => 2324,
            Mode2_2336 | Cdi2336 => 2336,
        }
    }

    /// CD-DA samples (an audio track; CD+G carries its graphics after the
    /// samples of each sector).
    pub fn is_audio(self) -> bool {
        matches!(self, TrackMode::Audio | TrackMode::Cdg)
    }

    /// ADR 1 and the control nibble of the Q sub-channel: 10h audio, 14h
    /// data (CDR-19, CDR-25).
    pub fn control(self) -> u8 {
        if self.is_audio() { 0x10 } else { 0x14 }
    }

    /// Modes the emulation reads as specified; others are accepted with a
    /// log message (CDR-5).
    pub fn is_supported(self) -> bool {
        use TrackMode::*;
        matches!(self, Audio | Mode1_2048 | Mode1_2352 | Mode2_2352)
    }
}

/// File types of the `FILE` statement (CDR-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum FileType {
    Binary,
    Motorola,
    Mp3,
    Wave,
    Aiff,
}

impl FileType {
    /// The type named `word`, case-insensitively; unknown names are
    /// `BINARY`.
    pub fn from_name(word: &[u8]) -> Self {
        use FileType::*;
        [
            (&b"MOTOROLA"[..], Motorola),
            (b"MP3", Mp3),
            (b"WAVE", Wave),
            (b"AIFF", Aiff),
        ]
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(word))
        .map_or(Binary, |&(_, t)| t)
    }
}

/// One track of a parsed cue sheet, with its LBAs on the disc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Track {
    /// Track number from the `TRACK` statement.
    pub number: u8,
    pub mode: TrackMode,
    /// Index of the data file, in `FILE` statement order.
    pub file: u8,
    /// First LBA of the track: the start of its unstored pregap, of its
    /// stored pregap (`INDEX 00`), or `INDEX 01`.
    pub start: u32,
    /// First LBA stored in the data file.
    pub stored: u32,
    /// LBA after the last one stored in the data file; an unstored
    /// postgap follows up to the next track's start.
    pub stored_end: u32,
    /// `INDEX 01`: the data start reported in the TOC.
    pub data: u32,
    /// File offset of `stored`.
    pub offset: u64,
}

impl Track {
    pub fn sector_size(&self) -> u32 {
        self.mode.sector_size()
    }

    /// File offset of the sector at `lba`, `None` for an LBA in an
    /// unstored gap. `lba` lies inside the track.
    pub fn file_offset(&self, lba: u32) -> Option<u64> {
        (self.stored..self.stored_end)
            .contains(&lba)
            .then(|| self.offset + u64::from(lba - self.stored) * u64::from(self.sector_size()))
    }
}

/// Why a cue sheet was rejected (CDR-5, CDR-7), and the line that caused
/// it (0 for a check at the end of the sheet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CueError {
    pub kind: CueErrorKind,
    pub line: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CueErrorKind {
    /// The sheet describes no track.
    NoTrack,
    /// A referenced data file does not exist.
    MissingFile,
    /// A track's file offset lies beyond the end of its data file.
    OffsetBeyondFile,
    /// A statement that cannot be parsed.
    Syntax,
    /// More than [`MAX_TRACKS`] tracks.
    TooManyTracks,
    /// More than [`MAX_FILES`] files.
    TooManyFiles,
    /// A statement longer than [`LINE_MAX`] bytes.
    LineTooLong,
    /// `TRACK` before any `FILE`, or `INDEX`/`PREGAP`/`POSTGAP` outside a
    /// track.
    Misplaced,
    /// A track without `INDEX 01`.
    NoIndex01,
    /// Index times that go backwards.
    Order,
    /// LBAs beyond 32 bits.
    TooLarge,
}

/// The tracks of a cue-sheet CD. `Copy`, so that one is copied from
/// place to place without a temporary on the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CueSheet {
    tracks: [Track; MAX_TRACKS],
    count: usize,
    files: usize,
    lead_out: u32,
    unsupported: bool,
}

const EMPTY_TRACK: Track = Track {
    number: 0,
    mode: TrackMode::Mode1_2048,
    file: 0,
    start: 0,
    stored: 0,
    stored_end: 0,
    data: 0,
    offset: 0,
};

impl CueSheet {
    pub fn tracks(&self) -> &[Track] {
        &self.tracks[..self.count]
    }

    /// Number of data files.
    pub fn files(&self) -> usize {
        self.files
    }

    /// The lead-out LBA, which is also the capacity (CDR-8).
    pub fn lead_out(&self) -> u32 {
        self.lead_out
    }

    /// A track mode or file type outside the supported set appears; the
    /// sheet is used and the firmware logs it (CDR-5).
    pub fn has_unsupported(&self) -> bool {
        self.unsupported
    }

    /// Index of the track containing `lba`, `None` at or beyond the
    /// lead-out.
    pub fn track_index(&self, lba: u32) -> Option<usize> {
        track_index(self.tracks(), self.lead_out, lba)
    }
}

/// Index of the track of `tracks` (ordered by start) containing `lba`.
pub(crate) fn track_index(tracks: &[Track], lead_out: u32, lba: u32) -> Option<usize> {
    if lba >= lead_out || tracks.is_empty() {
        return None;
    }
    Some(tracks.partition_point(|t| t.start <= lba).saturating_sub(1))
}

/// Times of one track as written in the sheet, in frames relative to its
/// file.
#[derive(Clone, Copy, Debug, Default)]
struct Times {
    index0: Option<u32>,
    index1: Option<u32>,
    pregap: u32,
    postgap: u32,
}

/// Parses a cue sheet given in chunks.
pub struct CueParser {
    sheet: CueSheet,
    times: [Times; MAX_TRACKS],
    line: [u8; LINE_MAX],
    len: usize,
    overflow: bool,
    line_no: u32,
    /// A `FILE` statement is open: its size, first track and start LBA.
    file: Option<(u64, usize, u32)>,
    /// LBA at which the next data file starts.
    next_start: u32,
    error: Option<CueError>,
}

impl Default for CueParser {
    fn default() -> Self {
        Self::new()
    }
}

impl CueParser {
    pub fn new() -> Self {
        let mut p = core::mem::MaybeUninit::<Self>::uninit();
        // SAFETY: `p` is valid for writes and aligned; `init_at` writes
        // every field.
        unsafe {
            Self::init_at(p.as_mut_ptr());
            p.assume_init()
        }
    }

    /// Makes the parser at `p` new in place: a parser in a work area
    /// starts without a copy on the stack (SCF-91).
    ///
    /// # Safety
    ///
    /// `p` is valid for writes and aligned for `CueParser`.
    pub unsafe fn init_at(p: *mut Self) {
        use core::ptr::addr_of_mut;
        // SAFETY: the caller's guarantee; each field is written once, the
        // arrays element by element.
        unsafe {
            let tracks = addr_of_mut!((*p).sheet.tracks).cast::<Track>();
            let times = addr_of_mut!((*p).times).cast::<Times>();
            for i in 0..MAX_TRACKS {
                tracks.add(i).write(EMPTY_TRACK);
                times.add(i).write(Times::default());
            }
            addr_of_mut!((*p).sheet.count).write(0);
            addr_of_mut!((*p).sheet.files).write(0);
            addr_of_mut!((*p).sheet.lead_out).write(0);
            addr_of_mut!((*p).sheet.unsupported).write(false);
            addr_of_mut!((*p).line)
                .cast::<u8>()
                .write_bytes(0, LINE_MAX);
            addr_of_mut!((*p).len).write(0);
            addr_of_mut!((*p).overflow).write(false);
            addr_of_mut!((*p).line_no).write(0);
            addr_of_mut!((*p).file).write(None);
            addr_of_mut!((*p).next_start).write(0);
            addr_of_mut!((*p).error).write(None);
        }
    }

    /// Starts a new sheet in place.
    pub fn reset(&mut self) {
        // SAFETY: `self` is valid for writes and aligned; the parser holds
        // nothing to drop.
        unsafe { Self::init_at(self) }
    }

    /// Parses the next chunk of the sheet. `file` receives the name of
    /// every `FILE` statement (a leading `./` or `.\` removed) with its type
    /// and returns the size of that file, or `None` when it does not exist.
    pub fn feed(
        &mut self,
        chunk: &[u8],
        file: &mut impl FnMut(&[u8], FileType) -> Option<u64>,
    ) -> Result<(), CueError> {
        if let Some(e) = self.error {
            return Err(e);
        }
        for &b in chunk {
            if b == b'\n' || b == b'\r' {
                self.end_line(file)?;
            } else if self.len < LINE_MAX {
                self.line[self.len] = b;
                self.len += 1;
            } else {
                self.overflow = true;
            }
        }
        Ok(())
    }

    /// Parses an unterminated last line and completes the sheet.
    pub fn finish(
        mut self,
        file: &mut impl FnMut(&[u8], FileType) -> Option<u64>,
    ) -> Result<CueSheet, CueError> {
        self.complete(file)?;
        Ok(self.sheet)
    }

    /// [`finish`](Self::finish) in place: the completed sheet is
    /// [`sheet`](Self::sheet).
    pub fn complete(
        &mut self,
        file: &mut impl FnMut(&[u8], FileType) -> Option<u64>,
    ) -> Result<(), CueError> {
        if let Some(e) = self.error {
            return Err(e);
        }
        self.end_line(file)?;
        self.line_no = 0;
        self.close_file().map_err(|kind| self.fail(kind))?;
        if self.sheet.count == 0 {
            return Err(self.fail(CueErrorKind::NoTrack));
        }
        self.sheet.lead_out = self.next_start;
        Ok(())
    }

    /// The sheet parsed so far; complete after [`complete`](Self::complete).
    pub fn sheet(&self) -> &CueSheet {
        &self.sheet
    }

    fn fail(&mut self, kind: CueErrorKind) -> CueError {
        let e = CueError {
            kind,
            line: self.line_no,
        };
        self.error = Some(e);
        e
    }

    fn end_line(
        &mut self,
        file: &mut impl FnMut(&[u8], FileType) -> Option<u64>,
    ) -> Result<(), CueError> {
        self.line_no += 1;
        let len = core::mem::take(&mut self.len);
        let overflow = core::mem::take(&mut self.overflow);
        let line = self.line;
        self.statement(&line[..len], overflow, file)
            .map_err(|kind| self.fail(kind))
    }

    fn statement(
        &mut self,
        line: &[u8],
        overflow: bool,
        file: &mut impl FnMut(&[u8], FileType) -> Option<u64>,
    ) -> Result<(), CueErrorKind> {
        let line = line.trim_ascii();
        let (keyword, rest) = split_word(line);
        let is = |k: &[u8]| keyword.eq_ignore_ascii_case(k);
        let known = ["FILE", "TRACK", "INDEX", "PREGAP", "POSTGAP"]
            .iter()
            .any(|k| is(k.as_bytes()));
        if !known {
            return Ok(());
        }
        if overflow {
            return Err(CueErrorKind::LineTooLong);
        }
        if is(b"FILE") {
            let (name, kind) = file_reference(rest)?;
            self.close_file()?;
            if self.sheet.files == MAX_FILES {
                return Err(CueErrorKind::TooManyFiles);
            }
            let ty = FileType::from_name(kind);
            if ty != FileType::Binary {
                self.sheet.unsupported = true;
            }
            let size = file(name, ty).ok_or(CueErrorKind::MissingFile)?;
            self.sheet.files += 1;
            self.file = Some((size, self.sheet.count, self.next_start));
        } else if is(b"TRACK") {
            if self.file.is_none() {
                return Err(CueErrorKind::Misplaced);
            }
            if self.sheet.count == MAX_TRACKS {
                return Err(CueErrorKind::TooManyTracks);
            }
            let (number, rest) = split_word(rest);
            let (mode, _) = split_word(rest);
            let number = decimal(number)
                .filter(|n| (1..=99).contains(n))
                .ok_or(CueErrorKind::Syntax)?;
            let mode = TrackMode::from_name(mode);
            if !mode.is_some_and(TrackMode::is_supported) {
                self.sheet.unsupported = true;
            }
            let i = self.sheet.count;
            self.sheet.tracks[i] = Track {
                number: number as u8,
                mode: mode.unwrap_or(TrackMode::Mode1_2048),
                file: (self.sheet.files - 1) as u8,
                ..EMPTY_TRACK
            };
            self.times[i] = Times::default();
            self.sheet.count += 1;
        } else {
            let first = self.file.map_or(usize::MAX, |(_, first, _)| first);
            if self.sheet.count == 0 || self.sheet.count <= first {
                return Err(CueErrorKind::Misplaced);
            }
            let t = &mut self.times[self.sheet.count - 1];
            if is(b"INDEX") {
                let (index, rest) = split_word(rest);
                let index = decimal(index).ok_or(CueErrorKind::Syntax)?;
                let time = time(split_word(rest).0)?;
                match index {
                    0 => t.index0 = Some(time),
                    1 => t.index1 = Some(time),
                    _ => {}
                }
            } else if is(b"PREGAP") {
                t.pregap = time(split_word(rest).0)?;
            } else {
                t.postgap = time(split_word(rest).0)?;
            }
        }
        Ok(())
    }

    /// Lays out the tracks of the open data file on the disc.
    fn close_file(&mut self) -> Result<(), CueErrorKind> {
        let Some((size, first, file_start)) = self.file.take() else {
            return Ok(());
        };
        let file_start = u64::from(file_start);
        let end = self.sheet.count;
        let mut acc = 0u64;
        // Start time, file offset at it and sector size of the previous
        // track of this file, with its INDEX 01 time.
        let mut prev: Option<(u32, u64, u32, u32)> = None;
        for k in first..end {
            let t = self.times[k];
            let index1 = t.index1.ok_or(CueErrorKind::NoIndex01)?;
            if t.index0.is_some_and(|i0| i0 > index1) {
                return Err(CueErrorKind::Order);
            }
            let size_k = self.sheet.tracks[k].sector_size();
            // The first track of a file starts at the file's beginning:
            // sectors before its INDEX 00/01 are its stored pregap.
            let start = if k == first {
                0
            } else {
                t.index0.unwrap_or(index1)
            };
            let offset = match prev {
                None => 0,
                Some((p_start, p_offset, p_size, p_index1)) => {
                    if start < p_index1 {
                        return Err(CueErrorKind::Order);
                    }
                    let p = &mut self.sheet.tracks[k - 1];
                    p.stored_end = u32::try_from(u64::from(p.stored) + u64::from(start - p_start))
                        .map_err(|_| CueErrorKind::TooLarge)?;
                    acc += u64::from(self.times[k - 1].postgap);
                    p_offset + u64::from(start - p_start) * u64::from(p_size)
                }
            };
            let data_offset = offset + u64::from(index1 - start) * u64::from(size_k);
            if data_offset > size {
                return Err(CueErrorKind::OffsetBeyondFile);
            }
            let lba = |v: u64| u32::try_from(v).map_err(|_| CueErrorKind::TooLarge);
            let track = &mut self.sheet.tracks[k];
            track.start = lba(file_start + u64::from(start) + acc)?;
            track.stored = lba(u64::from(track.start) + u64::from(t.pregap))?;
            track.data = lba(file_start + u64::from(index1) + acc + u64::from(t.pregap))?;
            track.offset = offset;
            acc += u64::from(t.pregap);
            prev = Some((start, offset, size_k, index1));
        }
        if let Some((_, offset, size_k, _)) = prev {
            let last = &mut self.sheet.tracks[end - 1];
            let stored_end = u64::from(last.stored) + (size - offset) / u64::from(size_k);
            last.stored_end = u32::try_from(stored_end).map_err(|_| CueErrorKind::TooLarge)?;
            let next = stored_end + u64::from(self.times[end - 1].postgap);
            self.next_start = u32::try_from(next).map_err(|_| CueErrorKind::TooLarge)?;
        }
        Ok(())
    }
}

/// Parses a whole cue sheet; see [`CueParser::feed`] for `file`.
pub fn parse(
    text: &[u8],
    mut file: impl FnMut(&[u8], FileType) -> Option<u64>,
) -> Result<CueSheet, CueError> {
    let mut p = CueParser::new();
    p.feed(text, &mut file)?;
    p.finish(&mut file)
}

/// The first word of `s` and the rest, both trimmed.
fn split_word(s: &[u8]) -> (&[u8], &[u8]) {
    let s = s.trim_ascii_start();
    let end = s
        .iter()
        .position(|b| b.is_ascii_whitespace())
        .unwrap_or(s.len());
    (&s[..end], s[end..].trim_ascii_start())
}

/// Name and type of a `FILE` statement: a quoted name, or an unquoted one
/// up to the last word (the type).
fn file_reference(rest: &[u8]) -> Result<(&[u8], &[u8]), CueErrorKind> {
    let rest = rest.trim_ascii();
    let (name, kind) = if let Some(quoted) = rest.strip_prefix(b"\"") {
        let close = quoted
            .iter()
            .position(|&b| b == b'"')
            .ok_or(CueErrorKind::Syntax)?;
        (&quoted[..close], quoted[close + 1..].trim_ascii())
    } else {
        match rest.iter().rposition(|b| b.is_ascii_whitespace()) {
            Some(i) => (rest[..i].trim_ascii_end(), &rest[i + 1..]),
            None => (rest, &b""[..]),
        }
    };
    let name = name
        .strip_prefix(b"./")
        .or_else(|| name.strip_prefix(b".\\"))
        .unwrap_or(name);
    if name.is_empty() {
        return Err(CueErrorKind::Syntax);
    }
    Ok((name, kind))
}

fn decimal(s: &[u8]) -> Option<u32> {
    if s.is_empty() || s.len() > 9 || !s.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(s.iter().fold(0, |n, &d| n * 10 + u32::from(d - b'0')))
}

/// `mm:ss:ff` in frames.
fn time(s: &[u8]) -> Result<u32, CueErrorKind> {
    let mut parts = s.split(|&b| b == b':');
    let mut next = || parts.next().and_then(decimal).ok_or(CueErrorKind::Syntax);
    let (m, sec, f) = (next()?, next()?, next()?);
    if parts.next().is_some() || m > 9999 || sec >= 60 || f >= FRAMES_PER_SECOND {
        return Err(CueErrorKind::Syntax);
    }
    Ok((m * 60 + sec) * FRAMES_PER_SECOND + f)
}

/// CDR-6: the first `FILE` reference of a single-file image's cue sheet
/// names the image: its file name (directory part ignored) equals the
/// image's name case-insensitively, or is a suffix of it preceded by a
/// character that is not a letter or digit (`castles.bin` names
/// `CD3_castles.bin`).
pub fn names_image(reference: &[u8], image: &[u8]) -> bool {
    let base = |s: &[u8]| -> usize {
        s.iter()
            .rposition(|&b| b == b'/' || b == b'\\')
            .map_or(0, |i| i + 1)
    };
    let reference = &reference[base(reference)..];
    let image = &image[base(image)..];
    if reference.is_empty() || reference.len() > image.len() {
        return false;
    }
    let cut = image.len() - reference.len();
    image[cut..].eq_ignore_ascii_case(reference)
        && (cut == 0 || !image[cut - 1].is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdr_4_times_and_words() {
        assert_eq!(time(b"01:02:03"), Ok((62) * 75 + 3));
        assert_eq!(time(b"00:60:00"), Err(CueErrorKind::Syntax));
        assert_eq!(time(b"00:00:75"), Err(CueErrorKind::Syntax));
        assert_eq!(time(b"00:00"), Err(CueErrorKind::Syntax));
        assert_eq!(
            split_word(b"  TRACK 01  AUDIO"),
            (&b"TRACK"[..], &b"01  AUDIO"[..])
        );
    }

    #[test]
    fn cdr_4_file_references() {
        assert_eq!(
            file_reference(b"\"./My Disc.bin\" BINARY"),
            Ok((&b"My Disc.bin"[..], &b"BINARY"[..]))
        );
        assert_eq!(
            file_reference(b"track 2.wav WAVE"),
            Ok((&b"track 2.wav"[..], &b"WAVE"[..]))
        );
        assert_eq!(file_reference(b".\\a.bin"), Ok((&b"a.bin"[..], &b""[..])));
        assert_eq!(file_reference(b"\"a.bin"), Err(CueErrorKind::Syntax));
    }

    #[test]
    fn cdr_4_modes_and_types() {
        assert_eq!(
            TrackMode::from_name(b"mode2/2352"),
            Some(TrackMode::Mode2_2352)
        );
        assert_eq!(TrackMode::from_name(b"MODE3/2352"), None);
        assert_eq!(TrackMode::Cdg.sector_size(), 2448);
        assert_eq!(TrackMode::Mode2_2324.sector_size(), 2324);
        assert_eq!(FileType::from_name(b"wave"), FileType::Wave);
        assert_eq!(FileType::from_name(b"OGG"), FileType::Binary);
    }

    #[test]
    fn cdr_6_image_names() {
        assert!(names_image(b"castles.bin", b"CD3_castles.bin"));
        assert!(names_image(b"Castles.BIN", b"castles.bin"));
        assert!(names_image(b"discs/castles.bin", b"CD3 castles.bin"));
        assert!(!names_image(b"castles.bin", b"CD3castles.bin"));
        assert!(!names_image(b"other.bin", b"CD3_castles.bin"));
    }
}
