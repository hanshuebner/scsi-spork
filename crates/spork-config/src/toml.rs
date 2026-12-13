//! A `no_std` TOML reader without an allocator for `spork.toml` (SCF-1,
//! SCF-5, SCF-40): TOML v1.0 without date and time values (OQ-CFG-1).
//!
//! Reading has two steps. [`canonicalize`] checks the syntax of the text in
//! its buffer and decodes every basic string with escapes in place. A
//! statement with an error is reported with line and column and blanked,
//! so the rest of the file still applies (SCF-10). [`Document`] then
//! iterates the entries of the canonical text as key paths with values
//! that borrow from the buffer.
//!
//! A decoded string keeps its place in the text in a form TOML text never
//! contains. A single-line string becomes byte 0x01, the decoded length
//! (two bytes, little endian) and the decoded bytes; a multi-line string
//! becomes byte 0x02, the decoded length, the number of line breaks the
//! string spanned (two bytes each) and the decoded bytes. Spaces fill the
//! rest of the original string. Escapes always take more bytes than they
//! decode to, so the decoded form fits.
//!
//! Inline tables are flattened into the key paths of their entries.
//! Duplicate keys and table redefinitions are left to the consumer of the
//! entries. Strings pass bytes through without checking UTF-8.

use core::fmt;

/// Most segments in a key path: table header, dotted key and inline
/// tables together.
pub const MAX_SEGMENTS: usize = 8;
/// Deepest nesting of arrays and inline tables in one value.
pub const MAX_DEPTH: usize = 8;

const SINGLE: u8 = 0x01;
const MULTI: u8 = 0x02;

/// A syntax error; the statement it is in is skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    /// 1-based line.
    pub line: u32,
    /// 1-based column, in bytes.
    pub col: u32,
    pub kind: ErrorKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ErrorKind {
    ExpectedKey,
    ExpectedEquals,
    ExpectedValue,
    /// Something follows a complete statement on its line.
    ExpectedNewline,
    ExpectedBracket,
    /// Between array elements or inline table entries.
    ExpectedComma,
    UnterminatedString,
    InvalidEscape,
    ControlCharacter,
    InvalidNumber,
    IntegerOverflow,
    /// A bare word that is no boolean, number or other TOML value.
    InvalidValue,
    /// Date and time values are not supported (OQ-CFG-1).
    DateTime,
    /// More than [`MAX_SEGMENTS`] key segments or [`MAX_DEPTH`] nested
    /// values.
    TooDeep,
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ErrorKind::ExpectedKey => {
                crate::flash!("expected a key name (letters, digits, - and _) or a [table] header")
            }
            ErrorKind::ExpectedEquals => crate::flash!("expected \"=\" after the key name"),
            ErrorKind::ExpectedValue => crate::flash!(
                "expected a value after \"=\": a number, true, false, \"text\" or [a, list]"
            ),
            ErrorKind::ExpectedNewline => {
                crate::flash!("expected the end of the line; each key goes on a line of its own")
            }
            ErrorKind::ExpectedBracket => crate::flash!("expected \"]\" to close the table name"),
            ErrorKind::ExpectedComma => {
                crate::flash!("expected \",\" between list items or the closing bracket")
            }
            ErrorKind::UnterminatedString => {
                crate::flash!("the text has no closing quote on this line")
            }
            ErrorKind::InvalidEscape => crate::flash!(
                "unknown escape after \\; write \\\\ for a backslash or use 'single quotes'"
            ),
            ErrorKind::ControlCharacter => crate::flash!("a control character is not allowed here"),
            ErrorKind::InvalidNumber => {
                crate::flash!("not a number; write numbers like 512 or 0x1F, and text in quotes")
            }
            ErrorKind::IntegerOverflow => crate::flash!("the number is too large"),
            ErrorKind::InvalidValue => crate::flash!(
                "not a value; write text in quotes (\"...\"), or true, false or a number"
            ),
            ErrorKind::DateTime => {
                crate::flash!("dates and times are not supported; write them in quotes")
            }
            ErrorKind::TooDeep => crate::flash!("nested too deeply"),
        })
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}, column {}: {}", self.line, self.col, self.kind)
    }
}

type Step = Result<usize, (usize, ErrorKind)>;

fn at(text: &[u8], p: usize) -> u8 {
    text.get(p).copied().unwrap_or(0)
}

