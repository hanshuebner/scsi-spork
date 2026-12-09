//! The check of an image as it arrives (PLT-114, PLT-114b, WEB-172f).
//!
//! Pieces come in order from offset 0; the record and the start of the
//! image are read from the first, which holds at least [`HEAD`] bytes
//! (or the whole file), so no piece is kept. The image's SHA-256 runs up to the record's end; the
//! file's SHA-256, for the feed's value, runs over everything; the bytes
//! after the image are the signature block.

use crate::ed25519::Verify;
use crate::record::{self, Record};

/// The first piece holds at least this many bytes; the record follows
/// the vector table (and on the RP2350 the image definition) well within.
pub const HEAD: usize = 1024;
use crate::sha::Sha256;
use crate::sig::{self, Block, Key};

/// What the board takes.
#[derive(Clone, Copy, Debug)]
pub struct Expect<'a> {
    pub chip: &'a str,
    pub family: &'a str,
    /// The main firmware region: its flash address and size (PLT-120).
    pub region_start: u32,
    pub region_len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Problem {
    /// A piece not at the next offset.
    Order,
    /// The first piece is shorter than [`HEAD`] and is not the whole file.
    ShortHead,
    /// No identification record in the first 4 KiB.
    NoRecord,
    /// The record names another chip.
    Chip,
    /// The record names another board family.
    Family,
    /// The record's start is not the main firmware region's.
    Start,
    /// The image and its signature do not fit the region.
    TooLarge,
    /// The file is not the image, or the image and a signature block.
    Size,
    /// The image does not start as a firmware for the chip.
    Vectors,
    /// The file's SHA-256 is not the one given with it.
    Sha256,
}

impl Problem {
    /// The reason in the words of the log and the web interface.
    pub fn text(self) -> &'static str {
        match self {
            Problem::Order => "the pieces did not arrive in order",
            Problem::ShortHead => "the first piece is shorter than 1 KiB",
            Problem::NoRecord => "no scsi-spork identification record in its first 4 KiB",
            Problem::Chip => "it is for another chip",
            Problem::Family => "it is for another board",
            Problem::Start => "it starts at another flash address",
            Problem::TooLarge => "it is larger than the main firmware region",
            Problem::Size => "its size does not match its identification record",
            Problem::Vectors => "it does not start as a firmware for this chip",
            Problem::Sha256 => "its SHA-256 is not the one of the update feed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Signed {
    /// Signed with the release key of this number (PLT-114b).
    Release(u32),
    /// No signature block.
    Unsigned,
    /// A signature block that does not verify.
    Invalid,
}

/// A file that passed the checks of PLT-114; its signature is checked
/// next ([`Verdict::verifier`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub record: Record,
    /// SHA-256 of the whole file.
    pub sha256: [u8; 32],
    /// SHA-256 of the image, which the signature signs.
    pub digest: [u8; 32],
    pub block: Option<Block>,
}

impl Verdict {
    /// Starts the signature check (PLT-114b): the key's number and the
    /// check to [`Verify::step`] through, or the outcome when there is
    /// nothing to compute.
    #[inline(never)]
    pub fn verifier(&self, keys: &[Key]) -> Result<(u32, Verify), Signed> {
        let b = self.block.ok_or(Signed::Unsigned)?;
        b.verifier(&self.digest, keys)
            .map(|v| (b.key, v))
            .ok_or(Signed::Invalid)
    }

    /// The signature check at once.
    pub fn signed(&self, keys: &[Key]) -> Signed {
        match self.verifier(keys) {
            Err(s) => s,
            Ok((key, v)) => match v.run() {
                true => Signed::Release(key),
                false => Signed::Invalid,
            },
        }
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    chip_ok: bool,
    record: Option<Record>,
    pos: u64,
    image: Sha256,
    file: Sha256,
    image_digest: Option<[u8; 32]>,
    tail: [u8; sig::SIZE],
    tail_len: usize,
    problem: Option<Problem>,
}

impl Default for Check {
    fn default() -> Self {
        Check::new()
    }
}

impl Check {
    pub fn new() -> Check {
        Check {
            chip_ok: false,
            record: None,
            pos: 0,
            image: Sha256::new(),
            file: Sha256::new(),
            image_digest: None,
            tail: [0; sig::SIZE],
            tail_len: 0,
            problem: None,
        }
    }

