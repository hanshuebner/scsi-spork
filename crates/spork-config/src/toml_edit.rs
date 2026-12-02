//! Format-preserving edits of a TOML text (SCF-41, WEB-115) for keys
//! with single-line values: setting a key changes the value on its line
//! and keeps the comment behind it; a new key goes after the last key of
//! its table; a new `[device.<id>]` table goes before the first device
//! table with a higher ID, else after the last device table, other new
//! tables to the end. Removing a key removes its line with the comment
//! lines directly above it, and the table header when no key or comment
//! is left in the table. Every other line stays as it is. The board
//! configuration (BCF-12, BCF-81) and the web interface's forms edit
//! this way.
//!
//! The text is in a buffer of fixed capacity: `buf[..len]` holds it,
//! the rest is room to grow.

/// The edited text does not fit the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong;

/// A line: start, end without the line break, end with it.
#[derive(Clone, Copy)]
struct Line {
    start: usize,
    end: usize,
    next: usize,
}

fn lines(text: &[u8]) -> impl Iterator<Item = Line> + '_ {
    let mut pos = 0;
    core::iter::from_fn(move || {
        if pos >= text.len() {
            return None;
        }
        let start = pos;
        let mut end = start;
        while end < text.len() && text[end] != b'\n' {
            end += 1;
        }
        let next = (end + 1).min(text.len());
        pos = if end < text.len() { end + 1 } else { end };
        let end = if end > start && text[end - 1] == b'\r' {
            end - 1
        } else {
            end
        };
        Some(Line { start, end, next })
    })
}

fn trim_start(text: &[u8], mut p: usize, end: usize) -> usize {
    while p < end && matches!(text[p], b' ' | b'\t') {
        p += 1;
    }
    p
}

/// The table name of a header line (`[name]`, with optional blanks and a
/// comment behind it); `None` for other lines and `[[name]]`.
fn header(text: &[u8], l: Line) -> Option<&[u8]> {
    let p = trim_start(text, l.start, l.end);
    if text.get(p) != Some(&b'[') || text.get(p + 1) == Some(&b'[') {
        return None;
    }
    let close = text[p..l.end].iter().position(|&b| b == b']')? + p;
    Some(text[p + 1..close].trim_ascii())
}

/// The key path of a key line, the part before `=`, with blanks around
/// the dots removed; `None` for lines without `=`.
fn key_path(text: &[u8], l: Line) -> Option<(usize, usize)> {
    let p = trim_start(text, l.start, l.end);
    if matches!(text.get(p), None | Some(b'#') | Some(b'[')) {
        return None;
    }
    let eq = text[p..l.end].iter().position(|&b| b == b'=')? + p;
    Some((p, eq))
}

/// Whether the key path `text[start..eq]` is `want` (segments split by
/// `.`, blanks around them ignored, bare or quoted).
fn path_is(text: &[u8], start: usize, eq: usize, want: &[&[u8]]) -> bool {
    let mut segs = text[start..eq].split(|&b| b == b'.');
    for w in want {
        let Some(s) = segs.next() else { return false };
        let s = s.trim_ascii();
        let s = match s {
            [b'"', inner @ .., b'"'] | [b'\'', inner @ .., b'\''] => inner,
            _ => s,
        };
        if s != *w {
            return false;
        }
    }
    segs.next().is_none()
}

/// The value of a key line: from after `=` and its blanks to the comment
/// or the line end, trailing blanks excluded.
fn value_span(text: &[u8], eq: usize, end: usize) -> (usize, usize) {
    let start = trim_start(text, eq + 1, end);
    let mut p = start;
    let mut quote: Option<u8> = None;
    while p < end {
        let b = text[p];
        match quote {
            Some(q) => {
                if b == b'\\' && q == b'"' {
                    p += 1;
                } else if b == q {
                    quote = None;
                }
            }
            None => match b {
                b'"' | b'\'' => quote = Some(b),
                b'#' => break,
                _ => {}
            },
        }
        p += 1;
    }
    let mut v_end = p.min(end);
    while v_end > start && matches!(text[v_end - 1], b' ' | b'\t') {
        v_end -= 1;
    }
    (start, v_end)
}