fn is_bare(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// A byte no string or comment may contain: control characters other than
/// tab.
fn is_control(b: u8) -> bool {
    (b < 0x20 && b != b'\t') || b == 0x7F
}

fn skip_ws(text: &[u8], mut p: usize) -> usize {
    while matches!(at(text, p), b' ' | b'\t') {
        p += 1;
    }
    p
}

fn u16_at(text: &[u8], p: usize) -> usize {
    usize::from(at(text, p)) | usize::from(at(text, p + 1)) << 8
}

/// Line and column of byte `pos` of a canonical (or partly canonical)
/// text. On the line a decoded multi-line string ends on, columns count
/// from the end of the string.
pub fn line_col(text: &[u8], pos: usize) -> (u32, u32) {
    let (mut line, mut start, mut i) = (1u32, 0usize, 0usize);
    while i < pos.min(text.len()) {
        match text[i] {
            SINGLE => i += 3 + u16_at(text, i + 1),
            MULTI => {
                line += u16_at(text, i + 3) as u32;
                i += 5 + u16_at(text, i + 1);
                start = i;
            }
            b'\n' => {
                line += 1;
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    (line, (pos.saturating_sub(start) + 1) as u32)
}

// ---------------------------------------------------------------------
// Step 1: syntax check and string decoding.

/// Checks the syntax of the TOML text in `buf` and decodes its strings in
/// place (see the module description). Each error goes to `report`; the
/// statement it is in is blanked. A table header with an error is left as
/// a lone `[`, which [`Document`] reads as a table whose entries are
/// skipped. A UTF-8 byte-order mark is ignored (SCF-5).
pub fn canonicalize(buf: &mut [u8], mut report: impl FnMut(Error)) {
    if buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
        buf[..3].fill(b' ');
    }
    let mut pos = 0;
    let mut table_segments = 0;
    while pos < buf.len() {
        let start = skip_ws(buf, pos);
        match statement(buf, start, &mut table_segments) {
            Ok(end) => pos = end,
            Err((err, kind)) => {
                let (line, col) = line_col(buf, err);
                report(Error { line, col, kind });
                let header = at(buf, start) == b'[';
                let mut end = err.min(buf.len());
                while end < buf.len() && buf[end] != b'\n' {
                    end += 1;
                }
                blank(buf, start, err, end);
                if header {
                    buf[start] = b'[';
                }
                pos = end;
            }
        }
    }
}

/// Replaces `buf[start..end]` with spaces, keeping its line breaks and
/// those of decoded multi-line strings before `err`.
fn blank(buf: &mut [u8], start: usize, err: usize, end: usize) {
    let mut i = start;
    while i < end {
        match buf[i] {
            SINGLE if i < err => {
                let n = (3 + u16_at(buf, i + 1)).min(end - i);
                buf[i..i + n].fill(b' ');
                i += n;
            }
            MULTI if i < err => {
                let lines = u16_at(buf, i + 3);
                let n = (5 + u16_at(buf, i + 1)).min(end - i);
                buf[i..i + n].fill(b' ');
                // The string took at least as many bytes as it had line
                // breaks, and only spaces follow its decoded bytes.
                let k = lines.min(end - i);
                buf[i..i + k].fill(b'\n');
                i += n.max(k);
            }
            b'\n' => i += 1,
            _ => {
                buf[i] = b' ';
                i += 1;
            }
        }
    }
}

/// One statement starting at `p` (after leading blanks): an empty line, a
/// comment, a table header or a key/value pair, with its line break.
fn statement(buf: &mut [u8], p: usize, table_segments: &mut usize) -> Step {
    let p = match at(buf, p) {
        b'[' if p < buf.len() => header(buf, p, table_segments)?,
        b'#' | b'\n' | b'\r' => p,
        _ if p >= buf.len() => return Ok(p),
        _ => keyval(buf, p, *table_segments, 0)?,
    };
    end_of_line(buf, p)
}

/// Blanks, an optional comment and a line break (or the end of the text).
fn end_of_line(buf: &[u8], p: usize) -> Step {
    let p = comment(buf, skip_ws(buf, p))?;
    match at(buf, p) {
        _ if p >= buf.len() => Ok(p),
        b'\n' => Ok(p + 1),
        b'\r' if at(buf, p + 1) == b'\n' => Ok(p + 2),
        b'\r' => Err((p, ErrorKind::ControlCharacter)),
        _ => Err((p, ErrorKind::ExpectedNewline)),
    }
}

/// A comment, if one starts at `p`, up to its line break.
fn comment(buf: &[u8], mut p: usize) -> Step {
    if at(buf, p) != b'#' {
        return Ok(p);
    }
    p += 1;
    while p < buf.len() && buf[p] != b'\n' {
        if buf[p] == b'\r' && at(buf, p + 1) == b'\n' {
            break;
        }
        if is_control(buf[p]) {
            return Err((p, ErrorKind::ControlCharacter));
        }
        p += 1;
    }
    Ok(p)
}

fn header(buf: &mut [u8], p: usize, table_segments: &mut usize) -> Step {
    let array = at(buf, p + 1) == b'[';
    let mut p = skip_ws(buf, p + if array { 2 } else { 1 });
    let mut segments = 0;
    p = key(buf, p, &mut segments)?;
    p = skip_ws(buf, p);
    for _ in 0..if array { 2 } else { 1 } {
        if at(buf, p) != b']' {
            return Err((p, ErrorKind::ExpectedBracket));
        }
        p += 1;
    }
    *table_segments = segments;
    Ok(p)
}

/// A dotted key; `segments` counts its parts.
fn key(buf: &mut [u8], mut p: usize, segments: &mut usize) -> Step {
    loop {
        let start = p;
        p = match at(buf, p) {
            b'"' => basic(buf, p)?,
            b'\'' => literal(buf, p)?,
            b if is_bare(b) && p < buf.len() => {
                while is_bare(at(buf, p)) && p < buf.len() {
                    p += 1;
                }
                p
            }
            _ => return Err((p, ErrorKind::ExpectedKey)),
        };
        *segments += 1;
        if *segments > MAX_SEGMENTS {
            return Err((start, ErrorKind::TooDeep));
        }
        let q = skip_ws(buf, p);
        if at(buf, q) != b'.' {
            return Ok(p);
        }
        p = skip_ws(buf, q + 1);
    }
}

/// `key = value`; `segments` key segments are already in use.
fn keyval(buf: &mut [u8], p: usize, segments: usize, depth: usize) -> Step {
    let mut segments = segments;
    let p = key(buf, p, &mut segments)?;
    let p = skip_ws(buf, p);
    if at(buf, p) != b'=' {
        return Err((p, ErrorKind::ExpectedEquals));
    }
    let p = skip_ws(buf, p + 1);
    value(buf, p, segments, depth)
}

fn value(buf: &mut [u8], p: usize, segments: usize, depth: usize) -> Step {
    match at(buf, p) {
        _ if p >= buf.len() => Err((p, ErrorKind::ExpectedValue)),
        b'"' if buf[p..].starts_with(b"\"\"\"") => multi_basic(buf, p),
        b'"' => basic(buf, p),
        b'\'' if buf[p..].starts_with(b"'''") => multi_literal(buf, p),
        b'\'' => literal(buf, p),
        b'[' | b'{' if depth >= MAX_DEPTH => Err((p, ErrorKind::TooDeep)),
        b'[' => array(buf, p, segments, depth + 1),
        b'{' => inline_table(buf, p, segments, depth + 1),
        _ => scalar(buf, p),
    }
}

/// Blanks, line breaks and comments inside an array.
fn array_gap(buf: &[u8], mut p: usize) -> Step {
    loop {
        p = comment(buf, skip_ws(buf, p))?;
        match at(buf, p) {
            b'\n' if p < buf.len() => p += 1,
            b'\r' if at(buf, p + 1) == b'\n' => p += 2,
            _ => return Ok(p),
        }
    }
}

fn array(buf: &mut [u8], p: usize, segments: usize, depth: usize) -> Step {
    let mut p = array_gap(buf, p + 1)?;
    loop {
        if at(buf, p) == b']' {
            return Ok(p + 1);
        }
        p = value(buf, p, segments, depth)?;
        p = array_gap(buf, p)?;
        match at(buf, p) {
            b',' => p = array_gap(buf, p + 1)?,
            b']' => return Ok(p + 1),
            _ => return Err((p, ErrorKind::ExpectedComma)),
        }
    }
}

fn inline_table(buf: &mut [u8], p: usize, segments: usize, depth: usize) -> Step {
    let mut p = skip_ws(buf, p + 1);
    if at(buf, p) == b'}' {
        return Ok(p + 1);
    }
    loop {
        p = keyval(buf, p, segments, depth)?;
        p = skip_ws(buf, p);
        match at(buf, p) {
            b',' => p = skip_ws(buf, p + 1),
            b'}' => return Ok(p + 1),
            _ => return Err((p, ErrorKind::ExpectedComma)),
        }
    }
}

/// End of a bare value: a boolean, number or (rejected) date.
fn token_end(text: &[u8], mut p: usize) -> usize {
    while p < text.len()
        && !matches!(
            text[p],
            b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}' | b'#'
        )
    {
        p += 1;
    }
    p
}

fn scalar(buf: &[u8], p: usize) -> Step {
    let end = token_end(buf, p);
    let token = &buf[p..end];
    match token {
        [] => Err((p, ErrorKind::ExpectedValue)),
        b"true" | b"false" => Ok(end),
        _ if is_date_time(token) => Err((p, ErrorKind::DateTime)),
        _ => match parse_integer(token) {
            Ok(_) => Ok(end),
            Err(ErrorKind::IntegerOverflow) => Err((p, ErrorKind::IntegerOverflow)),
            Err(_) if is_float(token) => Ok(end),
            Err(_) if token[0].is_ascii_digit() || matches!(token[0], b'+' | b'-') => {
                Err((p, ErrorKind::InvalidNumber))
            }
            Err(_) => Err((p, ErrorKind::InvalidValue)),
        },
    }
}

fn is_date_time(t: &[u8]) -> bool {
    let digits =
        |r: core::ops::Range<usize>| t.get(r).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    (digits(0..4) && at(t, 4) == b'-') || (digits(0..2) && at(t, 2) == b':')
}

/// Digits of `radix` with single underscores between them.
fn digits(t: &[u8], radix: u32) -> Option<&[u8]> {
    let ok = !t.is_empty()
        && t.first() != Some(&b'_')
        && t.last() != Some(&b'_')
        && !t.windows(2).any(|w| w == b"__")
        && t.iter().all(|&b| b == b'_' || (b as char).is_digit(radix));
    ok.then_some(t)
}

/// A TOML integer: decimal with optional sign, or `0x`, `0o`, `0b`.
pub fn parse_integer(t: &[u8]) -> Result<i64, ErrorKind> {
    let (radix, body, negative) = match t {
        [b'0', b'x', rest @ ..] => (16, rest, false),
        [b'0', b'o', rest @ ..] => (8, rest, false),
        [b'0', b'b', rest @ ..] => (2, rest, false),
        [b'-', rest @ ..] => (10, rest, true),
        [b'+', rest @ ..] => (10, rest, false),
        _ => (10, t, false),
    };
    let body = digits(body, radix).ok_or(ErrorKind::InvalidNumber)?;
    if radix == 10 && body.len() > 1 && body[0] == b'0' {
        return Err(ErrorKind::InvalidNumber);
    }
    let mut n: i64 = 0;
    for &b in body.iter().filter(|&&b| b != b'_') {
        let d = i64::from((b as char).to_digit(radix).unwrap_or(0));
        n = n
            .checked_mul(i64::from(radix))
            .and_then(|n| {
                if negative {
                    n.checked_sub(d)
                } else {
                    n.checked_add(d)
                }
            })
            .ok_or(ErrorKind::IntegerOverflow)?;
    }
    Ok(n)
}

fn is_float(t: &[u8]) -> bool {
    let body = match t {
        [b'+' | b'-', rest @ ..] => rest,
        _ => t,
    };
    if body == b"inf" || body == b"nan" {
        return true;
    }
    let (mantissa, exponent) = match body.iter().position(|&b| b == b'e' || b == b'E') {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let (int, frac) = match mantissa.iter().position(|&b| b == b'.') {
        Some(i) => (&mantissa[..i], Some(&mantissa[i + 1..])),
        None => (mantissa, None),
    };
    let int_ok = digits(int, 10).is_some() && !(int.len() > 1 && int[0] == b'0');
    let frac_ok = frac.is_none_or(|f| digits(f, 10).is_some());
    let exp_ok = exponent.is_none_or(|e| {
        let e = match e {
            [b'+' | b'-', rest @ ..] => rest,
            _ => e,
        };
        digits(e, 10).is_some()
    });
    int_ok && frac_ok && exp_ok && (frac.is_some() || exponent.is_some())
}

fn literal(buf: &[u8], p: usize) -> Step {
    let mut q = p + 1;
    loop {
        match at(buf, q) {
            _ if q >= buf.len() => return Err((p, ErrorKind::UnterminatedString)),
            b'\'' => return Ok(q + 1),
            b'\n' => return Err((p, ErrorKind::UnterminatedString)),
            b if is_control(b) => return Err((q, ErrorKind::ControlCharacter)),
            _ => q += 1,
        }
    }
}

/// Length of a closing run of 3 to 5 `quote` bytes at `q`, if there is
/// one: up to two quotes before the closing three belong to the content.
fn closing(buf: &[u8], q: usize, quote: u8) -> Option<usize> {
    let mut n = 0;
    while at(buf, q + n) == quote && q + n < buf.len() {
        n += 1;
    }
    (3..=5).contains(&n).then_some(n)
}

fn multi_literal(buf: &[u8], p: usize) -> Step {
    let mut q = p + 3;
    loop {
        match at(buf, q) {
            _ if q >= buf.len() => return Err((p, ErrorKind::UnterminatedString)),
            b'\'' => match closing(buf, q, b'\'') {
                Some(n) => return Ok(q + n),
                None if at(buf, q + 1) == b'\'' && at(buf, q + 2) == b'\'' => {
                    return Err((q, ErrorKind::UnterminatedString));
                }
                None => q += 1,
            },
            b'\n' => q += 1,
            b'\r' if at(buf, q + 1) == b'\n' => q += 2,
            b if is_control(b) => return Err((q, ErrorKind::ControlCharacter)),
            _ => q += 1,
        }
    }
}

/// Length in the text and decoded value of the escape at `q` (a
/// backslash), for the escapes TOML defines.
fn escape(buf: &[u8], q: usize) -> Result<(usize, char), (usize, ErrorKind)> {
    let simple = match at(buf, q + 1) {
        b'b' => Some('\u{8}'),
        b't' => Some('\t'),
        b'n' => Some('\n'),
        b'f' => Some('\u{c}'),
        b'r' => Some('\r'),
        b'"' => Some('"'),
        b'\\' => Some('\\'),
        _ => None,
    };
    if let Some(c) = simple {
        return Ok((2, c));
    }
    let n = match at(buf, q + 1) {
        b'u' => 4,
        b'U' => 8,
        _ => return Err((q, ErrorKind::InvalidEscape)),
    };
    let hex = buf
        .get(q + 2..q + 2 + n)
        .ok_or((q, ErrorKind::InvalidEscape))?;
    let mut v: u32 = 0;
    for &h in hex {
        v = v * 16
            + (h as char)
                .to_digit(16)
                .ok_or((q, ErrorKind::InvalidEscape))?;
    }
    let c = char::from_u32(v).ok_or((q, ErrorKind::InvalidEscape))?;
    Ok((2 + n, c))
}

/// Writes `c` as UTF-8 at `w`; returns the new write position.
fn put(buf: &mut [u8], w: usize, c: char) -> usize {
    let mut tmp = [0u8; 4];
    let s = c.encode_utf8(&mut tmp);
    buf[w..w + s.len()].copy_from_slice(s.as_bytes());
    w + s.len()
}

/// A single-line basic string; decoded in place when it has escapes.
fn basic(buf: &mut [u8], p: usize) -> Step {
    let mut q = p + 1;
    let mut escapes = false;
    let end = loop {
        match at(buf, q) {
            _ if q >= buf.len() => return Err((p, ErrorKind::UnterminatedString)),
            b'"' => break q,
            b'\\' => {
                q += escape(buf, q)?.0;
                escapes = true;
            }
            b'\n' => return Err((p, ErrorKind::UnterminatedString)),
            b if is_control(b) => return Err((q, ErrorKind::ControlCharacter)),
            _ => q += 1,
        }
    };
    if escapes {
        let (mut r, mut w) = (p + 1, p + 1);
        while r < end {
            if buf[r] == b'\\' {
                let (n, c) = escape(buf, r)?;
                w = put(buf, w, c);
                r += n;
            } else {
                buf[w] = buf[r];
                w += 1;
                r += 1;
            }
        }
        let len = w - (p + 1);
        buf.copy_within(p + 1..w, p + 3);
        buf[p] = SINGLE;
        buf[p + 1] = len as u8;
        buf[p + 2] = (len >> 8) as u8;
        buf[p + 3 + len..=end].fill(b' ');
    }
    Ok(end + 1)
}

/// Whether a backslash at `q` ends its line: only blanks follow it before
/// the line break.
fn line_ending_backslash(buf: &[u8], q: usize) -> bool {
    let r = skip_ws(buf, q + 1);
    at(buf, r) == b'\n' || (at(buf, r) == b'\r' && at(buf, r + 1) == b'\n')
}

/// Skips blanks and line breaks after a line-ending backslash.
fn skip_trimmed(buf: &[u8], mut q: usize, lines: &mut usize) -> usize {
    loop {
        match at(buf, q) {
            b' ' | b'\t' if q < buf.len() => q += 1,
            b'\r' if at(buf, q + 1) == b'\n' => q += 1,
            b'\n' if q < buf.len() => {
                *lines += 1;
                q += 1;
            }
            _ => return q,
        }
    }
}

/// A multi-line basic string; decoded in place when it has escapes or
/// line-ending backslashes. Line breaks in the content become LF.
fn multi_basic(buf: &mut [u8], p: usize) -> Step {
    let mut q = p + 3;
    let mut escapes = false;
    let mut lines = 0usize;
    let (content_end, end) = loop {
        match at(buf, q) {
            _ if q >= buf.len() => return Err((p, ErrorKind::UnterminatedString)),
            b'"' => match closing(buf, q, b'"') {
                Some(n) => break (q + n - 3, q + n),
                None if at(buf, q + 1) == b'"' && at(buf, q + 2) == b'"' => {
                    return Err((q, ErrorKind::UnterminatedString));
                }
                None => q += 1,
            },
            b'\\' if line_ending_backslash(buf, q) => {
                escapes = true;
                q = skip_trimmed(buf, q + 1, &mut lines);
            }
            b'\\' => {
                q += escape(buf, q)?.0;
                escapes = true;
            }
            b'\n' => {
                lines += 1;
                q += 1;
            }
            b'\r' if at(buf, q + 1) == b'\n' => q += 1,
            b if is_control(b) => return Err((q, ErrorKind::ControlCharacter)),
            _ => q += 1,
        }
    };
    if !escapes {
        return Ok(end);
    }
    let mut r = p + 3;
    if at(buf, r) == b'\n' {
        r += 1;
    } else if at(buf, r) == b'\r' && at(buf, r + 1) == b'\n' {
        r += 2;
    }
    let start = p + 3;
    let mut w = start;
    let mut ignored = 0;
    while r < content_end {
        match buf[r] {
            b'\\' if line_ending_backslash(buf, r) => {
                r = skip_trimmed(buf, r + 1, &mut ignored).min(content_end);
            }
            b'\\' => {
                let (n, c) = escape(buf, r)?;
                w = put(buf, w, c);
                r += n;
            }
            b'\r' if at(buf, r + 1) == b'\n' => r += 1,
            b => {
                buf[w] = b;
                w += 1;
                r += 1;
            }
        }
    }
    let len = w - start;
    buf.copy_within(start..w, p + 5);
    buf[p] = MULTI;
    buf[p + 1] = len as u8;
    buf[p + 2] = (len >> 8) as u8;
    buf[p + 3] = lines as u8;
    buf[p + 4] = (lines >> 8) as u8;
    buf[p + 5 + len..end].fill(b' ');
    Ok(end)
}

// ---------------------------------------------------------------------
// Step 2: entries of the canonical text.

/// A canonical text from [`canonicalize`].
#[derive(Clone, Copy, Debug)]
pub struct Document<'a> {
    text: &'a [u8],
}

/// The key path of an entry: table header segments, then the dotted key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Path<'a> {
    segments: [&'a [u8]; MAX_SEGMENTS],
    len: usize,
}

impl<'a> Path<'a> {
    pub fn segments(&self) -> &[&'a [u8]] {
        &self.segments[..self.len]
    }

    fn push(&mut self, s: &'a [u8]) {
        if self.len < MAX_SEGMENTS {
            self.segments[self.len] = s;
            self.len += 1;
        }
    }
}

impl fmt::Display for Path<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, s) in self.segments().iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            write!(f, "{}", Bytes(s))?;
        }
        Ok(())
    }
}

