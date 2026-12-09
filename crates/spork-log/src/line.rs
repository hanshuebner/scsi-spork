//! One log line: the prefix of PLT-071, the message, and CRLF (PLT-070).

use core::fmt;

use crate::Level;

/// A line being built, at most `L` bytes with its CRLF; a longer message
/// is cut at a character boundary. Line breaks inside the message become
/// CRLF.
pub struct Line<const L: usize> {
    buf: [u8; L],
    len: usize,
}

/// The prefix of a line with debug or the time of day on (PLT-071):
/// `[<ms>ms] `, with the local time `[<ms>ms 2026-12-09 14:35:12.345] `
/// and `~` after it while the time is estimated, and `DBG ` for a debug
/// line.
pub fn prefix(
    level: Level,
    ms: u64,
    local: Option<(spork_time::DateTime, bool)>,
) -> impl fmt::Display {
    struct Prefix(Level, u64, Option<(spork_time::DateTime, bool)>);
    impl fmt::Display for Prefix {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "[{}ms", self.1)?;
            if let Some((t, estimated)) = self.2 {
                write!(
                    f,
                    " {}{}",
                    spork_time::Local(t),
                    if estimated { "~" } else { "" }
                )?;
            }
            f.write_str("] ")?;
            if self.0 == Level::Debug {
                f.write_str("DBG ")?;
            }
            Ok(())
        }
    }
    Prefix(level, ms, local)
}

impl<const L: usize> Line<L> {
    pub const fn new() -> Self {
        Line {
            buf: [0; L],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Ends the line with CRLF; room for it is always kept.
    pub fn finish(&mut self) {
        self.buf[self.len..self.len + 2].copy_from_slice(b"\r\n");
        self.len += 2;
    }

    /// The line so far.
    pub fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    /// The text from byte `from` to the end, without a final CRLF.
    pub fn text(&self, from: usize) -> &str {
        let b = &self.buf[from.min(self.len)..self.len];
        let b = b.strip_suffix(b"\r\n").unwrap_or(b);
        // The writer copies whole characters only.
        core::str::from_utf8(b).unwrap_or("")
    }

    fn put(&mut self, s: &str) {
        let room = (L - 2).saturating_sub(self.len);
        let mut n = s.len().min(room);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
    }
}

impl<const L: usize> Default for Line<L> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const L: usize> fmt::Write for Line<L> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut pieces = s.split('\n');
        if let Some(first) = pieces.next() {
            self.put(first.strip_suffix('\r').unwrap_or(first));
        }
        for piece in pieces {
            self.put("\r\n");
            self.put(piece.strip_suffix('\r').unwrap_or(piece));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::fmt::Write;

    #[test]
    fn plt_070_lines_end_in_crlf() {
        let mut l = Line::<32>::new();
        let unit = "disk";
        write!(l, "SCSI ID {}: {unit}", 4).unwrap();
        l.finish();
        assert_eq!(l.bytes(), b"SCSI ID 4: disk\r\n");
        assert_eq!(l.text(0), "SCSI ID 4: disk");
        l.clear();
        write!(l, "a\nb\r\nc").unwrap();
        l.finish();
        assert_eq!(l.bytes(), b"a\r\nb\r\nc\r\n");
    }

    #[test]
    fn plt_070_long_messages_are_cut_at_a_character() {
        let mut l = Line::<8>::new();
        write!(l, "abcdeäöü").unwrap();
        l.finish();
        assert_eq!(l.bytes(), "abcde\r\n".as_bytes());
        let mut l = Line::<8>::new();
        write!(l, "abcd").unwrap();
        write!(l, "ä").unwrap();
        l.finish();
        assert_eq!(l.bytes(), "abcdä\r\n".as_bytes());
    }

    #[test]
    fn plt_071_prefix_with_debug_on() {
        let mut l = Line::<64>::new();
        write!(l, "{}", prefix(Level::Info, 1234, None)).unwrap();
        let at = l.len();
        write!(l, "ready").unwrap();
        l.finish();
        assert_eq!(l.bytes(), b"[1234ms] ready\r\n");
        assert_eq!(l.text(at), "ready");
        l.clear();
        write!(l, "{}CDB", prefix(Level::Debug, 5, None)).unwrap();
        assert_eq!(l.bytes(), b"[5ms] DBG CDB");
        l.clear();
        write!(l, "{}x", prefix(Level::Warn, 0, None)).unwrap();
        assert_eq!(l.bytes(), b"[0ms] x");
    }

    #[test]
    fn plt_071_prefix_with_the_time_of_day() {
        let t = spork_time::DateTime::from_unix_ms(1_796_826_912_345);
        let mut l = Line::<96>::new();
        write!(l, "{}x", prefix(Level::Debug, 9014282, Some((t, false)))).unwrap();
        assert_eq!(l.bytes(), b"[9014282ms 2026-12-09 14:35:12.345] DBG x");
        l.clear();
        write!(l, "{}x", prefix(Level::Info, 7, Some((t, true)))).unwrap();
        assert_eq!(l.bytes(), b"[7ms 2026-12-09 14:35:12.345~] x");
    }
}
