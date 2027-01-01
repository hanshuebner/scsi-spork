//! The configuration forms of the web interface on the firmware's side
//! (WEB-101, WEB-115, WEB-126 to WEB-128a, WEB-151): key-level edit
//! operations on a working copy, messages written for the person editing,
//! and the board configuration's check and model as JSON.
//!
//! A request carries its operations, one per line, an empty line and
//! then the working copy's text:
//!
//! ```text
//! set <table> <key> <TOML value>
//! unset <table> <key>
//! drop <table>
//! ```

use core::fmt::{self, Write};

use crate::board::{self, BoardConfig, CardLines, Hw, Key, Toml, Val};
use crate::schema::{self, Check, Ty};
use crate::settings::Diagnostic;
use crate::toml::{self, Bytes, Document};
use crate::toml_edit;

/// Writes literal pieces and `{value}`s one after the other. The pieces
/// are plain string constants, which the firmware keeps in flash, where
/// the argument tables of `write!` would take RAM (`memory/rp2350.x`).
/// A string literal kept in flash on the firmware: a named static the
/// linker script places in `.flash_text` (`memory/rp2350.x`), where
/// anonymous constants would be copied to RAM.
#[macro_export]
macro_rules! flash {
    ($l:literal) => {{
        const L: &str = $l;
        #[cfg_attr(target_os = "none", unsafe(link_section = ".rodata.flash.text"))]
        static S: [u8; L.len()] = {
            let b = L.as_bytes();
            let mut a = [0u8; L.len()];
            let mut i = 0;
            while i < b.len() {
                a[i] = b[i];
                i += 1;
            }
            a
        };
        // SAFETY: the bytes are those of a string literal.
        unsafe { ::core::str::from_utf8_unchecked(&S) }
    }};
}

#[macro_export]
macro_rules! pieces {
    ($w:expr, $($p:tt),+ $(,)?) => {{
        let w: &mut dyn ::core::fmt::Write = $w;
        let r: ::core::fmt::Result = (|| {
            $( $crate::pieces!(@ w, $p); )+
            Ok(())
        })();
        r
    }};
    (@ $w:ident, $l:literal) => { ::core::fmt::Write::write_str($w, $crate::flash!($l))? };
    (@ $w:ident, $e:tt) => { ::core::write!($w, "{}", $e)? };
}

// ---------------------------------------------------------------------
// Operations.

/// Why an operation is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpError {
    /// A line that is no operation.
    Unknown,
    /// The text does not fit the buffer.
    TooLong,
}

/// Splits a request into its operations and the text: the position where
/// the text starts.
pub fn text_start(req: &[u8]) -> usize {
    let mut p = 0;
    while p < req.len() {
        let end = req[p..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(req.len(), |i| p + i);
        if req[p..end].trim_ascii().is_empty() {
            return (end + 1).min(req.len());
        }
        p = end + 1;
    }
    req.len()
}

fn word(s: &[u8]) -> (&[u8], &[u8]) {
    let s = s.trim_ascii_start();
    match s.iter().position(u8::is_ascii_whitespace) {
        Some(i) => (&s[..i], s[i..].trim_ascii_start()),
        None => (s, b""),
    }
}

/// Applies the operations `ops` to the text `buf[..len]` (WEB-115); the
/// new length.
pub fn apply_ops(ops: &[u8], buf: &mut [u8], len: usize) -> Result<usize, OpError> {
    let mut len = len;
    for line in ops.split(|&b| b == b'\n') {
        let (op, rest) = word(line);
        let (table, rest) = word(rest);
        let table = core::str::from_utf8(table).map_err(|_| OpError::Unknown)?;
        let (key, value) = word(rest);
        let key = core::str::from_utf8(key).map_err(|_| OpError::Unknown)?;
        let value = value.trim_ascii_end();
        len = match op {
            b"" => len,
            b"set" if !key.is_empty() && !value.is_empty() => {
                toml_edit::set(buf, len, table, key, value).map_err(|_| OpError::TooLong)?
            }
            b"unset" if !key.is_empty() => toml_edit::unset(buf, len, table, key),
            b"drop" if !table.is_empty() => toml_edit::remove_table(buf, len, table),
            b"add" if !table.is_empty() && key.is_empty() => {
                toml_edit::add_table(buf, len, table).map_err(|_| OpError::TooLong)?
            }
            _ => return Err(OpError::Unknown),
        };
    }
    Ok(toml_edit::tidy(buf, len))
}

/// The one change that turns `old` into `new`: the byte range of `old`
/// it replaces and the range of `new` that replaces it.
pub fn splice(old: &[u8], new: &[u8]) -> (usize, usize, usize, usize) {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let max = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(max)
        .take_while(|(a, b)| a == b)
        .count();
    (prefix, old.len() - suffix, prefix, new.len() - suffix)
}

// ---------------------------------------------------------------------
// JSON.

/// Writes into a JSON string: quotes, backslashes and control characters
/// escaped.
pub struct JsonStr<'w>(pub &'w mut dyn Write);

impl Write for JsonStr<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            match c {
                '"' => self.0.write_str(crate::flash!("\\\""))?,
                '\\' => self.0.write_str(crate::flash!("\\\\"))?,
                '\n' => self.0.write_str(crate::flash!("\\n"))?,
                c if (c as u32) < 0x20 || c == '\u{7f}' => write!(self.0, "\\u{:04x}", c as u32)?,
                c => self.0.write_char(c)?,
            }
        }
        Ok(())
    }
}

/// `bytes` as a JSON string; invalid UTF-8 as `?`.
pub fn json_bytes(out: &mut dyn Write, bytes: &[u8]) -> fmt::Result {
    out.write_char('"')?;
    for chunk in bytes.utf8_chunks() {
        JsonStr(out).write_str(chunk.valid())?;
        if !chunk.invalid().is_empty() {
            out.write_char('?')?;
        }
    }
    out.write_char('"')
}

// ---------------------------------------------------------------------
// Where a message points to.

/// The place of a line in the original text: the table it is in, the key
/// and value on it, and their columns.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place<'t> {
    pub table: &'t [u8],
    pub key: &'t [u8],
    pub value: &'t [u8],
    pub key_col: u32,
    pub value_col: u32,
}

/// The table, key and value of line `line` (1-based) of `text`.
pub fn place(text: &[u8], line: u32) -> Place<'_> {
    let mut table: &[u8] = b"";
    for (i, l) in text.split(|&b| b == b'\n').enumerate() {
        let l = l.strip_suffix(b"\r").unwrap_or(l);
        let t = l.trim_ascii_start();
        let indent = l.len() - t.len();
        if t.first() == Some(&b'[') {
            let inner = t.trim_start_matches(b'[');
            if let Some(end) = inner.iter().position(|&b| b == b']') {
                table = inner[..end].trim_ascii();
            }
        }
        if i + 1 != line as usize {
            continue;
        }
        let mut p = Place {
            table,
            key_col: indent as u32 + 1,
            ..Place::default()
        };
        if let Some(eq) = t.iter().position(|&b| b == b'=')
            && t.first() != Some(&b'[')
        {
            p.key = t[..eq].trim_ascii();
            let v = &t[eq + 1..];
            let vt = v.trim_ascii_start();
            p.value_col = (indent + eq + 1 + v.len() - vt.len()) as u32 + 1;
            p.value = value_part(vt);
        }
        return p;
    }
    Place {
        table,
        ..Place::default()
    }
}

