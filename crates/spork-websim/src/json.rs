//! JSON text into buffers of the firmware's sizes.

use core::fmt;

/// A text of at most `cap` bytes. A piece that does not fit is refused
/// whole and the writer remembers it, as the firmware's writers into its
/// mailbox and snapshot do: an answer that outgrows the device's buffer
/// comes out the same way here.
pub struct Cap {
    pub s: String,
    cap: usize,
    pub overflow: bool,
}

impl Cap {
    pub fn new(cap: usize) -> Self {
        Cap {
            s: String::new(),
            cap,
            overflow: false,
        }
    }

    pub fn len(&self) -> usize {
        self.s.len()
    }

    pub fn is_empty(&self) -> bool {
        self.s.is_empty()
    }
}

impl fmt::Write for Cap {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.s.len() + s.len() > self.cap {
            self.overflow = true;
            return Err(fmt::Error);
        }
        self.s.push_str(s);
        Ok(())
    }
}

/// `bytes` as a JSON string.
pub fn string(bytes: &[u8]) -> String {
    let mut s = String::new();
    spork_web::json::string(&mut s, bytes);
    s
}

/// The value of `key` in a query string.
pub fn query<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| {
        kv.split_once('=')
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
    })
}

/// A query value with `%XX` and `+` decoded.
pub fn query_text(q: &str, key: &str) -> Option<String> {
    let v = query(q, key)?;
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let h = core::str::from_utf8(&b[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                match h {
                    Some(c) => {
                        out.push(c);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// The JSON escape of a log or file text as `respond_text` of
/// `firmware/src/web/http.rs` writes it: `\n`, `\r`, `\t`, `\"` and `\\`
/// short, other control characters as `\u00XX`, valid UTF-8 kept,
/// invalid bytes as `?`.
pub fn escape_text(out: &mut String, input: &[u8]) {
    let mut i = 0;
    while i < input.len() {
        let b = input[i];
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x00..=0x1f | 0x7f => {
                let _ = core::fmt::Write::write_fmt(out, format_args!("\\u00{b:02x}"));
            }
            0x20..=0x7e => out.push(char::from(b)),
            _ => {
                let n = match b {
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf4 => 4,
                    _ => 0,
                };
                match input
                    .get(i..i + n)
                    .and_then(|s| core::str::from_utf8(s).ok())
                {
                    Some(s) if n > 0 => {
                        out.push_str(s);
                        i += n;
                        continue;
                    }
                    _ => out.push('?'),
                }
            }
        }
        i += 1;
    }
}
