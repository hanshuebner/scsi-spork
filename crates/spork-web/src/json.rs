//! Pieces of JSON text.

use core::fmt::Write;

/// `bytes` as a JSON string: valid UTF-8 kept, `"` and `\` escaped,
/// control characters as `\u00XX`, invalid bytes as `?`.
pub fn string(out: &mut impl Write, bytes: &[u8]) {
    let _ = out.write_char('"');
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            let _ = match c {
                '"' => out.write_str("\\\""),
                '\\' => out.write_str("\\\\"),
                '\u{0}'..='\u{1f}' | '\u{7f}' => write!(out, "\\u{:04x}", u32::from(c)),
                c => out.write_char(c),
            };
        }
        if !chunk.invalid().is_empty() {
            let _ = out.write_char('?');
        }
    }
    let _ = out.write_char('"');
}

/// `v` as a JSON number, or `null`.
pub fn opt(out: &mut impl Write, v: Option<impl core::fmt::Display>) {
    let _ = match v {
        Some(v) => write!(out, "{v}"),
        None => out.write_str("null"),
    };
}

/// An INQUIRY field as the host reads it, trailing spaces and NULs
/// dropped (WEB-81).
pub fn trimmed(b: &[u8]) -> &[u8] {
    let end = b
        .iter()
        .rposition(|&c| c != b' ' && c != 0)
        .map_or(0, |i| i + 1);
    &b[..end]
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::String;

    use super::*;

    fn s(b: &[u8]) -> String {
        let mut o = String::new();
        string(&mut o, b);
        o
    }

    #[test]
    fn web_82_paths_keep_utf8_and_escape_the_rest() {
        assert_eq!(s(b"HD/caf\xc3\xa9.hda"), "\"HD/caf\u{e9}.hda\"");
        assert_eq!(s(b"a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(s(b"x\ny\x7f"), "\"x\\u000ay\\u007f\"");
        assert_eq!(s(b"bad\xff."), "\"bad?.\"");
    }

    #[test]
    fn web_81_inquiry_fields_keep_inner_spaces() {
        assert_eq!(trimmed(b"QUANTUM  FIREBALL  "), b"QUANTUM  FIREBALL");
        assert_eq!(trimmed(b"    "), b"");
        assert_eq!(trimmed(b"1.0\0\0"), b"1.0");
    }
}