/// The value at the start of `v`, without a comment behind it.
fn value_part(v: &[u8]) -> &[u8] {
    let mut quote = None;
    let mut i = 0;
    while i < v.len() {
        match (quote, v[i]) {
            (Some(b'"'), b'\\') => i += 1,
            (Some(q), b) if b == q => quote = None,
            (None, b'"' | b'\'') => quote = Some(v[i]),
            (None, b'#') => break,
            _ => {}
        }
        i += 1;
    }
    v[..i.min(v.len())].trim_ascii_end()
}

trait TrimStart {
    fn trim_start_matches(&self, b: u8) -> &[u8];
}

impl TrimStart for [u8] {
    fn trim_start_matches(&self, b: u8) -> &[u8] {
        let n = self.iter().take_while(|&&c| c == b).count();
        &self[n..]
    }
}

/// `b` without trailing spaces and NULs.
pub fn trim_end(b: &[u8]) -> &[u8] {
    let n = b
        .iter()
        .rposition(|&c| c != b' ' && c != 0)
        .map_or(0, |i| i + 1);
    &b[..n]
}

/// The line of the first `key` in `[table]` of `text`.
pub fn find_line(text: &[u8], table: &[u8], key: &[u8]) -> Option<u32> {
    let mut current: &[u8] = b"";
    for (i, l) in text.split(|&b| b == b'\n').enumerate() {
        let t = l.trim_ascii();
        if t.first() == Some(&b'[') {
            let inner = t.trim_start_matches(b'[');
            current = inner
                .iter()
                .position(|&b| b == b']')
                .map_or(inner, |e| inner[..e].trim_ascii());
            continue;
        }
        if current == table
            && let Some(eq) = t.iter().position(|&b| b == b'=')
            && t[..eq].trim_ascii() == key
        {
            return Some(i as u32 + 1);
        }
    }
    None
}

// ---------------------------------------------------------------------
// Messages (WEB-126 to WEB-128a).

/// How bad a message is (WEB-126).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// The firmware ignores the value.
    Error,
    /// The value is used with the stated effect.
    Warning,
}

/// A message about the working copy: its place and its text.
#[derive(Clone, Copy, Debug)]
pub struct Message<'a> {
    pub severity: Severity,
    pub line: u32,
    pub col: u32,
    pub diag: Problem<'a>,
}

/// What a message says.
#[derive(Clone, Copy, Debug)]
pub enum Problem<'a> {
    /// A parser or settings diagnostic.
    Diag(Diagnostic<'a>),
    /// The RAM disk and WiFi share the RP2040's RAM (BCF-49); the key
    /// that is refused.
    SharedRam(Key),
    /// The RAM disk is larger than its buffer (BCF-41): the size used.
    RamDiskClamped(u32),
    /// The RAM disk and the passthrough have one ID (BCF-46).
    RamDiskPassthroughId(u8),
    /// One image file at two IDs (WEB-126): the path and the other ID.
    SameImage(&'a [u8], u8),
    /// An image for the RAM disk's ID (BCF-33).
    RamDiskImage(u8),
    /// A device at the initiator's own ID in initiator mode (WEB-126).
    InitiatorId(u8),
    /// An image path, list entry or directory that is not on the card
    /// (WEB-126).
    Missing(&'a [u8]),
}

impl Severity {
    fn of(d: &Diagnostic<'_>) -> Severity {
        use Diagnostic::*;
        match d {
            Syntax(_)
            | BadValue { .. }
            | UnknownName { .. }
            | UnknownSystemPreset(_)
            | UnknownDevicePreset { .. }
            | InvalidWifiMac(_)
            | IncompleteStaticAddress => Severity::Error,
            _ => Severity::Warning,
        }
    }
}

/// Facts the messages need.
#[derive(Clone, Copy)]
pub struct Ctx<'t> {
    /// The original text of the working copy.
    pub text: &'t [u8],
    /// The board configuration's text (keys named `table.key`).
    pub board: bool,
    /// SCSI IDs of the board.
    pub ids: u8,
}

/// A table and key as `[table] key`.
struct At<'a>(&'a [u8], &'a [u8]);

impl fmt::Display for At<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.0.is_empty() {
            pieces!(f, "[", { Bytes(self.0) }, "] ")?;
        }
        pieces!(f, { Bytes(self.1) })
    }
}

/// A key as the subject of a sentence: its words without the dashes
/// (`block-size` reads "block size").
struct Subject(&'static str);

impl fmt::Display for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, w) in self.0.split('-').enumerate() {
            if i > 0 {
                f.write_char(' ')?;
            }
            f.write_str(w)?;
        }
        Ok(())
    }
}

