//! Uploads (WEB-170): the body of an upload request moves through the
//! core-0 mailbox in pieces. The mailbox holds the request's query and
//! two halves behind it: core 1 fills one while core 0 writes the other.

/// Longest query of a file request; the mailbox keeps this much room in
/// front of a piece (WEB-56).
pub const QUERY_MAX: usize = 512;

/// Bytes of a piece, one half of the mailbox behind the query: 3.5 KiB
/// in the RP2040's 8 KiB, 7.5 KiB in the RP2350's 16 KiB. A whole number
/// of sectors, so every piece but a file's last one starts and ends on a
/// sector.
pub const fn piece_len(mailbox: usize) -> usize {
    (mailbox - QUERY_MAX) / 2 / 512 * 512
}

/// Mailbox position of half `i` (0 or 1).
pub const fn half_at(mailbox: usize, i: usize) -> usize {
    QUERY_MAX + i * piece_len(mailbox)
}

/// Pieces core 1 sends in a row before it lets other requests use the
/// mailbox.
pub const HOLD_PIECES: u32 = 64;

/// One piece of a request body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    /// Position of the piece in the file.
    pub at: u64,
    /// Bytes of the piece.
    pub len: usize,
    /// The request's last piece: the card's write is completed after it.
    pub last: bool,
}

/// The pieces of a body of `len` bytes for the file from `offset` on; a
/// body of no bytes is one empty piece, so the request still reaches
/// core 0 and gets its answer.
#[derive(Clone, Debug)]
pub struct Pieces {
    at: u64,
    left: u64,
    piece: usize,
    started: bool,
}

impl Pieces {
    pub fn new(offset: u64, len: u64, mailbox: usize) -> Self {
        Self {
            at: offset,
            left: len,
            piece: piece_len(mailbox),
            started: false,
        }
    }

    /// Body bytes not yet handed out.
    pub fn left(&self) -> u64 {
        self.left
    }
}

impl Iterator for Pieces {
    type Item = Piece;

    fn next(&mut self) -> Option<Piece> {
        if self.started && self.left == 0 {
            return None;
        }
        self.started = true;
        let len = self.left.min(self.piece as u64) as usize;
        let p = Piece {
            at: self.at,
            len,
            last: len as u64 == self.left,
        };
        self.at += len as u64;
        self.left -= len as u64;
        Some(p)
    }
}

/// The rate of `bytes` moved in `ms` milliseconds, in KiB/s.
pub fn kib_per_s(bytes: u64, ms: u64) -> u64 {
    bytes * 1000 / 1024 / ms.max(1)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec::Vec;

    use super::*;

    #[test]
    fn web_56_web_170_two_pieces_fit_the_mailbox_behind_the_query() {
        assert_eq!(piece_len(8 * 1024), 3584);
        assert_eq!(piece_len(16 * 1024), 7680);
        for m in [8 * 1024, 16 * 1024] {
            assert_eq!(piece_len(m) % 512, 0);
            assert_eq!(half_at(m, 0), QUERY_MAX);
            assert!(half_at(m, 1) + piece_len(m) <= m);
        }
        let p: Vec<_> = Pieces::new(3584, 9000, 8 * 1024).collect();
        assert_eq!(
            p,
            [
                Piece {
                    at: 3584,
                    len: 3584,
                    last: false
                },
                Piece {
                    at: 7168,
                    len: 3584,
                    last: false
                },
                Piece {
                    at: 10752,
                    len: 1832,
                    last: true
                },
            ]
        );
    }

    #[test]
    fn web_170_an_empty_body_is_one_empty_piece() {
        let p: Vec<_> = Pieces::new(0, 0, 8 * 1024).collect();
        assert_eq!(
            p,
            [Piece {
                at: 0,
                len: 0,
                last: true
            }]
        );
        let p: Vec<_> = Pieces::new(0, 3584, 8 * 1024).collect();
        assert_eq!(p.len(), 1);
        assert!(p[0].last);
    }

    #[test]
    fn web_170_rate_in_kib_per_second() {
        assert_eq!(kib_per_s(1024 * 1024, 1000), 1024);
        assert_eq!(kib_per_s(700 * 1024, 1000), 700);
        assert_eq!(kib_per_s(5, 0), 4);
    }
}