/// Bytes shown as text; bytes outside printable ASCII appear as `?`.
#[derive(Clone, Copy, Debug)]
pub struct Bytes<'a>(pub &'a [u8]);

impl fmt::Display for Bytes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &b in self.0 {
            let c = if (0x20..0x7F).contains(&b) {
                b as char
            } else {
                '?'
            };
            fmt::Write::write_char(f, c)?;
        }
        Ok(())
    }
}

/// A value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value<'a> {
    Str(&'a [u8]),
    Int(i64),
    Bool(bool),
    Float,
    Array(Array<'a>),
    /// An inline table inside an array; [`Table::iter`] yields its
    /// entries.
    Table(Table<'a>),
}

/// An inline table inside an array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table<'a> {
    text: &'a [u8],
    start: usize,
}

impl<'a> Table<'a> {
    /// The key, value and position of each entry, in text order. Dotted
    /// keys yield their last segment.
    pub fn iter(&self) -> TableIter<'a> {
        TableIter {
            text: self.text,
            pos: self.start + 1,
        }
    }

    /// The value of `key`.
    pub fn get(&self, key: &str) -> Option<Value<'a>> {
        self.iter()
            .find(|(k, _, _)| *k == key.as_bytes())
            .map(|e| e.1)
    }
}

/// Entries of an inline table.
pub struct TableIter<'a> {
    text: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for TableIter<'a> {
    type Item = (&'a [u8], Value<'a>, usize);

    fn next(&mut self) -> Option<Self::Item> {
        let t = self.text;
        let mut p = gap(t, self.pos);
        if p >= t.len() || t[p] == b'}' {
            self.pos = t.len();
            return None;
        }
        let start = p;
        let mut key: &[u8];
        loop {
            let (segment, q) = match at(t, p) {
                SINGLE | MULTI | b'"' | b'\'' => read_string(t, p),
                _ => {
                    let mut q = p;
                    while q < t.len() && is_bare(t[q]) {
                        q += 1;
                    }
                    (&t[p..q], q)
                }
            };
            key = segment;
            let r = skip_ws(t, q);
            if at(t, r) != b'.' || q == p {
                p = r.max(q);
                break;
            }
            p = r + 1;
        }
        if at(t, p) != b'=' {
            self.pos = t.len();
            return None;
        }
        let q = skip_ws(t, p + 1);
        let (v, end) = read_value(t, q);
        let end = gap(t, end.max(q + 1));
        self.pos = if at(t, end) == b',' { end + 1 } else { end };
        Some((key, v, start))
    }
}