/// The schema field of a key at a place.
fn field_at(ctx: &Ctx<'_>, table: &[u8], key: &str) -> Option<&'static Check> {
    let (table, key) = match key.split_once('.') {
        Some((t, k)) if ctx.board => (t.as_bytes(), k),
        _ => (table, key),
    };
    let t = if table == b"defaults" || table.starts_with(b"device.") {
        "device"
    } else {
        core::str::from_utf8(table).ok()?
    };
    schema::field(t, key, ctx.board)
}

/// Names of a schema list, quoted, joined with commas and "or".
fn names_of(f: &mut dyn Write, list: &str) -> fmt::Result {
    let names = NAME_LISTS
        .iter()
        .find(|(l, _)| *l == list)
        .map_or("", |(_, n)| n);
    let count = names.split(',').count();
    for (i, n) in names.split(',').enumerate() {
        if i > 0 {
            f.write_str(if i + 1 == count { " or " } else { ", " })?;
        }
        f.write_str(crate::flash!("\""))?;
        f.write_str(n)?;
        f.write_str(crate::flash!("\""))?;
    }
    Ok(())
}

/// The names of the schema's lists, comma-separated (one string each, so
/// they stay with the other strings in flash).
static NAME_LISTS: [(&str, &str); 12] = [
    ("card-mode", crate::flash!("compatible,native")),
    (
        "type",
        crate::flash!("fixed,removable,cdrom,floppy,mo,tape,network,zip100,amiga-network,printer"),
    ),
    ("security", crate::flash!("wpa2,wpa2-aes,wpa3,wpa3-wpa2")),
    ("sync", crate::flash!("async,fast-5,fast-10,fast-20")),
    ("handling", crate::flash!("skip,copy,overwrite")),
    ("ext", crate::flash!("plextor-d8")),
    ("ramdisk-type", crate::flash!("fixed,removable")),
    ("reset", crate::flash!("shared,gpio17,off")),
    (
        "speed",
        crate::flash!("Default,TurboMax,A,B,C,AudioSPDIF,AudioI2S,WifiRM2,Base203,Base155,Custom"),
    ),
    (
        "system",
        crate::flash!(
            "mac,mac-plus,mpc3000,mega-ste,x68000,x68000-sasi,next,pc-9801-55,generic,as400"
        ),
    ),
    (
        "device",
        crate::flash!(
            "st32430n,tdc3820,tz30,tzk10,tlz04,tz85,tz86,tz87,sasi,xebec-s1410,xebec-s1420,omti-5000,dtc-510,sa1400,wd1002-shd,acb-4000"
        ),
    ),
    ("", crate::flash!("")),
];

/// What a key expects, after "must be".
fn expect(f: &mut dyn Write, field: &Check, ctx: &Ctx<'_>) -> fmt::Result {
    let unit = field.unit;
    let range = |f: &mut dyn Write| -> fmt::Result {
        if field.min != field.max {
            pieces!(f, " from ", { field.min }, " to ", { field.max })?;
            if !unit.is_empty() && unit != "K" && unit != "M" {
                pieces!(f, " ", { unit })?;
            }
        }
        Ok(())
    };
    match field.ty {
        Ty::Bool => f.write_str(crate::flash!("true or false")),
        Ty::BoolAuto => f.write_str(crate::flash!("true, false or \"auto\"")),
        Ty::Int if ctx.board && field.key == "block-size" => {
            f.write_str(crate::flash!("a power of two from 64 to 8192"))
        }
        Ty::Int => {
            f.write_str(crate::flash!("a whole number"))?;
            range(f)
        }
        Ty::Id => pieces!(f, "a SCSI ID from 0 to ", { ctx.ids.saturating_sub(1) }),
        // PLT-197a: the time zone names its format.
        Ty::Str if ctx.board && field.key == "timezone" => f.write_str(crate::flash!(
            "a POSIX time zone in quotes, at most 64 characters, like \"CET-1CEST,M3.5.0,M10.5.0/3\""
        )),
        Ty::Str => pieces!(f, "text in quotes, at most ", { field.max }, " characters"),
        Ty::Host => f.write_str(crate::flash!("1 to 32 letters, digits or -, in quotes")),
        Ty::Name => {
            f.write_str(crate::flash!("one of "))?;
            names_of(f, field.list)
        }
        Ty::Dur => {
            pieces!(
                f,
                "a number of ",
                { unit },
                ", or text with a unit like \"400us\", \"1ms\" or \"2s\""
            )?;
            if field.auto {
                f.write_str(crate::flash!(", or \"auto\""))?;
            }
            range(f)
        }
        Ty::Size => {
            f.write_str(crate::flash!(
                "a size in bytes, or text like \"64K\" or \"650M\""
            ))?;
            if field.min != field.max && unit == "bytes" {
                range(f)?;
            }
            Ok(())
        }
        Ty::Sync => {
            f.write_str(crate::flash!("a rate in MB/s from 0 to 255, or "))?;
            names_of(f, "sync")
        }
        Ty::Nums => pieces!(
            f,
            "a list of numbers from ",
            { field.min },
            " to ",
            { field.max },
            ", like [",
            { field.min },
            "]"
        ),
        Ty::Paths => f.write_str(crate::flash!(
            "a list of paths in quotes, at most 10, like [\"HD0.hda\"]"
        )),
        Ty::Path => f.write_str(crate::flash!("a path in quotes, like \"images/HD0.hda\"")),
        Ty::Hosts => f.write_str(crate::flash!(
            "a list of up to 4 host names or IPv4 addresses, like [\"ntp.example.org\"]"
        )),
        Ty::Quirks => f.write_str(crate::flash!(
            "a list of quirk names, like [\"apple\", \"-apple-cd-audio\"]"
        )),
        Ty::Ip => f.write_str(crate::flash!(
            "an IPv4 address in quotes, like \"10.83.0.1\""
        )),
        Ty::Mac => f.write_str(crate::flash!(
            "a MAC address in quotes, like \"02:12:34:56:78:9a\""
        )),
        Ty::Ext => {
            f.write_str(crate::flash!("a list of names or bit numbers: "))?;
            names_of(f, field.list)
        }
    }
}

/// The allowed value closest to a number that is out of range.
fn closest_number(field: &Check, value: &[u8], ctx: &Ctx<'_>) -> Option<i64> {
    let n = toml::parse_integer(value.trim_ascii()).ok()?;
    let (min, max) = match field.ty {
        Ty::Id => (0, i64::from(ctx.ids) - 1),
        Ty::Int | Ty::Size | Ty::Dur | Ty::Sync if field.min != field.max => (field.min, field.max),
        _ => return None,
    };
    if ctx.board && field.key == "block-size" {
        let mut best = 64i64;
        let mut p = 64i64;
        while p <= 8192 {
            if (p - n).abs() < (best - n).abs() {
                best = p;
            }
            p *= 2;
        }
        return (best != n).then_some(best);
    }
    let c = n.clamp(min, max);
    (c != n).then_some(c)
}

impl<'a> Message<'a> {
    /// The message of a diagnostic, placed in the text of `ctx`.
    pub fn of(d: Diagnostic<'a>, ctx: &Ctx<'_>) -> Message<'a> {
        let (line, col) = match d {
            Diagnostic::Syntax(e) => (e.line, e.col),
            _ => match d.line().or_else(|| line_of(&d, ctx)) {
                Some(line) => {
                    let p = place(ctx.text, line);
                    let col = match d {
                        Diagnostic::BadValue { .. } | Diagnostic::UnknownName { .. } => p.value_col,
                        _ => p.key_col,
                    };
                    (line, col)
                }
                None => (0, 0),
            },
        };
        Message {
            severity: Severity::of(&d),
            line,
            col,
            diag: Problem::Diag(d),
        }
    }

    /// Writes the message for the person editing (WEB-128a).
    pub fn write(&self, f: &mut dyn Write, ctx: &Ctx<'_>) -> fmt::Result {
        let p = place(ctx.text, self.line);
        if self.line > 0 {
            pieces!(f, "line ", { self.line })?;
            if matches!(self.diag, Problem::Diag(Diagnostic::Syntax(_))) {
                pieces!(f, ", column ", { self.col })?;
            }
            f.write_str(crate::flash!(": "))?;
        }
        let d = match self.diag {
            Problem::Diag(d) => d,
            Problem::SharedRam(k) => {
                return f.write_str(match k {
                    Key::RamdiskId => crate::flash!("[ramdisk] id: the RAM disk and WiFi share 64 KiB of RAM on the RP2040; unset wifi.ssid first"),
                    _ => crate::flash!("[wifi] ssid: WiFi and the RAM disk share 64 KiB of RAM on the RP2040; unset ramdisk.id first"),
                });
            }
            Problem::RamDiskClamped(max) => {
                return pieces!(
                    f,
                    "[ramdisk] size = ",
                    { Bytes(p.value) },
                    ": larger than the board's RAM disk buffer; the RAM disk gets ",
                    { max / 1024 },
                    " KiB"
                );
            }
            Problem::RamDiskPassthroughId(id) => {
                return pieces!(
                    f,
                    "[passthrough] id = ",
                    { id },
                    ": the RAM disk has this ID too; the RAM disk keeps it and the whole card is not presented"
                );
            }
            Problem::SameImage(path, other) => {
                return pieces!(
                    f,
                    { At(p.table, p.key) },
                    ": ",
                    { Bytes(path) },
                    " is the image of [device.",
                    { other },
                    "] too; one image file serves one ID"
                );
            }
            Problem::RamDiskImage(id) => {
                return pieces!(
                    f,
                    { At(p.table, p.key) },
                    ": SCSI ID ",
                    { id },
                    " is the RAM disk's (board configuration); this image is skipped"
                );
            }
            Problem::InitiatorId(id) => {
                return pieces!(
                    f,
                    "[device.",
                    { id },
                    "]: in initiator mode the board itself has SCSI ID ",
                    { id },
                    "; this device is not presented"
                );
            }
            Problem::Missing(path) => {
                return pieces!(
                    f,
                    { At(p.table, p.key) },
                    ": ",
                    { Bytes(path) },
                    " is not on the SD card"
                );
            }
        };
        use Diagnostic::*;
        match d {
            Syntax(e) => pieces!(f, {e.kind}),
            UnknownTable { name, closest, .. } => {
                pieces!(f, "[", {Bytes(name)}, "]: unknown table, its keys are ignored")?;
                if let Some(c) = closest {
                    pieces!(f, " (did you mean [", {c}, "]?)")?;
                }
                Ok(())
            }
            UnknownKey { key, closest, .. } => {
                pieces!(f, {At(p.table, key)}, ": unknown key, ignored")?;
                if let Some(c) = closest {
                    pieces!(f, " (did you mean ", {c}, "?)")?;
                }
                Ok(())
            }
            UnknownName {
                key, name, closest, ..
            } => {
                let field = field_at(ctx, p.table, key);
                pieces!(f, {At(p.table, p.key)}, " = ", {Bytes(p.value)}, ": unknown name \"", {Bytes(name)}, "\"")?;
                if let Some(fl) = field.filter(|fl| !fl.list.is_empty()) {
                    pieces!(f, "; ", {Subject(fl.key)}, " must be one of ")?;
                    names_of(f, fl.list)?;
                }
                if let Some(c) = closest {
                    pieces!(f, " (did you mean \"", {c}, "\"?)")?;
                }
                Ok(())
            }
            BadValue { key, .. } => {
                pieces!(f, {At(p.table, p.key)}, " = ", {Bytes(p.value)}, ": ")?;
                match field_at(ctx, p.table, key) {
                    Some(fl) => {
                        pieces!(f, {Subject(fl.key)}, " must be ")?;
                        expect(f, fl, ctx)?;
                        if let Some(c) = closest_number(fl, p.value, ctx) {
                            pieces!(f, " (did you mean ", {c}, "?)")?;
                        }
                        Ok(())
                    }
                    None => f.write_str(crate::flash!("invalid value, ignored")),
                }
            }
            DuplicateKey { key, .. } => pieces!(f, {At(p.table, key.split_once('.').map_or(key, |(_, k)| k).as_bytes())}, ": given again; the first value is used, remove one of them"),
            BusQuirkInDevice { quirk, .. } => pieces!(f, {At(p.table, p.key)}, " = ", {Bytes(p.value)}, ": quirk \"", {quirk}, "\" acts on the bus and is used only in [system] quirks"),
            QuirkConflict { dropped, kept, .. } => pieces!(f, {At(p.table, p.key)}, " = ", {Bytes(p.value)}, ": quirks \"", {dropped}, "\" and \"", {kept}, "\" answer the same question differently; \"", {kept}, "\" is used, remove one of them"),
            NoSuchId { id, .. } => pieces!(f, "[device.", {id}, "]: this board has SCSI IDs 0 to ", {ctx.ids.saturating_sub(1)}, "; the table is ignored"),
            LunNotServed { id, lun, .. } => pieces!(f, "[device.", {id}, ".lun.", {lun}, "]: configured, not served: the board serves ", {crate::settings::LUN_POOL}, " LUN tables"),
            NotInLun { key, .. } => pieces!(f, {At(p.table, key.as_bytes())}, ": acts on the whole target; set it in [device.<id>], it is ignored in a LUN table"),
            NativeIgnored { table, key: [], .. } => pieces!(f, "[", {table}, "]: native card mode has no device defaults; the table is ignored (copy its keys into each device)"),
            NativeIgnored { table, key, .. } => pieces!(f, "[", {table}, "] ", {Bytes(key)}, ": native card mode assigns no image by its name; the key is ignored"),
            NoScaConnector { .. } => f.write_str(crate::flash!("[device.sca]: this board has no SCA connector; the table is kept for a board that has one")),
            NoType { id, .. } => pieces!(f, "[device.", {id}, "]: an image without type is a fixed disk; set type"),
            BoardSetting { table, key, .. } => pieces!(f, "[", {table}, "] ", {Bytes(key)}, ": a board setting, ignored on the card; set it on the Board tab"),
            IncompleteStaticAddress => f.write_str(crate::flash!("[web] wifi-address, wifi-netmask and wifi-gateway: set all three for a static address, or none for DHCP")),
            UnknownSystemPreset(name) => {
                pieces!(f, "[system] system = \"", {Bytes(name)}, "\": unknown system preset; it must be one of ")?;
                names_of(f, "system")
            }
            UnknownDevicePreset { name, .. } => {
                pieces!(f, {At(p.table, b"device")}, " = \"", {Bytes(name)}, "\": unknown device preset; it must be one of ")?;
                names_of(f, "device")
            }
            InvalidWifiMac(_) => pieces!(f, {At(p.table, p.key)}, " = ", {Bytes(p.value)}, ": a MAC address must be 6 hex pairs with colons, like \"02:12:34:56:78:9a\""),
            MacPlusDebugForcedOff => {
                f.write_str(crate::flash!("[system] debug: the mac-plus preset keeps the debug log off"))
            }
            BusWidthClamped { requested, max } => pieces!(f, "[system] max-bus-width = ", {requested}, ": this board's bus is narrower; ", {max}, " is used"),
            d => pieces!(f, {d}),
        }
    }

    /// The table and key a message is about, for placing it next to its
    /// field (WEB-127).
    pub fn key<'t>(&self, ctx: &Ctx<'t>) -> (&'t [u8], &'t [u8]) {
        let p = place(ctx.text, self.line);
        match self.diag {
            Problem::SharedRam(Key::RamdiskId) => (b"ramdisk", b"id"),
            Problem::SharedRam(_) => (b"wifi", b"ssid"),
            Problem::RamDiskClamped(_) => (b"ramdisk", b"size"),
            Problem::RamDiskPassthroughId(_) => (b"passthrough", b"id"),
            Problem::InitiatorId(_) => (p.table, b"type"),
            Problem::Diag(Diagnostic::IncompleteStaticAddress) => (b"web", b"wifi-address"),
            Problem::Diag(Diagnostic::Syntax(_) | Diagnostic::UnknownTable { .. }) => (b"", b""),
            _ => (p.table, p.key),
        }
    }

    /// Writes the message as a JSON object: `sev` (`e`, `w`), `line`,
    /// `col`, `t` table, `k` key and `m` the text.
    pub fn json(&self, out: &mut dyn Write, ctx: &Ctx<'_>) -> fmt::Result {
        let (t, k) = self.key(ctx);
        pieces!(
            out,
            "{\"sev\":\"",
            {
                match self.severity {
                    Severity::Error => 'e',
                    Severity::Warning => 'w',
                }
            },
            "\",\"line\":",
            { self.line },
            ",\"col\":",
            { self.col },
            ",\"t\":"
        )?;
        json_bytes(out, t)?;
        out.write_str(crate::flash!(",\"k\":"))?;
        json_bytes(out, k)?;
        out.write_str(crate::flash!(",\"m\":\""))?;
        self.write(&mut JsonStr(out), ctx)?;
        out.write_str(crate::flash!("\"}"))
    }
}

