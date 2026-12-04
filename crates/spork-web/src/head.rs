//! Reading the request header into a small buffer (WEB-16a): the request
//! line and the fields the server uses stay, every other field is dropped
//! as it arrives.

/// Header fields the server reads.
const KEPT: [&[u8]; 3] = [b"content-length", b"authorization", b"range"];

/// The header reader's state over one buffer: `buf[..kept]` holds the
/// complete lines kept so far, the bytes after it the line being read.
#[derive(Default)]
pub struct HeadReader {
    kept: usize,
    /// The rest of the current line is dropped.
    skipping: bool,
}

/// What the reader needs next.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Read more bytes into `buf[have..]`.
    More { have: usize },
    /// The header is complete: `buf[..end]` is the kept header up to and
    /// including the empty line, `buf[end..have]` the body bytes read
    /// with it.
    Done { end: usize, have: usize },
    /// The request line or a kept field does not fit the buffer.
    TooLarge,
}

impl HeadReader {
    /// Takes the bytes in `buf[..have]`, of which those from the last
    /// `More` on are new, and drops the fields the server does not use.
    pub fn step(&mut self, buf: &mut [u8], mut have: usize) -> Step {
        loop {
            let Some(nl) = buf[self.kept..have].iter().position(|&b| b == b'\n') else {
                if self.skipping {
                    return Step::More { have: self.kept };
                }
                if have < buf.len() {
                    return Step::More { have };
                }
                if self.kept == 0 || wanted(&buf[self.kept..have]) {
                    return Step::TooLarge;
                }
                self.skipping = true;
                return Step::More { have: self.kept };
            };
            let line = self.kept..self.kept + nl + 1;
            let keep = !self.skipping && (self.kept == 0 || nl <= 1 || wanted(&buf[line.clone()]));
            if self.skipping || !keep {
                self.skipping = false;
                buf.copy_within(line.end..have, line.start);
                have -= line.len();
                continue;
            }
            self.kept = line.end;
            if line.start > 0 && nl <= 1 {
                return Step::Done {
                    end: line.end,
                    have,
                };
            }
        }
    }
}

/// The line starts with the name of a field the server reads.
fn wanted(line: &[u8]) -> bool {
    let name = match line.iter().position(|&b| b == b':') {
        Some(c) => &line[..c],
        None => return false,
    };
    let name = name.trim_ascii();
    KEPT.iter().any(|k| name.eq_ignore_ascii_case(k))
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    /// Feeds `input` in pieces of `chunk` bytes into a buffer of `size`.
    fn read(input: &[u8], size: usize, chunk: usize) -> Result<(Vec<u8>, Vec<u8>), ()> {
        let mut buf = std::vec![0u8; size];
        let mut r = HeadReader::default();
        let mut have = 0;
        let mut at = 0;
        loop {
            let n = chunk.min(size - have).min(input.len() - at);
            buf[have..have + n].copy_from_slice(&input[at..at + n]);
            at += n;
            match r.step(&mut buf, have + n) {
                Step::More { have: h } => {
                    have = h;
                    assert!(at < input.len(), "input ended");
                }
                Step::Done { end, have } => {
                    return Ok((buf[..end].to_vec(), buf[end..have].to_vec()));
                }
                Step::TooLarge => return Err(()),
            }
        }
    }

    #[test]
    fn web_16a_drops_unused_fields_and_keeps_the_body() {
        let input =
            b"POST /api/x HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\nCookie: x=1\r\n\r\nabc";
        for chunk in [1, 2, 7, 1000] {
            let (head, body) = read(input, 256, chunk).unwrap();
            assert_eq!(head, b"POST /api/x HTTP/1.1\r\nContent-Length: 3\r\n\r\n");
            assert!(b"abc".starts_with(&body));
        }
    }

    #[test]
    fn web_16a_a_cookie_longer_than_the_buffer_is_dropped() {
        let mut input = b"GET / HTTP/1.1\r\nCookie: ".to_vec();
        input.extend(std::iter::repeat_n(b'x', 5000));
        input.extend(b"\r\nAuthorization: Basic eDp5\r\nAccept: */*\r\n\r\n");
        for chunk in [1, 13, 100, 1024] {
            let (head, body) = read(&input, 64, chunk).unwrap();
            assert_eq!(head, b"GET / HTTP/1.1\r\nAuthorization: Basic eDp5\r\n\r\n");
            assert!(body.is_empty());
        }
    }

    #[test]
    fn web_16a_a_request_line_longer_than_the_buffer_is_too_large() {
        let mut input = b"GET /".to_vec();
        input.extend(std::iter::repeat_n(b'a', 100));
        input.extend(b" HTTP/1.1\r\n\r\n");
        assert!(read(&input, 64, 10).is_err());
    }

    #[test]
    fn web_16a_a_kept_field_longer_than_the_buffer_is_too_large() {
        let mut input = b"GET / HTTP/1.1\r\nAuthorization: Basic ".to_vec();
        input.extend(std::iter::repeat_n(b'a', 100));
        input.extend(b"\r\n\r\n");
        assert!(read(&input, 64, 10).is_err());
    }
}
