//! The launch drive (USB-1 to USB-51): a read-only FAT12 volume that the
//! firmware generates sector by sector from a snapshot of the board's
//! state.
//!
//! - [`Layout`] is a snapshot (USB-30): which files exist, their sizes,
//!   clusters and time stamps. [`Layout::sector`] renders the boot
//!   sector, the FATs and the root directory, and names the file and
//!   offset of a data sector, which the caller renders from the file's
//!   source through a [`Sink`] and completes with [`pad`].
//! - [`Fresh`] decides when the host sees a new snapshot: the change
//!   cycle of USB-32 and the eject of USB-33.
//! - [`Stamps`] keeps the time stamp of each file between snapshots
//!   (USB-7).
//!
//! Nothing here does I/O, so the firmware and the host tests share it.

#![no_std]

use core::fmt;

use spork_msc::Sense;

/// Bytes of a sector.
pub const SECTOR: usize = 512;
/// Sectors of the volume: 1 MiB (USB-4).
pub const TOTAL_SECTORS: u32 = 2048;
const FAT_START: u32 = 1;
const FAT_SECTORS: u32 = 6;
const ROOT_ENTRIES: u32 = 32;
const ROOT_LBA: u32 = FAT_START + 2 * FAT_SECTORS;
const ROOT_SECTORS: u32 = ROOT_ENTRIES * 32 / SECTOR as u32;
const DATA_LBA: u32 = ROOT_LBA + ROOT_SECTORS;
/// Clusters of one sector each that hold file data.
pub const DATA_CLUSTERS: u32 = TOTAL_SECTORS - DATA_LBA;
const FIRST_CLUSTER: u32 = 2;
/// The volume label in the boot sector and the root directory.
pub const LABEL: &[u8; 11] = b"SPORK      ";

/// The files of the drive, in the order of the root directory (USB-10
/// to USB-16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Readme,
    Open,
    Status,
    Board,
    CardToml,
    CardIni,
    LogTail,
}

/// Most files of a snapshot: one of the two card configuration files.
pub const MAX_FILES: usize = 6;

impl Kind {
    /// The name as the host shows it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Readme => "README.TXT",
            Kind::Open => "OPEN-SPORK.html",
            Kind::Status => "STATUS.TXT",
            Kind::Board => "spork-board.toml",
            Kind::CardToml => "spork.toml",
            Kind::CardIni => "bluescsi.ini",
            Kind::LogTail => "LOG-TAIL.TXT",
        }
    }

    /// The short name (USB-6).
    fn short(self) -> &'static [u8; 11] {
        match self {
            Kind::Readme => b"README  TXT",
            Kind::Open => b"OPEN-S~1HTM",
            Kind::Status => b"STATUS  TXT",
            Kind::Board => b"SPORK-~1TOM",
            Kind::CardToml => b"SPORK~1 TOM",
            Kind::CardIni => b"BLUESC~1INI",
            Kind::LogTail => b"LOG-TAILTXT",
        }
    }

    /// Long-name entries before the short entry (USB-6): names that do
    /// not fit 8.3 in upper case.
    fn long_entries(self) -> u32 {
        match self {
            Kind::Readme | Kind::Status | Kind::LogTail => 0,
            k => k.name().len().div_ceil(13) as u32,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// A FAT date and time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    /// Bits 15–9 year since 1980, 8–5 month, 4–0 day.
    pub date: u16,
    /// Bits 15–11 hour, 10–5 minute, 4–0 seconds / 2.
    pub time: u16,
}

/// The stamp of every file while the board has no valid time (USB-7):
/// the firmware's build date, and 2 s times the snapshot count, modulo
/// one day, as the time of day.
pub fn idle_stamp(build_date: u16, snapshots: u32) -> Stamp {
    let s = (u64::from(snapshots) * 2 % 86_400) as u32;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    Stamp {
        date: build_date,
        time: ((h << 11) | (m << 5) | (s / 2)) as u16,
    }
}

/// The volume serial number (USB-4): the last four hex digits of the
/// board's unique ID in the low 16 bits, the snapshot count in the high.
pub fn serial(unique: u16, snapshots: u32) -> u32 {
    (snapshots & 0xFFFF) << 16 | u32::from(unique)
}

/// A file as the caller describes it for a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spec {
    pub kind: Kind,
    pub size: u32,
    pub stamp: Stamp,
}

