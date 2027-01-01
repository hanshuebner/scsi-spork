//! Conversion between the card modes (SCF-80 to SCF-91): the plan with
//! its renames, the new `spork.toml`, warnings and conflicts; the journal
//! `spork-convert.toml`; the run in bounded steps with undo; and the
//! completion of a journal after a power loss.
//!
//! Everything runs in a fixed budget (SCF-91): the plan keeps its lists
//! in byte arenas ([`Plan`], about 15 KiB) and passes the configuration
//! through one text buffer of [`TEXT_BYTES`], reading it from the card
//! and writing the new one to [`PLAN_CONFIG`] between its passes. It
//! ends with the plan on the card: [`JOURNAL_NEW`] holds the journal
//! with the plan as shown, [`PLAN_CONFIG`] the new configuration. The run
//! installs both and reads each rename from the journal on the card, so
//! between its steps it keeps only a [`Runner`].
//!
//! The plan reads the card through the discovery [`Fs`] and writes
//! through [`Files`]; both are traits, so the firmware runs them on the
//! SD card and the tests on an in-memory card.

use core::fmt::{self, Write};

use heapless::{String, Vec};

use crate::board::{BoardConfig, Hw};
use crate::board_flash::{crc32, crc32_update};
use crate::discovery::{
    self, EntryInfo, Event, Fs, Hardware, Name, NotFound, Options, PATH_MAX, Path,
    Source as SlotSource, name_cmp, split_path,
};
use crate::identity::{self, Platform};
use crate::image_name::{self, CreateCommand, DeviceType, NameKind};
use crate::quirks::{DEFAULT_ON, ORIGINAL_DEFAULTS, PROFILES, QUIRKS, QuirkSet};
use crate::scf::DEVICE_TYPES;
use crate::settings::{Board, CardMode, Settings};
use crate::toml::{Document, Value};
use crate::toml_edit::{self, TooLong};

/// Most renames in one plan (SCF-91).
pub const MAX_RENAMES: usize = 64;
/// Bytes of the renames' paths in one plan (SCF-91).
pub const RENAME_BYTES: usize = 4 * 1024;
/// Most warnings and conflicts in one plan.
pub const MAX_NOTES: usize = 32;
const NOTE_BYTES: usize = 1536;
const DEVICE_BYTES: usize = 2048;
const MAX_EDITS: usize = 128;
const EDIT_BYTES: usize = 2048;
/// Bytes of a configuration text (SCF-5): the plan's text buffer.
pub const TEXT_BYTES: usize = 16 * 1024;
/// Most bytes of a journal; with a configuration of [`TEXT_BYTES`] it
/// leaves the completion's CRC checks room in [`WORK_BYTES`].
pub const JOURNAL_BYTES: usize = 15 * 1024;
/// The work area of a conversion (SCF-91): the text buffer, the plan and
/// a discovery's result, or the journal and a configuration while the
/// completion checks them.
pub const WORK_BYTES: usize = 32 * 1024;
/// The journal (SCF-85).
pub const JOURNAL: &[u8] = b"/spork-convert.toml";
/// The plan's journal, which the run installs as [`JOURNAL`] (SCF-81).
pub const JOURNAL_NEW: &[u8] = b"/spork-convert.new";
/// The plan's new configuration, which the run installs as
/// [`CONFIG_NEW`] (SCF-81).
pub const PLAN_CONFIG: &[u8] = b"/spork-convert.cfg";
/// The card configuration.
pub const CONFIG: &[u8] = b"/spork.toml";
/// The new card configuration while it is written (WEB-130).
pub const CONFIG_NEW: &[u8] = b"/spork.new";

/// One rename: full paths from the SD root, in the same directory or,
/// for a file moving into its image directory, into a folder in the
/// root (SCF-82).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rename<'a> {
    pub old: &'a [u8],
    pub new: &'a [u8],
}

/// How much a note weighs (SCF-81).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    /// The conversion runs; the note says what stays as it is.
    Warning,
    /// The conversion is blocked until the card changes.
    Conflict,
}

/// What a note says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    /// Discovery skipped the image; it keeps its name (SCF-83).
    Skipped,
    /// A cue sheet names the file, or the file is a cue sheet; both keep
    /// their names (SCF-83, OQ-CFG-12).
    NamedByCue,
    /// The files of a configured list or directory keep their names.
    Configured,
    /// File names cannot express the device; it stays in the card
    /// configuration (SCF-88).
    KeptInConfig,
    /// A file discovery would assign gets a leading `_` (SCF-88); `other`
    /// is its new path, `id` the device it would make.
    Hidden,
    /// A file kept by the switch of SCF-88 makes the device at `id`.
    KeptName,
    /// Compatible mode has no image switch (DSK-120a): the image of the
    /// closed switch, at `path`, is left out (SCF-88).
    SwitchDropped,
    /// The directory name `<prefix><ID>` is taken; the image directory
    /// stays configured (SCF-88).
    DirectoryNameTaken,
    /// The new name is longer than the file system or the firmware allows
    /// (SCF-84).
    NameTooLong,
    /// A path with `"` or `\`, which the journal does not hold.
    BadCharacter,
    /// Discovery on the renamed card does not give the device at `id`
    /// (SCF-88); `other` is what it gives instead, empty for nothing.
    NotReproduced,
    /// More renames than one plan holds (SCF-91).
    TooManyRenames,
    /// The new configuration does not fit its buffer.
    TextTooLong,
    /// The plan does not fit the conversion's working memory (SCF-91).
    PlanTooLarge,
    /// The card reported an error while the plan read or wrote it.
    CardError,
}

/// The names of the note kinds in the journal and the web interface.
pub const NOTE_KINDS: [(NoteKind, &str); 15] = [
    (NoteKind::Skipped, "skipped"),
    (NoteKind::NamedByCue, "cue"),
    (NoteKind::Configured, "configured"),
    (NoteKind::KeptInConfig, "kept-in-config"),
    (NoteKind::Hidden, "hidden"),
    (NoteKind::KeptName, "kept-name"),
    (NoteKind::SwitchDropped, "switch-dropped"),
    (NoteKind::DirectoryNameTaken, "directory-name-taken"),
    (NoteKind::NameTooLong, "name-too-long"),
    (NoteKind::BadCharacter, "bad-character"),
    (NoteKind::NotReproduced, "not-reproduced"),
    (NoteKind::TooManyRenames, "too-many-renames"),
    (NoteKind::TextTooLong, "text-too-long"),
    (NoteKind::PlanTooLarge, "plan-too-large"),
    (NoteKind::CardError, "card-error"),
];

/// The name of a note kind.
pub fn kind_name(k: NoteKind) -> &'static str {
    NOTE_KINDS
        .iter()
        .find(|(n, _)| *n == k)
        .map_or("", |(_, s)| s)
}

fn kind_of(name: &[u8]) -> Option<NoteKind> {
    NOTE_KINDS
        .iter()
        .find(|(_, s)| s.as_bytes() == name)
        .map(|(k, _)| *k)
}

/// A warning or conflict of the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note<'a> {
    pub weight: Weight,
    pub kind: NoteKind,
    pub id: Option<u8>,
    pub path: &'a [u8],
    pub other: &'a [u8],
}

/// A device before or after the conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Device<'a> {
    pub path: &'a [u8],
    pub device_type: Option<DeviceType>,
    pub block_size: u32,
}

/// What the plan needs besides the card.
#[derive(Clone, Copy)]
pub struct Input<'a> {
    pub target: CardMode,
    pub board: Board,
    /// The board configuration the settings follow (BCF-30 to BCF-32).
    pub bcf: Option<(&'a BoardConfig, Hw)>,
    pub hw: Hardware,
    pub opts: Options,
    pub platform: Platform<'a>,
    /// To compatible mode: write the quirks that come into effect as
    /// removals (SCF-88).
    pub keep_protocol: bool,
    /// To compatible mode: files that keep their names although
    /// discovery would assign them (SCF-88).
    pub keep_names: &'a [&'a [u8]],
}

/// Where the plan's configuration comes from (SCF-80).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// `spork.toml` on the card; a card without one has an empty text.
    Card,
    /// The first `n` bytes of the text buffer: `bluescsi.ini` converted
    /// in RAM (SCF-30).
    Text(usize),
}

// ---------------------------------------------------------------------
// Byte arenas.

/// Records of bytes in a fixed arena: `ends[i]` is where record `i`
/// ends.
struct Records<const N: usize, const M: usize> {
    data: [u8; N],
    ends: Vec<u16, M>,
}

impl<const N: usize, const M: usize> Records<N, M> {
    /// # Safety
    ///
    /// `p` is valid for writes and aligned; its bytes are initialized.
    unsafe fn init_at(p: *mut Self) {
        // SAFETY: the caller's guarantee; `data` takes any bytes.
        unsafe { core::ptr::addr_of_mut!((*p).ends).write(Vec::new()) }
    }

    fn used(&self) -> usize {
        self.ends.last().map_or(0, |&e| usize::from(e))
    }

    fn len(&self) -> usize {
        self.ends.len()
    }

    fn clear(&mut self) {
        self.ends.clear();
    }

    fn get(&self, i: usize) -> Option<&[u8]> {
        let end = usize::from(*self.ends.get(i)?);
        let start = if i == 0 {
            0
        } else {
            usize::from(self.ends[i - 1])
        };
        Some(&self.data[start..end])
    }

    fn iter(&self) -> impl DoubleEndedIterator<Item = &[u8]> + '_ {
        (0..self.len()).filter_map(move |i| self.get(i))
    }

    /// Appends the concatenation of `parts`; `false` when it does not
    /// fit.
    fn push(&mut self, parts: &[&[u8]]) -> bool {
        let n: usize = parts.iter().map(|p| p.len()).sum();
        let at = self.used();
        if at + n > N || self.ends.is_full() {
            return false;
        }
        let mut p = at;
        for part in parts {
            self.data[p..p + part.len()].copy_from_slice(part);
            p += part.len();
        }
        let _ = self.ends.push(p as u16);
        true
    }

    fn remove(&mut self, i: usize) {
        if i >= self.len() {
            return;
        }
        let start = if i == 0 {
            0
        } else {
            usize::from(self.ends[i - 1])
        };
        let end = usize::from(self.ends[i]);
        let used = self.used();
        self.data.copy_within(end..used, start);
        let gap = (end - start) as u16;
        self.ends.remove(i);
        for e in self.ends[i..].iter_mut() {
            *e -= gap;
        }
    }
}

fn rename_rec(r: &[u8]) -> Rename<'_> {
    let n = usize::from(r[0]);
    Rename {
        old: &r[1..1 + n],
        new: &r[1 + n..],
    }
}

fn note_rec(r: &[u8]) -> Note<'_> {
    let n = usize::from(r[3]);
    Note {
        weight: if r[0] == 1 {
            Weight::Conflict
        } else {
            Weight::Warning
        },
        kind: NOTE_KINDS[usize::from(r[1])].0,
        id: (r[2] != 0xff).then_some(r[2]),
        path: &r[4..4 + n],
        other: &r[4 + n..],
    }
}

/// A device record: ID, 0 before or 1 after, type (0xff none), block
/// size, path.
fn device_rec(r: &[u8]) -> (u8, u8, Device<'_>) {
    (
        r[0],
        r[1],
        Device {
            device_type: DeviceType::from_key(i64::from(r[2])).filter(|_| r[2] != 0xff),
            block_size: u32::from_le_bytes([r[3], r[4], r[5], r[6]]),
            path: &r[7..],
        },
    )
}

/// An edit of the new configuration: table (ID, or [`SYSTEM`]), set or
/// unset, key, value.
const SYSTEM: u8 = 0x80;

/// A conversion plan (SCF-81), in a fixed size (SCF-91).
pub struct Plan {
    pub target: CardMode,
    renames: Records<RENAME_BYTES, MAX_RENAMES>,
    notes: Records<NOTE_BYTES, MAX_NOTES>,
    devices: Records<DEVICE_BYTES, 32>,
    edits: Records<EDIT_BYTES, MAX_EDITS>,
    /// To native mode: the quirks written into `[system] quirks`. To
    /// compatible mode: per ID the quirks that come into effect, or with
    /// `keep_protocol` the ones written as removals (SCF-82, SCF-88).
    pub quirks: [QuirkSet; 16],
    /// The system quirk set of the configuration the plan converts.
    sys_quirks: QuirkSet,
    /// The length of the new configuration.
    pub len: usize,
    /// The CRC-32 of the configuration on the card, `None` without
    /// `spork.toml`, and of the new one (SCF-85).
    pub old_crc: Option<u32>,
    pub new_crc: u32,
    /// The renames and the new text (SCF-81).
    pub fingerprint: u32,
}