/// An array value; [`Array::iter`] yields its elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Array<'a> {
    text: &'a [u8],
    start: usize,
}

impl<'a> Array<'a> {
    pub fn iter(&self) -> ArrayIter<'a> {
        ArrayIter {
            text: self.text,
            pos: self.start + 1,
        }
    }

    /// The array's text from `[` to its `]`.
    pub fn text(&self) -> &'a [u8] {
        let end = skip_value(self.text, self.start).min(self.text.len());
        &self.text[self.start..end]
    }
}

/// Elements of an array, each with its position in the text.
pub struct ArrayIter<'a> {
    text: &'a [u8],
    pos: usize,
}

impl<'a> ArrayIter<'a> {
    /// The next element with its start and end in the text.
    pub fn next_span(&mut self) -> Option<(Value<'a>, usize, usize)> {
        let p = gap(self.text, self.pos);
        if p >= self.text.len() || self.text[p] == b']' {
            self.pos = p;
            return None;
        }
        let (v, end) = read_value(self.text, p);
        let q = gap(self.text, end);
        self.pos = if at(self.text, q) == b',' { q + 1 } else { q };
        if q == p {
            self.pos = self.text.len();
            return None;
        }
        Some((v, p, end))
    }
}

impl<'a> Iterator for ArrayIter<'a> {
    type Item = (Value<'a>, usize);

    fn next(&mut self) -> Option<Self::Item> {
        self.next_span().map(|(v, p, _)| (v, p))
    }
}

/// One key/value pair with its key path.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    pub path: Path<'a>,
    pub value: Value<'a>,
    /// Position of the key, for [`Document::line`].
    pub pos: usize,
    /// The entry is in a table of an array of tables (`[[name]]`).
    pub array_table: bool,
    /// Start and end of the value in the text; the canonical text keeps
    /// the positions of the text it came from.
    pub value_span: (usize, usize),
}