/// Where `table.key` is: the key lines, and where a new line for it
/// goes (`None` when the table has no header).
struct Found {
    /// Key lines of the key, at most a few.
    lines: [Option<Line>; 4],
    insert_at: Option<usize>,
}

fn find(text: &[u8], table: &str, key: &str) -> Found {
    let t = table.as_bytes();
    let k = key.as_bytes();
    let mut found = Found {
        lines: [None; 4],
        insert_at: None,
    };
    let mut n = 0;
    let mut current: Option<&[u8]> = Some(b"");
    let mut push = |l: Line, found: &mut Found| {
        if n < found.lines.len() {
            found.lines[n] = Some(l);
            n += 1;
        }
    };
    for l in lines(text) {
        if let Some(name) = header(text, l) {
            current = Some(name);
            if name == t {
                found.insert_at = Some(l.next);
            }
            continue;
        }
        let p = trim_start(text, l.start, l.end);
        if text.get(p) == Some(&b'[') && text.get(p + 1) == Some(&b'[') {
            current = None;
            continue;
        }
        let Some((start, eq)) = key_path(text, l) else {
            continue;
        };
        match current {
            Some(name) if name == t => {
                found.insert_at = Some(l.next);
                if path_is(text, start, eq, &[k]) {
                    push(l, &mut found);
                }
            }
            Some(b"") if path_is(text, start, eq, &[t, k]) => push(l, &mut found),
            _ => {}
        }
    }
    found
}

/// Replaces `buf[start..end]` of the text `buf[..len]` with `with`; the
/// new length.
fn splice(
    buf: &mut [u8],
    len: usize,
    start: usize,
    end: usize,
    with: &[&[u8]],
) -> Result<usize, TooLong> {
    let add: usize = with.iter().map(|w| w.len()).sum();
    let new_len = len - (end - start) + add;
    if new_len > buf.len() {
        return Err(TooLong);
    }
    buf.copy_within(end..len, start + add);
    let mut p = start;
    for w in with {
        buf[p..p + w.len()].copy_from_slice(w);
        p += w.len();
    }
    Ok(new_len)
}

/// Sets `table.key` to the TOML value text `value` in `buf[..len]`; the
/// new length. The first line of the key gets the value, further lines of
/// it are removed.
pub fn set(
    buf: &mut [u8],
    len: usize,
    table: &str,
    key: &str,
    value: &[u8],
) -> Result<usize, TooLong> {
    let f = find(&buf[..len], table, key);
    if let Some(first) = f.lines[0] {
        // Later duplicates go first, so the first line keeps its place.
        let mut len = len;
        for l in f.lines[1..].iter().rev().flatten() {
            len = splice(buf, len, l.start, l.next, &[])?;
        }
        let (start, eq) = key_path(&buf[..len], first).expect("a key line");
        let _ = start;
        let (vs, ve) = value_span(&buf[..len], eq, first.end);
        return splice(buf, len, vs, ve, &[value]);
    }
    let line: [&[u8]; 4] = [key.as_bytes(), b" = ", value, b"\n"];
    match f.insert_at {
        Some(at) => {
            if at > 0 && buf[at - 1] != b'\n' {
                splice(
                    buf,
                    len,
                    at,
                    at,
                    &[b"\n", line[0], line[1], line[2], line[3]],
                )
            } else {
                splice(buf, len, at, at, &line)
            }
        }
        None => {
            let at = new_table_at(&buf[..len], table);
            if at < len {
                return splice(
                    buf,
                    len,
                    at,
                    at,
                    &[
                        b"[",
                        table.as_bytes(),
                        b"]\n",
                        line[0],
                        line[1],
                        line[2],
                        line[3],
                        b"\n",
                    ],
                );
            }
            let sep: &[u8] = match len {
                0 => b"",
                _ if buf[len - 1] != b'\n' => b"\n\n",
                _ if len >= 2 && buf[len - 2] == b'\n' => b"",
                _ => b"\n",
            };
            splice(
                buf,
                len,
                len,
                len,
                &[
                    sep,
                    b"[",
                    table.as_bytes(),
                    b"]\n",
                    line[0],
                    line[1],
                    line[2],
                    line[3],
                ],
            )
        }
    }
}