    /// Bytes taken so far.
    pub fn pos(&self) -> u64 {
        self.pos
    }

    /// The record, once the first piece is in.
    pub fn record(&self) -> Option<&Record> {
        self.record.as_ref()
    }

    fn fail(&mut self, p: Problem) -> Result<(), Problem> {
        self.problem.get_or_insert(p);
        Err(p)
    }

    /// Takes the piece at `offset` of a file of `total` bytes.
    #[inline(never)]
    pub fn feed(
        &mut self,
        expect: &Expect<'_>,
        offset: u64,
        data: &[u8],
        total: u64,
    ) -> Result<(), Problem> {
        if let Some(p) = self.problem {
            return Err(p);
        }
        if offset != self.pos {
            return self.fail(Problem::Order);
        }
        if offset == 0 {
            self.head(expect, data, total)?;
        }
        let Some(r) = self.record else {
            return self.fail(Problem::NoRecord);
        };
        let image_len = u64::from(r.len);
        let mut d = data;
        if self.pos < image_len {
            let n = ((image_len - self.pos) as usize).min(d.len());
            self.image.update(&d[..n]);
            self.file.update(&d[..n]);
            self.pos += n as u64;
            d = &d[n..];
            if self.pos == image_len {
                self.image_digest = Some(self.image.clone().finalize());
            }
        }
        if !d.is_empty() {
            if self.tail_len + d.len() > sig::SIZE {
                return self.fail(Problem::Size);
            }
            self.tail[self.tail_len..self.tail_len + d.len()].copy_from_slice(d);
            self.tail_len += d.len();
            self.file.update(d);
            self.pos += d.len() as u64;
        }
        Ok(())
    }

    fn head(&mut self, expect: &Expect<'_>, data: &[u8], total: u64) -> Result<(), Problem> {
        if (data.len() as u64) < (HEAD as u64).min(total) {
            return self.fail(Problem::ShortHead);
        }
        let Some(r) = Record::find(data) else {
            return self.fail(Problem::NoRecord);
        };
        self.record = Some(r);
        if r.chip() != expect.chip {
            return self.fail(Problem::Chip);
        }
        if r.family() != expect.family {
            return self.fail(Problem::Family);
        }
        if r.start != expect.region_start {
            return self.fail(Problem::Start);
        }
        if u64::from(r.len) + sig::SIZE as u64 > u64::from(expect.region_len) {
            return self.fail(Problem::TooLarge);
        }
        if total != u64::from(r.len) && total != u64::from(r.len) + sig::SIZE as u64 {
            return self.fail(Problem::Size);
        }
        if !vectors_ok(expect.chip, data) {
            return self.fail(Problem::Vectors);
        }
        self.chip_ok = true;
        Ok(())
    }

    /// The verdict once every byte is in: `sha256` is the file's expected
    /// SHA-256 when one came with it (WEB-172f).
    #[inline(never)]
    pub fn finish(&mut self, sha256: Option<&[u8; 32]>) -> Result<Verdict, Problem> {
        if let Some(p) = self.problem {
            return Err(p);
        }
        let (Some(record), Some(digest)) = (self.record, self.image_digest) else {
            return Err(self.problem.unwrap_or(Problem::Size));
        };
        let file = self.file.clone().finalize();
        if sha256.is_some_and(|s| *s != file) {
            self.problem = Some(Problem::Sha256);
            return Err(Problem::Sha256);
        }
        let block = match self.tail_len {
            0 => None,
            // A block that does not parse is a signature that does not
            // verify.
            sig::SIZE => Some(Block::parse(&self.tail).unwrap_or(Block {
                key: u32::MAX,
                sig: [0; 64],
            })),
            _ => {
                self.problem = Some(Problem::Size);
                return Err(Problem::Size);
            }
        };
        Ok(Verdict {
            record,
            sha256: file,
            digest,
            block,
        })
    }
}

/// The start of a firmware for the chip (PLT-114): on the RP2040 the
/// vector table after the 256-byte boot2 block, with the initial stack
/// pointer in SRAM and the reset vector in flash (Thumb bit set); on the
/// RP2350 the vector table at the start and an image definition block
/// (the boot ROM's `PICOBIN` block markers) within the first 4 KiB.
fn vectors_ok(chip: &str, head: &[u8]) -> bool {
    let rp2040 = chip == "rp2040";
    let at = if rp2040 { 0x100 } else { 0 };
    if head.len() < at + 8 {
        return false;
    }
    let word = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
    let (sp, reset) = (word(at), word(at + 4));
    let vectors = sp >> 24 == 0x20 && reset >> 24 == 0x10 && reset & 1 == 1;
    vectors && (rp2040 || image_definition(&head[..head.len().min(record::SEARCH)]))
}

/// A block of the RP2350 boot ROM: the start marker, items, and the end
/// marker, word-aligned.
fn image_definition(head: &[u8]) -> bool {
    const START: u32 = 0xFFFF_DED3;
    const END: u32 = 0xAB12_3579;
    let words = head.len() / 4;
    let word = |i: usize| {
        u32::from_le_bytes([
            head[4 * i],
            head[4 * i + 1],
            head[4 * i + 2],
            head[4 * i + 3],
        ])
    };
    (0..words).any(|i| word(i) == START && (i + 1..words).take(64).any(|j| word(j) == END))
}

/// SHA-256 of `data`, for tools and tests.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use ed25519_compact::{KeyPair, Seed};

