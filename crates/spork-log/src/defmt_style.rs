//! Text from a defmt format string and its arguments, for log macros
//! that feed defmt and the text log from one call site.
//!
//! A macro turns each argument into an [`Arg`] by method resolution on
//! `(&&Wrap(&arg)).arg()` with [`ViaBytes`] and [`ViaDebug`] in scope:
//! byte slices become [`Arg::Bytes`], every other argument is shown by
//! its `Debug` implementation.
//!
//! Placeholders: `{=[u8]:a}` shows bytes as text ([`Text`]), other byte
//! arguments are hex bytes ([`Bytes`]); a hint `x` or `X` (`{:02x}`,
//! `{=u8:x}`) shows a number as `0x` and upper-case hex digits, padded to
//! the given width; `{{` and `}}` are braces.

use core::fmt::{self, Debug, Display, Write};

use crate::{Bytes, Text};

/// An argument of a log line.
#[derive(Clone, Copy)]
pub enum Arg<'a> {
    Bytes(&'a [u8]),
    Debug(&'a dyn Debug),
}

/// The reference an argument expression is wrapped in for method
/// resolution.
pub struct Wrap<'a, T: ?Sized>(pub &'a T);

/// Byte slices; preferred by method resolution, its receiver needs no
/// auto-reference.
pub trait ViaBytes<'a> {
    fn arg(&self) -> Arg<'a>;
}

/// Every argument with a `Debug` implementation.
pub trait ViaDebug<'a> {
    fn arg(&self) -> Arg<'a>;
}

impl<'a> ViaBytes<'a> for &Wrap<'a, &'a [u8]> {
    fn arg(&self) -> Arg<'a> {
        Arg::Bytes(self.0)
    }
}

impl<'a, T: Debug + 'a> ViaDebug<'a> for Wrap<'a, T> {
    fn arg(&self) -> Arg<'a> {
        Arg::Debug(self.0)
    }
}

/// A defmt format string with its arguments, displayed as text.
pub struct DefmtStyle<'a> {
    fmt: &'a str,
    args: &'a [Arg<'a>],
}

impl<'a> DefmtStyle<'a> {
    pub fn new(fmt: &'a str, args: &'a [Arg<'a>]) -> Self {
        DefmtStyle { fmt, args }
    }
}

impl Display for DefmtStyle<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut args = self.args.iter();
        let mut rest = self.fmt;
        while let Some(i) = rest.find(['{', '}']) {
            f.write_str(&rest[..i])?;
            let brace = rest.as_bytes()[i];
            rest = &rest[i + 1..];
            if rest.as_bytes().first() == Some(&brace) {
                f.write_char(char::from(brace))?;
                rest = &rest[1..];
                continue;
            }
            if brace == b'}' {
                f.write_char('}')?;
                continue;
            }
            let Some(close) = rest.find('}') else {
                f.write_char('{')?;
                continue;
            };
            let spec = &rest[..close];
            rest = &rest[close + 1..];
            match args.next() {
                Some(arg) => placeholder(f, spec, *arg)?,
                None => f.write_str("{?}")?,
            }
        }
        f.write_str(rest)
    }
}

/// One placeholder: `spec` is the text between the braces.
fn placeholder(f: &mut fmt::Formatter<'_>, spec: &str, arg: Arg<'_>) -> fmt::Result {
    let hint = spec.rsplit_once(':').map_or("", |(_, h)| h);
    match arg {
        Arg::Bytes(b) if hint == "a" => write!(f, "{}", Text(b)),
        Arg::Bytes(b) => write!(f, "{}", Bytes(b)),
        Arg::Debug(d) if hint.ends_with(['x', 'X']) => {
            let width: usize = hint
                .trim_start_matches(['#', '0'])
                .trim_end_matches(['x', 'X'])
                .parse()
                .unwrap_or(0);
            write!(f, "0x{d:0width$X?}")
        }
        Arg::Debug(d) => write!(f, "{d:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::format;
    use std::string::String;

    /// What a log macro builds from a defmt call site.
    macro_rules! text {
        ($fmt:literal $(, $arg:expr)* $(,)?) => {{
            #[allow(unused_imports)]
            use $crate::defmt_style::{ViaBytes as _, ViaDebug as _};
            format!("{}", DefmtStyle::new($fmt, &[$((&&Wrap(&$arg)).arg()),*]))
        }};
    }

    #[derive(Debug)]
    enum BusError {
        Timeout,
    }

    #[test]
    fn plt_071_engine_call_sites() {
        let buf = [0x12u8, 0, 0, 0, 0x24, 0, 0, 0];
        let len = 6;
        let id = 3u8;
        let initiator = 7u8;
        assert_eq!(
            text!("ID {} from {}: CDB {=[u8]:02x}", id, initiator, &buf[..len]),
            "ID 3 from 7: CDB 12 00 00 00 24 00"
        );
        let (key, asc, ascq, info) = (2u8, 0x3Au8, 0u8, 0u32);
        assert_eq!(
            text!(
                "ID {}: CHECK CONDITION, sense key {=u8:02x} ASC {=u8:02x} ASCQ {=u8:02x}, filemark {} EOM {} ILI {}, information {=u32}",
                id,
                key,
                asc,
                ascq,
                false,
                false,
                false,
                info
            ),
            "ID 3: CHECK CONDITION, sense key 0x02 ASC 0x3A ASCQ 0x00, filemark false EOM false ILI false, information 0"
        );
        assert_eq!(
            text!(
                "ID {}: CDB {=[u8]:02x} ended with bus error {}",
                id,
                &buf[..len],
                BusError::Timeout
            ),
            "ID 3: CDB 12 00 00 00 24 00 ended with bus error Timeout"
        );
        let (period, offset) = (25u8, 15u8);
        assert_eq!(
            text!("ID {}: SDTR period {} offset {}", id, period, offset),
            "ID 3: SDTR period 25 offset 15"
        );
    }

    #[test]
    fn plt_071_hints_and_braces() {
        let name: &[u8] = b"HD40.hda";
        assert_eq!(text!("{=[u8]:a} {:02x}", name, 10u8), "HD40.hda 0x0A");
        assert_eq!(text!("{=u32:08x}", 0xbeefu32), "0x0000BEEF");
        assert_eq!(text!("{{}} {} {}", 1u8), "{} 1 {?}");
        assert_eq!(text!("open {", 1u8), "open {");
        assert_eq!(text!("{=i32}", -5i32), "-5");
        let s: String = text!("plain");
        assert_eq!(s, "plain");
    }
}