/// The line of a diagnostic that does not carry one.
fn line_of(d: &Diagnostic<'_>, ctx: &Ctx<'_>) -> Option<u32> {
    match *d {
        Diagnostic::UnknownSystemPreset(_) | Diagnostic::MacPlusDebugForcedOff => {
            find_line(ctx.text, b"system", b"system")
        }
        Diagnostic::UnknownDevicePreset { id, .. } => {
            let mut name = heapless::String::<16>::new();
            let _ = pieces!(&mut name, "device.", { id });
            find_line(ctx.text, name.as_bytes(), b"device")
                .or_else(|| find_line(ctx.text, b"defaults", b"device"))
        }
        Diagnostic::IncompleteStaticAddress => find_line(ctx.text, b"web", b"wifi-address")
            .or_else(|| find_line(ctx.text, b"web", b"wifi-netmask"))
            .or_else(|| find_line(ctx.text, b"web", b"wifi-gateway")),
        Diagnostic::BusWidthClamped { .. } => find_line(ctx.text, b"system", b"max-bus-width"),
        Diagnostic::InvalidWifiMac(_) => find_line(ctx.text, b"wifi", b"mac-address"),
        _ => None,
    }
}

// ---------------------------------------------------------------------
// The card configuration (WEB-126).

/// Checks the card configuration parsed in `doc` (WEB-126): the parser's
/// messages and the conditions across keys: one image at two IDs, an
/// image at the RAM disk's ID (BCF-33), a device at the initiator's ID.
/// `text` is the unparsed text for the messages' places. Returns the
/// settings; each message goes to `each`.
pub fn check_card<'a>(
    doc: &crate::toml::Document<'a>,
    text: &[u8],
    board: crate::settings::Board,
    bcf: &'a BoardConfig,
    hw: Hw,
    mut each: impl FnMut(Message<'a>),
) -> crate::Settings<'a> {
    let ctx = Ctx {
        text,
        board: false,
        ids: board.ids,
    };
    let s = crate::Settings::from_toml_with(doc, board, bcf, hw, |d| {
        if d.is_problem()
            || matches!(
                d,
                Diagnostic::NoType { .. } | Diagnostic::NameBlockSize { .. }
            )
        {
            each(Message::of(d, &ctx));
        }
    });
    let line_of = |id: u8, key: &[u8]| {
        let mut t = heapless::String::<12>::new();
        let _ = pieces!(&mut t, "device.", { id });
        find_line(text, t.as_bytes(), key)
    };
    let image_line = |id: u8| line_of(id, b"image").or_else(|| line_of(id, b"images"));
    for id in 0..board.ids {
        let d = &s.devices[usize::from(id)];
        let Some(first) = d.images[0] else { continue };
        let Some(line) = image_line(id) else { continue };
        // The image switch gives an ID two images (DSK-120).
        let switched = s.switch_pair(id).map(|p| p[1]);
        let used = |path: &[u8]| {
            (0..id).find(|&o| {
                s.devices[usize::from(o)].images[0] == Some(path)
                    || s.switch_pair(o).is_some_and(|p| p[1] == path)
            })
        };
        for (path, line) in [
            (Some(first), Some(line)),
            (switched, line_of(id, b"switch-image")),
        ] {
            if let (Some(path), Some(line)) = (path, line)
                && let Some(other) = used(path)
            {
                each(Message {
                    severity: Severity::Warning,
                    line,
                    col: 1,
                    diag: Problem::SameImage(path, other),
                });
            }
        }
        if bcf.ramdisk(hw).is_some_and(|r| r.id == id) {
            each(Message {
                severity: Severity::Warning,
                line,
                col: 1,
                diag: Problem::RamDiskImage(id),
            });
        }
    }
    let ini = s.system.initiator;
    if ini.mode
        && let Some(line) = line_of(ini.id, b"type").or_else(|| image_line(ini.id))
    {
        each(Message {
            severity: Severity::Warning,
            line,
            col: 1,
            diag: Problem::InitiatorId(ini.id),
        });
    }
    s
}

