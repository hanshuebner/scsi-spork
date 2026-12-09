//! A small DEFLATE decoder (RFC 1951) for data the firmware keeps packed
//! in flash and unpacks a block at a time: the WiFi chip's firmware,
//! which takes 231 KB raw and about 153 KB packed, in the RP2040's main
//! firmware region (PLT-120).
//!
//! [`inflate`] decodes one raw DEFLATE stream into a buffer that holds
//! its whole output; back-references reach only into that buffer. The
//! Huffman codes are decoded bit by bit from canonical code counts, which
//! needs about 1 KB of stack and no tables in RAM beyond the call.
//!
//! [`Blocks`] walks a packed file: per block a 16-bit little-endian
//! length and that many bytes of a raw DEFLATE stream, which unpacks to
//! [`BLOCK`] bytes (the last block to the rest). [`pack`] makes one on
//! the host.

#![no_std]

#[cfg(any(test, feature = "std"))]
extern crate std;

/// Bytes a packed block unpacks to; the last may be shorter.
pub const BLOCK: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The input ends inside the stream.
    Input,
    /// The output does not fit the buffer.
    Output,
    /// The stream is not valid DEFLATE.
    Format,
}

struct Bits<'a> {
    src: &'a [u8],
    pos: usize,
    buf: u32,
    cnt: u32,
}

impl Bits<'_> {
    fn need(&mut self, n: u32) -> Result<u32, Error> {
        while self.cnt < n {
            let b = *self.src.get(self.pos).ok_or(Error::Input)?;
            self.pos += 1;
            self.buf |= u32::from(b) << self.cnt;
            self.cnt += 8;
        }
        let v = self.buf & ((1u32 << n) - 1);
        self.buf >>= n;
        self.cnt -= n;
        Ok(v)
    }
}

/// A canonical Huffman code: the number of codes of each length and the
/// symbols in code order.
struct Huffman<const N: usize> {
    count: [u16; 16],
    symbol: [u16; N],
}