impl Plan {
    /// An empty plan, on the heap of a host or in a static.
    pub fn new(target: CardMode) -> Self {
        Plan {
            target,
            renames: Records {
                data: [0; RENAME_BYTES],
                ends: Vec::new(),
            },
            notes: Records {
                data: [0; NOTE_BYTES],
                ends: Vec::new(),
            },
            devices: Records {
                data: [0; DEVICE_BYTES],
                ends: Vec::new(),
            },
            edits: Records {
                data: [0; EDIT_BYTES],
                ends: Vec::new(),
            },
            quirks: [QuirkSet::EMPTY; 16],
            sys_quirks: QuirkSet::EMPTY,
            len: 0,
            old_crc: None,
            new_crc: 0,
            fingerprint: 0,
        }
    }

    /// Makes `*p` an empty plan in place, so a plan can live in memory
    /// the caller provides without passing through the stack.
    ///
    /// # Safety
    ///
    /// `p` is valid for writes and aligned for `Plan`, and its bytes are
    /// initialized (any values).
    pub unsafe fn init_at(p: *mut Plan) {
        // SAFETY: the caller's guarantee; each field is written once and
        // the arenas' bytes take any values.
        unsafe {
            core::ptr::addr_of_mut!((*p).target).write(CardMode::Compatible);
            Records::init_at(core::ptr::addr_of_mut!((*p).renames));
            Records::init_at(core::ptr::addr_of_mut!((*p).notes));
            Records::init_at(core::ptr::addr_of_mut!((*p).devices));
            Records::init_at(core::ptr::addr_of_mut!((*p).edits));
            core::ptr::addr_of_mut!((*p).quirks).write([QuirkSet::EMPTY; 16]);
            core::ptr::addr_of_mut!((*p).sys_quirks).write(QuirkSet::EMPTY);
            core::ptr::addr_of_mut!((*p).len).write(0);
            core::ptr::addr_of_mut!((*p).old_crc).write(None);
            core::ptr::addr_of_mut!((*p).new_crc).write(0);
            core::ptr::addr_of_mut!((*p).fingerprint).write(0);
        }
    }

    /// Empties the plan for `target`.
    fn reset(&mut self, target: CardMode) {
        self.target = target;
        self.renames.clear();
        self.notes.clear();
        self.devices.clear();
        self.edits.clear();
        self.quirks = [QuirkSet::EMPTY; 16];
        self.sys_quirks = QuirkSet::EMPTY;
        self.len = 0;
        self.old_crc = None;
        self.new_crc = 0;
        self.fingerprint = 0;
    }

    /// The plan has a conflict and cannot run.
    pub fn blocked(&self) -> bool {
        self.notes().any(|n| n.weight == Weight::Conflict)
    }

    /// The renames in order.
    pub fn renames(&self) -> impl DoubleEndedIterator<Item = Rename<'_>> + '_ {
        self.renames.iter().map(rename_rec)
    }

    pub fn rename_count(&self) -> usize {
        self.renames.len()
    }

    pub fn rename(&self, i: usize) -> Option<Rename<'_>> {
        self.renames.get(i).map(rename_rec)
    }

    /// The warnings and conflicts in order.
    pub fn notes(&self) -> impl Iterator<Item = Note<'_>> + '_ {
        self.notes.iter().map(note_rec)
    }

    fn device(&self, id: usize, which: u8) -> Option<Device<'_>> {
        self.devices
            .iter()
            .map(device_rec)
            .find(|(i, w, _)| usize::from(*i) == id && *w == which)
            .map(|(_, _, d)| d)
    }

    /// The device at `id` before the conversion.
    pub fn before(&self, id: usize) -> Option<Device<'_>> {
        self.device(id, 0)
    }

    /// The device at `id` after the conversion.
    pub fn after(&self, id: usize) -> Option<Device<'_>> {
        self.device(id, 1)
    }

    fn set_device(&mut self, id: u8, which: u8, d: Device<'_>) {
        let at = self
            .devices
            .iter()
            .map(device_rec)
            .position(|(i, w, _)| i == id && w == which);
        if let Some(i) = at {
            self.devices.remove(i);
        }
        let t = d.device_type.map_or(0xff, |t| t as u8);
        let ok = self.devices.push(&[
            &[id, which, t],
            &d.block_size.to_le_bytes(),
            &d.path[..d.path.len().min(PATH_MAX)],
        ]);
        if !ok {
            self.conflict(NoteKind::PlanTooLarge, Some(id), b"");
        }
    }

    /// A fingerprint of the plan: the renames and the new text, so a
    /// plan computed again at the start of the run can be compared with
    /// the one shown (SCF-81).
    pub fn fingerprint_of(&self, text: &[u8]) -> u32 {
        let mut crc = !0u32;
        for r in self.renames() {
            crc = crc32_update(crc, r.old);
            crc = crc32_update(crc, b"\0");
            crc = crc32_update(crc, r.new);
            crc = crc32_update(crc, b"\0");
        }
        crc32_update(crc, &text[..self.len.min(text.len())]) ^ !0
    }

    fn note(&mut self, weight: Weight, kind: NoteKind, id: Option<u8>, path: &[u8], other: &[u8]) {
        let path = &path[..path.len().min(PATH_MAX)];
        let other = &other[..other.len().min(PATH_MAX)];
        let n = Note {
            weight,
            kind,
            id,
            path,
            other,
        };
        if self.notes().any(|m| m == n) {
            return;
        }
        let k = NOTE_KINDS.iter().position(|(x, _)| *x == kind).unwrap_or(0) as u8;
        let head = [
            u8::from(weight == Weight::Conflict),
            k,
            id.unwrap_or(0xff),
            path.len() as u8,
        ];
        if self.notes.push(&[&head, path, other]) || weight != Weight::Conflict {
            return;
        }
        // A conflict always shows: it replaces the last warning, without
        // its paths when they do not fit either.
        let last = self
            .notes()
            .enumerate()
            .filter(|(_, m)| m.weight == Weight::Warning)
            .last()
            .map(|(i, _)| i);
        if let Some(i) = last {
            self.notes.remove(i);
            if !self.notes.push(&[&head, path, other]) {
                let mut short = head;
                short[3] = 0;
                let _ = self.notes.push(&[&short]);
            }
        }
    }

    fn conflict(&mut self, kind: NoteKind, id: Option<u8>, path: &[u8]) {
        self.note(Weight::Conflict, kind, id, path, b"");
    }

    fn warn(&mut self, kind: NoteKind, id: Option<u8>, path: &[u8]) {
        self.note(Weight::Warning, kind, id, path, b"");
    }

    fn push_rename(&mut self, old: &[u8], new: &[u8]) -> bool {
        old.len() <= PATH_MAX && self.renames.push(&[&[old.len() as u8], old, new])
    }

    /// The new path of `path` after the renames of the plan, including
    /// renamed directories above it.
    pub fn renamed(&self, path: &[u8]) -> Path {
        let mut p = norm(path);
        for r in self.renames() {
            if p == r.old {
                p = Path::from_slice(r.new).unwrap_or_default();
            } else if p.starts_with(r.old) && p.get(r.old.len()) == Some(&b'/') {
                let mut q = Path::from_slice(r.new).unwrap_or_default();
                let _ = q.extend_from_slice(&p[r.old.len()..]);
                p = q;
            }
        }
        p
    }

    /// The path on the card now of a path after the plan's renames.
    fn original(&self, path: &[u8]) -> Path {
        let mut p = norm(path);
        for r in self.renames().rev() {
            if p == r.new {
                p = Path::from_slice(r.old).unwrap_or_default();
            } else if p.starts_with(r.new) && p.get(r.new.len()) == Some(&b'/') {
                let mut q = Path::from_slice(r.old).unwrap_or_default();
                let _ = q.extend_from_slice(&p[r.new.len()..]);
                p = q;
            }
        }
        p
    }

    /// Records an edit of the new configuration: `value` `None` unsets
    /// the key.
    fn edit(&mut self, table: u8, key: &str, value: Option<&[u8]>) {
        let head = [table, u8::from(value.is_none()), key.len() as u8];
        if !self
            .edits
            .push(&[&head, key.as_bytes(), value.unwrap_or(b"")])
        {
            self.conflict(NoteKind::TextTooLong, None, b"");
        }
    }
}

/// `path` with a leading `/`.
fn norm(path: &[u8]) -> Path {
    let mut p = Path::new();
    if path.first() != Some(&b'/') {
        let _ = p.push(b'/');
    }
    let _ = p.extend_from_slice(&path[..path.len().min(PATH_MAX - p.len())]);
    p
}

/// `path` with a leading `/`, as the renames hold paths.
pub fn rooted(path: &[u8]) -> Path {
    norm(path)
}

/// `text` with each quoted reference to the path `old` replaced by `new`
/// (with and without the leading `/`), into `out`; its length, `None`
/// when it does not fit.
pub fn replace_paths(text: &[u8], old: &[u8], new: &[u8], out: &mut [u8]) -> Option<usize> {
    let buf = out.get_mut(..text.len())?;
    buf.copy_from_slice(text);
    let mut t = Text {
        out,
        len: text.len(),
        overflow: false,
    };
    t.replace_path(old, new);
    (!t.overflow).then_some(t.len)
}

// ---------------------------------------------------------------------
// The card as the plan sees it.

/// The card with the renames of the plan applied, read-only: discovery
/// runs on it without creating or removing anything.
struct View<'f, F> {
    fs: &'f mut F,
    plan: Option<&'f Plan>,
}

impl<F: Fs> View<'_, F> {
    /// The directory on the card that `dir` names after the renames.
    fn real_dir(&self, dir: &[u8]) -> Path {
        match self.plan {
            Some(p) => p.original(dir),
            None => norm(dir),
        }
    }
}

impl<F: Fs> Fs for View<'_, F> {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        let real = self.real_dir(dir);
        let info = self.fs.entry(&real, index, name)?;
        if info.is_some()
            && let Some(plan) = self.plan
            && let Some(full) = discovery::join(&real, name)
            && let Some(r) = plan.renames().find(|r| r.old == full.as_slice())
        {
            let (_, n) = split_path(r.new);
            name.clear();
            let _ = name.extend_from_slice(n);
        }
        Ok(info)
    }

    fn create_image(&mut self, _: &[u8], _: &[u8], _: &CreateCommand<'_>) -> bool {
        false
    }

    fn clear_rom(&mut self, _: &[u8]) {}
}

/// The entry `name` of `dir`, compared without regard to case.
fn lookup<F: Fs>(fs: &mut F, dir: &[u8], name: &[u8]) -> Option<EntryInfo> {
    let mut n = Name::new();
    let mut i = 0;
    while let Ok(Some(e)) = fs.entry(dir, i, &mut n) {
        i += 1;
        if n.eq_ignore_ascii_case(name) {
            return Some(e);
        }
    }
    None
}

/// The entry `name` of the card directory `dir` as the plan's renames
/// leave it.
fn lookup_after<F: Fs>(fs: &mut F, plan: &Plan, dir: &[u8], name: &[u8]) -> Option<EntryInfo> {
    let mut view = View {
        fs,
        plan: Some(plan),
    };
    let real = view.real_dir(dir);
    lookup(&mut view, &real, name)
}

/// The entry `name` of `dir`, a path after the plan's renames.
fn lookup_renamed<F: Fs>(fs: &mut F, plan: &Plan, dir: &[u8], name: &[u8]) -> Option<EntryInfo> {
    let mut view = View {
        fs,
        plan: Some(plan),
    };
    lookup(&mut view, dir, name)
}
// ---------------------------------------------------------------------
// Names (SCF-83, SCF-84, SCF-88).

/// The base name and extension of `name`; directories have none.
fn split_ext(name: &[u8], is_dir: bool) -> (&[u8], &[u8]) {
    match name.iter().rposition(|&b| b == b'.') {
        Some(dot) if !is_dir && dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, b""),
    }
}

/// Steps 1 and 2 of SCF-83: the base without the prefix, ID character,
/// LUN digit and the `_<number>` of the block size, trimmed of spaces,
/// `-` and `_`.
pub fn bare_base(name: &[u8], is_dir: bool, wide: bool) -> &[u8] {
    let (base, _) = split_ext(name, is_dir);
    let mut rest = base;
    if let Some(img) = image_name::image_name(name, wide) {
        rest = &base[2.min(base.len())..];
        if img.id.is_some() && base.len() > 2 && image_name::image_name(name, wide).is_some() {
            // The ID character is there when the name has a third
            // character that is one (CFG-073); a bare `HD` has none.
            let c = base[2];
            if c.is_ascii_hexdigit() {
                rest = &rest[1..];
                if img.lun.is_some() {
                    rest = &rest[1.min(rest.len())..];
                }
            }
        }
        if img.block_size.is_some()
            && let Some(us) = rest.iter().position(|&b| b == b'_')
        {
            let digits = rest[us + 1..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            let (a, b) = (&rest[..us], &rest[us + 1 + digits..]);
            // Rebuild without the `_<number>`: the parts are adjacent
            // when one is empty, the usual case.
            rest = if a.is_empty() {
                b
            } else if b.is_empty() {
                a
            } else {
                // Keep the longer side; names with text on both sides of
                // the block size are rare.
                if a.len() >= b.len() { a } else { b }
            };
        }
    }
    trim_base(rest)
}

/// `base` without spaces, `-`, `_` and `.` at its start and end (SCF-83
/// step 2); a leading `.` would hide the file (`HD0.hda.vhd` gives `.hda`).
fn trim_base(base: &[u8]) -> &[u8] {
    let trim = |b: &u8| matches!(b, b' ' | b'-' | b'_' | b'.');
    let start = base.iter().position(|b| !trim(b)).unwrap_or(base.len());
    let end = base.iter().rposition(|b| !trim(b)).map_or(start, |e| e + 1);
    &base[start..end]
}

/// The type name of SCF-12.
pub fn type_name(t: DeviceType) -> &'static str {
    DEVICE_TYPES
        .iter()
        .find(|n| n.1 == t)
        .map_or("fixed", |n| n.0)
}