impl<'a> Document<'a> {
    pub fn new(text: &'a [u8]) -> Self {
        Document { text }
    }

    /// Checks and decodes `buf` ([`canonicalize`]) and returns the
    /// document in it.
    pub fn parse(buf: &'a mut [u8], report: impl FnMut(Error)) -> Self {
        canonicalize(buf, report);
        Document::new(buf)
    }

    /// The canonical text.
    pub fn text(&self) -> &'a [u8] {
        self.text
    }

    pub fn entries(&self) -> Entries<'a> {
        Entries {
            text: self.text,
            pos: 0,
            path: Path {
                segments: [&[]; MAX_SEGMENTS],
                len: 0,
            },
            bases: [0; MAX_DEPTH + 1],
            depth: 0,
            skip_table: false,
            array_table: false,
        }
    }

    /// The first entry with key path `path`.
    pub fn get(&self, path: &[&str]) -> Option<Entry<'a>> {
        self.entries().find(|e| {
            e.path.len == path.len()
                && e.path
                    .segments()
                    .iter()
                    .zip(path)
                    .all(|(a, b)| *a == b.as_bytes())
        })
    }

    /// The line of a position in the text.
    pub fn line(&self, pos: usize) -> u32 {
        line_col(self.text, pos).0
    }
}

/// Blanks, line breaks and comments.
fn gap(text: &[u8], mut p: usize) -> usize {
    loop {
        match at(text, p) {
            b' ' | b'\t' | b'\n' | b'\r' if p < text.len() => p += 1,
            b'#' => {
                while p < text.len() && text[p] != b'\n' {
                    p += 1;
                }
            }
            _ => return p,
        }
    }
}