/// The ID of a `device.<id>` table name.
fn device_id(name: &[u8]) -> Option<u32> {
    let id = name.strip_prefix(b"device.")?;
    if id.is_empty() || id.len() > 3 || !id.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(id.iter().fold(0, |n, d| n * 10 + u32::from(d - b'0')))
}

/// Where a new table `[table]` goes (WEB-115): for a device table before
/// the first device table with a higher ID (and the comment lines
/// directly above its header), else after the last device table; the
/// text's length for the end.
fn new_table_at(text: &[u8], table: &str) -> usize {
    let Some(id) = device_id(table.as_bytes()) else {
        return text.len();
    };
    let mut after_last_device: Option<usize> = None;
    let mut in_device = false;
    for l in lines(text) {
        if let Some(name) = header(text, l) {
            match device_id(name) {
                Some(other) if other > id => return comments_above(text, l.start),
                Some(_) => in_device = true,
                None if in_device => {
                    in_device = false;
                    after_last_device = Some(comments_above(text, l.start));
                }
                None => {}
            }
        }
    }
    match after_last_device {
        Some(at) if !in_device => at,
        _ => text.len(),
    }
}

/// The start of the comment lines directly above the line at `start`
/// (no blank line between), or `start`.
fn comments_above(text: &[u8], start: usize) -> usize {
    let mut at = start;
    while at > 0 {
        let end = at - 1;
        let mut s = end;
        while s > 0 && text[s - 1] != b'\n' {
            s -= 1;
        }
        let p = trim_start(text, s, end);
        if text.get(p) != Some(&b'#') {
            break;
        }
        at = s;
    }
    at
}

/// Whether the line holds nothing but blanks.
fn is_blank(text: &[u8], l: Line) -> bool {
    text[l.start..l.end]
        .iter()
        .all(|b| matches!(b, b' ' | b'\t'))
}

/// The header line of `[table]` and whether the table has a key or
/// comment line.
fn table_lines(text: &[u8], table: &[u8]) -> Option<(Line, bool)> {
    let mut found: Option<(Line, bool)> = None;
    for l in lines(text) {
        if let Some(name) = header(text, l) {
            if found.is_some() {
                break;
            }
            if name == table {
                found = Some((l, false));
            }
            continue;
        }
        let p = trim_start(text, l.start, l.end);
        if text.get(p) == Some(&b'[') && text.get(p + 1) == Some(&b'[') && found.is_some() {
            break;
        }
        if let Some((_, used)) = found.as_mut()
            && !is_blank(text, l)
        {
            *used = true;
        }
    }
    found
}

/// Removes every line of `table.key` from `buf[..len]` with the comment
/// lines directly above each, and the header of `[table]` when no key
/// or comment is left in it; the new length.
pub fn unset(buf: &mut [u8], len: usize, table: &str, key: &str) -> usize {
    let f = find(&buf[..len], table, key);
    if f.lines[0].is_none() {
        return len;
    }
    let mut len = len;
    for l in f.lines.iter().rev().flatten() {
        let start = comments_above(&buf[..len], l.start);
        len = splice(buf, len, start, l.next, &[]).expect("shrinks");
    }
    if let Some((h, false)) = table_lines(&buf[..len], table.as_bytes()) {
        len = splice(buf, len, h.start, h.next, &[]).expect("shrinks");
    }
    len
}