/// `scsi<id>-<type>` (SCF-83 step 3).
fn generated(id: u8, t: DeviceType) -> String<32> {
    let mut s = String::new();
    let _ = write!(s, "scsi{id}-{}", type_name(t));
    s
}

/// The native name of `name` at `id` (SCF-83).
pub fn native_name(name: &[u8], is_dir: bool, id: u8, t: DeviceType, wide: bool) -> Name {
    let (_, ext) = split_ext(name, is_dir);
    let base = bare_base(name, is_dir, wide);
    let mut out = Name::new();
    if base.is_empty() {
        let _ = out.extend_from_slice(generated(id, t).as_bytes());
    } else {
        let _ = out.extend_from_slice(base);
    }
    let _ = out.extend_from_slice(ext);
    out
}

/// The name prefix of a device type (CFG-072), for the types file names
/// can express.
fn prefix(t: DeviceType) -> Option<&'static [u8; 2]> {
    Some(match t {
        DeviceType::Fixed => b"HD",
        DeviceType::Removable => b"RE",
        DeviceType::Optical => b"CD",
        DeviceType::Floppy => b"FD",
        DeviceType::MagnetoOptical => b"MO",
        DeviceType::Tape => b"TP",
        DeviceType::Zip100 => b"ZP",
        _ => return None,
    })
}

fn id_char(id: u8) -> u8 {
    if id < 10 { b'0' + id } else { b'A' + id - 10 }
}

/// The compatible name of a native image at `id` (SCF-88):
/// `<prefix><ID>[_<block size>][-<base>].<extension>`.
pub fn compatible_name(
    name: &[u8],
    is_dir: bool,
    id: u8,
    t: DeviceType,
    block_size: u32,
    wide: bool,
) -> Option<Name> {
    let p = prefix(t)?;
    let _ = wide;
    // The whole native base: a native name means nothing (SCF-62), so
    // nothing in it is taken for a prefix, ID or block size, and SCF-83
    // takes off exactly what is added here (SCF-88).
    let (base, ext) = split_ext(name, is_dir);
    let base = trim_base(base);
    let base = if base == generated(id, t).as_bytes() {
        &b""[..]
    } else {
        base
    };
    let mut out = Name::new();
    let _ = out.extend_from_slice(p);
    let _ = out.push(id_char(id));
    if block_size != t.default_block_size() || base.contains(&b'_') {
        let mut n = String::<12>::new();
        let _ = write!(n, "_{block_size}");
        let _ = out.extend_from_slice(n.as_bytes());
    }
    if !base.is_empty() {
        let _ = out.push(b'-');
        let _ = out.extend_from_slice(base);
    }
    let _ = out.extend_from_slice(ext);
    Some(out)
}

/// The new path for `old` named `name` in its directory: free on the card
/// after the renames so far, compared without regard to case, else with
/// `-2`, `-3`, … appended to its base (SCF-84). `None` when too long.
fn free_path<F: Fs>(
    fs: &mut F,
    plan: &Plan,
    old: &[u8],
    name: &[u8],
    is_dir: bool,
) -> Option<Path> {
    let (dir, old_name) = split_path(old);
    if name.eq_ignore_ascii_case(old_name) && name == old_name {
        return discovery::join(dir, name);
    }
    let (base, ext) = split_ext(name, is_dir);
    for n in 1..1000u32 {
        let mut cand = Name::new();
        cand.extend_from_slice(base).ok()?;
        if n > 1 {
            let mut s = String::<12>::new();
            let _ = write!(s, "-{n}");
            cand.extend_from_slice(s.as_bytes()).ok()?;
        }
        cand.extend_from_slice(ext).ok()?;
        let path = discovery::join(dir, &cand)?;
        let taken = lookup_after(fs, plan, dir, &cand).is_some()
            && !(cand.eq_ignore_ascii_case(old_name))
            || plan.renames().any(|r| r.new.eq_ignore_ascii_case(&path));
        if !taken {
            return Some(path);
        }
    }
    None
}

/// Adds the rename of `old` to `name` with collisions resolved, and the
/// rename of its kiosk copy `<old>.ori` (CFG-105). The new path, or
/// `old` with a conflict noted.
fn add_rename<F: Fs>(
    fs: &mut F,
    plan: &mut Plan,
    id: Option<u8>,
    old: &[u8],
    name: &[u8],
    is_dir: bool,
) -> Path {
    let old = norm(old);
    if old.contains(&b'"') || old.contains(&b'\\') || name.contains(&b'"') || name.contains(&b'\\')
    {
        plan.conflict(NoteKind::BadCharacter, id, &old);
        return old;
    }
    let Some(new) = free_path(fs, plan, &old, name, is_dir) else {
        plan.conflict(NoteKind::NameTooLong, id, &old);
        return old;
    };
    if new == old {
        return old;
    }
    if new.len() > PATH_MAX - 4 || split_path(&new).1.len() > 255 {
        plan.conflict(NoteKind::NameTooLong, id, &old);
        return old;
    }
    let mut ori_old = old.clone();
    let ori = !is_dir && ori_old.extend_from_slice(b".ori").is_ok() && {
        let (dir, n) = split_path(&ori_old);
        lookup_after(fs, plan, dir, n).is_some()
    };
    if !plan.push_rename(&old, &new) {
        plan.conflict(NoteKind::TooManyRenames, id, &old);
        return old;
    }
    if ori {
        let mut ori_new = new.clone();
        let _ = ori_new.extend_from_slice(b".ori");
        if !plan.push_rename(&ori_old, &ori_new) {
            plan.conflict(NoteKind::TooManyRenames, id, &old);
        }
    }
    new
}

// ---------------------------------------------------------------------
// Text edits.

/// TOML text of a quoted string.
fn quoted(s: &[u8]) -> Vec<u8, { PATH_MAX + 2 }> {
    let mut v = Vec::new();
    let _ = v.push(b'"');
    let _ = v.extend_from_slice(&s[..s.len().min(PATH_MAX)]);
    let _ = v.push(b'"');
    v
}

/// A `quirks` array naming `set`: whole profiles first, then the single
/// quirks.
pub fn quirk_array(set: QuirkSet, removed: QuirkSet) -> String<1024> {
    let mut out = String::new();
    let _ = out.push('[');
    let mut rest = set;
    let mut first = true;
    let mut item = |out: &mut String<1024>, minus: bool, name: &str| {
        let _ = out.push_str(if first { "\"" } else { ", \"" });
        first = false;
        if minus {
            let _ = out.push('-');
        }
        let _ = out.push_str(name);
        let _ = out.push('"');
    };
    for (name, bits, _) in PROFILES.iter() {
        if !bits.is_empty() && rest.and(*bits) == *bits {
            item(&mut out, false, name);
            rest = rest.minus(*bits);
        }
    }
    for (b, (_, name)) in QUIRKS.iter().enumerate() {
        if rest.0 & 1 << b != 0 {
            item(&mut out, false, name);
        }
    }
    for (b, (_, name)) in QUIRKS.iter().enumerate() {
        if removed.0 & 1 << b != 0 {
            item(&mut out, true, name);
        }
    }
    let _ = out.push(']');
    out
}

fn device_table(id: u8) -> String<12> {
    let mut t = String::new();
    let _ = write!(t, "device.{id}");
    t
}

/// The keys of `[table]` in `text` with their value texts, in order.
fn table_keys<'t>(text: &'t [u8], table: &[u8]) -> impl Iterator<Item = (&'t [u8], &'t [u8])> {
    let mut current: &[u8] = b"";
    text.split(|&b| b == b'\n').filter_map(move |line| {
        let t = line.trim_ascii();
        if t.first() == Some(&b'[') {
            let inner = &t[1..];
            current = inner
                .iter()
                .position(|&b| b == b']')
                .map_or(inner, |e| inner[..e].trim_ascii());
            return None;
        }
        if current != table || t.first() == Some(&b'#') {
            return None;
        }
        let eq = t.iter().position(|&b| b == b'=')?;
        let key = t[..eq].trim_ascii();
        let v = t[eq + 1..].trim_ascii();
        // The value without a trailing comment.
        let mut quote = None;
        let mut end = v.len();
        for (i, &b) in v.iter().enumerate() {
            match (quote, b) {
                (Some(q), b) if b == q => quote = None,
                (None, b'"' | b'\'') => quote = Some(b),
                (None, b'#') => {
                    end = i;
                    break;
                }
                _ => {}
            }
        }
        Some((key, v[..end].trim_ascii_end()))
    })
}

fn has_table(text: &[u8], table: &[u8]) -> bool {
    text.split(|&b| b == b'\n').any(|l| {
        let t = l.trim_ascii();
        t.first() == Some(&b'[')
            && t.get(1) != Some(&b'[')
            && t[1..]
                .iter()
                .position(|&b| b == b']')
                .is_some_and(|e| t[1..1 + e].trim_ascii() == table)
    })
}

fn sets(text: &[u8], table: &str, key: &str) -> bool {
    crate::form::find_line(text, table.as_bytes(), key.as_bytes()).is_some()
}

/// The new text in `out[..len]`.
struct Text<'o> {
    out: &'o mut [u8],
    len: usize,
    overflow: bool,
}