// ---------------------------------------------------------------------
// The board configuration (WEB-150 to WEB-153).

/// The value a secret shows in the page's working copy while it equals
/// the stored one (WEB-120).
pub const HIDDEN: &[u8] = b"\"********\"";

/// Hides the secrets of the text `buf[..len]` (WEB-111, WEB-120): every
/// password with a value becomes [`HIDDEN`], so no secret leaves the
/// board. With `reveal`, a [`HIDDEN`] value becomes the one stored in
/// `stored` again, or the key is removed when none is stored. The new
/// length.
pub fn hide_secrets(
    buf: &mut [u8],
    len: usize,
    stored: &BoardConfig,
    reveal: bool,
) -> Result<usize, OpError> {
    let mut len = len;
    for k in Key::ALL.into_iter().filter(|k| k.def().secret) {
        let d = k.def();
        let Some(line) = find_line(&buf[..len], d.table.as_bytes(), d.key.as_bytes()) else {
            continue;
        };
        let current = place(&buf[..len], line).value;
        let empty = matches!(current, b"\"\"" | b"''" | b"");
        len = match (reveal, stored.get(k)) {
            (false, _) if !empty && current != HIDDEN => {
                toml_edit::set(buf, len, d.table, d.key, HIDDEN).map_err(|_| OpError::TooLong)?
            }
            (true, Some(Val::Str(s))) if current == HIDDEN && !s.is_empty() => {
                let text = board::value_text::<160>(k, Val::Str(s));
                toml_edit::set(buf, len, d.table, d.key, text.as_bytes())
                    .map_err(|_| OpError::TooLong)?
            }
            (true, _) if current == HIDDEN => toml_edit::unset(buf, len, d.table, d.key),
            _ => len,
        };
    }
    Ok(len)
}

/// The secrets of `spork.toml` (WEB-111).
pub const CARD_SECRETS: [(&str, &str); 1] = [("wifi", "password")];

/// Hides the passwords of the card configuration text `buf[..len]`
/// (WEB-111): each one with a value becomes [`HIDDEN`]. With `reveal`
/// set to the text of the file on the card, a [`HIDDEN`] value becomes
/// that file's value again, or the key is removed when the file has
/// none. The new length.
pub fn hide_card_secrets(
    buf: &mut [u8],
    len: usize,
    reveal: Option<&[u8]>,
) -> Result<usize, OpError> {
    let mut len = len;
    for (table, key) in CARD_SECRETS {
        let Some(line) = find_line(&buf[..len], table.as_bytes(), key.as_bytes()) else {
            continue;
        };
        let current = place(&buf[..len], line).value;
        let empty = matches!(current, b"\"\"" | b"''" | b"");
        len = match reveal {
            None if !empty && current != HIDDEN => {
                toml_edit::set(buf, len, table, key, HIDDEN).map_err(|_| OpError::TooLong)?
            }
            Some(file) if current == HIDDEN => {
                let stored = find_line(file, table.as_bytes(), key.as_bytes())
                    .map(|l| place(file, l).value)
                    .filter(|v| !v.is_empty());
                match stored {
                    Some(v) => {
                        let mut tmp = [0u8; 160];
                        let n = v.len().min(tmp.len());
                        tmp[..n].copy_from_slice(&v[..n]);
                        toml_edit::set(buf, len, table, key, &tmp[..n])
                            .map_err(|_| OpError::TooLong)?
                    }
                    None => toml_edit::unset(buf, len, table, key),
                }
            }
            _ => len,
        };
    }
    Ok(len)
}