/// A file of a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub size: u32,
    pub stamp: Stamp,
    /// First cluster; 0 for an empty file.
    first: u16,
}

impl Entry {
    fn clusters(&self) -> u32 {
        self.size.div_ceil(SECTOR as u32)
    }

    fn first(&self) -> u32 {
        u32::from(self.first)
    }
}

/// What [`Layout::sector`] made of a sector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sector {
    /// The sector is complete.
    Done,
    /// The sector holds the bytes of `kind` from `offset`; the caller
    /// renders them and pads the sector up to the file's `size` ([`pad`]).
    File { kind: Kind, offset: u32, size: u32 },
}

/// A snapshot of the volume (USB-30).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    files: [Option<Entry>; MAX_FILES],
    serial: u32,
    stamp: Stamp,
}

fn put16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn lfn_checksum(name: &[u8; 11]) -> u8 {
    name.iter().fold(0u8, |sum, &c| {
        (sum >> 1).wrapping_add(sum << 7).wrapping_add(c)
    })
}

impl Layout {
    /// A snapshot of `files` in their order, at most [`MAX_FILES`]; a
    /// file that does not fit the volume is cut. `stamp` dates the
    /// volume label.
    pub fn new(serial: u32, stamp: Stamp, files: &[Spec]) -> Self {
        let mut l = Layout {
            files: [None; MAX_FILES],
            serial,
            stamp,
        };
        let mut next = FIRST_CLUSTER;
        for (slot, f) in l.files.iter_mut().zip(files) {
            let room = (FIRST_CLUSTER + DATA_CLUSTERS - next) * SECTOR as u32;
            let mut e = Entry {
                kind: f.kind,
                size: f.size.min(room),
                stamp: f.stamp,
                first: 0,
            };
            if e.size > 0 {
                e.first = next as u16;
                next += e.clusters();
            }
            *slot = Some(e);
        }
        l
    }

    pub fn serial(&self) -> u32 {
        self.serial
    }

    /// The files in directory order.
    pub fn files(&self) -> impl Iterator<Item = &Entry> {
        self.files.iter().flatten()
    }

    /// The file of `kind`, when the snapshot has it.
    pub fn file(&self, kind: Kind) -> Option<&Entry> {
        self.files().find(|e| e.kind == kind)
    }

    /// Renders sector `lba` into `b`, or names the file data it holds.
    pub fn sector(&self, lba: u32, b: &mut [u8; SECTOR]) -> Sector {
        b.fill(0);
        match lba {
            0 => self.boot_sector(b),
            l if l < ROOT_LBA => self.fat_sector((l - FAT_START) % FAT_SECTORS, b),
            l if l < DATA_LBA => self.root_sector(l - ROOT_LBA, b),
            l if l < TOTAL_SECTORS => {
                let c = l - DATA_LBA + FIRST_CLUSTER;
                if let Some(e) = self
                    .files()
                    .find(|e| e.first != 0 && (e.first()..e.first() + e.clusters()).contains(&c))
                {
                    return Sector::File {
                        kind: e.kind,
                        offset: (c - e.first()) * SECTOR as u32,
                        size: e.size,
                    };
                }
            }
            _ => {}
        }
        Sector::Done
    }

    fn boot_sector(&self, b: &mut [u8; SECTOR]) {
        b[0..3].copy_from_slice(&[0xEB, 0x3C, 0x90]);
        b[3..11].copy_from_slice(b"MSDOS5.0");
        put16(b, 11, SECTOR as u16);
        b[13] = 1; // sectors per cluster
        put16(b, 14, FAT_START as u16); // reserved sectors
        b[16] = 2; // FATs
        put16(b, 17, ROOT_ENTRIES as u16);
        put16(b, 19, TOTAL_SECTORS as u16);
        b[21] = 0xF8;
        put16(b, 22, FAT_SECTORS as u16);
        put16(b, 24, 32); // sectors per track
        put16(b, 26, 2); // heads
        b[36] = 0x80;
        b[38] = 0x29;
        put32(b, 39, self.serial);
        b[43..54].copy_from_slice(LABEL);
        b[54..62].copy_from_slice(b"FAT12   ");
        b[510] = 0x55;
        b[511] = 0xAA;
    }