impl Text<'_> {
    fn text(&self) -> &[u8] {
        &self.out[..self.len]
    }

    fn set(&mut self, table: &str, key: &str, value: &[u8]) {
        match toml_edit::set(self.out, self.len, table, key, value) {
            Ok(n) => self.len = n,
            Err(TooLong) => self.overflow = true,
        }
    }

    fn unset(&mut self, table: &str, key: &str) {
        self.len = toml_edit::unset(self.out, self.len, table, key);
    }

    /// Replaces each quoted `old` path by `new`, with and without its
    /// leading `/`.
    fn replace_path(&mut self, old: &[u8], new: &[u8]) {
        for strip in [false, true] {
            let (o, n) = if strip {
                (&old[1.min(old.len())..], &new[1.min(new.len())..])
            } else {
                (old, new)
            };
            let o = quoted(o);
            let n = quoted(n);
            let mut p = 0;
            while p + o.len() <= self.len {
                if self.out[p..p + o.len()] == o[..] {
                    let tail = self.len - (p + o.len());
                    let new_len = self.len - o.len() + n.len();
                    if new_len > self.out.len() {
                        self.overflow = true;
                        return;
                    }
                    self.out.copy_within(p + o.len()..self.len, p + n.len());
                    self.out[p..p + n.len()].copy_from_slice(&n);
                    let _ = tail;
                    self.len = new_len;
                    p += n.len();
                } else {
                    p += 1;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------
// The plan.

/// Settings of the canonical text `doc` for the plan's board.
#[inline(always)]
fn parse<'d>(doc: &Document<'d>, input: &Input<'d>) -> Settings<'d> {
    Settings::from_toml_for(doc, input.board, input.bcf, |_| {})
}

/// Writes a file of the plan, in a frame of its own so the card's
/// futures stay out of the frames that hold settings and discovery.
#[inline(never)]
fn write_file<F: Files>(fs: &mut F, path: &[u8], data: &[u8]) -> Result<(), IoError> {
    fs.write(path, data)
}

/// Reads a file of the plan, in a frame of its own.
#[inline(never)]
fn read_file<F: Files>(fs: &mut F, path: &[u8], buf: &mut [u8]) -> Result<Option<usize>, IoError> {
    fs.read(path, buf)
}

/// Reads `path` into `text`: its length, 0 for a missing file, `None`
/// for a card error or a text that does not fit.
fn read_text<F: Files>(fs: &mut F, path: &[u8], text: &mut [u8]) -> Option<usize> {
    match read_file(fs, path, text) {
        Ok(Some(n)) if n < text.len() => Some(n),
        Ok(None) => Some(0),
        _ => None,
    }
}

/// The memory of a plan besides the stack (SCF-91): the text buffer
/// ([`TEXT_BYTES`]), the plan and the result of a discovery.
pub struct Work<'w> {
    pub text: &'w mut [u8],
    pub plan: &'w mut Plan,
    pub found: &'w mut discovery::Discovery,
}

/// Computes the plan of converting the card to `input.target` (SCF-81)
/// into `w.plan` and writes it onto the card: the new configuration as
/// [`PLAN_CONFIG`], the journal with the plan as shown as
/// [`JOURNAL_NEW`]. Images and the configuration stay as they are.
///
/// `w.text` is the text buffer: it holds the configuration, its parsed
/// copy and the new configuration in turn, and at the end the journal,
/// whose length is returned (0 when the card refused it).
pub fn plan_into<F: Fs + Files>(
    w: &mut Work<'_>,
    fs: &mut F,
    source: Source,
    input: &Input<'_>,
) -> usize {
    let plan = &mut *w.plan;
    plan.reset(input.target);
    let cap = w.text.len().min(TEXT_BYTES);
    let buf = &mut w.text[..cap];
    let (len, src) = match source {
        Source::Card => match read_file(fs, CONFIG, buf) {
            Ok(Some(n)) if n < buf.len() => {
                plan.old_crc = Some(crc32(&buf[..n]));
                (Some(n), CONFIG)
            }
            Ok(Some(_)) => {
                plan.conflict(NoteKind::TextTooLong, None, b"");
                (None, CONFIG)
            }
            Ok(None) => (Some(0), CONFIG),
            Err(_) => {
                plan.conflict(NoteKind::CardError, None, CONFIG);
                (None, CONFIG)
            }
        },
        // The converted text goes onto the card, where the passes read
        // it again.
        Source::Text(n) => match write_file(fs, PLAN_CONFIG, &buf[..n.min(cap)]) {
            Ok(()) => (Some(n.min(cap)), PLAN_CONFIG),
            Err(_) => {
                plan.conflict(NoteKind::CardError, None, PLAN_CONFIG);
                (None, PLAN_CONFIG)
            }
        },
    };
    let found = &mut *w.found;
    let new = len.and_then(|len| match input.target {
        CardMode::Native => to_native(plan, fs, buf, found, len, src, input),
        CardMode::Compatible => to_compatible(plan, fs, buf, found, len, src, input),
    });
    let n = new.unwrap_or(0);
    if new.is_some() && write_file(fs, PLAN_CONFIG, &buf[..n]).is_err() {
        plan.conflict(NoteKind::CardError, None, PLAN_CONFIG);
    }
    plan.len = n;
    plan.new_crc = crc32(&buf[..n]);
    plan.fingerprint = plan.fingerprint_of(buf);
    write_plan_journal(plan, fs, w.text)
}

/// Writes the journal of `plan` into `text` and onto the card as
/// [`JOURNAL_NEW`]; its length, 0 when the card refused it.
#[inline(never)]
fn write_plan_journal<F: Files>(plan: &mut Plan, fs: &mut F, text: &mut [u8]) -> usize {
    let cap = text.len().min(JOURNAL_BYTES);
    let mut len = journal_into(plan, &mut text[..cap], true);
    if len.is_none() {
        // The plan as shown does not fit the journal: it says so, and
        // the conversion is blocked.
        plan.conflict(NoteKind::PlanTooLarge, None, b"");
        len = journal_into(plan, &mut text[..cap], false);
    }
    let len = len.unwrap_or(0);
    match write_file(fs, JOURNAL_NEW, &text[..len]) {
        Ok(()) => len,
        Err(_) => 0,
    }
}

fn journal_into(plan: &Plan, buf: &mut [u8], full: bool) -> Option<usize> {
    let mut w = Bytes { buf, len: 0 };
    write_journal_of(&mut w, plan, full).ok()?;
    Some(w.len)
}

/// A text writer into a byte buffer.
pub struct Bytes<'b> {
    pub buf: &'b mut [u8],
    pub len: usize,
}

impl fmt::Write for Bytes<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len + s.len();
        if end > self.buf.len() {
            return Err(fmt::Error);
        }
        self.buf[self.len..end].copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

fn slot_device(slot: &discovery::Slot) -> (Path, Option<DeviceType>, u32) {
    (norm(&slot.path), Some(slot.device_type), slot.block_size)
}

fn set_dev(plan: &mut Plan, id: u8, which: u8, d: &(Path, Option<DeviceType>, u32)) {
    plan.set_device(
        id,
        which,
        Device {
            path: &d.0,
            device_type: d.1,
            block_size: d.2,
        },
    );
}

/// Applies the plan's recorded edits to the text.
fn apply_edits(plan: &Plan, t: &mut Text<'_>) {
    for r in plan.edits.iter() {
        let n = usize::from(r[2]);
        let key = core::str::from_utf8(&r[3..3 + n]).unwrap_or("");
        let value = &r[3 + n..];
        let table = if r[0] == SYSTEM {
            String::<12>::try_from("system").unwrap_or_default()
        } else {
            device_table(r[0])
        };
        if r[1] == 1 {
            t.unset(&table, key);
        } else {
            t.set(&table, key, value);
        }
    }
}

/// What the plan needs of one ID's settings once they are parsed, so
/// the settings need not stay on the stack while the renames are found.
#[derive(Clone, Copy, Default)]
struct IdInfo {
    device_type: Option<DeviceType>,
    block_size: Option<u32>,
    quirks: QuirkSet,
    luns: u8,
    img_dir: bool,
    /// One image in `image` or `images`.
    single: bool,
    /// The image list moves into a folder (SCF-82).
    folder: bool,
    /// `name-from-image`, and the identity it gives now.
    name_from_image: bool,
    vendor: [u8; 8],
    product: [u8; 16],
}

/// Parses the configuration in `text`, runs discovery with it into
/// `found` (`view` with the plan's renames) and collects what the plan
/// needs of each ID's settings. `None` for the system quirk set means
/// the text could not be read.
#[inline(never)]
fn parse_and_discover<F: Fs>(
    plan: &mut Plan,
    fs: &mut F,
    text: &mut [u8],
    found: &mut discovery::Discovery,
    input: &Input<'_>,
    view: bool,
    mut skipped: impl FnMut(&mut Plan, &[u8]),
) -> ([IdInfo; 16], QuirkSet) {
    let doc = Document::parse(text, |_| {});
    let settings = parse(&doc, input);
    let mut gone: Vec<Path, 8> = Vec::new();
    discover_into(
        found,
        &mut View {
            fs: &mut *fs,
            plan: view.then_some(&*plan),
        },
        &settings,
        input,
        &mut gone,
    );
    for p in &gone {
        skipped(plan, p);
    }
    let mut info = [IdInfo::default(); 16];
    for (id, (i, d)) in info.iter_mut().zip(settings.devices.iter()).enumerate() {
        *i = IdInfo {
            device_type: d.device_type,
            block_size: d.block_size,
            quirks: d.quirks,
            luns: d.luns,
            img_dir: d.img_dir.is_some(),
            single: d.images.iter().flatten().count() == 1,
            name_from_image: d.name_from_image,
            ..IdInfo::default()
        };
        // DSK-120a: compatible mode keeps the image of the open switch.
        if !view
            && input.target == CardMode::Compatible
            && (d.switch_image.is_some() || d.switch_on_reset)
        {
            if let Some(p) = d.switch_image {
                plan.warn(NoteKind::SwitchDropped, Some(id as u8), &norm(p));
            }
            plan.edit(id as u8, "switch-image", None);
            plan.edit(id as u8, "switch-on-reset", None);
        }
        // An image list becomes an image directory in native mode (SCF-82).
        if let Some(slot) = found.slots[id].as_ref()
            && !view
            && input.target == CardMode::Native
            && matches!(slot.source, SlotSource::List(_))
        {
            i.folder = native_list(plan, fs, id as u8, d, slot);
        }
        if let Some(slot) = found.slots[id].as_ref().filter(|_| d.name_from_image) {
            let (_, file) = split_path(&slot.path);
            let ident = identity::identity(d, slot.device_type, d.profile(), input.platform, file);
            i.vendor = ident.vendor;
            i.product = ident.product;
        }
    }
    (info, settings.system.quirk_set)
}

/// Runs discovery into `found`, in a frame of its own beside the
/// settings; `gone` collects the images it skipped (SCF-83).
#[inline(never)]
fn discover_into<F: Fs>(
    found: &mut discovery::Discovery,
    fs: &mut F,
    settings: &Settings<'_>,
    input: &Input<'_>,
    gone: &mut Vec<Path, 8>,
) {
    // The plan is the same in both positions of an image switch.
    let opts = discovery::Options {
        switch_closed: false,
        ..input.opts
    };
    discovery::discover_in(found, fs, settings, input.hw, opts, |e| {
        let p = match e {
            Event::IdInUse { path, .. }
            | Event::NetworkUnsupported(path)
            | Event::VhdRejected(path) => path,
            Event::Empty(name) | Event::Compressed(name) => name,
            _ => return,
        };
        let _ = gone.push(norm(p));
    });
}

/// Compatible to native (SCF-82, SCF-83): the first pass on the parsed
/// configuration records renames, devices and edits; the second applies
/// the edits to the configuration read again.
#[inline(never)]
fn to_native<F: Fs + Files>(
    plan: &mut Plan,
    fs: &mut F,
    buf: &mut [u8],
    found: &mut discovery::Discovery,
    len: usize,
    src: &[u8],
    input: &Input<'_>,
) -> Option<usize> {
    let (info, sys) =
        parse_and_discover(plan, fs, &mut buf[..len], found, input, false, |p, path| {
            p.warn(NoteKind::Skipped, None, path)
        });
    for id in 0..input.hw.ids {
        let Some(slot) = found.slots[usize::from(id)].as_ref() else {
            continue;
        };
        if !matches!(
            slot.source,
            SlotSource::RawFallback | SlotSource::SectorRange
        ) {
            native_id(plan, fs, id, slot, &info[usize::from(id)], input);
        }
    }
    plan.sys_quirks = sys;
    // The quirks on by default stay on in native mode (QRK-1b): the
    // plan lists the quirks the array adds.
    plan.quirks = [sys.minus(DEFAULT_ON); 16];
    let Some(len) = read_text(fs, src, buf) else {
        plan.conflict(NoteKind::CardError, None, src);
        return None;
    };
    let mut t = Text {
        out: buf,
        len,
        overflow: false,
    };
    apply_edits(plan, &mut t);
    fold_defaults(plan, &mut t, input);
    t.set(
        "system",
        "quirks",
        // Native mode has the quirks on by default too (QRK-1b): named
        // only where `[system]` removed them.
        quirk_array(
            plan.sys_quirks.minus(DEFAULT_ON),
            DEFAULT_ON.minus(plan.sys_quirks),
        )
        .as_bytes(),
    );
    t.unset("system", "scan");
    t.unset("system", "dirs");
    t.set("system", "card-mode", b"\"native\"");
    if t.overflow {
        plan.conflict(NoteKind::TextTooLong, None, b"");
        return None;
    }
    Some(t.len)
}

/// The renames, devices and edits of one ID (SCF-82, SCF-83).
#[inline(never)]
fn native_id<F: Fs>(
    plan: &mut Plan,
    fs: &mut F,
    id: u8,
    slot: &discovery::Slot,
    d: &IdInfo,
    input: &Input<'_>,
) {
    let hw = input.hw;
    set_dev(plan, id, 0, &slot_device(slot));
    let mut after = slot_device(slot);
    match &slot.source {
        SlotSource::Scan => {
            let (dir, name) = split_path(&slot.path);
            let is_dir = lookup(fs, dir, name).is_some_and(|e| e.is_dir);
            if !native_cycle(plan, fs, id, slot, d, &mut after.0, hw.wide) {
                let new = rename_native(
                    fs,
                    plan,
                    id,
                    &slot.path,
                    name,
                    is_dir,
                    slot.device_type,
                    hw.wide,
                );
                plan.edit(id, "images", None);
                plan.edit(id, "image", Some(&quoted(&new)));
                after.0 = new;
            }
        }
        SlotSource::Directory(dir) if !d.img_dir => {
            let (_, name) = split_path(dir);
            let new_name = native_name(name, true, id, slot.device_type, hw.wide);
            let new = add_rename(fs, plan, Some(id), dir, &new_name, true);
            after.0 = plan.renamed(&slot.path);
            plan.edit(id, "image-dir", Some(&quoted(&new)));
        }
        SlotSource::List(_) if d.folder => after.0 = plan.renamed(&slot.path),
        SlotSource::Directory(_) | SlotSource::List(_) => {
            plan.warn(NoteKind::Configured, Some(id), &slot.path);
        }
        SlotSource::RawFallback | SlotSource::SectorRange => {}
    }
    let mut n = String::<16>::new();
    let _ = write!(n, "\"{}\"", type_name(slot.device_type));
    plan.edit(id, "type", Some(n.as_bytes()));
    let mut n = String::<16>::new();
    let _ = write!(n, "{}", slot.block_size);
    plan.edit(id, "block-size", Some(n.as_bytes()));
    if d.name_from_image {
        plan.edit(
            id,
            "vendor",
            Some(&quoted(crate::form::trim_end(&d.vendor))),
        );
        plan.edit(
            id,
            "product",
            Some(&quoted(crate::form::trim_end(&d.product))),
        );
        plan.edit(id, "name-from-image", None);
    }
    set_dev(plan, id, 1, &after);
}

/// A prefix cycle (CFG-096) at `slot` becomes `images` in cycle order
/// (SCF-82), each entry renamed; `false` for a single image.
#[inline(never)]
fn native_cycle<F: Fs>(
    plan: &mut Plan,
    fs: &mut F,
    id: u8,
    slot: &discovery::Slot,
    d: &IdInfo,
    first: &mut Path,
    wide: bool,
) -> bool {
    let (dir, name) = split_path(&slot.path);
    let cycle = prefix_cycle(fs, dir, name, wide);
    if cycle.len() < 2 {
        return false;
    }
    // The cycle moves into a folder under its native names, unless a cue
    // sheet or a block size of its own keeps it a list.
    let mut files: Vec<(Path, Name), 10> = Vec::new();
    for entry in &cycle {
        let own = image_name::image_name(entry, wide).and_then(|n| n.block_size);
        if own.is_some_and(|b| b != slot.block_size) || cue_bound(fs, dir, entry) {
            files.clear();
            break;
        }
        let old = discovery::join(dir, entry).unwrap_or_default();
        let _ = files.push((
            norm(&old),
            native_name(entry, false, id, slot.device_type, wide),
        ));
    }
    if !files.is_empty()
        && let Some(folder) = into_folder(fs, plan, id, slot.device_type, &files)
    {
        *first = plan.renamed(&files[0].0);
        plan.edit(id, "image-dir", Some(&quoted(&folder)));
        return true;
    }
    plan.warn(NoteKind::Configured, Some(id), &slot.path);
    let mut list: String<1536> = String::new();
    let _ = list.push('[');
    for (i, entry) in cycle.iter().enumerate() {
        let old = discovery::join(dir, entry).unwrap_or_default();
        let new = rename_native(fs, plan, id, &old, entry, false, slot.device_type, wide);
        if i == 0 {
            *first = new.clone();
        }
        let own = image_name::image_name(entry, wide)
            .and_then(|n| n.block_size)
            .unwrap_or_else(|| {
                d.block_size
                    .unwrap_or(slot.device_type.default_block_size())
            });
        let _ = list.push_str(if i == 0 { "" } else { ", " });
        let q = quoted(&new);
        let q = core::str::from_utf8(&q).unwrap_or("\"\"");
        if own == slot.block_size {
            let _ = list.push_str(q);
        } else {
            let _ = write!(list, "{{ path = {q}, block-size = {own} }}");
        }
    }
    let _ = list.push(']');
    plan.edit(id, "image", None);
    plan.edit(id, "images", Some(list.as_bytes()));
    true
}

/// Whether `name` in `dir` is a cue sheet or the image of the cue sheet
/// `<base>.cue`; both keep their names and places (SCF-83, OQ-CFG-12).
fn cue_bound<F: Fs>(fs: &mut F, dir: &[u8], name: &[u8]) -> bool {
    let (base, ext) = split_ext(name, false);
    let mut cue = Name::new();
    let _ = cue.extend_from_slice(base);
    let _ = cue.extend_from_slice(b".cue");
    ext.eq_ignore_ascii_case(b".cue") || lookup(fs, dir, &cue).is_some()
}

/// A free folder name `base`, `base-2`, … in the card root (SCF-84).
fn free_folder<F: Fs>(fs: &mut F, plan: &Plan, base: &[u8]) -> Option<Path> {
    for n in 1..1000u32 {
        let mut cand = Name::new();
        cand.extend_from_slice(base).ok()?;
        if n > 1 {
            let mut s = String::<12>::new();
            let _ = write!(s, "-{n}");
            cand.extend_from_slice(s.as_bytes()).ok()?;
        }
        let path = discovery::join(b"/", &cand)?;
        let under = |p: &[u8]| {
            p.len() >= path.len()
                && p[..path.len()].eq_ignore_ascii_case(&path)
                && matches!(p.get(path.len()), None | Some(b'/'))
        };
        if lookup_after(fs, plan, b"/", &cand).is_none() && !plan.renames().any(|r| under(r.new)) {
            return Some(path);
        }
    }
    None
}

/// Plans the move of `files` (path, name in the folder) into a new
/// folder `scsi<id>-<type>` in the card root, in their order (SCF-82):
/// each name starts with its position when the name order of CFG-091
/// differs. The folder; `None`, with nothing planned, when two names are
/// the same or one holds a character the journal does not.
fn into_folder<F: Fs>(
    fs: &mut F,
    plan: &mut Plan,
    id: u8,
    t: DeviceType,
    files: &[(Path, Name)],
) -> Option<Path> {
    for (i, (old, name)) in files.iter().enumerate() {
        if files[..i].iter().any(|(_, n)| n.eq_ignore_ascii_case(name))
            || [&old[..], &name[..]]
                .iter()
                .any(|s| s.contains(&b'"') || s.contains(&b'\\'))
        {
            return None;
        }
    }
    let ordered = files.windows(2).all(|w| name_cmp(&w[0].1, &w[1].1).is_lt());
    let folder = free_folder(fs, plan, generated(id, t).as_bytes())?;
    for (i, (old, name)) in files.iter().enumerate() {
        let mut new = folder.clone();
        let mut pos = String::<8>::new();
        if !ordered {
            let _ = write!(pos, "{}-", i + 1);
        }
        let fits = new.push(b'/').is_ok()
            && new.extend_from_slice(pos.as_bytes()).is_ok()
            && new.extend_from_slice(name).is_ok()
            && new.len() <= PATH_MAX - 4;
        if !fits {
            plan.conflict(NoteKind::NameTooLong, Some(id), old);
            continue;
        }
        if !plan.push_rename(old, &new) {
            plan.conflict(NoteKind::TooManyRenames, Some(id), old);
            continue;
        }
        // The kiosk copy moves along (CFG-105).
        let mut ori = old.clone();
        if ori.extend_from_slice(b".ori").is_ok() {
            let (dir, n) = split_path(&ori);
            if lookup_after(fs, plan, dir, n).is_some() {
                let _ = new.extend_from_slice(b".ori");
                if !plan.push_rename(&ori, &new) {
                    plan.conflict(NoteKind::TooManyRenames, Some(id), &ori);
                }
            }
        }
    }
    Some(folder)
}

/// An image list (CFG-095) as an image directory (SCF-82): its files
/// move into a folder, keeping their names, and the device gets
/// `image-dir`. `false`, with the list kept and a warning, when an entry
/// is not a plain file of the device's block size or two names collide.
#[inline(never)]
fn native_list<F: Fs>(
    plan: &mut Plan,
    fs: &mut F,
    id: u8,
    d: &crate::settings::DeviceSettings<'_>,
    slot: &discovery::Slot,
) -> bool {
    let mut files: Vec<(Path, Name), 10> = Vec::new();
    for (p, &bs) in d.images.iter().zip(&d.image_block_sizes) {
        let Some(p) = p else { continue };
        let path = norm(p);
        let (dir, name) = split_path(&path);
        let plain = !p.starts_with(b"RAW:")
            && !p.starts_with(b"ROM:")
            && (bs == 0 || u32::from(bs) == slot.block_size)
            && lookup(fs, dir, name).is_some_and(|e| !e.is_dir)
            && !cue_bound(fs, dir, name);
        if !plain {
            return false;
        }
        let Ok(n) = Name::from_slice(name) else {
            return false;
        };
        let _ = files.push((path.clone(), n));
    }
    if files.len() < 2 {
        return false;
    }
    let Some(folder) = into_folder(fs, plan, id, slot.device_type, &files) else {
        return false;
    };
    plan.edit(id, "images", None);
    plan.edit(id, "image", None);
    plan.edit(id, "image-dir", Some(&quoted(&folder)));
    true
}

/// `[defaults]` into every device table (SCF-82), the RAM disk's
/// included, then `[defaults]` removed.
#[inline(never)]
fn fold_defaults(plan: &Plan, t: &mut Text<'_>, input: &Input<'_>) {
    let mut i = 0;
    loop {
        let Some((k, v)) = table_keys(t.text(), b"defaults").nth(i) else {
            break;
        };
        i += 1;
        let (Ok(key), Ok(value)) = (Vec::<u8, 32>::from_slice(k), Vec::<u8, 256>::from_slice(v))
        else {
            continue;
        };
        let key = core::str::from_utf8(&key).unwrap_or("");
        for id in 0..input.hw.ids {
            let table = device_table(id);
            let used = plan.after(usize::from(id)).is_some()
                || input.opts.ramdisk == Some(id)
                || has_table(t.text(), table.as_bytes());
            if !used {
                continue;
            }
            if key == "quirks" {
                let own = table_keys(t.text(), table.as_bytes())
                    .find(|(k, _)| *k == b"quirks")
                    .map(|(_, v)| Vec::<u8, 256>::from_slice(v).unwrap_or_default());
                let joined = join_arrays(&value, own.as_deref());
                t.set(&table, "quirks", &joined);
            } else if !sets(t.text(), &table, key)
                && !(key == "image" && sets(t.text(), &table, "images"))
                && !(key == "images" && sets(t.text(), &table, "image"))
            {
                t.set(&table, key, &value);
            }
        }
    }
    t.len = toml_edit::remove_table(t.out, t.len, "defaults");
}

/// `[a…]` and `[b…]` as one array, `a`'s entries first.
fn join_arrays(a: &[u8], b: Option<&[u8]>) -> Vec<u8, 512> {
    let inner = |v: &[u8]| -> Vec<u8, 256> {
        let v = v.trim_ascii();
        let v = v.strip_prefix(b"[").unwrap_or(v);
        let v = v.strip_suffix(b"]").unwrap_or(v).trim_ascii();
        let v = v.strip_suffix(b",").unwrap_or(v).trim_ascii();
        Vec::from_slice(v).unwrap_or_default()
    };
    let mut out = Vec::new();
    let _ = out.push(b'[');
    let ia = inner(a);
    let _ = out.extend_from_slice(&ia);
    if let Some(b) = b {
        let ib = inner(b);
        if !ia.is_empty() && !ib.is_empty() {
            let _ = out.extend_from_slice(b", ");
        }
        let _ = out.extend_from_slice(&ib);
    }
    let _ = out.push(b']');
    out
}

#[allow(clippy::too_many_arguments, reason = "the parts of one rename")]
fn rename_native<F: Fs>(
    fs: &mut F,
    plan: &mut Plan,
    id: u8,
    old: &[u8],
    name: &[u8],
    is_dir: bool,
    t: DeviceType,
    wide: bool,
) -> Path {
    let (dir, _) = split_path(old);
    // A cue sheet and the files it names keep their names (OQ-CFG-12).
    let (base, ext) = split_ext(name, is_dir);
    let is_cue = ext.eq_ignore_ascii_case(b".cue");
    let mut cue = Name::new();
    let _ = cue.extend_from_slice(base);
    let _ = cue.extend_from_slice(b".cue");
    if is_cue || (!is_dir && lookup(fs, dir, &cue).is_some()) {
        plan.warn(NoteKind::NamedByCue, Some(id), old);
        return norm(old);
    }
    let new_name = native_name(name, is_dir, id, t, wide);
    add_rename(fs, plan, Some(id), old, &new_name, is_dir)
}

/// The images of a prefix cycle (CFG-096) in the cycle order of CFG-092,
/// starting with `current`.
fn prefix_cycle<F: Fs>(fs: &mut F, dir: &[u8], current: &[u8], wide: bool) -> Vec<Name, 10> {
    let mut all: Vec<Name, 10> = Vec::new();
    let Some(pfx) = current.get(..3) else {
        let _ = all.push(Name::from_slice(current).unwrap_or_default());
        return all;
    };
    let mut name = Name::new();
    let mut i = 0;
    while let Ok(Some(e)) = fs.entry(dir, i, &mut name) {
        i += 1;
        if e.hidden || e.is_dir || name.len() < 3 || !name[..3].eq_ignore_ascii_case(pfx) {
            continue;
        }
        if !matches!(image_name::classify(&name, wide), NameKind::Image(_)) {
            continue;
        }
        let _ = all.push(name.clone());
    }
    all.sort_unstable_by(|a, b| name_cmp(a, b));
    let start = all.iter().position(|n| n == current).unwrap_or(0);
    all.rotate_left(start);
    if all.is_empty() {
        let _ = all.push(Name::from_slice(current).unwrap_or_default());
    }
    all
}

/// Native to compatible (SCF-88): the first pass on the parsed
/// configuration records renames, devices and edits; the second applies
/// the edits; then discovery runs on the renamed card with the new
/// configuration, parsed in the same buffer, which [`PLAN_CONFIG`] keeps
/// between the passes.
#[inline(never)]
fn to_compatible<F: Fs + Files>(
    plan: &mut Plan,
    fs: &mut F,
    buf: &mut [u8],
    found: &mut discovery::Discovery,
    len: usize,
    src: &[u8],
    input: &Input<'_>,
) -> Option<usize> {
    let (info, sys) = parse_and_discover(plan, fs, &mut buf[..len], found, input, false, |_, _| {});
    for id in 0..input.hw.ids {
        let i = usize::from(id);
        // The quirks of the card now, against which the plan names the
        // ones that come into effect.
        plan.quirks[i] = info[i].quirks;
        compatible_id(plan, fs, id, found.slots[i].as_ref(), &info[i], input);
    }
    plan.sys_quirks = sys;
    let old = plan.quirks;
    let Some(len) = read_text(fs, src, buf) else {
        plan.conflict(NoteKind::CardError, None, src);
        return None;
    };
    let mut t = Text {
        out: &mut *buf,
        len,
        overflow: false,
    };
    apply_edits(plan, &mut t);
    t.set("system", "card-mode", b"\"compatible\"");
    if t.overflow {
        plan.conflict(NoteKind::TextTooLong, None, b"");
        return None;
    }
    let mut len = t.len;
    // Discovery on the renamed card: a file it assigns outside the
    // mapping gets a leading `_` (CFG-076), unless it is kept. The last
    // round only collects the quirks.
    plan.quirks = [QuirkSet::EMPTY; 16];
    let mut coming = QuirkSet::EMPTY;
    for round in 0..13 {
        if write_file(fs, PLAN_CONFIG, &buf[..len]).is_err() {
            plan.conflict(NoteKind::CardError, None, PLAN_CONFIG);
            return None;
        }
        let (info, _) =
            parse_and_discover(plan, fs, &mut buf[..len], found, input, true, |_, _| {});
        let Some(n) = read_text(fs, PLAN_CONFIG, buf) else {
            plan.conflict(NoteKind::CardError, None, PLAN_CONFIG);
            return None;
        };
        len = n;
        let check = if round < 12 {
            compatible_check(plan, fs, found, input)
        } else {
            Check::Done
        };
        match check {
            Check::Hide(path, to) => {
                let mut t = Text {
                    out: &mut *buf,
                    len,
                    overflow: false,
                };
                t.replace_path(&path, &to);
                if t.overflow {
                    plan.conflict(NoteKind::TextTooLong, None, b"");
                    return None;
                }
                len = t.len;
            }
            Check::Stop => return Some(len),
            Check::Done => {
                // The quirks that come into effect (SCF-88).
                let ids = usize::from(input.hw.ids);
                for (q, (new, old)) in plan.quirks.iter_mut().zip(info.iter().zip(old)).take(ids) {
                    *q = new.quirks.minus(old);
                    coming = coming.union(*q);
                }
                break;
            }
        }
    }
    if input.keep_protocol && !coming.is_empty() {
        let sys = plan.sys_quirks;
        let removed = ORIGINAL_DEFAULTS
            .union(DEFAULT_ON)
            .minus(sys)
            .union(coming.minus(sys));
        let mut t = Text {
            out: &mut *buf,
            len,
            overflow: false,
        };
        let named = sys.minus(DEFAULT_ON);
        t.set("system", "quirks", quirk_array(named, removed).as_bytes());
        if t.overflow {
            plan.conflict(NoteKind::TextTooLong, None, b"");
            return None;
        }
        len = t.len;
    }
    Some(len)
}

/// The renames, devices and edits of one ID (SCF-88).
#[inline(never)]
fn compatible_id<F: Fs>(
    plan: &mut Plan,
    fs: &mut F,
    id: u8,
    slot: Option<&discovery::Slot>,
    d: &IdInfo,
    input: &Input<'_>,
) {
    let hw = input.hw;
    if d.luns != 0 {
        plan.warn(NoteKind::KeptInConfig, Some(id), b"");
    }
    let Some(slot) = slot else {
        if matches!(
            d.device_type,
            Some(DeviceType::Network | DeviceType::AmigaNetwork | DeviceType::Printer)
        ) {
            plan.warn(NoteKind::KeptInConfig, Some(id), b"");
        }
        return;
    };
    if matches!(
        slot.source,
        SlotSource::RawFallback | SlotSource::SectorRange
    ) {
        return;
    }
    set_dev(plan, id, 0, &slot_device(slot));
    let mut after = slot_device(slot);
    let path = norm(&slot.path);
    let (dir, name) = split_path(&path);
    match &slot.source {
        SlotSource::List(_)
            if d.single
                && dir == b"/"
                && !slot.rom
                && !slot.path.starts_with(b"RAW:")
                && prefix(slot.device_type).is_some() =>
        {
            let is_dir = lookup(fs, b"/", name).is_some_and(|e| e.is_dir);
            let Some(new_name) =
                compatible_name(name, is_dir, id, slot.device_type, slot.block_size, hw.wide)
            else {
                return;
            };
            after.0 = add_rename(fs, plan, Some(id), &path, &new_name, is_dir);
            plan.edit(id, "image", None);
            plan.edit(id, "images", None);
            plan.edit(id, "type", None);
            plan.edit(id, "block-size", None);
        }
        SlotSource::Directory(dir)
            if split_path(dir).0 == b"/"
                && dir.len() > 1
                && matches!(
                    slot.device_type,
                    DeviceType::Fixed
                        | DeviceType::Optical
                        | DeviceType::Removable
                        | DeviceType::MagnetoOptical
                        | DeviceType::Tape
                        | DeviceType::Floppy
                        | DeviceType::Zip100
                ) =>
        {
            let p = prefix(slot.device_type).unwrap_or(b"HD");
            let new_name = [p[0], p[1], id_char(id)];
            let new = discovery::join(b"/", &new_name).unwrap_or_default();
            let free = lookup_renamed(fs, plan, b"/", &new_name).is_none()
                && !plan.renames().any(|r| r.new.eq_ignore_ascii_case(&new));
            if free {
                add_rename(fs, plan, Some(id), dir, &new_name, true);
                after.0 = plan.renamed(&slot.path);
                plan.edit(id, "image-dir", None);
                if d.device_type.is_some() {
                    plan.edit(id, "type", None);
                }
            } else {
                plan.warn(NoteKind::DirectoryNameTaken, Some(id), dir);
            }
        }
        _ => plan.warn(NoteKind::KeptInConfig, Some(id), &slot.path),
    }
    set_dev(plan, id, 1, &after);
}

/// What a round of discovery on the renamed card found (SCF-88). It
/// lives for one round on the stack.
#[allow(clippy::large_enum_variant, reason = "one value per round")]
enum Check {
    /// The file at the first path gets the second, a leading `_`.
    Hide(Path, Path),
    /// A conflict ends the rounds.
    Stop,
    /// The mapping is checked.
    Done,
}

fn kept_name(plan: &Plan, path: &[u8]) -> bool {
    plan.notes()
        .any(|n| n.kind == NoteKind::KeptName && n.path == path)
}

/// Checks what discovery found on the card as the renames leave it
/// (`found`): the first file it assigns outside the mapping gets a
/// leading `_`; else each ID's device is compared with the mapping.
#[inline(never)]
fn compatible_check<F: Fs>(
    plan: &mut Plan,
    fs: &mut F,
    found: &discovery::Discovery,
    input: &Input<'_>,
) -> Check {
    let hw = input.hw;
    for id in 0..hw.ids {
        let Some(slot) = &found.slots[usize::from(id)] else {
            continue;
        };
        let path = norm(&slot.path);
        let want = plan
            .after(usize::from(id))
            .map(|a| a.path == path.as_slice());
        if want == Some(true) || slot.source != SlotSource::Scan {
            continue;
        }
        let now = plan.original(&path);
        if input
            .keep_names
            .iter()
            .any(|k| norm(k) == now || norm(k) == path)
        {
            if !kept_name(plan, &path) {
                plan.note(Weight::Warning, NoteKind::KeptName, Some(id), &path, b"");
            }
            continue;
        }
        let (dir, name) = split_path(&path);
        let mut hidden = Name::new();
        let _ = hidden.push(b'_');
        let _ = hidden.extend_from_slice(name);
        let is_dir = lookup_renamed(fs, plan, dir, name).is_some_and(|e| e.is_dir);
        // The rename applies to the path the card has now.
        let before = plan.rename_count();
        let at = plan.renames().position(|r| r.new == path.as_slice());
        let to = if let Some(i) = at {
            // Already renamed by the plan: rename further.
            let old =
                Path::from_slice(plan.rename(i).map_or(&[][..], |r| r.old)).unwrap_or_default();
            plan.renames.remove(i);
            let to = add_rename(fs, plan, Some(id), &old, &hidden, is_dir);
            if plan.rename_count() < before {
                plan.conflict(NoteKind::NotReproduced, Some(id), &path);
                return Check::Stop;
            }
            to
        } else {
            add_rename(fs, plan, Some(id), &now, &hidden, is_dir)
        };
        if to == path {
            plan.conflict(NoteKind::NotReproduced, Some(id), &path);
            return Check::Stop;
        }
        plan.note(Weight::Warning, NoteKind::Hidden, Some(id), &path, &to);
        return Check::Hide(path, to);
    }
    for id in 0..hw.ids {
        let got = found.slots[usize::from(id)].as_ref().map(|s| norm(&s.path));
        let want = plan
            .after(usize::from(id))
            .map(|a| Path::from_slice(a.path).unwrap_or_default());
        let kept_extra = want.is_none() && got.as_ref().is_some_and(|g| kept_name(plan, g));
        if got != want && !kept_extra {
            plan.note(
                Weight::Conflict,
                NoteKind::NotReproduced,
                Some(id),
                want.as_deref().unwrap_or(b""),
                got.as_deref().unwrap_or(b""),
            );
        }
    }
    Check::Done
}

// ---------------------------------------------------------------------
// The journal (SCF-85).

/// Writes `b` as the inside of a TOML string: bytes that are no UTF-8,
/// `"` and `\` become `?`. The renames hold neither (SCF-84).
fn write_field(out: &mut dyn Write, b: &[u8]) -> fmt::Result {
    for c in b.utf8_chunks() {
        for part in c.valid().split_inclusive(['"', '\\']) {
            match part.strip_suffix(['"', '\\']) {
                Some(head) => {
                    out.write_str(head)?;
                    out.write_char('?')?;
                }
                None => out.write_str(part)?,
            }
        }
        for _ in c.invalid() {
            out.write_char('?')?;
        }
    }
    Ok(())
}

fn write_head(
    out: &mut dyn Write,
    mode: CardMode,
    old_crc: Option<u32>,
    new_crc: u32,
) -> fmt::Result {
    out.write_str(
        "# Card conversion in progress (SCF-85); the firmware completes it at start-up.\n",
    )?;
    writeln!(out, "mode = \"{}\"", mode_name(mode))?;
    if let Some(c) = old_crc {
        writeln!(out, "old-crc = 0x{c:08x}")?;
    }
    writeln!(out, "new-crc = 0x{new_crc:08x}")
}

fn write_renames<'r>(
    out: &mut dyn Write,
    renames: impl Iterator<Item = Rename<'r>>,
) -> fmt::Result {
    out.write_str("renames = [\n")?;
    for r in renames {
        out.write_str("  [\"")?;
        write_field(out, r.old)?;
        out.write_str("\", \"")?;
        write_field(out, r.new)?;
        out.write_str("\"],\n")?;
    }
    out.write_str("]\n")
}

/// Writes a journal without the plan as shown: the target mode, the
/// CRC-32 of the `spork.toml` it replaces (none for a card without one),
/// the CRC-32 of the new one, and the renames in order.
pub fn write_journal(
    out: &mut dyn Write,
    mode: CardMode,
    old_crc: Option<u32>,
    new_crc: u32,
    renames: &[Rename<'_>],
) -> fmt::Result {
    write_head(out, mode, old_crc, new_crc)?;
    write_renames(out, renames.iter().copied())
}

/// Writes the journal of `plan`; with `full` also the plan as shown:
/// the devices before and after, the notes and the quirks (SCF-85).
pub fn write_journal_of(out: &mut dyn Write, plan: &Plan, full: bool) -> fmt::Result {
    write_head(out, plan.target, plan.old_crc, plan.new_crc)?;
    writeln!(out, "fingerprint = 0x{:08x}", plan.fingerprint)?;
    writeln!(out, "blocked = {}", plan.blocked())?;
    if full {
        write_renames(out, plan.renames())?;
    } else {
        out.write_str("renames = []\n")?;
    }
    if full {
        out.write_str("devices = [\n")?;
        for id in 0..16 {
            let (b, a) = (plan.before(id), plan.after(id));
            if b.is_none() && a.is_none() {
                continue;
            }
            write!(out, "  [\"{id}\"")?;
            for d in [b, a] {
                match d {
                    Some(d) => {
                        out.write_str(", \"")?;
                        write_field(out, d.path)?;
                        write!(
                            out,
                            "\", \"{}\", \"{}\"",
                            d.device_type.map_or("", type_name),
                            d.block_size
                        )?;
                    }
                    None => out.write_str(", \"\", \"\", \"\"")?,
                }
            }
            out.write_str("],\n")?;
        }
        out.write_str("]\n")?;
    }
    out.write_str("notes = [\n")?;
    for n in plan.notes() {
        write!(
            out,
            "  [\"{}\", \"{}\", \"",
            match n.weight {
                Weight::Warning => "warning",
                Weight::Conflict => "conflict",
            },
            kind_name(n.kind)
        )?;
        if let Some(id) = n.id {
            write!(out, "{id}")?;
        }
        out.write_str("\", \"")?;
        write_field(out, n.path)?;
        out.write_str("\", \"")?;
        write_field(out, n.other)?;
        out.write_str("\"],\n")?;
    }
    out.write_str("]\n")?;
    if full {
        out.write_str("quirks = [\n")?;
        for (id, q) in plan.quirks.iter().enumerate() {
            if q.is_empty() || (plan.target == CardMode::Native && id > 0) {
                continue;
            }
            write!(out, "  [\"{id}\"")?;
            for (b, (_, name)) in QUIRKS.iter().enumerate() {
                if q.0 & 1 << b != 0 {
                    write!(out, ", \"{name}\"")?;
                }
            }
            out.write_str("],\n")?;
        }
        out.write_str("]\n")?;
    }
    Ok(())
}

fn mode_name(m: CardMode) -> &'static str {
    match m {
        CardMode::Compatible => "compatible",
        CardMode::Native => "native",
    }
}

fn write_bytes(out: &mut dyn Write, b: &[u8]) -> fmt::Result {
    for c in b.utf8_chunks() {
        out.write_str(c.valid())?;
        for _ in c.invalid() {
            out.write_char('?')?;
        }
    }
    Ok(())
}

/// A journal read from its text.
#[derive(Clone, Copy, Debug)]
pub struct Journal<'a> {
    doc: Document<'a>,
}