/// Hides the value of `WiFiPassword` lines of a `bluescsi.ini` text in
/// place (WEB-111): the value becomes asterisks of the same length. Lines
/// commented out with `#` or `;` count too, so the original line a
/// conversion keeps above a key (SCF-30) is hidden in `spork.toml`.
pub fn hide_ini_secrets(text: &mut [u8]) {
    let mut start = 0;
    while start < text.len() {
        let end = text[start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(text.len(), |i| start + i);
        let line = &text[start..end];
        let lead = line
            .iter()
            .take_while(|b| b.is_ascii_whitespace() || matches!(b, b'#' | b';'))
            .count();
        let key = b"wifipassword";
        if line.len() >= lead + key.len() && line[lead..lead + key.len()].eq_ignore_ascii_case(key)
        {
            if let Some(sep) = line.iter().position(|&b| b == b'=' || b == b':') {
                for b in &mut text[start + sep + 1..end] {
                    if !matches!(*b, b'\r' | b' ' | b'\t') {
                        *b = b'*';
                    }
                }
            }
        }
        start = end + 1;
    }
}

/// Checks the board configuration text in `buf` (WEB-126, BCF-12,
/// BCF-41, BCF-46, BCF-49); `text` is the same text unparsed, for the
/// places of the messages. `current` is the configuration in effect;
/// `shared_ram` marks the RP2040, whose RAM disk and WiFi exclude each
/// other. Returns the parsed configuration and the key lines; each
/// message goes to `each`.
pub fn check_board<'b>(
    buf: &'b mut [u8],
    current: &BoardConfig,
    hw: Hw,
    shared_ram: bool,
    mut each: impl FnMut(Message<'b>),
) -> (BoardConfig, Document<'b>) {
    let doc = Document::parse(buf, |e| {
        each(Message::of_syntax(e));
    });
    let mut c = BoardConfig::from_toml(&doc, hw, |d| each(Message::of_board(d, &doc)));
    if shared_ram && c.is_set(Key::RamdiskId) && c.has_wifi() {
        let refused = if current.has_wifi() {
            Key::RamdiskId
        } else {
            Key::WifiSsid
        };
        let d = refused.def();
        let line = doc.get(&[d.table, d.key]).map_or(0, |e| doc.line(e.pos));
        each(Message {
            severity: Severity::Error,
            line,
            col: 1,
            diag: Problem::SharedRam(refused),
        });
        c.copy_key(current, refused);
    }
    if let Some(r) = c.ramdisk(hw) {
        if r.clamped {
            let line = doc.get(&["ramdisk", "size"]).map_or(0, |e| doc.line(e.pos));
            each(Message {
                severity: Severity::Warning,
                line,
                col: 1,
                diag: Problem::RamDiskClamped(hw.ramdisk_max),
            });
        }
        let pt = c.passthrough(hw);
        if pt.enabled && pt.id == r.id {
            let line = doc
                .get(&["passthrough", "id"])
                .or_else(|| doc.get(&["passthrough", "enabled"]))
                .map_or(0, |e| doc.line(e.pos));
            each(Message {
                severity: Severity::Warning,
                line,
                col: 1,
                diag: Problem::RamDiskPassthroughId(r.id),
            });
        }
    }
    (c, doc)
}

impl<'a> Message<'a> {
    fn of_syntax(e: toml::Error) -> Message<'a> {
        Message {
            severity: Severity::Error,
            line: e.line,
            col: e.col,
            diag: Problem::Diag(Diagnostic::Syntax(e)),
        }
    }

    /// A board diagnostic; the column is the key's or the value's on its
    /// line of the parsed text.
    fn of_board(d: Diagnostic<'a>, doc: &Document<'_>) -> Message<'a> {
        let line = d.line().unwrap_or(0);
        let col = match d {
            Diagnostic::BadValue { key, .. } | Diagnostic::UnknownName { key, .. } => {
                let (t, k) = key.split_once('.').unwrap_or(("", key));
                doc.get(&[t, k]).map_or(1, |e| {
                    let (_, c) = toml::line_col(doc.text(), e.pos);
                    let rest = &doc.text()[e.pos..];
                    let eq = rest.iter().position(|&b| b == b'=').unwrap_or(0);
                    let blanks = rest[eq + 1..]
                        .iter()
                        .take_while(|b| matches!(b, b' ' | b'\t'))
                        .count();
                    c + (eq + 1 + blanks) as u32
                })
            }
            _ => 1,
        };
        Message {
            severity: Severity::of(&d),
            line,
            col,
            diag: Problem::Diag(d),
        }
    }
}

/// The card configuration's view of the board keys, for the sources of
/// effective values (BCF-31, BCF-32, BCF-34).
pub struct CardView<'c> {
    pub file: &'c str,
    pub lines: &'c CardLines,
}

/// Writes the board model (WEB-102, WEB-151): per key `k` (`table.key`),
/// `v` the value written in the working copy `text` (TOML text as
/// written, secrets `[set]`) and its `line`, `e` the effective value,
/// `src` its source (`default`, `board`, `card`) and `cl` the card line.
pub fn board_model(
    out: &mut dyn Write,
    c: &BoardConfig,
    text: &[u8],
    hw: Hw,
    card: Option<&CardView<'_>>,
) -> fmt::Result {
    out.write_char('[')?;
    for (i, k) in Key::ALL.into_iter().enumerate() {
        let d = k.def();
        if i > 0 {
            out.write_char(',')?;
        }
        pieces!(out, "{\"k\":\"", { d.name }, "\",\"v\":")?;
        let line = find_line(text, d.table.as_bytes(), d.key.as_bytes());
        match line.map(|l| place(text, l).value) {
            Some(v) if d.secret && v.len() > 2 => {
                out.write_str(crate::flash!("\"\\\"[set]\\\"\""))?
            }
            Some(v) => json_bytes(out, v)?,
            None => out.write_str(crate::flash!("null"))?,
        }
        if let Some(l) = line {
            pieces!(out, ",\"line\":", { l })?;
        }
        let src = board::source(k, c, card.map(|v| v.lines));
        out.write_str(crate::flash!(",\"e\":"))?;
        match (src, c.value(k, hw)) {
            (board::Source::Card(_), _) | (_, None) => out.write_str(crate::flash!("null"))?,
            (_, Some(Val::Str(s))) if d.secret && !s.is_empty() => {
                out.write_str(crate::flash!("\"\\\"[set]\\\"\""))?
            }
            (_, Some(v)) => {
                out.write_char('"')?;
                pieces!(&mut JsonStr(out), { Toml(k, v) })?;
                out.write_char('"')?;
            }
        }
        match src {
            board::Source::Default => out.write_str(crate::flash!(",\"src\":\"default\"}"))?,
            board::Source::Board => out.write_str(crate::flash!(",\"src\":\"board\"}"))?,
            board::Source::Card(l) => {
                pieces!(out, ",\"src\":\"card\",\"cl\":", { l }, ",\"cf\":")?;
                json_bytes(out, card.map_or("", |v| v.file).as_bytes())?;
                out.write_char('}')?;
            }
        }
    }
    out.write_char(']')
}

/// Whether a syntax error stops a save: every error does (WEB-128).
pub fn blocks_save(m: &Message<'_>) -> bool {
    m.severity == Severity::Error
}

#[cfg(test)]
mod tests {
    use std::string::String;
    use std::vec::Vec;

    use super::*;

    const HW: Hw = Hw {
        ids: 8,
        ramdisk_max: 128 * 1024,
    };

