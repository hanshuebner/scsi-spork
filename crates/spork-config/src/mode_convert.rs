//! Conversion between the card modes (SCF-80 to SCF-90): the plan with
//! its renames, the new `spork.toml`, warnings and conflicts; the journal
//! `spork-convert.toml`; the run in bounded steps with undo; and the
//! completion of a journal after a power loss.
//!
//! The plan reads the card through the discovery [`Fs`] and changes
//! nothing; the run and the completion act through [`Files`]. Both are
//! traits, so the firmware runs them on the SD card and the tests on an
//! in-memory card.

use core::fmt::{self, Write};

use heapless::{String, Vec};

use crate::board_flash::crc32;
use crate::discovery::{
    self, EntryInfo, Event, Fs, Hardware, Name, NotFound, Options, PATH_MAX, Path, Source,
    name_cmp, split_path,
};
use crate::identity::{self, Platform};
use crate::image_name::{self, CreateCommand, DeviceType, NameKind};
use crate::quirks::{ORIGINAL_DEFAULTS, PROFILES, QUIRKS, QuirkSet};
use crate::scf::DEVICE_TYPES;
use crate::settings::{Board, CardMode, Settings};
use crate::toml::{Document, Value};
use crate::toml_edit::{self, TooLong};

/// Most renames in one plan.
pub const MAX_RENAMES: usize = 40;
/// Most warnings and conflicts in one plan.
pub const MAX_NOTES: usize = 32;
/// The journal (SCF-85).
pub const JOURNAL: &[u8] = b"/spork-convert.toml";
/// The journal while it is written.
pub const JOURNAL_NEW: &[u8] = b"/spork-convert.new";
/// The card configuration.
pub const CONFIG: &[u8] = b"/spork.toml";
/// The new card configuration while it is written (WEB-130).
pub const CONFIG_NEW: &[u8] = b"/spork.new";

/// One rename: full paths from the SD root, in the same directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rename {
    pub old: Path,
    pub new: Path,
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
    /// More renames than one run holds ([`MAX_RENAMES`]).
    TooManyRenames,
    /// The new configuration does not fit its buffer.
    TextTooLong,
}

/// A warning or conflict of the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub weight: Weight,
    pub kind: NoteKind,
    pub id: Option<u8>,
    pub path: Path,
    pub other: Path,
}

/// A device before or after the conversion.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    pub path: Path,
    pub device_type: Option<DeviceType>,
    pub block_size: u32,
}

/// What the plan needs besides the card and the configuration.
#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    pub target: CardMode,
    pub board: Board,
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

/// A conversion plan (SCF-81). The new configuration is in the caller's
/// buffer, `len` bytes.
#[derive(Clone, Debug)]
pub struct Plan {
    pub target: CardMode,
    pub renames: Vec<Rename, MAX_RENAMES>,
    pub notes: Vec<Note, MAX_NOTES>,
    pub before: [Option<Device>; 16],
    pub after: [Option<Device>; 16],
    /// To native mode: the quirks written into `[system] quirks`. To
    /// compatible mode: per ID the quirks that come into effect, or with
    /// `keep_protocol` the ones written as removals (SCF-82, SCF-88).
    pub quirks: [QuirkSet; 16],
    pub len: usize,
}

impl Plan {
    fn new(target: CardMode) -> Self {
        Plan {
            target,
            renames: Vec::new(),
            notes: Vec::new(),
            before: Default::default(),
            after: Default::default(),
            quirks: [QuirkSet::EMPTY; 16],
            len: 0,
        }
    }

    /// Makes `*p` an empty plan in place, so a plan can live in memory
    /// the caller provides without passing through the stack.
    ///
    /// # Safety
    ///
    /// `p` is valid for writes and aligned for `Plan`.
    pub unsafe fn init_at(p: *mut Plan) {
        // SAFETY: the caller's guarantee; each field is written once.
        unsafe {
            core::ptr::addr_of_mut!((*p).target).write(CardMode::Compatible);
            core::ptr::addr_of_mut!((*p).renames).write(Vec::new());
            core::ptr::addr_of_mut!((*p).notes).write(Vec::new());
            core::ptr::addr_of_mut!((*p).before).write(Default::default());
            core::ptr::addr_of_mut!((*p).after).write(Default::default());
            core::ptr::addr_of_mut!((*p).quirks).write([QuirkSet::EMPTY; 16]);
            core::ptr::addr_of_mut!((*p).len).write(0);
        }
    }