/// The strings of an array row of the journal.
fn strings<'a>(v: &Value<'a>) -> impl Iterator<Item = &'a [u8]> + use<'a> {
    let a = match v {
        Value::Array(a) => Some(*a),
        _ => None,
    };
    a.into_iter().flat_map(|a| a.iter()).map(|(v, _)| match v {
        Value::Str(s) => s,
        _ => &[][..],
    })
}

fn number(s: &[u8]) -> Option<u32> {
    core::str::from_utf8(s).ok()?.parse().ok()
}

impl<'a> Journal<'a> {
    /// The journal in `text`; `None` when it has no mode or renames.
    pub fn new(text: &'a [u8]) -> Option<Self> {
        let j = Journal {
            doc: Document::new(text),
        };
        j.mode()?;
        j.doc.get(&["renames"])?;
        Some(j)
    }

    pub fn mode(&self) -> Option<CardMode> {
        match self.doc.get(&["mode"])?.value {
            Value::Str(b"native") => Some(CardMode::Native),
            Value::Str(b"compatible") => Some(CardMode::Compatible),
            _ => None,
        }
    }

    fn crc(&self, key: &str) -> Option<u32> {
        match self.doc.get(&[key])?.value {
            Value::Int(n) => u32::try_from(n).ok(),
            _ => None,
        }
    }