    fn ops(req: &str) -> String {
        let req = req.as_bytes();
        let start = text_start(req);
        let mut buf = [0u8; 1024];
        let text = &req[start..];
        buf[..text.len()].copy_from_slice(text);
        let n = apply_ops(&req[..start], &mut buf, text.len()).unwrap();
        String::from_utf8(buf[..n].to_vec()).unwrap()
    }

    #[test]
    fn web_128a_name_lists_match_the_schema() {
        let mut out = String::new();
        crate::schema::write_json(&mut out).unwrap();
        for (list, names) in NAME_LISTS.iter().filter(|l| !l.0.is_empty()) {
            let quoted: Vec<String> = names.split(',').map(|n| format!("\"{n}\"")).collect();
            assert!(
                out.contains(&format!("\"{list}\":[{}]", quoted.join(","))),
                "{list}"
            );
        }
    }

    #[test]
    fn web_115_operations_edit_the_text() {
        assert_eq!(
            ops("set ramdisk id 3\nset web hostname \"lab\"\n\n[web]\nusb = true # keep\n"),
            "[web]\nusb = true # keep\nhostname = \"lab\"\n\n[ramdisk]\nid = 3\n"
        );
        assert_eq!(ops("unset web usb\n\n[web]\nusb = true\n"), "");
        assert_eq!(
            ops("drop device.3\n\n[system]\n[device.3]\ntype = \"mo\"\n"),
            "[system]\n"
        );
        assert_eq!(ops("\n# only text\n"), "# only text\n");
        // WEB-104c: "Add LUN" adds the empty table.
        assert_eq!(
            ops("add device.3.lun.1\n\n[device.3]\ntype = \"mo\"\n"),
            "[device.3]\ntype = \"mo\"\n\n[device.3.lun.1]\n"
        );
        let mut buf = [0u8; 8];
        assert_eq!(apply_ops(b"add x y", &mut buf, 0), Err(OpError::Unknown));
        assert_eq!(apply_ops(b"frob x y", &mut buf, 0), Err(OpError::Unknown));
    }

    #[test]
    fn web_115_one_splice_per_edit() {
        assert_eq!(
            splice(b"a = 1\nb = 2\n", b"a = 1\nb = 22\n"),
            (11, 11, 11, 12)
        );
        assert_eq!(splice(b"abc", b"abc"), (3, 3, 3, 3));
        assert_eq!(splice(b"aXa", b"aa"), (1, 2, 1, 1));
    }

    fn card_messages(text: &str) -> Vec<String> {
        let board = crate::settings::Board {
            ids: 8,
            max_width: 0,
            cd_audio_default: true,
        };
        let mut buf = text.as_bytes().to_vec();
        let ctx = Ctx {
            text: text.as_bytes(),
            board: false,
            ids: 8,
        };
        let mut out = Vec::new();
        let doc = Document::parse(&mut buf, |e| {
            let m = Message::of_syntax(e);
            let mut s = String::new();
            m.write(&mut s, &ctx).unwrap();
            out.push(s);
        });
        crate::Settings::from_toml(&doc, board, |d| {
            if !d.is_problem() {
                return;
            }
            let m = Message::of(d, &ctx);
            let mut s = String::new();
            m.write(&mut s, &ctx).unwrap();
            out.push(s);
        });
        out
    }

    #[test]
    fn web_128a_messages_name_place_expectation_and_closest() {
        assert_eq!(
            card_messages("[system]\ndebug = true\n\n[device.3]\nblock-size = 10000\n"),
            [
                "line 5: [device.3] block-size = 10000: block size must be a size in bytes, or text like \"64K\" or \"650M\" from 64 to 8192 bytes (did you mean 8192?)"
            ]
        );
        assert_eq!(
            card_messages("[device.1]\ntype = \"cdrm\"\n"),
            [
                "line 2: [device.1] type = \"cdrm\": unknown name \"cdrm\"; type must be one of \"fixed\", \"removable\", \"cdrom\", \"floppy\", \"mo\", \"tape\", \"network\", \"zip100\", \"amiga-network\" or \"printer\" (did you mean \"cdrom\"?)"
            ]
        );
        assert_eq!(
            card_messages("[system]\nmax-volume = 120 # loud\n"),
            [
                "line 2: [system] max-volume = 120: max volume must be a whole number from 0 to 100 % (did you mean 100?)"
            ]
        );
        assert_eq!(
            card_messages("[system]\nselction-delay = 3\n"),
            [
                "line 2: [system] selction-delay: unknown key, ignored (did you mean selection-delay?)"
            ]
        );
        assert_eq!(
            card_messages("[sytem]\ndebug = true\n"),
            ["line 2: [sytem]: unknown table, its keys are ignored (did you mean [system]?)"]
        );
        assert_eq!(
            card_messages("[system]\ndebug = yes\n"),
            [
                "line 2, column 9: not a value; write text in quotes (\"...\"), or true, false or a number"
            ]
        );
        assert_eq!(
            card_messages("[system]\ndebug true\n"),
            ["line 2, column 7: expected \"=\" after the key name"]
        );
    }

    fn board_check(text: &str, current: &BoardConfig, shared: bool) -> Vec<(char, String)> {
        let mut buf = text.as_bytes().to_vec();
        let ctx = Ctx {
            text: text.as_bytes(),
            board: true,
            ids: 8,
        };
        let mut out = Vec::new();
        let hw = if shared {
            Hw {
                ids: 8,
                ramdisk_max: 64 * 1024,
            }
        } else {
            HW
        };
        let _ = check_board(&mut buf, current, hw, shared, |m| {
            let mut s = String::new();
            m.write(&mut s, &ctx).unwrap();
            let sev = if m.severity == Severity::Error {
                'e'
            } else {
                'w'
            };
            out.push((sev, s));
        });
        out
    }

    #[test]
    fn web_128a_board_messages() {
        let none = BoardConfig::default();
        assert_eq!(
            board_check("[ramdisk]\nid = 9\nblock-size = 520\n", &none, false),
            [
                ('e', "line 2: [ramdisk] id = 9: id must be a SCSI ID from 0 to 7 (did you mean 7?)".into()),
                ('e', "line 3: [ramdisk] block-size = 520: block size must be a power of two from 64 to 8192 (did you mean 512?)".into()),
            ]
        );
        assert_eq!(
            board_check("[wifi]\nsecurity = \"wpa\"\n", &none, false),
            [('e', "line 2: [wifi] security = \"wpa\": unknown name \"wpa\"; security must be one of \"wpa2\", \"wpa2-aes\", \"wpa3\" or \"wpa3-wpa2\" (did you mean \"wpa2\"?)".into())]
        );
    }

    #[test]
    fn plt_197a_web_158_time_zone_message_names_the_format() {
        let none = BoardConfig::default();
        assert_eq!(
            board_check("[time]\ntimezone = \"Europe/Berlin\"\n", &none, false),
            [('e', "line 2: [time] timezone = \"Europe/Berlin\": timezone must be a POSIX time zone in quotes, at most 64 characters, like \"CET-1CEST,M3.5.0,M10.5.0/3\"".into())]
        );
        assert_eq!(
            board_check(
                "[time]\ntimezone = \"<+02>-2<+03>,M3.4.4/26,M10.5.0\"\n",
                &none,
                false
            ),
            []
        );
    }