impl<const N: usize> Huffman<N> {
    /// The code of `lengths` (one per symbol, 0 for unused). Codes that
    /// are over-subscribed are refused; incomplete ones are allowed, and a
    /// missing code fails when it is read.
    fn new(lengths: &[u8]) -> Result<Self, Error> {
        let mut h = Huffman {
            count: [0; 16],
            symbol: [0; N],
        };
        for &l in lengths {
            h.count[usize::from(l)] += 1;
        }
        let mut left: i32 = 1;
        for &c in &h.count[1..] {
            left = 2 * left - i32::from(c);
            if left < 0 {
                return Err(Error::Format);
            }
        }
        let mut offs = [0u16; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + h.count[len];
        }
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                h.symbol[usize::from(offs[usize::from(l)])] = sym as u16;
                offs[usize::from(l)] += 1;
            }
        }
        Ok(h)
    }

    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, Error> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= bits.need(1)? as i32;
            let count = i32::from(self.count[len]);
            if code - count < first {
                return Ok(self.symbol[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Error::Format)
    }
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// The order of the code length code's lengths (RFC 1951, 3.2.7).
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// The symbols of one compressed block into `out` from `*at`.
fn codes(
    bits: &mut Bits<'_>,
    out: &mut [u8],
    at: &mut usize,
    lit: &Huffman<288>,
    dist: &Huffman<30>,
) -> Result<(), Error> {
    loop {
        let sym = usize::from(lit.decode(bits)?);
        match sym {
            0..=255 => {
                *out.get_mut(*at).ok_or(Error::Output)? = sym as u8;
                *at += 1;
            }
            256 => return Ok(()),
            257..=285 => {
                let i = sym - 257;
                let len = usize::from(LEN_BASE[i]) + bits.need(u32::from(LEN_EXTRA[i]))? as usize;
                let d = usize::from(dist.decode(bits)?);
                if d >= 30 {
                    return Err(Error::Format);
                }
                let back =
                    usize::from(DIST_BASE[d]) + bits.need(u32::from(DIST_EXTRA[d]))? as usize;
                if back > *at {
                    return Err(Error::Format);
                }
                if *at + len > out.len() {
                    return Err(Error::Output);
                }
                for k in *at..*at + len {
                    out[k] = out[k - back];
                }
                *at += len;
            }
            _ => return Err(Error::Format),
        }
    }
}

fn fixed() -> (Huffman<288>, Huffman<30>) {
    let mut l = [0u8; 288];
    l[..144].fill(8);
    l[144..256].fill(9);
    l[256..280].fill(7);
    l[280..].fill(8);
    // Both are valid codes.
    let lit = Huffman::new(&l).unwrap_or(Huffman {
        count: [0; 16],
        symbol: [0; 288],
    });
    let dist = Huffman::new(&[5u8; 30]).unwrap_or(Huffman {
        count: [0; 16],
        symbol: [0; 30],
    });
    (lit, dist)
}

fn dynamic(bits: &mut Bits<'_>) -> Result<(Huffman<288>, Huffman<30>), Error> {
    let nlen = bits.need(5)? as usize + 257;
    let ndist = bits.need(5)? as usize + 1;
    let ncode = bits.need(4)? as usize + 4;
    if nlen > 286 || ndist > 30 {
        return Err(Error::Format);
    }
    let mut lengths = [0u8; 320];
    for &o in &ORDER[..ncode] {
        lengths[o] = bits.need(3)? as u8;
    }
    let lencode = Huffman::<19>::new(&lengths[..19])?;
    let mut i = 0;
    while i < nlen + ndist {
        let sym = lencode.decode(bits)?;
        let (value, times) = match sym {
            0..=15 => (sym as u8, 1),
            16 => {
                let prev = *lengths[..nlen + ndist]
                    .get(i.wrapping_sub(1))
                    .ok_or(Error::Format)?;
                (prev, 3 + bits.need(2)? as usize)
            }
            17 => (0, 3 + bits.need(3)? as usize),
            _ => (0, 11 + bits.need(7)? as usize),
        };
        if sym < 16 {
            lengths[i] = value;
            i += 1;
            continue;
        }
        if i + times > nlen + ndist {
            return Err(Error::Format);
        }
        lengths[i..i + times].fill(value);
        i += times;
    }
    if lengths[256] == 0 {
        return Err(Error::Format);
    }
    let lit = Huffman::<288>::new(&lengths[..nlen])?;
    let dist = Huffman::<30>::new(&lengths[nlen..nlen + ndist])?;
    Ok((lit, dist))
}

/// Decodes the raw DEFLATE stream `src` into `out`; the bytes written.
pub fn inflate(src: &[u8], out: &mut [u8]) -> Result<usize, Error> {
    let mut bits = Bits {
        src,
        pos: 0,
        buf: 0,
        cnt: 0,
    };
    let mut at = 0;
    loop {
        let last = bits.need(1)? == 1;
        match bits.need(2)? {
            0 => {
                // Stored: from the next byte boundary.
                bits.buf = 0;
                bits.cnt = 0;
                let p = bits.pos;
                let head = src.get(p..p + 4).ok_or(Error::Input)?;
                let len = usize::from(u16::from_le_bytes([head[0], head[1]]));
                let nlen = u16::from_le_bytes([head[2], head[3]]);
                if nlen != !(len as u16) {
                    return Err(Error::Format);
                }
                let data = src.get(p + 4..p + 4 + len).ok_or(Error::Input)?;
                out.get_mut(at..at + len)
                    .ok_or(Error::Output)?
                    .copy_from_slice(data);
                at += len;
                bits.pos = p + 4 + len;
            }
            1 => {
                let (lit, dist) = fixed();
                codes(&mut bits, out, &mut at, &lit, &dist)?;
            }
            2 => {
                let (lit, dist) = dynamic(&mut bits)?;
                codes(&mut bits, out, &mut at, &lit, &dist)?;
            }
            _ => return Err(Error::Format),
        }
        if last {
            return Ok(at);
        }
    }
}

/// The blocks of a packed file, in order.
pub struct Blocks<'a> {
    src: &'a [u8],
}

impl<'a> Blocks<'a> {
    pub fn new(src: &'a [u8]) -> Self {
        Blocks { src }
    }

    /// Unpacks the next block into `out`: its length, or `None` after the
    /// last.
    pub fn next(&mut self, out: &mut [u8; BLOCK]) -> Option<Result<usize, Error>> {
        let (head, rest) = self.src.split_first_chunk::<2>()?;
        let n = usize::from(u16::from_le_bytes(*head));
        let Some((block, rest)) = rest.split_at_checked(n) else {
            self.src = &[];
            return Some(Err(Error::Input));
        };
        self.src = rest;
        Some(inflate(block, out))
    }
}

