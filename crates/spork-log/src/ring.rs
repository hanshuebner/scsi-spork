//! The RAM ring buffer of the log (PLT-070).

/// The last `N` bytes logged. Positions count every byte logged since
/// start, so a reader that kept a position learns what it missed when the
/// buffer wrapped past it.
pub struct Ring<const N: usize> {
    buf: [u8; N],
    end: u64,
}

/// The bytes logged since a position, as one or two slices.
#[derive(Debug, PartialEq, Eq)]
pub struct Unread<'a> {
    /// Position of the first byte of `first`.
    pub start: u64,
    /// Bytes logged after the position that the buffer no longer holds.
    pub lost: u64,
    pub first: &'a [u8],
    pub second: &'a [u8],
}

impl Unread<'_> {
    pub fn len(&self) -> usize {
        self.first.len() + self.second.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<const N: usize> Ring<N> {
    pub const fn new() -> Self {
        Ring {
            buf: [0; N],
            end: 0,
        }
    }

    /// Position after the last byte logged.
    pub fn end(&self) -> u64 {
        self.end
    }

    /// Appends `data`; the oldest bytes give way.
    pub fn push(&mut self, data: &[u8]) {
        let skipped = data.len().saturating_sub(N);
        let data = &data[skipped..];
        self.end += skipped as u64;
        let at = (self.end % N as u64) as usize;
        let n = data.len().min(N - at);
        self.buf[at..at + n].copy_from_slice(&data[..n]);
        self.buf[..data.len() - n].copy_from_slice(&data[n..]);
        self.end += data.len() as u64;
    }

    /// The bytes from position `from` to the end.
    pub fn since(&self, from: u64) -> Unread<'_> {
        let oldest = self.end.saturating_sub(N as u64);
        let start = from.clamp(oldest, self.end);
        let len = (self.end - start) as usize;
        let at = (start % N as u64) as usize;
        let n = len.min(N - at);
        Unread {
            start,
            lost: start - from.min(start),
            first: &self.buf[at..at + n],
            second: &self.buf[..len - n],
        }
    }

    /// Where a reader at `from` continues (PLT-075): `from` while the
    /// buffer still holds it; after a reader fell behind, the start of
    /// the first line beginning at least `SKIP` bytes past the oldest
    /// byte held, or the end when no line break follows.
    pub fn resume(&self, from: u64) -> u64 {
        const SKIP: u64 = 512;
        let oldest = self.end.saturating_sub(N as u64);
        if from >= oldest {
            return from.min(self.end);
        }
        let u = self.since((oldest + SKIP).min(self.end));
        u.first
            .iter()
            .chain(u.second)
            .position(|&b| b == b'\n')
            .map_or(self.end, |i| u.start + i as u64 + 1)
    }

    /// Copies the bytes from position `from` (or the oldest one held)
    /// into `out`; the number copied.
    pub fn read(&self, from: u64, out: &mut [u8]) -> usize {
        let u = self.since(from);
        let a = u.first.len().min(out.len());
        out[..a].copy_from_slice(&u.first[..a]);
        let b = u.second.len().min(out.len() - a);
        out[a..a + b].copy_from_slice(&u.second[..b]);
        a + b
    }
}

impl<const N: usize> Default for Ring<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn joined(u: &Unread<'_>) -> Vec<u8> {
        [u.first, u.second].concat()
    }

    #[test]
    fn plt_070_ring_keeps_the_last_n_bytes() {
        let mut r = Ring::<8>::new();
        r.push(b"abc");
        assert_eq!(joined(&r.since(0)), b"abc");
        assert_eq!(r.since(0).lost, 0);
        r.push(b"defgh");
        assert_eq!(joined(&r.since(0)), b"abcdefgh");
        r.push(b"ij");
        let u = r.since(0);
        assert_eq!(joined(&u), b"cdefghij");
        assert_eq!((u.start, u.lost), (2, 2));
        assert_eq!(u.first, b"cdefgh");
        assert_eq!(u.second, b"ij");
        assert_eq!(joined(&r.since(7)), b"hij");
        assert!(r.since(10).is_empty());
        assert_eq!(r.end(), 10);
        let mut out = [0u8; 5];
        assert_eq!(r.read(5, &mut out), 5);
        assert_eq!(&out, b"fghij");
        assert_eq!(r.read(0, &mut out[..3]), 3);
        assert_eq!(&out[..3], b"cde");
    }

    #[test]
    fn plt_075_reader_behind_skips_to_a_line_start() {
        let mut r = Ring::<1024>::new();
        assert_eq!(r.resume(0), 0);
        let line = b"0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuv\r\n";
        assert_eq!(line.len(), 70);
        for _ in 0..30 {
            r.push(line);
        }
        // 2100 bytes logged; the buffer holds 1076..2100.
        assert_eq!(r.resume(1500), 1500);
        assert_eq!(r.resume(5000), 2100);
        let at = r.resume(3);
        assert_eq!(at % 70, 0);
        assert!((1076 + 512..1076 + 512 + 70).contains(&at));
        r.push(b"no line break at the end");
        assert_eq!(r.resume(0) % 70, 0);
        let mut s = Ring::<1024>::new();
        s.push(&[b'x'; 2000]);
        assert_eq!(s.resume(0), 2000);
    }

    #[test]
    fn plt_070_push_longer_than_the_ring() {
        let mut r = Ring::<4>::new();
        r.push(b"x");
        r.push(b"0123456789");
        let u = r.since(0);
        assert_eq!(joined(&u), b"6789");
        assert_eq!((u.start, u.lost, r.end()), (7, 7, 11));
    }
}