    #[test]
    fn bcf_49_shared_ram_refuses_the_newer_key() {
        let mut wifi = BoardConfig::default();
        wifi.set(Key::WifiSsid, Val::Str(b"lab")).unwrap();
        let both = "[ramdisk]\nid = 3\n[wifi]\nssid = \"lab\"\n";
        assert_eq!(
            board_check(both, &wifi, true),
            [('e', "line 2: [ramdisk] id: the RAM disk and WiFi share 64 KiB of RAM on the RP2040; unset wifi.ssid first".into())]
        );
        assert_eq!(
            board_check(both, &BoardConfig::default(), true),
            [('e', "line 4: [wifi] ssid: WiFi and the RAM disk share 64 KiB of RAM on the RP2040; unset ramdisk.id first".into())]
        );
        assert!(board_check(both, &wifi, false).is_empty());
    }

    #[test]
    fn bcf_41_bcf_46_board_warnings() {
        let m = board_check(
            "[ramdisk]\nid = 1\nsize = \"1M\"\n[passthrough]\nenabled = true\n",
            &BoardConfig::default(),
            false,
        );
        assert_eq!(
            m,
            [
                ('w', "line 3: [ramdisk] size = \"1M\": larger than the board's RAM disk buffer; the RAM disk gets 128 KiB".into()),
                ('w', "line 5: [passthrough] id = 1: the RAM disk has this ID too; the RAM disk keeps it and the whole card is not presented".into()),
            ]
        );
    }

    #[test]
    fn web_120_secrets_hidden_and_revealed() {
        let mut stored = BoardConfig::default();
        stored
            .set(Key::WifiPassword, Val::Str(b"s3cret!!"))
            .unwrap();
        let text = "[wifi]\nssid = \"lab\"\npassword = \"s3cret!!\" # pw\n";
        let mut buf = [0u8; 256];
        buf[..text.len()].copy_from_slice(text.as_bytes());
        let n = hide_secrets(&mut buf, text.len(), &stored, false).unwrap();
        assert_eq!(
            &buf[..n],
            b"[wifi]\nssid = \"lab\"\npassword = \"********\" # pw\n"
        );
        let n = hide_secrets(&mut buf, n, &stored, true).unwrap();
        assert_eq!(&buf[..n], text.as_bytes());
        // A value typed in the page is hidden in the answer too; a hidden
        // value without a stored one is removed on saving.
        let typed = "[web]\npassword = 'new one'\n[wifi]\npassword = \"\"\n";
        buf[..typed.len()].copy_from_slice(typed.as_bytes());
        let n = hide_secrets(&mut buf, typed.len(), &stored, false).unwrap();
        assert_eq!(
            &buf[..n],
            b"[web]\npassword = \"********\"\n[wifi]\npassword = \"\"\n"
        );
        let n = hide_secrets(&mut buf, n, &BoardConfig::default(), true).unwrap();
        assert_eq!(&buf[..n], b"[wifi]\npassword = \"\"\n");
    }

    #[test]
    fn web_111_card_passwords_never_leave_the_board() {
        let file = "[wifi]\nssid = \"lab\"\npassword = \"s3cret!!\" # pw\n";
        let mut buf = [0u8; 256];
        buf[..file.len()].copy_from_slice(file.as_bytes());
        let n = hide_card_secrets(&mut buf, file.len(), None).unwrap();
        let shown = String::from_utf8(buf[..n].to_vec()).unwrap();
        assert_eq!(
            shown,
            "[wifi]\nssid = \"lab\"\npassword = \"********\" # pw\n"
        );
        // Saving the shown text writes the file's value back, byte for byte.
        let n = hide_card_secrets(&mut buf, n, Some(file.as_bytes())).unwrap();
        assert_eq!(&buf[..n], file.as_bytes());
        // A hidden value without one in the file is removed.
        let n = hide_card_secrets(&mut buf, n, None).unwrap();
        let n = hide_card_secrets(&mut buf, n, Some(b"[wifi]\nssid = \"lab\"\n")).unwrap();
        assert_eq!(&buf[..n], b"[wifi]\nssid = \"lab\"\n");
        let mut ini = *b"[SCSI]\nWiFiSSID=lab\nWiFiPassword = s3cret\r\nQuirks=1\n";
        hide_ini_secrets(&mut ini);
        assert_eq!(
            &ini,
            b"[SCSI]\nWiFiSSID=lab\nWiFiPassword = ******\r\nQuirks=1\n"
        );
        // The original line a conversion keeps as a comment.
        let mut toml = *b"[wifi]\n# WiFiPassword=s3cret\npassword = \"********\"\n";
        hide_ini_secrets(&mut toml);
        assert_eq!(
            &toml,
            b"[wifi]\n# WiFiPassword=******\npassword = \"********\"\n"
        );
    }

    #[test]
    fn web_151_board_model_values_lines_and_sources() {
        let text = "[ramdisk]\nid = 3\n[web]\npassword = \"x\"\n";
        let mut buf = text.as_bytes().to_vec();
        let (c, _doc) = check_board(&mut buf, &BoardConfig::default(), HW, false, |_| {});
        let mut s = String::new();
        board_model(&mut s, &c, text.as_bytes(), HW, None).unwrap();
        assert!(
            s.contains(
                "{\"k\":\"ramdisk.id\",\"v\":\"3\",\"line\":2,\"e\":\"3\",\"src\":\"board\"}"
            ),
            "{s}"
        );
        assert!(s.contains("{\"k\":\"web.password\",\"v\":\"\\\"[set]\\\"\",\"line\":4,\"e\":\"\\\"[set]\\\"\",\"src\":\"board\"}"), "{s}");
        assert!(
            s.contains(
                "{\"k\":\"ramdisk.size\",\"v\":null,\"e\":\"\\\"128K\\\"\",\"src\":\"default\"}"
            ),
            "{s}"
        );
    }

    /// The answer of `GET /api/board` for a sample board text, recorded
    /// for the page test (firmware/src/web/page-test.cjs).
    #[test]
    fn web_151_recorded_board_answer() {
        let text = "# lab board\n[ramdisk]\nid = 3\nsize = \"64K\"\n\n[web]\nhostname = \"lab_1\"\npassword = \"********\"\n\n[system]\ndebug = true\nfrobnicate = 1\n";
        let mut buf = text.as_bytes().to_vec();
        let ctx = Ctx {
            text: text.as_bytes(),
            board: true,
            ids: 8,
        };
        let mut s = String::new();
        s.push_str("{\"rev\":7,\"saves\":4,\"hw\":{\"ids\":8,\"ramdisk_max\":131072,\"shared_ram\":false},\"text\":");
        json_bytes(&mut s, text.as_bytes()).unwrap();
        s.push_str(",\"messages\":[");
        let mut errors = 0;
        let mut first = true;
        let (c, doc) = check_board(&mut buf, &BoardConfig::default(), HW, false, |m| {
            if m.severity == Severity::Error {
                errors += 1;
            }
            if !first {
                s.push(',');
            }
            first = false;
            m.json(&mut s, &ctx).unwrap();
        });
        s.push_str(&format!("],\"errors\":{errors},\"model\":"));
        let _ = doc;
        board_model(&mut s, &c, text.as_bytes(), HW, None).unwrap();
        s.push('}');
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../spork-web/testdata/board.json"
        );
        let recorded = std::fs::read_to_string(path).unwrap_or_default();
        if recorded.trim() != s {
            std::fs::write(path, format!("{s}\n")).unwrap();
            panic!("crates/spork-web/testdata/board.json was out of date and is rewritten");
        }
    }
}
