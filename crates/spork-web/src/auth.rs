//! The password of the web interface over WiFi (WEB-32), checked with
//! HTTP Basic authentication (RFC 7617): the browser asks for it once per
//! site and sends it with every request of the page. The user name is
//! not checked.

/// The `WWW-Authenticate` header line of a `401 Unauthorized` answer.
pub const CHALLENGE: &str = "WWW-Authenticate: Basic realm=\"scsi-spork\", charset=\"UTF-8\"\r\n";

/// True when the request header `head` (request line and header lines,
/// CRLF-separated) carries Basic credentials whose password is `password`.
pub fn authorized(head: &str, password: &[u8]) -> bool {
    head.split("\r\n").skip(1).any(|line| {
        let Some((name, value)) = line.split_once(':') else {
            return false;
        };
        if !name.trim().eq_ignore_ascii_case("authorization") {
            return false;
        }
        let value = value.trim();
        let Some((scheme, token)) = value.split_once(' ') else {
            return false;
        };
        if !scheme.eq_ignore_ascii_case("basic") {
            return false;
        }
        let mut buf = [0u8; 192];
        let Some(n) = base64_decode(token.trim().as_bytes(), &mut buf) else {
            return false;
        };
        let decoded = &buf[..n];
        let Some(colon) = decoded.iter().position(|&b| b == b':') else {
            return false;
        };
        same(&decoded[colon + 1..], password)
    })
}

/// Compares in time independent of where the first difference is.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn sextet(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Decodes standard base64 with optional padding into `out`; the bytes
/// written, `None` for invalid input or a full `out`.
fn base64_decode(input: &[u8], out: &mut [u8]) -> Option<usize> {
    let data = match input.iter().position(|&c| c == b'=') {
        Some(p) if input[p..].iter().all(|&c| c == b'=') && input.len() % 4 == 0 => &input[..p],
        Some(_) => return None,
        None => input,
    };
    if data.len() % 4 == 1 {
        return None;
    }
    let mut n = 0;
    for chunk in data.chunks(4) {
        let mut acc = 0u32;
        for &c in chunk {
            acc = acc << 6 | u32::from(sextet(c)?);
        }
        let bytes = chunk.len() * 6 / 8;
        acc <<= 6 * (4 - chunk.len());
        if n + bytes > out.len() {
            return None;
        }
        for i in 0..bytes {
            out[n + i] = (acc >> (16 - 8 * i)) as u8;
        }
        n += bytes;
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    fn head(auth: &str) -> std::string::String {
        std::format!("GET /api/status HTTP/1.1\r\nHost: spork.local\r\n{auth}Accept: */*\r\n\r\n")
    }

    #[test]
    fn web_32_basic_password_checked() {
        // "user:secret"
        assert!(authorized(
            &head("Authorization: Basic dXNlcjpzZWNyZXQ=\r\n"),
            b"secret"
        ));
        // Any user name, header name and scheme in any case.
        // ":secret"
        assert!(authorized(
            &head("authorization: basic OnNlY3JldA==\r\n"),
            b"secret"
        ));
        assert!(!authorized(
            &head("Authorization: Basic dXNlcjpzZWNyZXQ=\r\n"),
            b"secreT"
        ));
        assert!(!authorized(
            &head("Authorization: Basic dXNlcjpzZWNyZXQ=\r\n"),
            b"secre"
        ));
    }

    #[test]
    fn web_32_missing_or_broken_credentials_refused() {
        assert!(!authorized(&head(""), b"secret"));
        assert!(!authorized(
            &head("Authorization: Bearer abc\r\n"),
            b"secret"
        ));
        assert!(!authorized(
            &head("Authorization: Basic !!!!\r\n"),
            b"secret"
        ));
        // "secret" without a colon.
        assert!(!authorized(
            &head("Authorization: Basic c2VjcmV0\r\n"),
            b"secret"
        ));
        // The request line is not a header line.
        assert!(!authorized(
            "Authorization: Basic OnNlY3JldA==\r\n\r\n",
            b"secret"
        ));
    }

    #[test]
    fn web_32_base64_forms() {
        let mut out = [0u8; 16];
        for (enc, dec) in [
            ("", ""),
            ("YQ==", "a"),
            ("YWI=", "ab"),
            ("YWJj", "abc"),
            ("YWJjZA", "abcd"),
            ("YWJjZGU", "abcde"),
        ] {
            let n = base64_decode(enc.as_bytes(), &mut out).unwrap();
            assert_eq!(&out[..n], dec.as_bytes(), "{enc}");
        }
        assert_eq!(base64_decode(b"YQ=a", &mut out), None);
        assert_eq!(base64_decode(b"Y", &mut out), None);
        assert_eq!(base64_decode(b"YWJjYWJjYWJjYWJjYWJjYWJj", &mut out), None);
    }
}