    /// The FAT entry of cluster `c`.
    fn fat_entry(&self, c: u32) -> u16 {
        if c < 2 {
            return [0xFF8, 0xFFF][c as usize];
        }
        for e in self.files().filter(|e| e.first != 0) {
            let last = e.first() + e.clusters() - 1;
            if (e.first()..last).contains(&c) {
                return c as u16 + 1;
            }
            if c == last {
                return 0xFFF;
            }
        }
        0
    }

    /// Sector `k` of a FAT: every byte from the two 12-bit entries it
    /// holds a part of.
    fn fat_sector(&self, k: u32, b: &mut [u8; SECTOR]) {
        for (i, byte) in b.iter_mut().enumerate() {
            let p = k * SECTOR as u32 + i as u32;
            let pair = p / 3 * 2;
            let (lo, hi) = (self.fat_entry(pair), self.fat_entry(pair + 1));
            *byte = match p % 3 {
                0 => lo as u8,
                1 => ((lo >> 8) as u8 & 0x0F) | ((hi as u8 & 0x0F) << 4),
                _ => (hi >> 4) as u8,
            };
        }
    }

    /// Sector `k` of the root directory: the volume label, then each
    /// file's long-name entries and short entry.
    fn root_sector(&self, k: u32, b: &mut [u8; SECTOR]) {
        let per = SECTOR as u32 / 32;
        let range = k * per..(k + 1) * per;
        if let Some(e) = slot(b, &range, 0) {
            self.short_entry(e, LABEL, 0x08, 0, 0, self.stamp);
        }
        let mut n = 1;
        for f in self.files() {
            let short = f.kind.short();
            let parts = f.kind.long_entries();
            for part in 0..parts {
                // Last part first, as FAT requires.
                if let Some(e) = slot(b, &range, n + parts - 1 - part) {
                    long_entry(
                        e,
                        f.kind.name().as_bytes(),
                        part,
                        parts,
                        lfn_checksum(short),
                    );
                }
            }
            n += parts;
            if let Some(e) = slot(b, &range, n) {
                // Read-only (USB-6).
                self.short_entry(e, short, 0x01, f.first(), f.size, f.stamp);
            }
            n += 1;
        }
    }

    fn short_entry(
        &self,
        e: &mut [u8],
        name: &[u8; 11],
        attr: u8,
        first: u32,
        size: u32,
        s: Stamp,
    ) {
        e[..11].copy_from_slice(name);
        e[11] = attr;
        put16(e, 14, s.time);
        put16(e, 16, s.date);
        put16(e, 18, s.date);
        put16(e, 22, s.time);
        put16(e, 24, s.date);
        put16(e, 26, first as u16);
        put32(e, 28, size);
    }
}

/// Directory slot `n` in `b`, the sector of slots `range`.
fn slot<'b>(
    b: &'b mut [u8; SECTOR],
    range: &core::ops::Range<u32>,
    n: u32,
) -> Option<&'b mut [u8]> {
    range
        .contains(&n)
        .then(move || &mut b[((n - range.start) * 32) as usize..][..32])
}

/// Long-name entry `part` (0 for the first 13 characters) of `parts`.
fn long_entry(e: &mut [u8], name: &[u8], part: u32, parts: u32, sum: u8) {
    const POS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
    e[0] = (part as u8 + 1) | if part == parts - 1 { 0x40 } else { 0 };
    e[11] = 0x0F;
    e[13] = sum;
    for (k, &pos) in POS.iter().enumerate() {
        let i = part as usize * 13 + k;
        let c: u16 = match i.cmp(&name.len()) {
            core::cmp::Ordering::Less => u16::from(name[i]),
            core::cmp::Ordering::Equal => 0,
            core::cmp::Ordering::Greater => 0xFFFF,
        };
        put16(e, pos, c);
    }
}

