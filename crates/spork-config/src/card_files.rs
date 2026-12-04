//! Files on the card as the Images sub-tab shows and changes them
//! (WEB-164 to WEB-171): the files the sub-tab protects, name checks,
//! the mapping column (which ID and LUN uses a file), the plan of a
//! journaled rename that updates the card configuration, and the JSON of
//! a conversion plan (WEB-145).

use core::fmt::{self, Write};

use crate::discovery::{Path, Slot, Source};
use crate::form::json_bytes;
use crate::mode_convert::{self, NoteKind, Plan, Weight};
use crate::settings::{CardMode, Settings};

/// Files the Images sub-tab downloads and never renames, replaces or
/// deletes (WEB-169), in the SD root.
pub const PROTECTED: [&[u8]; 7] = [
    b"spork.toml",
    b"spork.new",
    b"bluescsi.ini",
    b"bluescsi_timings.ini",
    b"spork-convert.toml",
    b"spork-convert.new",
    b"log.txt",
];

/// Entries per page of a listing (WEB-160, WEB-164).
pub const PAGE: usize = 128;

/// `path` without its leading and trailing `/`.
pub fn trim(path: &[u8]) -> &[u8] {
    let s = path.iter().position(|&b| b != b'/').unwrap_or(path.len());
    let e = path.iter().rposition(|&b| b != b'/').map_or(s, |e| e + 1);
    &path[s..e]
}

/// The file is one of the card configuration's files (WEB-169).
pub fn protected(path: &[u8]) -> bool {
    let p = trim(path);
    PROTECTED.iter().any(|f| f.eq_ignore_ascii_case(p))
}

/// Why a name cannot be a file or folder name (WEB-170, WEB-171): the
/// rules of FAT long names and exFAT.
pub fn name_problem(name: &[u8]) -> Option<&'static str> {
    if name.is_empty() || name == b"." || name == b".." {
        return Some("a name is needed");
    }
    if name.len() > 255 {
        return Some("names have at most 255 characters");
    }
    if name
        .iter()
        .any(|&b| b < 0x20 || b"\"*/:<>?\\|".contains(&b))
    {
        return Some("names cannot hold control characters or \" * / : < > ? \\ |");
    }
    if matches!(name.last(), Some(b' ' | b'.')) {
        return Some("names cannot end in a space or a period");
    }
    None
}

/// The largest file the volume holds: 4 GiB − 1 byte on FAT (WEB-170).
pub fn max_file(exfat: bool) -> u64 {
    if exfat { u64::MAX } else { u32::MAX as u64 }
}

fn same(a: &[u8], b: &[u8]) -> bool {
    trim(a).eq_ignore_ascii_case(trim(b))
}

/// `path` is `dir` or lies below it.
fn within(path: &[u8], dir: &[u8]) -> bool {
    let (p, d) = (trim(path), trim(dir));
    d.is_empty()
        || p.eq_ignore_ascii_case(d)
        || (p.len() > d.len() && p[..d.len()].eq_ignore_ascii_case(d) && p[d.len()] == b'/')
}

/// What each ID has open now: its slot and whether a target serves it.
pub struct Open<'a> {
    pub slots: &'a [Option<Slot>],
    /// A bit per ID whose target answers.
    pub answers: u16,
}

impl Open<'_> {
    /// The ID whose target has `path` open, or a file below it when
    /// `path` is a folder (WEB-168).
    pub fn holder(&self, path: &[u8]) -> Option<u8> {
        self.slots.iter().enumerate().find_map(|(id, s)| {
            let s = s.as_ref()?;
            (self.answers & 1 << id != 0 && (within(&s.path, path) || same(&s.path, path)))
                .then_some(id as u8)
        })
    }
}

