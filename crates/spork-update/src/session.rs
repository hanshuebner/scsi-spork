//! An uploaded image from its first piece to the verdict (WEB-172f,
//! PLT-114, PLT-114b): the checks as the pieces arrive, the signature
//! a step at a time afterwards, and the answer of `GET
//! /api/firmware/check`. The firmware and the web simulator share it.

use core::fmt::{self, Write};

use crate::check::{Check, Expect, Signed, Verdict};
use crate::ed25519::Verify;
use crate::record::Record;
use crate::sig::Key;

/// Where the image stands.
// One instance per board: the verifier's state stays inline (no heap).
#[allow(clippy::large_enum_variant)]
enum Stage {
    /// Pieces arrive.
    Receiving,
    /// Every byte is in; the signature is checked a step at a time.
    Verifying(u32, Verify),
    /// Checked.
    Checked(Signed),
    /// Refused, with the reason.
    Refused(&'static str),
}

/// The check of one upload.
pub struct Session {
    check: Check,
    total: u64,
    sha256: Option<[u8; 32]>,
    verdict: Option<Verdict>,
    stage: Stage,
}

/// What a step of the signature check did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing to check.
    Idle,
    /// A step; more follow.
    Busy,
    /// The check ended with this verdict.
    Done(Signed),
}

impl Session {
    /// A new upload of `total` bytes; `sha256` is the feed's (WEB-172f),
    /// absent for a file from the computer.
    pub fn new(total: u64, sha256: Option<[u8; 32]>) -> Self {
        Session {
            check: Check::new(),
            total,
            sha256,
            verdict: None,
            stage: Stage::Receiving,
        }
    }

    /// Takes the piece at `at`: the reason when the image is refused,
    /// which ends the upload.
    #[inline(never)]
    pub fn piece(
        &mut self,
        expect: &Expect<'_>,
        keys: &[Key],
        at: u64,
        body: &[u8],
    ) -> Result<(), &'static str> {
        if !matches!(self.stage, Stage::Receiving) {
            return Err("the image is already complete; start again");
        }
        if let Err(p) = self.check.feed(expect, at, body, self.total) {
            self.stage = Stage::Refused(p.text());
            return Err(p.text());
        }
        if self.check.pos() == self.total {
            match self.check.finish(self.sha256.as_ref()) {
                Ok(v) => {
                    self.stage = match v.verifier(keys) {
                        Ok((key, verify)) => Stage::Verifying(key, verify),
                        Err(s) => Stage::Checked(s),
                    };
                    self.verdict = Some(v);
                }
                Err(p) => {
                    self.stage = Stage::Refused(p.text());
                    return Err(p.text());
                }
            }
        }
        Ok(())
    }

    /// One step of the signature check (one bit of its scalars).
    #[inline(never)]
    pub fn step(&mut self) -> Step {
        let Stage::Verifying(key, v) = &mut self.stage else {
            return Step::Idle;
        };
        match v.step(1) {
            None => Step::Busy,
            Some(ok) => {
                let signed = if ok {
                    Signed::Release(*key)
                } else {
                    Signed::Invalid
                };
                self.stage = Stage::Checked(signed);
                Step::Done(signed)
            }
        }
    }

    /// The image's identification record, once the first piece is in.
    pub fn record(&self) -> Option<&Record> {
        self.check.record()
    }

    /// The image may be installed (PLT-114, PLT-114b): its record, or why
    /// not. `unsigned_allowed` is `[web] allow-unsigned-firmware`.
    pub fn ready(&self, unsigned_allowed: bool) -> Result<Record, &'static str> {
        let Some(v) = self.verdict.as_ref() else {
            return Err(match self.stage {
                Stage::Refused(why) => why,
                _ => "the image is not complete",
            });
        };
        match self.stage {
            Stage::Checked(Signed::Release(_)) => Ok(v.record),
            Stage::Checked(_) if unsigned_allowed => Ok(v.record),
            Stage::Checked(_) => Err("This image is not signed as a scsi-spork release"),
            Stage::Verifying(..) => Err("the signature is still being checked"),
            Stage::Refused(why) => Err(why),
            Stage::Receiving => Err("the image is not complete"),
        }
    }

    /// The answer of `GET /api/firmware/check` (WEB-172f); `running` is
    /// the running firmware's version.
    pub fn json(&self, w: &mut impl Write, running: &str, unsigned_allowed: bool) -> fmt::Result {
        let state = match self.stage {
            Stage::Receiving => "receiving",
            Stage::Verifying(..) => "checking",
            Stage::Checked(_) => "checked",
            Stage::Refused(_) => "refused",
        };
        write!(
            w,
            "{{\"state\":\"{state}\",\"received\":{},\"size\":{},\"running\":",
            self.check.pos(),
            self.total
        )?;
        string(w, running)?;
        if let Some(r) = self.check.record() {
            w.write_str(",\"version\":")?;
            string(w, r.version())?;
            w.write_str(",\"chip\":")?;
            string(w, r.chip())?;
            w.write_str(",\"family\":")?;
            string(w, r.family())?;
            write!(w, ",\"length\":{}", r.len)?;
        }
        match self.stage {
            Stage::Checked(s) => {
                let (signed, key) = match s {
                    Signed::Release(k) => ("release", k),
                    Signed::Unsigned => ("unsigned", 0),
                    Signed::Invalid => ("invalid", 0),
                };
                let allowed = matches!(s, Signed::Release(_)) || unsigned_allowed;
                write!(
                    w,
                    ",\"signed\":\"{signed}\",\"key\":{key},\"allowed\":{allowed}"
                )?;
            }
            Stage::Refused(why) => {
                w.write_str(",\"error\":")?;
                string(w, why)?;
            }
            _ => {}
        }
        w.write_str("}")
    }
}

/// The answer of `GET /api/firmware/check` without an upload.
pub const NONE_JSON: &str = "{\"state\":\"none\"}";

/// How a verdict reads in the log.
pub fn signed_text(s: Signed) -> &'static str {
    match s {
        Signed::Release(_) => "signed release",
        Signed::Unsigned => "not signed",
        Signed::Invalid => "signature not valid",
    }
}

/// The SHA-256 of 64 hex digits (the query's `sha256=`).
pub fn sha256_of_hex(hex: &[u8]) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = (digit(hex[2 * i])? << 4) | digit(hex[2 * i + 1])?;
    }
    Some(out)
}

/// `s` as a JSON string.
fn string(w: &mut impl Write, s: &str) -> fmt::Result {
    w.write_char('"')?;
    for c in s.chars() {
        match c {
            '"' => w.write_str("\\\"")?,
            '\\' => w.write_str("\\\\")?,
            c if (c as u32) < 0x20 => write!(w, "\\u{:04x}", c as u32)?,
            c => w.write_char(c)?,
        }
    }
    w.write_char('"')
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn web_172f_sha256_of_hex() {
        let hex = b"00ff".repeat(16);
        let d = sha256_of_hex(&hex).unwrap();
        assert_eq!(d[0], 0);
        assert_eq!(d[1], 0xff);
        assert!(sha256_of_hex(b"00").is_none());
        assert!(sha256_of_hex(&b"zz".repeat(32)).is_none());
    }

    #[test]
    fn web_172f_json_escapes() {
        let mut s = std::string::String::new();
        string(&mut s, "a\"b\\c\n").unwrap();
        assert_eq!(s, "\"a\\\"b\\\\c\\u000a\"");
    }
}