    pub fn old_crc(&self) -> Option<u32> {
        self.crc("old-crc")
    }

    pub fn new_crc(&self) -> Option<u32> {
        self.crc("new-crc")
    }

    /// The plan's fingerprint (SCF-81).
    pub fn fingerprint(&self) -> Option<u32> {
        self.crc("fingerprint")
    }

    /// The plan has a conflict.
    pub fn blocked(&self) -> bool {
        matches!(
            self.doc.get(&["blocked"]).map(|e| e.value),
            Some(Value::Bool(true))
        )
    }

    /// The rows of the array `key`.
    fn rows(&self, key: &str) -> impl Iterator<Item = Value<'a>> + use<'a> {
        let a = match self.doc.get(&[key]).map(|e| e.value) {
            Some(Value::Array(a)) => Some(a),
            _ => None,
        };
        a.into_iter().flat_map(|a| a.iter()).map(|(v, _)| v)
    }

    /// The renames in order.
    pub fn renames(&self) -> impl Iterator<Item = Rename<'a>> + use<'a> {
        self.rows("renames").filter_map(|v| {
            let Value::Array(pair) = v else { return None };
            let mut it = pair.iter();
            match (it.next(), it.next()) {
                (Some((Value::Str(o), _)), Some((Value::Str(n), _))) => {
                    Some(Rename { old: o, new: n })
                }
                _ => None,
            }
        })
    }