/// Writes the uses of `path` (WEB-165) as JSON strings separated by
/// commas: `"ID 3 · image"`, `"ID 4 · list, 2 of 3"`, `"ID 5 · image
/// directory"`, `"ID 1 · by its name"`, `"ID 3 LUN 1 · not served"`, each
/// with `" · open"` when a target has it open. `luns` lists the image of
/// each configured LUN table as (ID, LUN, path).
pub fn write_uses(
    out: &mut dyn Write,
    path: &[u8],
    settings: &Settings<'_>,
    open: &Open<'_>,
    luns: &[(u8, u8, &[u8])],
) -> fmt::Result {
    let mut first = true;
    let mut item = |out: &mut dyn Write, args: fmt::Arguments<'_>, is_open: bool| {
        let mut s = heapless::String::<64>::new();
        let _ = s.write_fmt(args);
        if is_open {
            let _ = s.push_str(" · open");
        }
        if !first {
            out.write_char(',')?;
        }
        first = false;
        json_bytes(out, s.as_bytes())
    };
    let native = settings.system.card_mode.is_native();
    for (id, d) in settings.devices.iter().enumerate() {
        let slot = open.slots.get(id).and_then(Option::as_ref);
        let is_open = slot.is_some_and(|s| same(&s.path, path)) && open.answers & 1 << id != 0;
        let count = d.images.iter().flatten().count();
        if let Some(dir) = d.img_dir.filter(|dir| same(dir, path)) {
            let _ = dir;
            item(out, format_args!("ID {id} · image directory"), false)?;
            continue;
        }
        if let Some(i) = d.images.iter().flatten().position(|p| same(p, path)) {
            if count == 1 {
                item(out, format_args!("ID {id} · image"), is_open)?;
            } else {
                item(
                    out,
                    format_args!("ID {id} · list, {} of {count}", i + 1),
                    is_open,
                )?;
            }
            continue;
        }
        if let Some(s) = slot
            && !native
            && open.answers & 1 << id != 0
        {
            match &s.source {
                Source::Scan if same(&s.path, path) => {
                    item(out, format_args!("ID {id} · by its name"), true)?;
                }
                Source::Directory(dir) if d.img_dir.is_none() && same(dir, path) => {
                    item(
                        out,
                        format_args!("ID {id} · image directory, by its name"),
                        false,
                    )?;
                }
                _ => {}
            }
        }
    }
    for &(id, lun, p) in luns {
        if same(p, path) {
            item(out, format_args!("ID {id} LUN {lun} · not served"), false)?;
        }
    }
    Ok(())
}

/// The image of each LUN 1 to 7 table of `text` as (ID, LUN, path), for
/// [`write_uses`] (SCF-70).
pub fn lun_images<'t>(text: &'t [u8], out: &mut heapless::Vec<(u8, u8, &'t [u8]), 16>) {
    let mut table: Option<(u8, u8)> = None;
    for line in text.split(|&b| b == b'\n') {
        let t = line.trim_ascii();
        if t.first() == Some(&b'[') {
            let inner = t[1..]
                .split(|&b| b == b']')
                .next()
                .unwrap_or(b"")
                .trim_ascii();
            let mut segs = inner.split(|&b| b == b'.');
            table = match (segs.next(), segs.next(), segs.next(), segs.next()) {
                (Some(b"device"), Some(id), Some(b"lun"), Some(lun)) => {
                    match (crate::ini::parse_int(id), crate::ini::parse_int(lun)) {
                        (Some(id @ 0..=15), Some(lun @ 1..=7)) => Some((id as u8, lun as u8)),
                        _ => None,
                    }
                }
                _ => None,
            };
            continue;
        }
        let Some((id, lun)) = table else { continue };
        let Some(eq) = t.iter().position(|&b| b == b'=') else {
            continue;
        };
        if matches!(t[..eq].trim_ascii(), b"image" | b"image-dir") {
            let v = t[eq + 1..].trim_ascii();
            if let Some(v) = v
                .strip_prefix(b"\"")
                .and_then(|v| v.split(|&b| b == b'"').next())
            {
                let _ = out.push((id, lun, v));
            }
        }
    }
}

/// A rename the card configuration follows (WEB-171): one journaled run
/// with one rename, in the mode the card is in, with each quoted
/// reference to `old` in `text` replaced. The new text goes to `out`.
pub fn rename_plan(
    mode: CardMode,
    text: &[u8],
    old: &[u8],
    new: &[u8],
    out: &mut [u8],
) -> Option<Plan> {
    let mut plan = Plan {
        target: mode,
        renames: heapless::Vec::new(),
        notes: heapless::Vec::new(),
        before: Default::default(),
        after: Default::default(),
        quirks: [crate::quirks::QuirkSet::EMPTY; 16],
        len: 0,
    };
    let old = mode_convert::rooted(old);
    let new = mode_convert::rooted(new);
    plan.renames
        .push(mode_convert::Rename {
            old: old.clone(),
            new: new.clone(),
        })
        .ok()?;
    plan.len = mode_convert::replace_paths(text, &old, &new, out)?;
    Some(plan)
}