/// Takes the text of a file and keeps the bytes of one sector of it, or
/// only counts them ([`Sink::measure`]); either way it hashes them, so a
/// snapshot can tell whether a file changed (USB-7).
pub struct Sink<'a> {
    out: Option<&'a mut [u8; SECTOR]>,
    start: u32,
    pos: u32,
    hash: u32,
}

impl Sink<'static> {
    /// Counts and hashes the bytes.
    pub fn measure() -> Self {
        Sink {
            out: None,
            start: 0,
            pos: 0,
            hash: FNV_START,
        }
    }
}

const FNV_START: u32 = 0x811C_9DC5;

impl<'a> Sink<'a> {
    /// Keeps the bytes of file offsets `start..start + 512` in `out`.
    pub fn window(out: &'a mut [u8; SECTOR], start: u32) -> Self {
        Sink {
            out: Some(out),
            start,
            pos: 0,
            hash: FNV_START,
        }
    }

    /// Takes `data` at the current position.
    pub fn bytes(&mut self, data: &[u8]) {
        if let Some(out) = self.out.as_deref_mut() {
            let end = self.pos + data.len() as u32;
            let from = self.start.max(self.pos);
            let to = (self.start + SECTOR as u32).min(end);
            if from < to {
                out[(from - self.start) as usize..(to - self.start) as usize]
                    .copy_from_slice(&data[(from - self.pos) as usize..(to - self.pos) as usize]);
            }
        } else {
            for &b in data {
                self.hash = (self.hash ^ u32::from(b)).wrapping_mul(0x0100_0193);
            }
        }
        self.pos += data.len() as u32;
    }

    /// Moves the position forward to `pos`; the bytes between stay as
    /// they are in the window.
    pub fn skip_to(&mut self, pos: u32) {
        self.pos = self.pos.max(pos);
    }

    /// The window no longer changes: every byte after it is past it.
    pub fn full(&self) -> bool {
        self.out.is_some() && self.pos >= self.start + SECTOR as u32
    }

    /// The file offset of the window's first byte.
    pub fn start(&self) -> u32 {
        self.start
    }

    /// Bytes taken so far: the file's length.
    pub fn len(&self) -> u32 {
        self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.pos == 0
    }

    /// Hash of the bytes a [`Sink::measure`] took.
    pub fn hash(&self) -> u32 {
        self.hash
    }
}

impl fmt::Write for Sink<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.bytes(s.as_bytes());
        Ok(())
    }
}

/// Writes text with CRLF line ends (USB-8): each `\n` the text has goes
/// out as `\r\n`.
pub struct Crlf<'w, W: fmt::Write + ?Sized>(pub &'w mut W);

impl<W: fmt::Write + ?Sized> fmt::Write for Crlf<'_, W> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut parts = s.split('\n');
        if let Some(first) = parts.next() {
            self.0.write_str(first)?;
        }
        for p in parts {
            self.0.write_str("\r\n")?;
            self.0.write_str(p)?;
        }
        Ok(())
    }
}

/// Writes text as the inside of a JavaScript string literal in an HTML
/// `<script>`: quotes, backslashes and line ends escaped, `<` as `\x3c`,
/// so no text closes the script (USB-12).
pub struct JsStr<'w, W: fmt::Write + ?Sized>(pub &'w mut W);

impl<W: fmt::Write + ?Sized> fmt::Write for JsStr<'_, W> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            match c {
                '"' => self.0.write_str("\\\""),
                '\\' => self.0.write_str("\\\\"),
                '\n' => self.0.write_str("\\n"),
                '\r' => self.0.write_str("\\r"),
                '<' => self.0.write_str("\\x3c"),
                c if (c as u32) < 0x20 => write!(self.0, "\\x{:02x}", c as u32),
                c => self.0.write_char(c),
            }?;
        }
        Ok(())
    }
}

/// Completes sector `out` of a file at `offset` whose source rendered
/// `rendered` bytes, for a snapshot size `size` (USB-8, USB-30): bytes
/// past the rendered ones are spaces, with CRLF as the file's last two
/// bytes; bytes past the size are zero, so a longer source is cut.
pub fn pad(out: &mut [u8; SECTOR], offset: u32, rendered: u32, size: u32) {
    for (i, b) in out.iter_mut().enumerate() {
        let p = offset + i as u32;
        if p >= size {
            *b = 0;
        } else if p >= rendered {
            *b = if p + 1 == size {
                b'\n'
            } else if p + 2 == size && size - rendered >= 2 {
                b'\r'
            } else {
                b' '
            };
        }
    }
}