    pub fn count(&self) -> usize {
        self.renames().count()
    }

    pub fn rename(&self, i: usize) -> Option<Rename<'a>> {
        self.renames().nth(i)
    }

    /// The devices before and after, per ID.
    pub fn devices(
        &self,
    ) -> impl Iterator<Item = (u8, Option<Device<'a>>, Option<Device<'a>>)> + use<'a> {
        self.rows("devices").filter_map(|v| {
            let mut f = strings(&v);
            let id = number(f.next()?)? as u8;
            let mut dev = || -> Option<Device<'a>> {
                let (path, t, bs) = (f.next()?, f.next()?, f.next()?);
                if t.is_empty() && path.is_empty() {
                    return None;
                }
                Some(Device {
                    path,
                    device_type: DEVICE_TYPES
                        .iter()
                        .find(|(n, _)| n.as_bytes() == t)
                        .map(|(_, d)| *d),
                    block_size: number(bs).unwrap_or(0),
                })
            };
            let b = dev();
            let a = dev();
            Some((id, b, a))
        })
    }

    /// The warnings and conflicts.
    pub fn notes(&self) -> impl Iterator<Item = Note<'a>> + use<'a> {
        self.rows("notes").filter_map(|v| {
            let mut f = strings(&v);
            let weight = match f.next()? {
                b"conflict" => Weight::Conflict,
                _ => Weight::Warning,
            };
            let kind = kind_of(f.next()?)?;
            let id = number(f.next()?).map(|n| n as u8);
            Some(Note {
                weight,
                kind,
                id,
                path: f.next()?,
                other: f.next().unwrap_or(b""),
            })
        })
    }

    /// The quirks of the plan per ID (SCF-82, SCF-88): to native mode
    /// ID 0 holds the system set.
    pub fn quirks(&self) -> impl Iterator<Item = (u8, QuirkSet)> + use<'a> {
        self.rows("quirks").filter_map(|v| {
            let mut f = strings(&v);
            let id = number(f.next()?)? as u8;
            let mut q = QuirkSet::EMPTY;
            for name in f {
                if let Some(b) = QUIRKS.iter().position(|(_, n)| n.as_bytes() == name) {
                    q.0 |= 1 << b;
                }
            }
            Some((id, q))
        })
    }
}

// ---------------------------------------------------------------------
// Running and completing (SCF-85 to SCF-87).

/// A file operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoError;

/// The file operations the run needs; paths are full paths from the SD
/// root. A rename stays within one directory.
pub trait Files {
    fn exists(&mut self, path: &[u8]) -> Result<bool, IoError>;
    /// Renames `from` to `to`. A file may move into another directory of
    /// the card root, which is made first when it is missing (SCF-85).
    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<(), IoError>;
    /// Creates or replaces `path` with `data`.
    fn write(&mut self, path: &[u8], data: &[u8]) -> Result<(), IoError>;
    /// Reads `path` into `buf`: `None` when it does not exist, else the
    /// length (at most `buf.len()`).
    fn read(&mut self, path: &[u8], buf: &mut [u8]) -> Result<Option<usize>, IoError>;
    /// Removes `path`; a missing file is no error.
    fn remove(&mut self, path: &[u8]) -> Result<(), IoError>;
    /// Whether `a` and `b` are two names of the same data: an interrupted
    /// rename that wrote the new name before removing the old one.
    fn same_file(&mut self, a: &[u8], b: &[u8]) -> Result<bool, IoError>;
    /// Removes the name `path` and keeps its data, which the other name
    /// of [`Files::same_file`] holds.
    fn unlink(&mut self, path: &[u8]) -> Result<(), IoError>;
}

/// Ends an interrupted rename: both names on the same data lose the old
/// one. `Ok(true)` when that was the case.
fn finish_rename<F: Files>(fs: &mut F, old: &[u8], new: &[u8]) -> Result<bool, IoError> {
    if fs.same_file(old, new)? {
        fs.unlink(old)?;
        return Ok(true);
    }
    Ok(false)
}

/// Why a rename failed (SCF-87).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Both names exist.
    BothExist,
    /// Neither name exists.
    NeitherExists,
    /// The card reported an error.
    Io,
    /// `spork.new` could not be installed.
    Install,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Failure::BothExist => "both names exist",
            Failure::NeitherExists => "neither name exists",
            Failure::Io => "the SD card reported an error",
            Failure::Install => "the new spork.toml could not be installed",
        })
    }
}

/// Where a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// [`JOURNAL_NEW`] becomes [`JOURNAL`].
    InstallJournal,
    /// A `spork.new` on the card goes.
    RemoveStaleConfig,
    /// [`PLAN_CONFIG`] becomes [`CONFIG_NEW`].
    InstallNewConfig,
    /// The rename with this index is next.
    Rename(u16),
    RemoveOldConfig,
    InstallConfig,
    RemoveJournal,
    /// Finished: the configuration is applied next (SCF-85 step 6).
    Done,
    /// Undoing: the rename below this index is undone next.
    Undo(u16),
    /// `spork.new` and the plan's configuration go.
    UndoRemoveConfig,
    /// The plan's configuration goes; `spork.new` was not touched yet.
    UndoRemovePlan,
    UndoRemoveJournal,
    /// Undone after a failure (SCF-87).
    Undone,
    /// The undo failed too; the journal stays (SCF-87, WEB-146).
    Stuck,
}

/// A conversion run, one file operation per [`Runner::step`]. The plan
/// is on the card ([`JOURNAL_NEW`], [`PLAN_CONFIG`]); each rename is read
/// from the journal, so the runner is all the run keeps in RAM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Runner {
    pub step: Step,
    pub total: u16,
    /// Renames done.
    pub done: u16,
    /// The failed rename (its index) and why.
    pub failure: Option<(u16, Failure)>,
    /// The step of the undo that failed.
    pub undo_failed: bool,
    /// The bytes of the journal the last step read into its buffer, and
    /// the rename it took from there.
    read: u16,
    at: u16,
}

/// What one step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// A step without a rename.
    Working,
    /// Rename `index` was done.
    Renamed(u16),
    /// Rename `index` was undone.
    Undid(u16),
    /// The run is complete.
    Done,
    /// A failure, the undo starts.
    Failed(u16, Failure),
    /// The undo is complete.
    Undone,
    /// The undo failed; the journal stays.
    Stuck,
}

/// The journal on the card read into `buf`.
fn read_journal<'b, F: Files>(fs: &mut F, buf: &'b mut [u8]) -> Option<(usize, Journal<'b>)> {
    match fs.read(JOURNAL, buf) {
        Ok(Some(n)) if n < buf.len() => Some((n, Journal::new(&buf[..n])?)),
        _ => None,
    }
}

impl Runner {
    pub fn new(total: usize) -> Self {
        Runner {
            step: Step::InstallJournal,
            total: total as u16,
            done: 0,
            failure: None,
            undo_failed: false,
            read: 0,
            at: 0,
        }
    }

    /// The run is over.
    pub fn finished(&self) -> bool {
        matches!(self.step, Step::Done | Step::Undone | Step::Stuck)
    }

