//! The request of a card conversion across the restart that runs it
//! (SCF-81, SCF-85, PLT-057b): the web interface or the console writes
//! it to the card, and the next start-up plans or runs the conversion
//! before the card is loaded.
//!
//! One item per line:
//!
//! ```text
//! to native              the target mode
//! keep-protocol          SCF-88's option
//! keep <name>            a name to keep, up to KEEP_MAX lines
//! run <fingerprint>      run the plan shown; without it, plan only
//! console                asked on the console
//! ```

use crate::settings::CardMode;

/// The request on the card.
pub const REQUEST: &[u8] = b"/spork-convert.req";
/// Most names a request keeps.
pub const KEEP_MAX: usize = 8;
/// Longest name a request keeps.
pub const KEEP_BYTES: usize = 96;
/// Longest request text.
pub const REQUEST_BYTES: usize = 64 + KEEP_MAX * (KEEP_BYTES + 6);

/// A conversion request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request<'a> {
    pub target: CardMode,
    pub keep_protocol: bool,
    pub keep: heapless::Vec<&'a [u8], KEEP_MAX>,
    /// The fingerprint of the plan shown, for a run; `None` plans only.
    pub run: Option<u32>,
    pub console: bool,
}

impl<'a> Request<'a> {
    /// Writes the request text into `out`; its length, or `None` when a
    /// name is too long or holds a line break.
    pub fn write(&self, out: &mut [u8]) -> Option<usize> {
        let mut w = Writer { out, len: 0 };
        w.put(b"to ")?;
        w.put(self.target.toml_name().as_bytes())?;
        w.put(b"\n")?;
        if self.keep_protocol {
            w.put(b"keep-protocol\n")?;
        }
        for k in &self.keep {
            if k.len() > KEEP_BYTES || k.iter().any(|&b| b == b'\n' || b == b'\r') {
                return None;
            }
            w.put(b"keep ")?;
            w.put(k)?;
            w.put(b"\n")?;
        }
        if let Some(f) = self.run {
            let mut digits = [0u8; 10];
            let mut n = f;
            let mut i = digits.len();
            loop {
                i -= 1;
                digits[i] = b'0' + (n % 10) as u8;
                n /= 10;
                if n == 0 {
                    break;
                }
            }
            w.put(b"run ")?;
            w.put(&digits[i..])?;
            w.put(b"\n")?;
        }
        if self.console {
            w.put(b"console\n")?;
        }
        Some(w.len)
    }

    /// Reads a request text; `None` when it is not one.
    pub fn parse(text: &'a [u8]) -> Option<Self> {
        let mut target = None;
        let mut r = Request {
            target: CardMode::Compatible,
            keep_protocol: false,
            keep: heapless::Vec::new(),
            run: None,
            console: false,
        };
        for line in text.split(|&b| b == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() {
                continue;
            }
            let (word, rest) = match line.iter().position(|&b| b == b' ') {
                Some(i) => (&line[..i], &line[i + 1..]),
                None => (line, &b""[..]),
            };
            match word {
                b"to" => {
                    target = Some(match rest {
                        b"native" => CardMode::Native,
                        b"compatible" => CardMode::Compatible,
                        _ => return None,
                    })
                }
                b"keep-protocol" => r.keep_protocol = true,
                b"keep" if !rest.is_empty() && rest.len() <= KEEP_BYTES => {
                    r.keep.push(rest).ok()?;
                }
                b"run" => r.run = Some(core::str::from_utf8(rest).ok()?.parse().ok()?),
                b"console" => r.console = true,
                _ => return None,
            }
        }
        r.target = target?;
        Some(r)
    }
}

struct Writer<'b> {
    out: &'b mut [u8],
    len: usize,
}

impl Writer<'_> {
    fn put(&mut self, b: &[u8]) -> Option<()> {
        let end = self.len + b.len();
        self.out.get_mut(self.len..end)?.copy_from_slice(b);
        self.len = end;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request<'a>(keep: &[&'a [u8]], run: Option<u32>) -> Request<'a> {
        Request {
            target: CardMode::Native,
            keep_protocol: true,
            keep: keep.iter().copied().collect(),
            run,
            console: true,
        }
    }

    #[test]
    fn scf_81_request_round_trip() {
        let r = request(&[b"HD10_512.hda", b"my disk.img"], Some(4_294_967_295));
        let mut buf = [0u8; REQUEST_BYTES];
        let n = r.write(&mut buf).unwrap();
        assert_eq!(
            &buf[..n],
            b"to native\nkeep-protocol\nkeep HD10_512.hda\nkeep my disk.img\nrun 4294967295\nconsole\n"
        );
        assert_eq!(Request::parse(&buf[..n]), Some(r));
    }

    #[test]
    fn scf_81_plan_request_without_run() {
        let r = Request::parse(b"to compatible\r\n").unwrap();
        assert_eq!(r.target, CardMode::Compatible);
        assert_eq!(r.run, None);
        assert!(!r.console && !r.keep_protocol && r.keep.is_empty());
    }

    #[test]
    fn scf_81_request_refuses_what_it_cannot_carry() {
        let long = [b'a'; KEEP_BYTES + 1];
        let mut buf = [0u8; REQUEST_BYTES];
        assert_eq!(request(&[&long], None).write(&mut buf), None);
        assert_eq!(request(&[b"a\nb"], None).write(&mut buf), None);
        assert_eq!(Request::parse(b"keep x\n"), None, "no target");
        assert_eq!(Request::parse(b"to native\nformat\n"), None);
        assert_eq!(Request::parse(b"to native\nrun x\n"), None);
    }

    #[test]
    fn scf_81_most_names_fit_the_request() {
        let name = [b'n'; KEEP_BYTES];
        let keep = [&name[..]; KEEP_MAX];
        let mut buf = [0u8; REQUEST_BYTES];
        let n = request(&keep, Some(1)).write(&mut buf).unwrap();
        assert_eq!(Request::parse(&buf[..n]).unwrap().keep.len(), KEEP_MAX);
    }
}
