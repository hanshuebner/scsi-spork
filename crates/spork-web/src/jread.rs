//! Reads values out of a JSON text without copying it: the status
//! snapshot that `STATUS.TXT` puts into words (USB-13). The text is
//! trusted to be well formed (the firmware wrote it); a malformed one
//! reads as missing values.

use core::fmt::Write;

/// A JSON value: its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct J<'a>(pub &'a str);

fn ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// The end of the value that starts at `i`.
fn value_end(b: &[u8], i: usize) -> usize {
    match b.get(i) {
        Some(b'"') => {
            let mut k = i + 1;
            while k < b.len() {
                match b[k] {
                    b'\\' => k += 2,
                    b'"' => return k + 1,
                    _ => k += 1,
                }
            }
            b.len()
        }
        Some(b'{' | b'[') => {
            let mut depth = 0usize;
            let mut k = i;
            while k < b.len() {
                match b[k] {
                    b'"' => {
                        k = value_end(b, k);
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return k + 1;
                        }
                    }
                    _ => {}
                }
                k += 1;
            }
            b.len()
        }
        _ => {
            let mut k = i;
            while k < b.len() && !matches!(b[k], b',' | b'}' | b']') && !b[k].is_ascii_whitespace()
            {
                k += 1;
            }
            k
        }
    }
}

impl<'a> J<'a> {
    /// The member `key` of an object.
    pub fn get(self, key: &str) -> Option<J<'a>> {
        let b = self.0.as_bytes();
        if b.first() != Some(&b'{') {
            return None;
        }
        let mut i = 1;
        loop {
            i = ws(b, i);
            if b.get(i) != Some(&b'"') {
                return None;
            }
            let k_end = value_end(b, i);
            let name = &self.0[i + 1..k_end.saturating_sub(1).max(i + 1)];
            i = ws(b, k_end);
            if b.get(i) != Some(&b':') {
                return None;
            }
            i = ws(b, i + 1);
            let v_end = value_end(b, i);
            if name == key {
                return Some(J(&self.0[i..v_end]));
            }
            i = ws(b, v_end);
            if b.get(i) != Some(&b',') {
                return None;
            }
            i += 1;
        }
    }

    /// The member at `path`, keys separated by dots.
    pub fn at(self, path: &str) -> Option<J<'a>> {
        path.split('.').try_fold(self, |v, k| v.get(k))
    }

    /// The elements of an array.
    pub fn items(self) -> Items<'a> {
        let ok = self.0.as_bytes().first() == Some(&b'[');
        Items {
            text: self.0,
            at: if ok { 1 } else { self.0.len() },
        }
    }

    pub fn is_null(self) -> bool {
        self.0 == "null"
    }

    pub fn u64(self) -> Option<u64> {
        self.0.parse().ok()
    }

    pub fn i64(self) -> Option<i64> {
        self.0.parse().ok()
    }

    pub fn bool(self) -> Option<bool> {
        match self.0 {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    /// The text of a string without its quotes, escapes as written.
    pub fn raw(self) -> Option<&'a str> {
        let s = self.0.strip_prefix('"')?.strip_suffix('"')?;
        Some(s)
    }

    /// Writes a string's characters, its escapes resolved.
    pub fn text(self, w: &mut (impl Write + ?Sized)) {
        let Some(s) = self.raw() else {
            return;
        };
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                let _ = w.write_char(c);
                continue;
            }
            let c = match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some('u') => {
                    let v = chars
                        .by_ref()
                        .take(4)
                        .try_fold(0u32, |v, h| h.to_digit(16).map(|d| v << 4 | d));
                    v.and_then(char::from_u32).unwrap_or('?')
                }
                Some(c) => c,
                None => break,
            };
            let _ = w.write_char(c);
        }
    }

    /// The string equals `s` (without escapes).
    pub fn is(self, s: &str) -> bool {
        self.raw() == Some(s)
    }
}

/// The elements of an array.
pub struct Items<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Iterator for Items<'a> {
    type Item = J<'a>;

    fn next(&mut self) -> Option<J<'a>> {
        let b = self.text.as_bytes();
        let i = ws(b, self.at);
        if i >= b.len() || b[i] == b']' {
            self.at = b.len();
            return None;
        }
        let end = value_end(b, i);
        let k = ws(b, end);
        self.at = if b.get(k) == Some(&b',') {
            k + 1
        } else {
            b.len()
        };
        Some(J(&self.text[i..end]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::string::String;

    #[test]
    fn usb_13_reads_members_arrays_and_strings() {
        let j = J(r#"{"a":{"b":[1, {"c":"x\"yé"}, null]},"n":-3,"t":true, "s":"q"}"#);
        assert_eq!(j.at("n").and_then(J::i64), Some(-3));
        assert_eq!(j.get("t").and_then(J::bool), Some(true));
        let items: std::vec::Vec<_> = j.at("a.b").unwrap().items().collect();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].u64(), Some(1));
        assert!(items[2].is_null());
        let mut s = String::new();
        items[1].get("c").unwrap().text(&mut s);
        assert_eq!(s, "x\"yé");
        assert!(j.get("s").unwrap().is("q"));
        assert_eq!(j.get("missing"), None);
        assert_eq!(J("[]").items().count(), 0);
    }
}