    /// The rename the last step took from the journal in `buf`, the
    /// buffer it was given.
    pub fn names<'b>(&self, buf: &'b [u8]) -> Option<Rename<'b>> {
        Journal::new(buf.get(..usize::from(self.read))?)?.rename(usize::from(self.at))
    }

    /// Rename `i` from the journal on the card, read into `buf`.
    fn take<'b, F: Files>(&mut self, fs: &mut F, buf: &'b mut [u8], i: u16) -> Option<Rename<'b>> {
        self.read = 0;
        let (n, j) = read_journal(fs, buf)?;
        let r = j.rename(usize::from(i))?;
        self.read = n as u16;
        self.at = i;
        Some(r)
    }

    /// Runs the next step; `buf` takes the journal while a rename is read
    /// from it ([`JOURNAL_BYTES`] and one more byte).
    pub fn step<F: Files>(&mut self, fs: &mut F, buf: &mut [u8]) -> Progress {
        match self.step {
            Step::InstallJournal => match fs.rename(JOURNAL_NEW, JOURNAL) {
                Ok(()) => self.go(Step::RemoveStaleConfig),
                Err(_) => self.fail_early(),
            },
            Step::RemoveStaleConfig => match fs.remove(CONFIG_NEW) {
                Ok(()) => self.go(Step::InstallNewConfig),
                Err(_) => self.fail_early(),
            },
            Step::InstallNewConfig => match fs.rename(PLAN_CONFIG, CONFIG_NEW) {
                Ok(()) => self.go(if self.total == 0 {
                    Step::RemoveOldConfig
                } else {
                    Step::Rename(0)
                }),
                Err(_) => self.fail(0, Failure::Io),
            },
            Step::Rename(i) => {
                let Some(r) = self.take(fs, buf, i) else {
                    return self.fail(i, Failure::Io);
                };
                let (old, new) = (r.old, r.new);
                match (fs.exists(old), fs.exists(new)) {
                    (Ok(true), Ok(false)) => {}
                    (Ok(true), Ok(true)) => {
                        return match finish_rename(fs, old, new) {
                            Ok(true) => self.renamed(i),
                            Ok(false) => self.fail(i, Failure::BothExist),
                            Err(_) => self.fail(i, Failure::Io),
                        };
                    }
                    (Ok(false), _) => return self.fail(i, Failure::NeitherExists),
                    _ => return self.fail(i, Failure::Io),
                }
                if fs.rename(old, new).is_err() {
                    return self.fail(i, Failure::Io);
                }
                self.renamed(i)
            }
            Step::RemoveOldConfig => match fs.remove(CONFIG) {
                Ok(()) => self.go(Step::InstallConfig),
                Err(_) => self.fail(self.total, Failure::Install),
            },
            // The old configuration is gone and `spork.new` holds the new
            // one: the journal stays, and its completion installs it.
            Step::InstallConfig => match fs.rename(CONFIG_NEW, CONFIG) {
                Ok(()) => self.go(Step::RemoveJournal),
                Err(_) => {
                    self.failure = Some((self.total, Failure::Install));
                    self.stuck()
                }
            },
            Step::RemoveJournal => {
                // The conversion is complete with `spork.toml` installed;
                // a journal left behind completes at the next start-up.
                let _ = fs.remove(JOURNAL);
                self.step = Step::Done;
                Progress::Done
            }
            Step::Undo(0) => self.go(Step::UndoRemoveConfig),
            Step::Undo(i) => {
                let Some(r) = self.take(fs, buf, i - 1) else {
                    return self.stuck();
                };
                if fs.rename(r.new, r.old).is_err() {
                    return self.stuck();
                }
                self.done = i - 1;
                self.step = Step::Undo(i - 1);
                Progress::Undid(i - 1)
            }
            Step::UndoRemoveConfig => {
                if fs.remove(CONFIG_NEW).is_err() {
                    return self.stuck();
                }
                self.go(Step::UndoRemovePlan)
            }
            Step::UndoRemovePlan => {
                if fs.remove(PLAN_CONFIG).is_err() {
                    return self.stuck();
                }
                self.go(Step::UndoRemoveJournal)
            }
            Step::UndoRemoveJournal => {
                if fs.remove(JOURNAL).is_err() || fs.remove(JOURNAL_NEW).is_err() {
                    return self.stuck();
                }
                self.step = Step::Undone;
                Progress::Undone
            }
            Step::Done => Progress::Done,
            Step::Undone => Progress::Undone,
            Step::Stuck => Progress::Stuck,
        }
    }

    fn renamed(&mut self, i: u16) -> Progress {
        self.done = i + 1;
        self.step = if i + 1 >= self.total {
            Step::RemoveOldConfig
        } else {
            Step::Rename(i + 1)
        };
        Progress::Renamed(i)
    }

    fn go(&mut self, s: Step) -> Progress {
        self.step = s;
        Progress::Working
    }

    /// A failure before `spork.new` was touched: the plan's files and
    /// the journal go.
    fn fail_early(&mut self) -> Progress {
        self.failure = Some((0, Failure::Io));
        self.step = Step::UndoRemovePlan;
        Progress::Failed(0, Failure::Io)
    }

    fn fail(&mut self, i: u16, why: Failure) -> Progress {
        self.failure = Some((i, why));
        self.step = Step::Undo(self.done);
        Progress::Failed(i, why)
    }

    fn stuck(&mut self) -> Progress {
        self.undo_failed = true;
        self.step = Step::Stuck;
        Progress::Stuck
    }
}

/// What the completion of a journal did (SCF-86).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    /// No journal on the card.
    None,
    /// The files of a plan that did not run were removed; no rename had
    /// started.
    Discarded,
    /// The conversion to `mode` is complete; `done` of `total` renames
    /// were done before.
    Completed {
        mode: CardMode,
        done: u16,
        total: u16,
    },
    /// The new configuration was lost before it was complete; the renames
    /// were undone and the journal removed.
    RolledBack { mode: CardMode, total: u16 },
    /// The completion failed at rename `index`; the journal stays
    /// (SCF-87, WEB-146).
    Failed { index: u16, why: Failure },
}

/// Ends the interrupted rename of `from` to `to` (both names on the same
/// data) by keeping `to`, or removes `from`, a file of a plan the run
/// did not install.
fn drop_plan_file<F: Files>(fs: &mut F, from: &[u8], to: &[u8]) -> Result<(), IoError> {
    if !fs.exists(from)? {
        return Ok(());
    }
    if fs.same_file(from, to)? {
        fs.unlink(from)
    } else {
        fs.remove(from)
    }
}

/// Completes a journal on the card (SCF-86): runs at every
/// (re)initialization before kiosk restore and image configuration.
/// `buf` ([`WORK_BYTES`]) holds the journal and, after it, the
/// configuration texts while their CRCs are checked.
pub fn complete<F: Files>(fs: &mut F, buf: &mut [u8]) -> Completion {
    let len = match fs.read(JOURNAL, buf) {
        Ok(Some(n)) => n,
        Ok(None) => {
            // A plan that did not run (SCF-81).
            let mut found = false;
            for p in [JOURNAL_NEW, PLAN_CONFIG] {
                if fs.exists(p).unwrap_or(false) {
                    found = true;
                    let _ = fs.remove(p);
                }
            }
            return if found {
                Completion::Discarded
            } else {
                Completion::None
            };
        }
        Err(_) => {
            return Completion::Failed {
                index: 0,
                why: Failure::Io,
            };
        }
    };
    let (jbuf, cbuf) = buf.split_at_mut(len);
    let Some(j) = Journal::new(jbuf) else {
        return Completion::Failed {
            index: 0,
            why: Failure::Io,
        };
    };
    let mode = j.mode().unwrap_or_default();
    let total = j.count() as u16;
    let new_crc = j.new_crc();
    // The installations of the journal and of the new configuration may
    // have been interrupted (SCF-85 steps 1 and 2).
    if drop_plan_file(fs, JOURNAL_NEW, JOURNAL).is_err()
        || drop_plan_file(fs, PLAN_CONFIG, CONFIG_NEW).is_err()
    {
        return Completion::Failed {
            index: 0,
            why: Failure::Io,
        };
    }
    let crc_of = |fs: &mut F, path: &[u8], cbuf: &mut [u8]| -> Option<u32> {
        match fs.read(path, cbuf) {
            Ok(Some(n)) if n < cbuf.len() => Some(crc32(&cbuf[..n])),
            _ => None,
        }
    };
    let pending = crc_of(fs, CONFIG_NEW, cbuf).is_some_and(|c| Some(c) == new_crc);
    let installed = !pending && crc_of(fs, CONFIG, cbuf).is_some_and(|c| Some(c) == new_crc);

    if !pending && !installed {
        // The new configuration is gone: undo the renames done.
        for r in j.renames().collect::<Vec<_, MAX_RENAMES>>().iter().rev() {
            let (o, n) = (fs.exists(r.old), fs.exists(r.new));
            // An interrupted rename keeps its old name.
            if let (Ok(true), Ok(true)) = (o, n)
                && fs.same_file(r.old, r.new).unwrap_or(false)
                && fs.unlink(r.new).is_err()
            {
                return Completion::Failed {
                    index: 0,
                    why: Failure::Io,
                };
            }
            if let (Ok(false), Ok(true)) = (o, n)
                && fs.rename(r.new, r.old).is_err()
            {
                return Completion::Failed {
                    index: 0,
                    why: Failure::Io,
                };
            }
        }
        let _ = fs.remove(CONFIG_NEW);
        if fs.remove(JOURNAL).is_err() {
            return Completion::Failed {
                index: 0,
                why: Failure::Io,
            };
        }
        return Completion::RolledBack { mode, total };
    }

    let mut done = 0u16;
    for (i, r) in j.renames().enumerate() {
        let fail = |why| Completion::Failed {
            index: i as u16,
            why,
        };
        match (fs.exists(r.old), fs.exists(r.new)) {
            (Ok(true), Ok(false)) => {
                if fs.rename(r.old, r.new).is_err() {
                    return fail(Failure::Io);
                }
            }
            (Ok(false), Ok(true)) => done += 1,
            (Ok(true), Ok(true)) => match finish_rename(fs, r.old, r.new) {
                Ok(true) => {}
                Ok(false) => return fail(Failure::BothExist),
                Err(_) => return fail(Failure::Io),
            },
            (Ok(false), Ok(false)) => return fail(Failure::NeitherExists),
            _ => return fail(Failure::Io),
        }
    }
    if pending && fs.same_file(CONFIG_NEW, CONFIG).unwrap_or(false) {
        // An interrupted installation: spork.toml holds the new text.
        if fs.unlink(CONFIG_NEW).is_err() {
            return Completion::Failed {
                index: total,
                why: Failure::Install,
            };
        }
    } else if pending {
        if fs.remove(CONFIG).is_err() || fs.rename(CONFIG_NEW, CONFIG).is_err() {
            return Completion::Failed {
                index: total,
                why: Failure::Install,
            };
        }
    } else {
        let _ = fs.remove(CONFIG_NEW);
    }
    if fs.remove(JOURNAL).is_err() {
        return Completion::Failed {
            index: total,
            why: Failure::Io,
        };
    }
    Completion::Completed { mode, done, total }
}

// ---------------------------------------------------------------------
// Texts for the console and the log.

/// A path shown as text.
pub struct Shown<'a>(pub &'a [u8]);

impl fmt::Display for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_bytes(f, self.0)
    }
}

/// Writes a note of the plan in words.
pub fn describe(out: &mut dyn Write, n: &Note<'_>) -> fmt::Result {
    out.write_str(match n.weight {
        Weight::Warning => "warning: ",
        Weight::Conflict => "conflict: ",
    })?;
    if let Some(id) = n.id {
        write!(out, "ID {id}: ")?;
    }
    let p = Shown(n.path);
    let o = Shown(n.other);
    match n.kind {
        NoteKind::Skipped => write!(out, "{p} keeps its name; discovery skips it"),
        NoteKind::NamedByCue => write!(out, "{p} keeps its name; a cue sheet names it"),
        NoteKind::Configured => {
            write!(
                out,
                "{p} comes from the card configuration; its files keep their names"
            )
        }
        NoteKind::KeptInConfig => {
            out.write_str("kept in the card configuration, file names cannot express it")?;
            if !n.path.is_empty() {
                write!(out, " ({p})")?;
            }
            Ok(())
        }
        NoteKind::Hidden => write!(
            out,
            "{p} becomes {o}, so discovery does not assign it; keep its name to let it make this device"
        ),
        NoteKind::KeptName => write!(out, "{p} keeps its name and makes this device"),
        NoteKind::SwitchDropped => write!(
            out,
            "{p} is no longer served: compatible mode has no image switch; the image of the open switch stays"
        ),
        NoteKind::DirectoryNameTaken => write!(
            out,
            "{p} stays a configured image directory; its directory name is taken"
        ),
        NoteKind::NameTooLong => write!(
            out,
            "the new name of {p} is too long; rename it shorter first"
        ),
        NoteKind::BadCharacter => write!(
            out,
            "{p} has a quote or backslash in its name; rename it first"
        ),
        NoteKind::NotReproduced => {
            if n.other.is_empty() {
                write!(
                    out,
                    "discovery would not find {p}; rename files that take its ID"
                )
            } else {
                write!(
                    out,
                    "discovery would find {o} instead of {p}; rename or remove {o}"
                )
            }
        }
        NoteKind::TooManyRenames => write!(
            out,
            "more than {MAX_RENAMES} renames or {RENAME_BYTES} bytes of paths; convert after moving images into image directories"
        ),
        NoteKind::TextTooLong => out.write_str("the new spork.toml does not fit in 16 KiB"),
        NoteKind::PlanTooLarge => out.write_str(
            "the plan does not fit the conversion's working memory; convert after moving images into image directories",
        ),
        NoteKind::CardError => write!(out, "the SD card reported an error on {p}"),
    }
}

/// Writes the plan for the console (SCF-90): each rename, the devices
/// after the conversion, the warnings and the conflicts.
pub fn write_plan(out: &mut dyn Write, plan: &Plan) -> fmt::Result {
    write!(
        out,
        "Conversion to {} mode: {} renames\r\n",
        mode_name(plan.target),
        plan.rename_count()
    )?;
    for r in plan.renames() {
        write!(out, "  {} -> {}\r\n", Shown(r.old), Shown(r.new))?;
    }
    for id in 0..16 {
        if let Some(d) = plan.after(id) {
            write!(
                out,
                "  ID {id}: {} {}, {}-byte blocks\r\n",
                d.device_type.map_or("fixed", type_name),
                Shown(d.path),
                d.block_size
            )?;
        }
    }
    for n in plan.notes() {
        out.write_str("  ")?;
        describe(out, &n)?;
        out.write_str("\r\n")?;
    }
    Ok(())
}