    const START: u32 = 0x1000_0000;
    const EXPECT: Expect<'static> = Expect {
        chip: "rp2040",
        family: "v2",
        region_start: START,
        region_len: 1664 * 1024,
    };

    fn image(len: usize, version: &str) -> [u8; 16384] {
        assert!(len <= 16384);
        let mut b = [0x5Au8; 16384];
        b[0x100..0x104].copy_from_slice(&0x2003_EE00u32.to_le_bytes());
        b[0x104..0x108].copy_from_slice(&0x1000_01F7u32.to_le_bytes());
        let r = record::Record::bytes("rp2040", "v2", version, START, len as u32);
        b[0x1C0..0x1C0 + record::SIZE].copy_from_slice(&r);
        b
    }

    fn keypair() -> KeyPair {
        KeyPair::from_seed(Seed::new([7u8; 32]))
    }

    fn keys() -> [Key; 1] {
        [Key {
            number: 1,
            public: *keypair().pk,
        }]
    }

    fn signed(img: &[u8], key: u32) -> [u8; sig::SIZE] {
        let digest = sha256(img);
        let s = keypair().sk.sign(digest, None);
        Block { key, sig: *s }.bytes()
    }

    struct Run {
        signed: Signed,
        version: [u8; 32],
    }

    fn run(file: &[u8], piece: usize, sha: Option<&[u8; 32]>) -> Result<Run, Problem> {
        let mut c = Check::new();
        for (i, p) in file.chunks(piece).enumerate() {
            c.feed(&EXPECT, (i * piece) as u64, p, file.len() as u64)?;
        }
        let v = c.finish(sha)?;
        let mut version = [0u8; 32];
        version[..v.record.version().len()].copy_from_slice(v.record.version().as_bytes());
        Ok(Run {
            signed: v.signed(&keys()),
            version,
        })
    }

    #[test]
    fn plt_114b_a_signed_release_verifies_in_pieces() {
        let img = image(10000, "0.1.5");
        let mut file = img[..10000].to_vec();
        file.extend_from_slice(&signed(&img[..10000], 1));
        let v = run(&file, 8192, Some(&sha256(&file))).unwrap();
        assert_eq!(v.signed, Signed::Release(1));
        assert_eq!(&v.version[..6], b"0.1.5\0");
        // Pieces of another size give the same verdict.
        assert_eq!(run(&file, 4096, None).unwrap().signed, Signed::Release(1));
    }

    #[test]
    fn web_172f_session_from_pieces_to_the_verdict() {
        use crate::session::{Session, Step};
        let img = image(10000, "0.1.5");
        let mut file = img[..10000].to_vec();
        file.extend_from_slice(&signed(&img[..10000], 1));
        let mut s = Session::new(file.len() as u64, Some(sha256(&file)));
        for (i, p) in file.chunks(3584).enumerate() {
            s.piece(&EXPECT, &keys(), (i * 3584) as u64, p).unwrap();
        }
        let mut json = std::string::String::new();
        s.json(&mut json, "0.1.4", false).unwrap();
        assert!(json.starts_with("{\"state\":\"checking\""), "{json}");
        assert!(s.ready(true).is_err());
        let mut steps = 0;
        let verdict = loop {
            steps += 1;
            match s.step() {
                Step::Busy => continue,
                Step::Done(v) => break v,
                Step::Idle => panic!("idle while verifying"),
            }
        };
        assert_eq!(verdict, Signed::Release(1));
        assert!(steps > 250, "{steps} steps");
        assert_eq!(s.step(), Step::Idle);
        assert_eq!(s.ready(false).unwrap().version(), "0.1.5");
        json.clear();
        s.json(&mut json, "0.1.4", false).unwrap();
        assert!(json.contains("\"version\":\"0.1.5\""), "{json}");
        assert!(
            json.contains("\"signed\":\"release\",\"key\":1,\"allowed\":true"),
            "{json}"
        );
        // A piece after the end, and an unsigned image without permission.
        assert!(s.piece(&EXPECT, &keys(), 0, &file[..10]).is_err());
        let mut u = Session::new(10000, None);
        for (i, p) in img[..10000].chunks(4096).enumerate() {
            u.piece(&EXPECT, &keys(), (i * 4096) as u64, p).unwrap();
        }
        assert_eq!(u.step(), Step::Idle);
        assert_eq!(
            u.ready(false).unwrap_err(),
            "This image is not signed as a scsi-spork release"
        );
        assert!(u.ready(true).is_ok());
    }

    #[test]
    fn plt_114b_unsigned_tampered_and_unknown_key() {
        let img = image(10000, "0.1.5");
        assert_eq!(
            run(&img[..10000], 8192, None).unwrap().signed,
            Signed::Unsigned
        );
        let mut file = img[..10000].to_vec();
        file.extend_from_slice(&signed(&img[..10000], 1));
        file[5000] ^= 1;
        assert_eq!(run(&file, 8192, None).unwrap().signed, Signed::Invalid);
        let mut other = img[..10000].to_vec();
        other.extend_from_slice(&signed(&img[..10000], 2));
        assert_eq!(run(&other, 8192, None).unwrap().signed, Signed::Invalid);
    }

    #[test]
    fn plt_114_refusals() {
        let img = image(10000, "0.1.5");
        let file = &img[..10000];
        // The feed's SHA-256 differs.
        assert_eq!(run(file, 8192, Some(&[0; 32])).err(), Some(Problem::Sha256));
        // Another chip, another family.
        let mut c = Check::new();
        let rp2350 = Expect {
            chip: "rp2350",
            ..EXPECT
        };
        assert_eq!(c.feed(&rp2350, 0, &file[..8192], 10000), Err(Problem::Chip));
        let mut c = Check::new();
        let ultra = Expect {
            family: "ultra",
            ..EXPECT
        };
        assert_eq!(
            c.feed(&ultra, 0, &file[..8192], 10000),
            Err(Problem::Family)
        );
        // Too large for the region.
        let mut c = Check::new();
        let small = Expect {
            region_len: 8192,
            ..EXPECT
        };
        assert_eq!(
            c.feed(&small, 0, &file[..8192], 10000),
            Err(Problem::TooLarge)
        );
        // A size that is neither the image nor the image and a block.
        assert_eq!(run(&img[..10001], 8192, None).err(), Some(Problem::Size));
        // A first piece shorter than 4 KiB.
        assert_eq!(run(file, 512, None).err(), Some(Problem::ShortHead));
        // Pieces of the RP2040's upload, 3.5 KiB.
        assert_eq!(run(file, 3584, None).unwrap().signed, Signed::Unsigned);
        // Out of order.
        let mut c = Check::new();
        c.feed(&EXPECT, 0, &file[..8192], 10000).unwrap();
        assert_eq!(
            c.feed(&EXPECT, 9000, &file[9000..], 10000),
            Err(Problem::Order)
        );
        // No vector table.
        let mut bad = img;
        bad[0x100..0x104].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        assert_eq!(run(&bad[..10000], 8192, None).err(), Some(Problem::Vectors));
        // No record.
        let blank = [0xFFu8; 10000];
        assert_eq!(run(&blank, 8192, None).err(), Some(Problem::NoRecord));
    }
}