/// Packs `data` for [`Blocks`] with the compressor `deflate`, which
/// returns a raw DEFLATE stream of its input (on the host, in `build.rs`).
#[cfg(any(test, feature = "std"))]
pub fn pack(data: &[u8], mut deflate: impl FnMut(&[u8]) -> std::vec::Vec<u8>) -> std::vec::Vec<u8> {
    let mut out = std::vec::Vec::new();
    for b in data.chunks(BLOCK) {
        let z = deflate(b);
        out.extend_from_slice(
            &u16::try_from(z.len())
                .expect("block too large")
                .to_le_bytes(),
        );
        out.extend_from_slice(&z);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use std::io::Write;
    use std::vec::Vec;

    fn deflate(data: &[u8], level: u32) -> Vec<u8> {
        let mut e = flate2::write::DeflateEncoder::new(Vec::new(), Compression::new(level));
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    fn sample(n: usize, seed: u32) -> Vec<u8> {
        // Text-like with repeats, and a stretch of noise.
        let mut x = seed;
        let words: [&[u8]; 6] = [
            b"spork ",
            b"target ",
            b"\x00\x00\x00\x00",
            b"SCSI ",
            b"\xff\xfe",
            b"0123456789",
        ];
        let mut v = Vec::new();
        while v.len() < n {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if (x >> 16) % 7 == 0 {
                v.push((x >> 8) as u8);
            } else {
                v.extend_from_slice(words[(x >> 16) as usize % words.len()]);
            }
        }
        v.truncate(n);
        v
    }

    #[test]
    fn plt_120_inflate_agrees_with_a_reference_implementation() {
        for (n, seed) in [(0, 1), (1, 2), (100, 3), (4096, 4), (4000, 5), (20000, 6)] {
            let data = sample(n, seed);
            // Level 0 gives stored blocks, 1 mostly fixed codes, 9 dynamic.
            for level in [0, 1, 6, 9] {
                let z = deflate(&data, level);
                let mut out = std::vec![0u8; n];
                assert_eq!(inflate(&z, &mut out), Ok(n), "{n} bytes, level {level}");
                assert_eq!(out, data, "{n} bytes, level {level}");
            }
        }
    }

    #[test]
    fn plt_120_bad_input_fails_without_panic() {
        let data = sample(4096, 7);
        let z = deflate(&data, 9);
        let mut out = [0u8; 4096];
        assert_eq!(inflate(&z[..z.len() / 2], &mut out), Err(Error::Input));
        let mut small = [0u8; 100];
        assert_eq!(inflate(&z, &mut small), Err(Error::Output));
        // Every single-byte change either decodes or fails, never panics.
        for i in 0..z.len() {
            let mut bad = z.clone();
            bad[i] ^= 0x5A;
            let _ = inflate(&bad, &mut out);
        }
    }

    #[test]
    fn plt_120_blocks_unpack_a_packed_file() {
        let data = sample(3 * BLOCK + 1234, 8);
        let packed = pack(&data, |b| deflate(b, 9));
        assert!(packed.len() < data.len());
        let mut blocks = Blocks::new(&packed);
        let mut out = [0u8; BLOCK];
        let mut back = Vec::new();
        while let Some(r) = blocks.next(&mut out) {
            let n = r.unwrap();
            back.extend_from_slice(&out[..n]);
        }
        assert_eq!(back, data);
        let mut cut = Blocks::new(&packed[..packed.len() - 10]);
        let results: Vec<_> = core::iter::from_fn(|| cut.next(&mut out)).collect();
        assert!(results.last().unwrap().is_err());
    }

    #[test]
    fn plt_120_the_wifi_chip_firmware_round_trips() {
        let fw = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../firmware/cyw43/43439A0.bin"
        ))
        .unwrap();
        let packed = pack(&fw, |b| deflate(b, 9));
        assert!(
            packed.len() < fw.len() * 7 / 10,
            "{} of {}",
            packed.len(),
            fw.len()
        );
        let mut blocks = Blocks::new(&packed);
        let mut out = [0u8; BLOCK];
        let mut back = Vec::new();
        while let Some(r) = blocks.next(&mut out) {
            back.extend_from_slice(&out[..r.unwrap()]);
        }
        assert!(back == fw);
    }
}