    /// Empties the plan for `target`.
    fn reset(&mut self, target: CardMode) {
        self.target = target;
        self.renames.clear();
        self.notes.clear();
        for d in self.before.iter_mut().chain(self.after.iter_mut()) {
            *d = None;
        }
        self.quirks = [QuirkSet::EMPTY; 16];
        self.len = 0;
    }

    /// The plan has a conflict and cannot run.
    pub fn blocked(&self) -> bool {
        self.notes.iter().any(|n| n.weight == Weight::Conflict)
    }

    /// A fingerprint of the plan: the renames and the new text, so a
    /// plan computed again at the start of the run can be compared with
    /// the one shown (SCF-81).
    pub fn fingerprint(&self, text: &[u8]) -> u32 {
        let mut crc = !0u32;
        for r in &self.renames {
            crc = crate::board_flash::crc32_update(crc, &r.old);
            crc = crate::board_flash::crc32_update(crc, b"\0");
            crc = crate::board_flash::crc32_update(crc, &r.new);
            crc = crate::board_flash::crc32_update(crc, b"\0");
        }
        crate::board_flash::crc32_update(crc, &text[..self.len.min(text.len())]) ^ !0
    }

    fn note(&mut self, weight: Weight, kind: NoteKind, id: Option<u8>, path: &[u8], other: &[u8]) {
        let n = Note {
            weight,
            kind,
            id,
            path: Path::from_slice(&path[..path.len().min(PATH_MAX)]).unwrap_or_default(),
            other: Path::from_slice(&other[..other.len().min(PATH_MAX)]).unwrap_or_default(),
        };
        if self.notes.contains(&n) {
            return;
        }
        if self.notes.push(n).is_err() && weight == Weight::Conflict {
            // A conflict always shows: it replaces the last warning.
            if let Some(i) = self.notes.iter().rposition(|m| m.weight == Weight::Warning) {
                self.notes[i] = Note {
                    weight,
                    kind,
                    id,
                    path: Path::new(),
                    other: Path::new(),
                };
            }
        }
    }

    fn conflict(&mut self, kind: NoteKind, id: Option<u8>, path: &[u8]) {
        self.note(Weight::Conflict, kind, id, path, b"");
    }

    fn warn(&mut self, kind: NoteKind, id: Option<u8>, path: &[u8]) {
        self.note(Weight::Warning, kind, id, path, b"");
    }

