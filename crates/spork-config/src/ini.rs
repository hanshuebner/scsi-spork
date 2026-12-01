//! `bluescsi.ini` syntax (CFG-003 to CFG-005).
//!
//! The parser works on the file contents in place. Lookups scan the text,
//! so no index is built; the file is at most a few kilobytes (CFG-006).

/// A parsed view of an ini file.
#[derive(Clone, Copy, Debug)]
pub struct Ini<'a> {
    text: &'a [u8],
}

/// One `Key=Value` entry with the section it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub section: &'a [u8],
    pub key: &'a [u8],
    pub value: &'a [u8],
}

impl<'a> Ini<'a> {
    pub fn new(text: &'a [u8]) -> Self {
        Ini { text }
    }

    /// The file contents.
    pub fn text(&self) -> &'a [u8] {
        self.text
    }

    /// Every entry in file order. Entries before the first section have an
    /// empty section name.
    pub fn entries(&self) -> impl Iterator<Item = Entry<'a>> + 'a {
        let mut section: &'a [u8] = b"";
        self.text
            .split(|&b| b == b'\n')
            .filter_map(move |line| match parse_line(line) {
                Line::Section(s) => {
                    section = s;
                    None
                }
                Line::Entry(key, value) => Some(Entry {
                    section,
                    key,
                    value,
                }),
                Line::Other => None,
            })
    }

    /// The raw value of `key` in `section`: the first matching entry, names
    /// compared case-insensitively. An empty value counts as missing
    /// (CFG-004).
    pub fn get(&self, section: &str, key: &str) -> Option<&'a [u8]> {
        self.entries()
            .find(|e| {
                e.section.eq_ignore_ascii_case(section.as_bytes())
                    && e.key.eq_ignore_ascii_case(key.as_bytes())
            })
            .map(|e| e.value)
            .filter(|v| !v.is_empty())
    }

    /// Whether `section` appears in the file.
    pub fn has_section(&self, section: &str) -> bool {
        self.text.split(|&b| b == b'\n').any(|line| {
            matches!(parse_line(line), Line::Section(s) if s.eq_ignore_ascii_case(section.as_bytes()))
        })
    }

    pub fn get_int(&self, section: &str, key: &str) -> Option<i64> {
        self.get(section, key).and_then(parse_int)
    }

    pub fn get_bool(&self, section: &str, key: &str) -> Option<bool> {
        self.get(section, key).and_then(parse_bool)
    }
}

enum Line<'a> {
    Section(&'a [u8]),
    Entry(&'a [u8], &'a [u8]),
    Other,
}

fn parse_line(line: &[u8]) -> Line<'_> {
    let line = line.trim_ascii();
    match line.first() {
        None | Some(b';' | b'#') => Line::Other,
        Some(b'[') => match line.iter().position(|&b| b == b']') {
            Some(end) => Line::Section(line[1..end].trim_ascii()),
            None => Line::Other,
        },
        Some(_) => match line.iter().position(|&b| b == b'=' || b == b':') {
            Some(sep) => Line::Entry(line[..sep].trim_ascii(), value(&line[sep + 1..])),
            None => Line::Other,
        },
    }
}