/// Writes the plan as the conversion dialog shows it (WEB-145):
/// `{"to","blocked","fingerprint","renames":[[old,new],…],
/// "devices":[{"id","before","after"}],"notes":[{"w","kind","id","path",
/// "other","text"}],"quirks":[[id,[names]],…],"config":"…"}`.
///
/// `text` is the new configuration; it goes into `"config"` with
/// `with_config`, else `"config"` is `null` (a mailbox too small for it).
pub fn plan_json(
    out: &mut dyn Write,
    plan: &Plan,
    config: &[u8],
    with_config: bool,
) -> fmt::Result {
    write!(
        out,
        "{{\"to\":\"{}\",\"blocked\":{},\"fingerprint\":{},\"renames\":[",
        plan.target.toml_name(),
        plan.blocked(),
        plan.fingerprint(config)
    )?;
    for (i, r) in plan.renames.iter().enumerate() {
        out.write_str(if i == 0 { "[" } else { ",[" })?;
        json_bytes(out, &r.old)?;
        out.write_char(',')?;
        json_bytes(out, &r.new)?;
        out.write_char(']')?;
    }
    out.write_str("],\"devices\":[")?;
    let mut first = true;
    for id in 0..16 {
        let (b, a) = (&plan.before[id], &plan.after[id]);
        if b.is_none() && a.is_none() {
            continue;
        }
        if !first {
            out.write_char(',')?;
        }
        first = false;
        write!(out, "{{\"id\":{id}")?;
        for (key, d) in [("before", b), ("after", a)] {
            write!(out, ",\"{key}\":")?;
            match d {
                Some(d) => {
                    out.write_str("{\"path\":")?;
                    json_bytes(out, &d.path)?;
                    write!(
                        out,
                        ",\"type\":\"{}\",\"bs\":{}}}",
                        d.device_type.map_or("fixed", mode_convert::type_name),
                        d.block_size
                    )?;
                }
                None => out.write_str("null")?,
            }
        }
        out.write_char('}')?;
    }
    out.write_str("],\"notes\":[")?;
    for (i, n) in plan.notes.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(
            out,
            "{{\"w\":\"{}\",\"kind\":\"{}\",\"id\":",
            match n.weight {
                Weight::Warning => "warning",
                Weight::Conflict => "conflict",
            },
            kind_name(n.kind)
        )?;
        match n.id {
            Some(id) => write!(out, "{id}")?,
            None => out.write_str("null")?,
        }
        out.write_str(",\"path\":")?;
        json_bytes(out, &n.path)?;
        out.write_str(",\"other\":")?;
        json_bytes(out, &n.other)?;
        out.write_str(",\"text\":")?;
        let mut t = heapless::String::<512>::new();
        let _ = mode_convert::describe(&mut t, n);
        json_bytes(out, t.as_bytes())?;
        out.write_char('}')?;
    }
    out.write_str("],\"quirks\":[")?;
    let mut first = true;
    for (id, q) in plan.quirks.iter().enumerate() {
        if q.is_empty() || (plan.target == CardMode::Native && id > 0) {
            continue;
        }
        if !first {
            out.write_char(',')?;
        }
        first = false;
        write!(out, "[{id},")?;
        let names = mode_convert::quirk_array(*q, crate::quirks::QuirkSet::EMPTY);
        out.write_str(&names)?;
        out.write_char(']')?;
    }
    out.write_str("],\"config\":")?;
    if with_config {
        json_bytes(out, &config[..plan.len.min(config.len())])?;
    } else {
        out.write_str("null")?;
    }
    out.write_char('}')
}

fn kind_name(k: NoteKind) -> &'static str {
    match k {
        NoteKind::Skipped => "skipped",
        NoteKind::NamedByCue => "cue",
        NoteKind::Configured => "configured",
        NoteKind::KeptInConfig => "kept-in-config",
        NoteKind::Hidden => "hidden",
        NoteKind::KeptName => "kept-name",
        NoteKind::DirectoryNameTaken => "directory-name-taken",
        NoteKind::NameTooLong => "name-too-long",
        NoteKind::BadCharacter => "bad-character",
        NoteKind::NotReproduced => "not-reproduced",
        NoteKind::TooManyRenames => "too-many-renames",
        NoteKind::TextTooLong => "text-too-long",
    }
}

/// A path for the JSON of a listing.
pub fn joined(dir: &[u8], name: &[u8]) -> Path {
    let mut p = Path::new();
    let d = trim(dir);
    let _ = p.push(b'/');
    if !d.is_empty() {
        let _ = p.extend_from_slice(d);
        let _ = p.push(b'/');
    }
    let _ = p.extend_from_slice(&name[..name.len().min(crate::discovery::PATH_MAX - p.len())]);
    p
}