    /// The new path of `path` after the renames of the plan, including
    /// renamed directories above it.
    pub fn renamed(&self, path: &[u8]) -> Path {
        let mut p = norm(path);
        for r in &self.renames {
            if p == r.old {
                p = r.new.clone();
            } else if p.starts_with(&r.old) && p.get(r.old.len()) == Some(&b'/') {
                let mut q = r.new.clone();
                let _ = q.extend_from_slice(&p[r.old.len()..]);
                p = q;
            }
        }
        p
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
    renames: &'f [Rename],
}

impl<F: Fs> View<'_, F> {
    /// The directory on the card that `dir` names after the renames.
    fn real_dir(&self, dir: &[u8]) -> Path {
        let mut p = norm(dir);
        for r in self.renames.iter().rev() {
            if p == r.new {
                p = r.old.clone();
            } else if p.starts_with(&r.new) && p.get(r.new.len()) == Some(&b'/') {
                let mut q = r.old.clone();
                let _ = q.extend_from_slice(&p[r.new.len()..]);
                p = q;
            }
        }
        p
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
            && let Some(full) = discovery::join(&real, name)
            && let Some(r) = self.renames.iter().find(|r| r.old == full)
        {
            let (_, n) = split_path(&r.new);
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
    let trim = |b: &u8| matches!(b, b' ' | b'-' | b'_');
    let start = rest.iter().position(|b| !trim(b)).unwrap_or(rest.len());
    let end = rest.iter().rposition(|b| !trim(b)).map_or(start, |e| e + 1);
    &rest[start..end]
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
    let (_, ext) = split_ext(name, is_dir);
    let base = bare_base(name, is_dir, wide);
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
        let mut view = View {
            fs: &mut *fs,
            renames: &plan.renames,
        };
        let real = view.real_dir(dir);
        let taken = lookup(&mut view, &real, &cand).is_some()
            && !(cand.eq_ignore_ascii_case(old_name))
            || plan
                .renames
                .iter()
                .any(|r| r.new.eq_ignore_ascii_case(&path));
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
        let mut view = View {
            fs: &mut *fs,
            renames: &plan.renames,
        };
        let real = view.real_dir(dir);
        lookup(&mut view, &real, n).is_some()
    };
    if plan
        .renames
        .push(Rename {
            old: old.clone(),
            new: new.clone(),
        })
        .is_err()
    {
        plan.conflict(NoteKind::TooManyRenames, id, &old);
        return old;
    }
    if ori {
        let mut ori_new = new.clone();
        let _ = ori_new.extend_from_slice(b".ori");
        if plan
            .renames
            .push(Rename {
                old: ori_old,
                new: ori_new,
            })
            .is_err()
        {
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

/// Computes the plan of converting the card configured by `settings`
/// (parsed from `text`) to `input.target`, and writes the new
/// configuration into `out`. `scratch` (at least as large as `out`)
/// holds the parsed new configuration while discovery checks it.
/// Nothing on the card changes (SCF-81).
pub fn plan<F: Fs>(
    fs: &mut F,
    text: &[u8],
    settings: &Settings<'_>,
    input: &Input<'_>,
    out: &mut [u8],
    scratch: &mut [u8],
) -> Plan {
    let mut plan = Plan::new(input.target);
    plan_into(&mut plan, fs, text, settings, input, out, scratch);
    plan
}

/// [`plan`] into `plan`, which it empties first.
pub fn plan_into<F: Fs>(
    plan: &mut Plan,
    fs: &mut F,
    text: &[u8],
    settings: &Settings<'_>,
    input: &Input<'_>,
    out: &mut [u8],
    scratch: &mut [u8],
) {
    plan.reset(input.target);
    if text.len() > out.len() {
        plan.conflict(NoteKind::TextTooLong, None, b"");
        return;
    }
    out[..text.len()].copy_from_slice(text);
    let mut t = Text {
        out,
        len: text.len(),
        overflow: false,
    };
    match input.target {
        CardMode::Native => to_native(fs, settings, input, plan, &mut t),
        CardMode::Compatible => to_compatible(fs, settings, input, plan, &mut t, scratch),
    }
    if t.overflow {
        plan.conflict(NoteKind::TextTooLong, None, b"");
    }
    plan.len = t.len;
}

/// Settings of `text`, parsed in `scratch`.
fn parse_into<'s>(text: &[u8], scratch: &'s mut [u8], board: Board) -> Option<Settings<'s>> {
    let buf = scratch.get_mut(..text.len())?;
    buf.copy_from_slice(text);
    let doc = Document::parse(buf, |_| {});
    Some(Settings::from_toml(&doc, board, |_| {}))
}

fn slot_device(slot: &discovery::Slot) -> Device {
    Device {
        path: norm(&slot.path),
        device_type: Some(slot.device_type),
        block_size: slot.block_size,
    }
}

/// Compatible to native (SCF-82, SCF-83).
fn to_native<F: Fs>(
    fs: &mut F,
    settings: &Settings<'_>,
    input: &Input<'_>,
    plan: &mut Plan,
    t: &mut Text<'_>,
) {
    let hw = input.hw;
    let mut skipped: Vec<Path, 16> = Vec::new();
    let found = {
        let mut view = View {
            fs: &mut *fs,
            renames: &[],
        };
        discovery::discover(&mut view, settings, hw, input.opts, |e| {
            let p = match e {
                Event::IdInUse { path, .. }
                | Event::NetworkUnsupported(path)
                | Event::VhdRejected(path) => path,
                Event::Empty(name) | Event::Compressed(name) => name,
                _ => return,
            };
            let _ = skipped.push(norm(p));
        })
    };
    for p in &skipped {
        plan.warn(NoteKind::Skipped, None, p);
    }

    // Renames and image sources per ID.
    for id in 0..hw.ids {
        let Some(slot) = &found.slots[usize::from(id)] else {
            continue;
        };
        if slot.source == Source::RawFallback {
            continue;
        }
        plan.before[usize::from(id)] = Some(slot_device(slot));
        let table = device_table(id);
        let d = &settings.devices[usize::from(id)];
        let mut after = slot_device(slot);
        match &slot.source {
            Source::Scan => {
                let (dir, name) = split_path(&slot.path);
                let is_dir = lookup(fs, dir, name).is_some_and(|e| e.is_dir);
                let cycle = prefix_cycle(fs, dir, name, hw.wide);
                if cycle.len() > 1 {
                    let mut list: String<1536> = String::new();
                    let _ = list.push('[');
                    for (i, entry) in cycle.iter().enumerate() {
                        let old = discovery::join(dir, entry).unwrap_or_default();
                        let new = rename_native(
                            fs,
                            plan,
                            id,
                            &old,
                            entry,
                            false,
                            slot.device_type,
                            hw.wide,
                        );
                        if i == 0 {
                            after.path = new.clone();
                        }
                        let own = image_name::image_name(entry, hw.wide)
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
                    t.unset(&table, "image");
                    t.set(&table, "images", list.as_bytes());
                } else {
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
                    after.path = new.clone();
                    t.unset(&table, "images");
                    t.set(&table, "image", &quoted(&new));
                }
            }
            Source::Directory(dir) if d.img_dir.is_none() => {
                let (_, name) = split_path(dir);
                let new_name = native_name(name, true, id, slot.device_type, hw.wide);
                let new = add_rename(fs, plan, Some(id), dir, &new_name, true);
                after.path = plan.renamed(&slot.path);
                t.set(&table, "image-dir", &quoted(&new));
            }
            Source::Directory(_) | Source::List(_) => {
                plan.warn(NoteKind::Configured, Some(id), &slot.path);
            }
            Source::RawFallback => {}
        }
        let mut n = String::<16>::new();
        let _ = write!(n, "\"{}\"", type_name(slot.device_type));
        t.set(&table, "type", n.as_bytes());
        let mut n = String::<16>::new();
        let _ = write!(n, "{}", slot.block_size);
        t.set(&table, "block-size", n.as_bytes());
        if d.name_from_image {
            let (_, file) = split_path(&slot.path);
            let ident = identity::identity(d, slot.device_type, d.profile(), input.platform, file);
            t.set(
                &table,
                "vendor",
                &quoted(crate::form::trim_end(&ident.vendor)),
            );
            t.set(
                &table,
                "product",
                &quoted(crate::form::trim_end(&ident.product)),
            );
            t.unset(&table, "name-from-image");
        }
        plan.after[usize::from(id)] = Some(after);
    }

    // [defaults] into every device table (SCF-82), the RAM disk's included.
    let defaults: Vec<(Vec<u8, 32>, Vec<u8, 256>), 34> = table_keys(t.text(), b"defaults")
        .filter_map(|(k, v)| Some((Vec::from_slice(k).ok()?, Vec::from_slice(v).ok()?)))
        .collect();
    if !defaults.is_empty() {
        for id in 0..hw.ids {
            let table = device_table(id);
            let used = plan.after[usize::from(id)].is_some()
                || input.opts.ramdisk == Some(id)
                || has_table(t.text(), table.as_bytes());
            if !used {
                continue;
            }
            for (k, v) in &defaults {
                let key = core::str::from_utf8(k).unwrap_or("");
                if key == "quirks" {
                    let own = table_keys(t.text(), table.as_bytes())
                        .find(|(k, _)| *k == b"quirks")
                        .map(|(_, v)| Vec::<u8, 256>::from_slice(v).unwrap_or_default());
                    let joined = join_arrays(v, own.as_deref());
                    t.set(&table, "quirks", &joined);
                } else if !sets(t.text(), &table, key)
                    && !(key == "image" && sets(t.text(), &table, "images"))
                    && !(key == "images" && sets(t.text(), &table, "image"))
                {
                    t.set(&table, key, v);
                }
            }
        }
    }
    t.len = toml_edit::remove_table(t.out, t.len, "defaults");

    // The quirks the card relied on, by name (SCF-82, SCF-54).
    let q = settings.system.quirk_set;
    plan.quirks = [q; 16];
    t.set(
        "system",
        "quirks",
        quirk_array(q, QuirkSet::EMPTY).as_bytes(),
    );
    t.unset("system", "scan");
    t.unset("system", "dirs");
    t.set("system", "card-mode", b"\"native\"");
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

/// Native to compatible (SCF-88).
fn to_compatible<F: Fs>(
    fs: &mut F,
    settings: &Settings<'_>,
    input: &Input<'_>,
    plan: &mut Plan,
    t: &mut Text<'_>,
    scratch: &mut [u8],
) {
    let hw = input.hw;
    let found = {
        let mut view = View {
            fs: &mut *fs,
            renames: &[],
        };
        discovery::discover(&mut view, settings, hw, input.opts, |_| {})
    };
    let mut kept_dirs = 0u16;
    for id in 0..hw.ids {
        let table = device_table(id);
        let d = &settings.devices[usize::from(id)];
        if d.luns != 0 {
            plan.warn(NoteKind::KeptInConfig, Some(id), b"");
        }
        let Some(slot) = &found.slots[usize::from(id)] else {
            if matches!(
                d.device_type,
                Some(DeviceType::Network | DeviceType::AmigaNetwork | DeviceType::Printer)
            ) {
                plan.warn(NoteKind::KeptInConfig, Some(id), b"");
            }
            continue;
        };
        if slot.source == Source::RawFallback {
            continue;
        }
        plan.before[usize::from(id)] = Some(slot_device(slot));
        let mut after = slot_device(slot);
        let single = d.images.iter().flatten().count() == 1;
        let path = norm(&slot.path);
        let (dir, name) = split_path(&path);
        match &slot.source {
            Source::List(_)
                if single
                    && dir == b"/"
                    && !slot.rom
                    && !slot.path.starts_with(b"RAW:")
                    && prefix(slot.device_type).is_some() =>
            {
                let is_dir = lookup(fs, b"/", name).is_some_and(|e| e.is_dir);
                let Some(new_name) =
                    compatible_name(name, is_dir, id, slot.device_type, slot.block_size, hw.wide)
                else {
                    continue;
                };
                let new = add_rename(fs, plan, Some(id), &path, &new_name, is_dir);
                after.path = new;
                t.unset(&table, "image");
                t.unset(&table, "images");
                t.unset(&table, "type");
                t.unset(&table, "block-size");
            }
            Source::Directory(dir)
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
                let free = {
                    let mut view = View {
                        fs: &mut *fs,
                        renames: &plan.renames,
                    };
                    lookup(&mut view, b"/", &new_name).is_none()
                } && !plan
                    .renames
                    .iter()
                    .any(|r| r.new.eq_ignore_ascii_case(&new));
                if free {
                    let n = add_rename(fs, plan, Some(id), dir, &new_name, true);
                    after.path = plan.renamed(&slot.path);
                    let _ = n;
                    t.unset(&table, "image-dir");
                    if d.device_type.is_some() {
                        t.unset(&table, "type");
                    }
                } else {
                    plan.warn(NoteKind::DirectoryNameTaken, Some(id), dir);
                    kept_dirs |= 1 << id;
                }
            }
            _ => plan.warn(NoteKind::KeptInConfig, Some(id), &slot.path),
        }
        plan.after[usize::from(id)] = Some(after);
    }
    let _ = kept_dirs;
    t.set("system", "card-mode", b"\"compatible\"");

    // Discovery on the renamed card: a file it assigns outside the
    // mapping gets a leading `_` (CFG-076), unless it is kept.
    let intended: [Option<Path>; 16] =
        core::array::from_fn(|i| plan.after[i].as_ref().map(|a| a.path.clone()));
    let mut kept: Vec<Path, 16> = Vec::new();
    for _round in 0..12 {
        if t.overflow {
            return;
        }
        let Some(new) = parse_into(t.text(), scratch, input.board) else {
            t.overflow = true;
            return;
        };
        let found = {
            let mut view = View {
                fs: &mut *fs,
                renames: &plan.renames,
            };
            discovery::discover(&mut view, &new, hw, input.opts, |_| {})
        };
        let mut changed = false;
        for id in 0..hw.ids {
            let Some(slot) = &found.slots[usize::from(id)] else {
                continue;
            };
            let path = norm(&slot.path);
            let want = intended[usize::from(id)].as_ref();
            if want == Some(&path) || slot.source != Source::Scan {
                continue;
            }
            let now = original_path(plan, &path);
            if input
                .keep_names
                .iter()
                .any(|k| norm(k) == now || norm(k) == path)
            {
                if !kept.contains(&path) {
                    let _ = kept.push(path.clone());
                    plan.note(Weight::Warning, NoteKind::KeptName, Some(id), &path, b"");
                }
                continue;
            }
            let (_, name) = split_path(&path);
            let mut hidden = Name::new();
            let _ = hidden.push(b'_');
            let _ = hidden.extend_from_slice(name);
            let is_dir = {
                let mut view = View {
                    fs: &mut *fs,
                    renames: &plan.renames,
                };
                let (dir, n) = split_path(&path);
                lookup(&mut view, dir, n).is_some_and(|e| e.is_dir)
            };
            // The rename applies to the path the card has now.
            let original = now;
            let before = plan.renames.len();
            let to = if let Some(i) = plan.renames.iter().position(|r| r.new == path) {
                // Already renamed by the plan: rename further.
                let old = plan.renames[i].old.clone();
                plan.renames.remove(i);
                let to = add_rename(fs, plan, Some(id), &old, &hidden, is_dir);
                if plan.renames.len() < before {
                    plan.conflict(NoteKind::NotReproduced, Some(id), &path);
                    return;
                }
                to
            } else {
                add_rename(fs, plan, Some(id), &original, &hidden, is_dir)
            };
            if to == path {
                plan.conflict(NoteKind::NotReproduced, Some(id), &path);
                return;
            }
            t.replace_path(&path, &to);
            plan.note(Weight::Warning, NoteKind::Hidden, Some(id), &path, &to);
            changed = true;
            break;
        }
        if !changed {
            for id in 0..hw.ids {
                let got = found.slots[usize::from(id)].as_ref().map(|s| norm(&s.path));
                let want = intended[usize::from(id)].clone();
                let kept_extra = want.is_none() && got.as_ref().is_some_and(|g| kept.contains(g));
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
            break;
        }
    }

    // The quirks that come into effect (SCF-88).
    let Some(new) = parse_into(t.text(), scratch, input.board) else {
        t.overflow = true;
        return;
    };
    let mut coming = QuirkSet::EMPTY;
    for id in 0..usize::from(hw.ids) {
        let q = new.devices[id].quirks.minus(settings.devices[id].quirks);
        plan.quirks[id] = q;
        coming = coming.union(q);
    }
    if input.keep_protocol && !coming.is_empty() {
        let sys = settings.system.quirk_set;
        let removed = ORIGINAL_DEFAULTS.minus(sys).union(coming.minus(sys));
        t.set("system", "quirks", quirk_array(sys, removed).as_bytes());
    }
}

/// The path on the card now of a path after the plan's renames.
fn original_path(plan: &Plan, path: &[u8]) -> Path {
    let mut p = norm(path);
    for r in plan.renames.iter().rev() {
        if p == r.new {
            p = r.old.clone();
        } else if p.starts_with(&r.new) && p.get(r.new.len()) == Some(&b'/') {
            let mut q = r.old.clone();
            let _ = q.extend_from_slice(&p[r.new.len()..]);
            p = q;
        }
    }
    p
}

// ---------------------------------------------------------------------
// The journal (SCF-85).

/// Writes the journal: the target mode, the CRC-32 of the `spork.toml` it
/// replaces (none for a card without one), the CRC-32 of the new one,
/// and the renames in order.
pub fn write_journal(
    out: &mut dyn Write,
    mode: CardMode,
    old_crc: Option<u32>,
    new_crc: u32,
    renames: &[Rename],
) -> fmt::Result {
    out.write_str(
        "# Card conversion in progress (SCF-85); the firmware completes it at start-up.\n",
    )?;
    writeln!(out, "mode = \"{}\"", mode_name(mode))?;
    if let Some(c) = old_crc {
        writeln!(out, "old-crc = 0x{c:08x}")?;
    }
    write!(out, "new-crc = 0x{new_crc:08x}\nrenames = [\n")?;
    for r in renames {
        out.write_str("  [\"")?;
        write_bytes(out, &r.old)?;
        out.write_str("\", \"")?;
        write_bytes(out, &r.new)?;
        out.write_str("\"],\n")?;
    }
    out.write_str("]\n")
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

    /// The renames in order, as (old, new).
    pub fn renames(&self) -> impl Iterator<Item = (&'a [u8], &'a [u8])> + 'a {
        let a = match self.doc.get(&["renames"]).map(|e| e.value) {
            Some(Value::Array(a)) => Some(a),
            _ => None,
        };
        a.into_iter().flat_map(|a| a.iter()).filter_map(|(v, _)| {
            let Value::Array(pair) = v else { return None };
            let mut it = pair.iter();
            match (it.next(), it.next()) {
                (Some((Value::Str(o), _)), Some((Value::Str(n), _))) => Some((o, n)),
                _ => None,
            }
        })
    }

    pub fn count(&self) -> usize {
        self.renames().count()
    }

    pub fn rename(&self, i: usize) -> Option<(&'a [u8], &'a [u8])> {
        self.renames().nth(i)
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
    WriteJournal,
    InstallJournal,
    WriteConfig,
    /// The rename with this index is next.
    Rename(u16),
    RemoveOldConfig,
    InstallConfig,
    RemoveJournal,
    /// Finished: the configuration is applied next (SCF-85 step 6).
    Done,
    /// Undoing: the rename below this index is undone next.
    Undo(u16),
    UndoRemoveConfig,
    UndoRemoveJournal,
    /// Undone after a failure (SCF-87).
    Undone,
    /// The undo failed too; the journal stays (SCF-87, WEB-146).
    Stuck,
}

/// A conversion run, one file operation per [`Runner::step`].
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

impl Runner {
    pub fn new(total: usize) -> Self {
        Runner {
            step: Step::WriteJournal,
            total: total as u16,
            done: 0,
            failure: None,
            undo_failed: false,
        }
    }

    /// The run is over.
    pub fn finished(&self) -> bool {
        matches!(self.step, Step::Done | Step::Undone | Step::Stuck)
    }

    /// Runs the next step: `journal` is the journal text, `config` the new
    /// configuration.
    pub fn step<F: Files>(&mut self, fs: &mut F, journal: &[u8], config: &[u8]) -> Progress {
        let j = Journal::new(journal);
        match self.step {
            Step::WriteJournal => match fs.write(JOURNAL_NEW, journal) {
                Ok(()) => self.go(Step::InstallJournal),
                Err(_) => self.fail_early(),
            },
            Step::InstallJournal => match fs.rename(JOURNAL_NEW, JOURNAL) {
                Ok(()) => self.go(Step::WriteConfig),
                Err(_) => self.fail_early(),
            },
            Step::WriteConfig => match fs.write(CONFIG_NEW, config) {
                Ok(()) => self.go(if self.total == 0 {
                    Step::RemoveOldConfig
                } else {
                    Step::Rename(0)
                }),
                Err(_) => self.fail(0, Failure::Io),
            },
            Step::Rename(i) => {
                let Some((old, new)) = j.and_then(|j| j.rename(usize::from(i))) else {
                    return self.fail(i, Failure::Io);
                };
                match (fs.exists(old), fs.exists(new)) {
                    (Ok(true), Ok(false)) => {}
                    (Ok(true), Ok(true)) => {
                        return match finish_rename(fs, old, new) {
                            Ok(true) => {
                                self.done = i + 1;
                                self.step = if i + 1 >= self.total {
                                    Step::RemoveOldConfig
                                } else {
                                    Step::Rename(i + 1)
                                };
                                Progress::Renamed(i)
                            }
                            Ok(false) => self.fail(i, Failure::BothExist),
                            Err(_) => self.fail(i, Failure::Io),
                        };
                    }
                    (Ok(false), Ok(false)) => return self.fail(i, Failure::NeitherExists),
                    (Ok(false), Ok(true)) => return self.fail(i, Failure::NeitherExists),
                    _ => return self.fail(i, Failure::Io),
                }
                if fs.rename(old, new).is_err() {
                    return self.fail(i, Failure::Io);
                }
                self.done = i + 1;
                self.step = if i + 1 >= self.total {
                    Step::RemoveOldConfig
                } else {
                    Step::Rename(i + 1)
                };
                Progress::Renamed(i)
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
                let Some((old, new)) = j.and_then(|j| j.rename(usize::from(i - 1))) else {
                    return self.stuck();
                };
                if fs.rename(new, old).is_err() {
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

    fn go(&mut self, s: Step) -> Progress {
        self.step = s;
        Progress::Working
    }

    /// A failure before any rename: the journal and `spork.new` go.
    fn fail_early(&mut self) -> Progress {
        self.failure = Some((0, Failure::Io));
        self.step = Step::UndoRemoveConfig;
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
    /// A journal being written was removed with `spork.new`; no rename
    /// had started.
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

/// Completes a journal on the card (SCF-86): runs at every
/// (re)initialization before kiosk restore and image configuration.
/// `buf` holds the journal and, after it, the configuration texts while
/// their CRCs are checked.
pub fn complete<F: Files>(fs: &mut F, buf: &mut [u8]) -> Completion {
    let len = match fs.read(JOURNAL, buf) {
        Ok(Some(n)) => n,
        Ok(None) => {
            if fs.exists(JOURNAL_NEW).unwrap_or(false) {
                let _ = fs.remove(JOURNAL_NEW);
                let _ = fs.remove(CONFIG_NEW);
                return Completion::Discarded;
            }
            return Completion::None;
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
    // The journal's own installation may have been interrupted.
    if fs.exists(JOURNAL_NEW).unwrap_or(false) {
        let r = if fs.same_file(JOURNAL_NEW, JOURNAL).unwrap_or(false) {
            fs.unlink(JOURNAL_NEW)
        } else {
            fs.remove(JOURNAL_NEW)
        };
        if r.is_err() {
            return Completion::Failed {
                index: 0,
                why: Failure::Io,
            };
        }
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
        for (old, new) in j.renames().collect::<Vec<_, MAX_RENAMES>>().iter().rev() {
            let (o, n) = (fs.exists(old), fs.exists(new));
            // An interrupted rename keeps its old name.
            if let (Ok(true), Ok(true)) = (o, n)
                && fs.same_file(old, new).unwrap_or(false)
                && fs.unlink(new).is_err()
            {
                return Completion::Failed {
                    index: 0,
                    why: Failure::Io,
                };
            }
            if let (Ok(false), Ok(true)) = (o, n)
                && fs.rename(new, old).is_err()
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
    for (i, (old, new)) in j.renames().enumerate() {
        match (fs.exists(old), fs.exists(new)) {
            (Ok(true), Ok(false)) => {
                if fs.rename(old, new).is_err() {
                    return Completion::Failed {
                        index: i as u16,
                        why: Failure::Io,
                    };
                }
            }
            (Ok(false), Ok(true)) => done += 1,
            (Ok(true), Ok(true)) => match finish_rename(fs, old, new) {
                Ok(true) => {}
                Ok(false) => {
                    return Completion::Failed {
                        index: i as u16,
                        why: Failure::BothExist,
                    };
                }
                Err(_) => {
                    return Completion::Failed {
                        index: i as u16,
                        why: Failure::Io,
                    };
                }
            },
            (Ok(false), Ok(false)) => {
                return Completion::Failed {
                    index: i as u16,
                    why: Failure::NeitherExists,
                };
            }
            _ => {
                return Completion::Failed {
                    index: i as u16,
                    why: Failure::Io,
                };
            }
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

/// The journal text for `plan` and its new configuration `config`, with
/// the CRC of the configuration it replaces.
pub fn journal_text<const N: usize>(
    plan: &Plan,
    config: &[u8],
    old_config: Option<&[u8]>,
) -> Option<String<N>> {
    let mut s = String::new();
    write_journal(
        &mut s,
        plan.target,
        old_config.map(crc32),
        crc32(config),
        &plan.renames,
    )
    .ok()?;
    Some(s)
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
pub fn describe(out: &mut dyn Write, n: &Note) -> fmt::Result {
    out.write_str(match n.weight {
        Weight::Warning => "warning: ",
        Weight::Conflict => "conflict: ",
    })?;
    if let Some(id) = n.id {
        write!(out, "ID {id}: ")?;
    }
    let p = Shown(&n.path);
    let o = Shown(&n.other);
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
            "more than {MAX_RENAMES} renames; convert after moving images into image directories"
        ),
        NoteKind::TextTooLong => out.write_str("the new spork.toml does not fit in 16 KiB"),
    }
}

/// Writes the plan for the console (SCF-90): each rename, the devices
/// after the conversion, the warnings and the conflicts.
pub fn write_plan(out: &mut dyn Write, plan: &Plan) -> fmt::Result {
    write!(
        out,
        "Conversion to {} mode: {} renames\r\n",
        mode_name(plan.target),
        plan.renames.len()
    )?;
    for r in &plan.renames {
        write!(out, "  {} -> {}\r\n", Shown(&r.old), Shown(&r.new))?;
    }
    for (id, d) in plan.after.iter().enumerate() {
        if let Some(d) = d {
            write!(
                out,
                "  ID {id}: {} {}, {}-byte blocks\r\n",
                d.device_type.map_or("fixed", type_name),
                Shown(&d.path),
                d.block_size
            )?;
        }
    }
    for n in &plan.notes {
        out.write_str("  ")?;
        describe(out, n)?;
        out.write_str("\r\n")?;
    }
    Ok(())
}