/// Removes `[table]`: its header, the comment lines directly above it
/// and every line up to the next table's header and the comment lines
/// directly above that one; the new length.
pub fn remove_table(buf: &mut [u8], len: usize, table: &str) -> usize {
    let text = &buf[..len];
    let mut span: Option<(usize, usize)> = None;
    for l in lines(text) {
        let p = trim_start(text, l.start, l.end);
        let is_header = text.get(p) == Some(&b'[');
        match (span, is_header) {
            (Some((start, _)), true) => {
                span = Some((start, comments_above(text, l.start)));
                break;
            }
            (None, true) if header(text, l) == Some(table.as_bytes()) => {
                span = Some((comments_above(text, l.start), len));
            }
            _ => {}
        }
    }
    match span {
        Some((start, end)) => splice(buf, len, start, end.max(start), &[]).expect("shrinks"),
        None => len,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(text: &str, f: impl FnOnce(&mut [u8], usize) -> usize) -> String {
        let mut buf = [0u8; 512];
        buf[..text.len()].copy_from_slice(text.as_bytes());
        let n = f(&mut buf, text.len());
        String::from_utf8(buf[..n].to_vec()).unwrap()
    }

    fn set_s(text: &str, table: &str, key: &str, value: &str) -> String {
        edit(text, |b, n| {
            set(b, n, table, key, value.as_bytes()).unwrap()
        })
    }

    #[test]
    fn scf_41_set_changes_value_keeps_comment() {
        let t = "# board\n[ramdisk]\nid = 3   # rig\nsize = \"64K\"\n";
        assert_eq!(
            set_s(t, "ramdisk", "id", "5"),
            "# board\n[ramdisk]\nid = 5   # rig\nsize = \"64K\"\n"
        );
    }

    #[test]
    fn scf_41_set_string_with_hash() {
        let t = "[wifi]\nssid = \"a#b\" # net\n";
        assert_eq!(
            set_s(t, "wifi", "ssid", "\"lab\""),
            "[wifi]\nssid = \"lab\" # net\n"
        );
    }

    #[test]
    fn scf_41_set_adds_key_after_last_key_of_table() {
        let t = "[ramdisk]\nid = 3\n\n# web\n[web]\nusb = true\n";
        assert_eq!(
            set_s(t, "ramdisk", "type", "\"removable\""),
            "[ramdisk]\nid = 3\ntype = \"removable\"\n\n# web\n[web]\nusb = true\n"
        );
    }

    #[test]
    fn scf_41_set_adds_key_to_empty_table() {
        assert_eq!(
            set_s("[ramdisk]\n[web]\n", "ramdisk", "id", "3"),
            "[ramdisk]\nid = 3\n[web]\n"
        );
    }

    #[test]
    fn scf_41_set_adds_table() {
        assert_eq!(set_s("", "ramdisk", "id", "3"), "[ramdisk]\nid = 3\n");
        assert_eq!(
            set_s("[web]\nusb = true\n", "ramdisk", "id", "3"),
            "[web]\nusb = true\n\n[ramdisk]\nid = 3\n"
        );
        assert_eq!(
            set_s("[web]\nusb = true", "ramdisk", "id", "3"),
            "[web]\nusb = true\n\n[ramdisk]\nid = 3\n"
        );
    }

    #[test]
    fn scf_41_set_last_line_without_newline() {
        assert_eq!(
            set_s("[ramdisk]\nid = 3", "ramdisk", "size", "1024"),
            "[ramdisk]\nid = 3\nsize = 1024\n"
        );
    }

    #[test]
    fn scf_41_dotted_key_at_top_level() {
        assert_eq!(
            set_s("ramdisk.id = 3 # x\n[web]\n", "ramdisk", "id", "4"),
            "ramdisk.id = 4 # x\n[web]\n"
        );
    }

    #[test]
    fn scf_41_duplicates_collapse_to_first() {
        assert_eq!(
            set_s(
                "[ramdisk]\nid = 3\nid = 4\nsize = 1\n",
                "ramdisk",
                "id",
                "6"
            ),
            "[ramdisk]\nid = 6\nsize = 1\n"
        );
    }

    #[test]
    fn scf_41_unknown_keys_and_other_tables_untouched() {
        let t = "[ramdisk]\nfuture-key = [1, 2]\n[wifi]\nid = 9\n";
        assert_eq!(
            set_s(t, "ramdisk", "id", "1"),
            "[ramdisk]\nfuture-key = [1, 2]\nid = 1\n[wifi]\nid = 9\n"
        );
    }

    #[test]
    fn scf_41_unset_removes_line() {
        let t = "[ramdisk]\nid = 3 # rig\nsize = 1\n";
        assert_eq!(
            edit(t, |b, n| unset(b, n, "ramdisk", "id")),
            "[ramdisk]\nsize = 1\n"
        );
        assert_eq!(edit(t, |b, n| unset(b, n, "ramdisk", "type")), t);
    }

    #[test]
    fn web_115_unset_removes_comments_above_and_empty_table() {
        let t = "[system]\n# the preset\nsystem = \"mac\"\n\n[device.3]\n# disk\ntype = \"fixed\" # x\n";
        assert_eq!(
            edit(t, |b, n| unset(b, n, "system", "system")),
            "\n[device.3]\n# disk\ntype = \"fixed\" # x\n"
        );
        assert_eq!(
            edit(t, |b, n| unset(b, n, "device.3", "type")),
            "[system]\n# the preset\nsystem = \"mac\"\n\n"
        );
        // A comment that is not directly above the key keeps the table.
        let t = "[web]\n# keep\n\nusb = true\n";
        assert_eq!(
            edit(t, |b, n| unset(b, n, "web", "usb")),
            "[web]\n# keep\n\n"
        );
    }

    #[test]
    fn web_115_new_device_table_in_id_order() {
        let t = "[system]\ndebug = true\n\n[device.2]\ntype = \"cdrom\"\n\n# five\n[device.5]\ntype = \"tape\"\n\n[initiator]\nid = 7\n";
        assert_eq!(
            set_s(t, "device.3", "type", "\"fixed\""),
            "[system]\ndebug = true\n\n[device.2]\ntype = \"cdrom\"\n\n[device.3]\ntype = \"fixed\"\n\n# five\n[device.5]\ntype = \"tape\"\n\n[initiator]\nid = 7\n"
        );
        assert_eq!(
            set_s(t, "device.6", "type", "\"mo\""),
            "[system]\ndebug = true\n\n[device.2]\ntype = \"cdrom\"\n\n# five\n[device.5]\ntype = \"tape\"\n\n[device.6]\ntype = \"mo\"\n\n[initiator]\nid = 7\n"
        );
        assert_eq!(
            set_s("[system]\n", "device.0", "type", "\"mo\""),
            "[system]\n\n[device.0]\ntype = \"mo\"\n"
        );
    }

    #[test]
    fn web_115_remove_table() {
        let t = "[system]\ndebug = true\n\n# three\n[device.3]\ntype = \"fixed\"\n\n# five\n[device.5]\n";
        assert_eq!(
            edit(t, |b, n| remove_table(b, n, "device.3")),
            "[system]\ndebug = true\n\n# five\n[device.5]\n"
        );
        assert_eq!(
            edit(t, |b, n| remove_table(b, n, "device.5")),
            "[system]\ndebug = true\n\n# three\n[device.3]\ntype = \"fixed\"\n\n"
        );
        assert_eq!(edit(t, |b, n| remove_table(b, n, "device.9")), t);
    }

    #[test]
    fn scf_41_crlf_lines() {
        assert_eq!(
            set_s("[ramdisk]\r\nid = 3\r\n", "ramdisk", "id", "2"),
            "[ramdisk]\r\nid = 2\r\n"
        );
    }

    #[test]
    fn scf_41_too_long() {
        let mut buf = *b"[a]\nb = 1\n";
        assert_eq!(set(&mut buf, 10, "a", "b", b"1234"), Err(TooLong));
        assert_eq!(&buf, b"[a]\nb = 1\n");
    }
}