/// A string of the canonical text: its content and the position after it.
fn read_string(text: &[u8], p: usize) -> (&[u8], usize) {
    let slice = |a: usize, b: usize| text.get(a..b.min(text.len())).unwrap_or(&[]);
    match at(text, p) {
        SINGLE => {
            let n = u16_at(text, p + 1);
            (slice(p + 3, p + 3 + n), p + 3 + n)
        }
        MULTI => {
            let n = u16_at(text, p + 1);
            (slice(p + 5, p + 5 + n), p + 5 + n)
        }
        q @ (b'"' | b'\'') if text[p..].starts_with(&[q, q, q]) => {
            let mut start = p + 3;
            if at(text, start) == b'\n' {
                start += 1;
            } else if at(text, start) == b'\r' && at(text, start + 1) == b'\n' {
                start += 2;
            }
            let mut i = start;
            while i < text.len() {
                if text[i] == q
                    && let Some(n) = closing(text, i, q)
                {
                    return (slice(start, i + n - 3), i + n);
                }
                i += 1;
            }
            (slice(start, text.len()), text.len())
        }
        q => {
            let start = p + 1;
            let end = text[start.min(text.len())..]
                .iter()
                .position(|&b| b == q)
                .map_or(text.len(), |i| start + i);
            (slice(start, end), end + 1)
        }
    }
}

