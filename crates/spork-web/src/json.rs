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

/// Formats a text and keeps its bytes from `at` on that fit `buf`,
/// ending at a character boundary, and counts the whole text's length:
/// one piece of an answer longer than the mailbox (WEB-56). The text
/// built again with `at` set to the end of a piece continues it.
pub struct Window<'b> {
    buf: &'b mut [u8],
    at: usize,
    /// Bytes of the text so far.
    pub total: usize,
    /// Bytes kept in `buf`.
    pub len: usize,
    full: bool,
}

impl<'b> Window<'b> {
    pub fn new(buf: &'b mut [u8], at: usize) -> Self {
        Window {
            buf,
            at,
            total: 0,
            len: 0,
            full: false,
        }
    }
}

impl Write for Window<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let start = self.total;
        self.total += s.len();
        if self.full || self.total <= self.at {
            return Ok(());
        }
        let piece = &s.as_bytes()[self.at.saturating_sub(start)..];
        let room = self.buf.len() - self.len;
        let mut n = piece.len().min(room);
        if n < piece.len() {
            // UTF-8 continuation bytes are 0b10xx_xxxx.
            while n > 0 && piece[n] & 0xc0 == 0x80 {
                n -= 1;
            }
            self.full = true;
        }
        self.buf[self.len..self.len + n].copy_from_slice(&piece[..n]);
        self.len += n;
        Ok(())
    }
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

    /// The pieces of `text` in windows of `cap` bytes, joined, and their
    /// number.
    fn pieces(text: &str, cap: usize) -> (String, usize) {
        let mut out = String::new();
        let mut buf = std::vec![0u8; cap];
        let (mut at, mut n) = (0, 0);
        loop {
            let mut w = Window::new(&mut buf, at);
            // Written in small pieces, as the formatters do.
            for c in text.split_inclusive(',') {
                let _ = w.write_str(c);
            }
            assert_eq!(w.total, text.len());
            let len = w.len;
            out.push_str(core::str::from_utf8(&buf[..len]).unwrap());
            n += 1;
            at += len;
            if at >= text.len() {
                return (out, n);
            }
            assert!(len > 0);
        }
    }

    #[test]
    fn web_56_pieces_join_to_the_whole_answer() {
        let text = "{\"a\":\"caf\u{e9}\",\"b\":[1,2,3],\"c\":\"\u{20ac}\u{1f600}x\"}";
        for cap in 4..text.len() + 2 {
            let (joined, n) = pieces(text, cap);
            assert_eq!(joined, text, "cap {cap}");
            assert_eq!(n == 1, cap >= text.len(), "cap {cap}");
        }
    }

    #[test]
    fn web_81_inquiry_fields_keep_inner_spaces() {
        assert_eq!(trimmed(b"QUANTUM  FIREBALL  "), b"QUANTUM  FIREBALL");
        assert_eq!(trimmed(b"    "), b"");
        assert_eq!(trimmed(b"1.0\0\0"), b"1.0");
    }
}