/// Longest copy of the card configuration (USB-15).
pub const CARD_LIMIT: u32 = 64 * 1024;

/// Writes the line that ends a cut card configuration (USB-15).
pub fn cut_note(out: &mut impl fmt::Write, file_size: u64) {
    let _ = write!(
        out,
        "# (cut: the file on the card is {file_size} bytes)\r\n"
    );
}

/// Bytes of [`cut_note`].
pub fn cut_note_len(file_size: u64) -> u32 {
    let mut s = Sink::measure();
    cut_note(&mut s, file_size);
    s.len()
}

/// Where the search for the cut of a card file of `file_size` bytes
/// ends: the cut and the note fit [`CARD_LIMIT`]. `None` for a file that
/// fits whole.
pub fn cut_search_end(file_size: u64) -> Option<u32> {
    (file_size > u64::from(CARD_LIMIT)).then(|| CARD_LIMIT - cut_note_len(file_size))
}

/// The cut: the line start after the last line break in `tail`, the
/// file's bytes from `tail_start`; the end of `tail` without one.
pub fn cut_at(tail: &[u8], tail_start: u32) -> u32 {
    tail.iter()
        .rposition(|&b| b == b'\n')
        .map_or(tail_start + tail.len() as u32, |i| {
            tail_start + i as u32 + 1
        })
}

/// The time stamp of each file across snapshots (USB-7): with a valid
/// time, a file keeps the stamp of the snapshot that last changed it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stamps {
    /// Per file: the hash of its size and content, and its stamp.
    seen: [Option<(u32, Stamp)>; 7],
}

impl Stamps {
    pub const fn new() -> Self {
        Stamps { seen: [None; 7] }
    }

    /// The stamp of `kind` with content `size` and `hash` in a snapshot
    /// taken at `now` (`None` without a valid time, then `idle`).
    pub fn stamp(
        &mut self,
        kind: Kind,
        size: u32,
        hash: u32,
        now: Option<Stamp>,
        idle: Stamp,
    ) -> Stamp {
        let seen = &mut self.seen[kind.index()];
        let Some(now) = now else {
            *seen = None;
            return idle;
        };
        let id = hash ^ size.rotate_left(16);
        match *seen {
            Some((h, stamp)) if h == id => stamp,
            _ => {
                *seen = Some((id, now));
                now
            }
        }
    }
}

/// UNIT ATTENTION, NOT READY TO READY CHANGE, MEDIUM MAY HAVE CHANGED
/// (USB-32).
pub const MEDIUM_CHANGED: Sense = Sense {
    key: 0x06,
    asc: 0x28,
    ascq: 0x00,
};
/// NOT READY, LOGICAL UNIT IS IN PROCESS OF BECOMING READY (USB-50).
pub const BECOMING_READY: Sense = Sense {
    key: 0x02,
    asc: 0x04,
    ascq: 0x01,
};

/// MEDIUM ERROR, UNRECOVERED READ ERROR: hosts report it to the reader
/// at once (USB-50).
pub const UNREADABLE: Sense = Sense {
    key: 0x03,
    asc: 0x11,
    ascq: 0x00,
};

/// Silence before a change cycle starts (USB-32).
pub const QUIET_MS: u64 = 1000;
/// Least time between the starts of two change cycles.
pub const CYCLE_GAP_MS: u64 = 10_000;
/// Time the medium reads absent in a cycle.
pub const ABSENT_MS: u64 = 2000;
/// Time after which a cycle ends at any media access, for a host that
/// does not poll while a read waits.
pub const ABSENT_MAX_MS: u64 = 5000;
/// TEST UNIT READY commands the medium answers absent in a cycle.
pub const ABSENT_TURS: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Ready,
    Absent { since: u64, turs: u8 },
    Attention,
}