/// Skips a value of the canonical text.
fn skip_value(text: &[u8], p: usize) -> usize {
    let mut depth = 0usize;
    let mut p = p;
    loop {
        p = gap(text, p);
        match at(text, p) {
            _ if p >= text.len() => return p,
            SINGLE | MULTI | b'"' | b'\'' => p = read_string(text, p).1,
            b'[' | b'{' => {
                depth += 1;
                p += 1;
            }
            b']' | b'}' => {
                depth = depth.saturating_sub(1);
                p += 1;
            }
            b',' | b'=' => p += 1,
            _ => p = token_end(text, p).max(p + 1),
        }
        if depth == 0 {
            return p;
        }
    }
}

fn read_value(text: &[u8], p: usize) -> (Value<'_>, usize) {
    match at(text, p) {
        SINGLE | MULTI | b'"' | b'\'' => {
            let (s, q) = read_string(text, p);
            (Value::Str(s), q)
        }
        b'[' => (Value::Array(Array { text, start: p }), skip_value(text, p)),
        b'{' => (Value::Table(Table { text, start: p }), skip_value(text, p)),
        _ => {
            let end = token_end(text, p).max(p + 1).min(text.len());
            let token = &text[p.min(end)..end];
            let v = match token {
                b"true" => Value::Bool(true),
                b"false" => Value::Bool(false),
                _ => match parse_integer(token) {
                    Ok(n) => Value::Int(n),
                    Err(_) => Value::Float,
                },
            };
            (v, end)
        }
    }
}