/// Strips a trailing comment outside double quotes, surrounding
/// whitespace and one pair of enclosing quotes.
fn value(raw: &[u8]) -> &[u8] {
    let mut quoted = false;
    let mut end = raw.len();
    for (i, &b) in raw.iter().enumerate() {
        match b {
            b'"' => quoted = !quoted,
            b';' | b'#' if !quoted => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    let v = raw[..end].trim_ascii();
    match v {
        [b'"', inner @ .., b'"'] => inner,
        _ => v,
    }
}

/// An integer value (CFG-004): decimal with optional sign, or hexadecimal
/// when the second character is `x` or `X`. Parsing stops at the first
/// character that is not a digit; a value without digits is `None`.
pub fn parse_int(v: &[u8]) -> Option<i64> {
    let (negative, digits) = match v {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, v),
    };
    let (radix, digits) = match digits {
        [_, b'x' | b'X', rest @ ..] => (16, rest),
        _ => (10, digits),
    };
    let mut n: i64 = 0;
    let mut any = false;
    for &b in digits {
        let Some(d) = (b as char).to_digit(radix) else {
            break;
        };
        n = n.checked_mul(i64::from(radix))?.checked_add(i64::from(d))?;
        any = true;
    }
    any.then_some(if negative { -n } else { n })
}

/// A boolean value (CFG-005), decided by its first character.
pub fn parse_bool(v: &[u8]) -> Option<bool> {
    match v.first()? {
        b'1' | b'y' | b'Y' | b't' | b'T' => Some(true),
        b'0' | b'n' | b'N' | b'f' | b'F' => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &[u8] = b"; comment\r\n\
        # another\n\
        Stray = before section\n\
        [scsi]\r\n\
        System = MacPlus ; trailing\n\
        Vendor=\"QUAN;TUM\" # quoted semicolon\n\
        Product : \"  spaced  \"\n\
        Empty =\n\
        MaxSyncSpeed=0x0A\n\
        Neg=-12\n\
        Junk=12abc\n\
        NoDigits=abc\n\
        Flag=yes\n\
        Other=maybe\n\
        [ SCSI3 ]\n\
        Type=2\n\
        [scsi]\n\
        Late=1\n\
        Vendor=SECOND\n";

    fn ini() -> Ini<'static> {
        Ini::new(TEXT)
    }

    #[test]
    fn cfg_003_sections_and_keys_are_case_insensitive() {
        assert_eq!(ini().get("SCSI", "system"), Some(&b"MacPlus"[..]));
        assert_eq!(ini().get("scsi3", "TYPE"), Some(&b"2"[..]));
        assert!(ini().has_section("Scsi3"));
        assert!(!ini().has_section("SCSI4"));
    }

    #[test]
    fn cfg_003_comments_quotes_and_separators() {
        assert_eq!(ini().get("SCSI", "Vendor"), Some(&b"QUAN;TUM"[..]));
        assert_eq!(ini().get("SCSI", "Product"), Some(&b"  spaced  "[..]));
        assert_eq!(ini().get("", "Stray"), Some(&b"before section"[..]));
    }

    #[test]
    fn cfg_003_first_entry_wins_and_sections_may_repeat() {
        assert_eq!(ini().get("SCSI", "Vendor"), Some(&b"QUAN;TUM"[..]));
        assert_eq!(ini().get("SCSI", "Late"), Some(&b"1"[..]));
    }

    #[test]
    fn cfg_004_integers() {
        assert_eq!(ini().get_int("SCSI", "MaxSyncSpeed"), Some(10));
        assert_eq!(ini().get_int("SCSI", "Neg"), Some(-12));
        assert_eq!(ini().get_int("SCSI", "Junk"), Some(12));
        assert_eq!(ini().get_int("SCSI", "NoDigits"), None);
        assert_eq!(ini().get_int("SCSI", "Empty"), None);
        assert_eq!(ini().get_int("SCSI", "Missing"), None);
        assert_eq!(parse_int(b"0X1f"), Some(31));
        assert_eq!(parse_int(b"99999999999999999999"), None);
    }

    #[test]
    fn cfg_005_booleans() {
        assert_eq!(ini().get_bool("SCSI", "Flag"), Some(true));
        assert_eq!(ini().get_bool("SCSI", "Other"), None);
        for t in [&b"1"[..], b"y", b"Yes", b"true", b"T"] {
            assert_eq!(parse_bool(t), Some(true));
        }
        for f in [&b"0"[..], b"n", b"No", b"false", b"F"] {
            assert_eq!(parse_bool(f), Some(false));
        }
    }

    #[test]
    fn cfg_003_long_lines() {
        let mut text = b"[SCSI]\nDir=/".to_vec();
        text.extend(core::iter::repeat_n(b'a', 600));
        let ini = Ini::new(&text);
        assert_eq!(ini.get("SCSI", "Dir").unwrap().len(), 601);
    }
}