/// What a command does in the change cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// The command runs.
    Pass,
    /// The command fails with this sense.
    Fail(Sense),
    /// The caller takes the snapshot, calls [`Fresh::snapped`] and asks
    /// again.
    Snapshot,
}

/// The change cycles of USB-31 to USB-33.
#[derive(Clone, Copy, Debug)]
pub struct Fresh {
    due: bool,
    held: bool,
    last_read: Option<u64>,
    last_cycle: Option<u64>,
    phase: Phase,
    ejected: bool,
}

impl Default for Fresh {
    fn default() -> Self {
        Self::new()
    }
}

/// Commands that need the medium: TEST UNIT READY, READ CAPACITY, READ
/// FORMAT CAPACITIES, the reads, writes, VERIFY, SYNCHRONIZE CACHE and
/// FORMAT UNIT.
fn media_access(op: u8) -> bool {
    matches!(
        op,
        0x00 | 0x04 | 0x08 | 0x0A | 0x23 | 0x25 | 0x28 | 0x2A | 0x2E | 0x2F | 0x35 | 0xA8 | 0xAA
    )
}

impl Fresh {
    pub const fn new() -> Self {
        Fresh {
            due: false,
            held: false,
            last_read: None,
            last_cycle: None,
            phase: Phase::Ready,
            ejected: false,
        }
    }

    /// A change happened: a cycle is due (USB-31).
    pub fn mark_due(&mut self) {
        self.due = true;
    }

    /// While `on`, cycles that are due wait (USB-32).
    pub fn hold(&mut self, on: bool) {
        self.held = on;
    }

    /// A cycle is due or running.
    pub fn busy(&self) -> bool {
        self.due || self.phase != Phase::Ready
    }

    /// The host ejected the medium (USB-33).
    pub fn ejected(&self) -> bool {
        self.ejected
    }

    /// The USB device was reset or reconnected: an ejected medium is
    /// back (USB-33).
    pub fn reset(&mut self) {
        self.ejected = false;
    }

    /// The snapshot of the running cycle is taken.
    pub fn snapped(&mut self) {
        if matches!(self.phase, Phase::Absent { .. }) {
            self.phase = Phase::Attention;
        }
    }

    /// What command `cb` does at `now` (ms).
    pub fn gate(&mut self, cb: &[u8; 16], now: u64) -> Gate {
        let op = cb[0];
        // INQUIRY and REQUEST SENSE are answered throughout.
        if matches!(op, 0x12 | 0x03) {
            return Gate::Pass;
        }
        if op == 0x1B && cb[4] & 0x03 == 0x02 {
            self.ejected = true;
        }
        let media = media_access(op);
        if self.ejected {
            return if media {
                Gate::Fail(Sense::NOT_PRESENT)
            } else {
                Gate::Pass
            };
        }
        // Only a host that polls sees the medium go and come back: macOS
        // does not poll a mounted drive and repeats a failed read.
        if self.phase == Phase::Ready
            && op == 0x00
            && self.due
            && !self.held
            && self
                .last_read
                .is_none_or(|t| now.saturating_sub(t) >= QUIET_MS)
            && self
                .last_cycle
                .is_none_or(|t| now.saturating_sub(t) >= CYCLE_GAP_MS)
        {
            // Changes from here on go to the next cycle.
            self.due = false;
            self.last_cycle = Some(now);
            self.phase = Phase::Absent {
                since: now,
                turs: 0,
            };
        }
        match &mut self.phase {
            Phase::Ready => {
                if matches!(op, 0x08 | 0x28 | 0xA8) {
                    self.last_read = Some(now);
                }
                Gate::Pass
            }
            Phase::Absent { since, turs } => {
                if op == 0x00 {
                    *turs = turs.saturating_add(1);
                }
                let absent = now.saturating_sub(*since);
                if absent >= ABSENT_MS && *turs >= ABSENT_TURS || media && absent >= ABSENT_MAX_MS {
                    Gate::Snapshot
                } else if media {
                    Gate::Fail(Sense::NOT_PRESENT)
                } else {
                    Gate::Pass
                }
            }
            Phase::Attention => {
                self.phase = Phase::Ready;
                Gate::Fail(MEDIUM_CHANGED)
            }
        }
    }
}