/// Entries of a [`Document`] in text order.
pub struct Entries<'a> {
    text: &'a [u8],
    pos: usize,
    path: Path<'a>,
    /// Path length before the key at each inline table depth; `bases[0]`
    /// is the table header's.
    bases: [usize; MAX_DEPTH + 1],
    depth: usize,
    /// The current table header had an error.
    skip_table: bool,
    array_table: bool,
}

impl<'a> Entries<'a> {
    fn key(&mut self, mut p: usize) -> usize {
        loop {
            p = skip_ws(self.text, p);
            let (segment, q) = match at(self.text, p) {
                SINGLE | MULTI | b'"' | b'\'' => read_string(self.text, p),
                _ => {
                    let mut q = p;
                    while q < self.text.len() && is_bare(self.text[q]) {
                        q += 1;
                    }
                    (&self.text[p..q], q)
                }
            };
            self.path.push(segment);
            let r = skip_ws(self.text, q);
            if at(self.text, r) != b'.' || q == p {
                return r.max(q);
            }
            p = r + 1;
        }
    }

    fn header(&mut self, p: usize) -> usize {
        let array = at(self.text, p + 1) == b'[';
        let start = skip_ws(self.text, p + if array { 2 } else { 1 });
        self.path.len = 0;
        self.depth = 0;
        self.array_table = array;
        if matches!(at(self.text, start), b'\n' | b'\r') || start >= self.text.len() {
            self.skip_table = true;
            self.bases[0] = 0;
            return start;
        }
        self.skip_table = false;
        let mut q = self.key(start);
        while q < self.text.len() && self.text[q] == b']' {
            q += 1;
        }
        self.bases[0] = self.path.len;
        q
    }
}

impl<'a> Iterator for Entries<'a> {
    type Item = Entry<'a>;

    fn next(&mut self) -> Option<Entry<'a>> {
        loop {
            let p = gap(self.text, self.pos);
            if p >= self.text.len() {
                self.pos = p;
                return None;
            }
            match self.text[p] {
                b',' if self.depth > 0 => {
                    self.pos = p + 1;
                    continue;
                }
                b'}' if self.depth > 0 => {
                    self.depth -= 1;
                    self.pos = p + 1;
                    continue;
                }
                b'[' if self.depth == 0 => {
                    self.pos = self.header(p);
                    continue;
                }
                _ => {}
            }
            self.path.len = self.bases[self.depth];
            let q = self.key(p);
            if at(self.text, q) != b'=' {
                // Not reached for a canonical text; skip the line.
                self.pos = token_end(self.text, q).max(q + 1);
                continue;
            }
            let q = skip_ws(self.text, q + 1);
            if at(self.text, q) == b'{' && self.depth < MAX_DEPTH {
                self.depth += 1;
                self.bases[self.depth] = self.path.len;
                self.pos = q + 1;
                continue;
            }
            let (value, end) = read_value(self.text, q);
            self.pos = end.max(q + 1);
            if self.skip_table {
                continue;
            }
            return Some(Entry {
                path: self.path,
                value,
                pos: p,
                array_table: self.array_table,
                value_span: (q, end),
            });
        }
    }
}
