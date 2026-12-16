//! `spork-image-check`: checks a firmware image file as a board does
//! before it installs it (PLT-114, PLT-114a, PLT-114b), with the board's
//! own check and the release keys the firmware embeds.
//!
//! ```text
//! spork-image-check [--key N=PUBLIC] [--unsigned] CHIP FILE
//! ```
//!
//! `--key` trusts the raw 32-byte Ed25519 public key in the file PUBLIC
//! as release key N in place of the firmware's keys. Prints the image's
//! version and how it is signed. Exit code 0: the board installs the
//! image as a signed release, or, with `--unsigned`, as an unsigned one;
//! 1: the board refuses it; 2: usage.

use std::process::ExitCode;

use spork_update::sig::Key;
use spork_update::{Check, Expect, Signed};

/// The release keys the firmware trusts (firmware/src/update/mod.rs).
const KEYS: [Key; 2] = [
    Key {
        number: 1,
        public: *include_bytes!("../../../../firmware/keys/release-1.pub.bin"),
    },
    Key {
        number: 2,
        public: *include_bytes!("../../../../firmware/keys/release-2.pub.bin"),
    },
];

/// The pieces the web page sends after its first (WEB-170).
const PIECE: usize = 1 << 20;

fn usage() -> ExitCode {
    eprintln!("usage: spork-image-check [--key N=PUBLIC] [--unsigned] rp2040|rp2350 FILE");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut keys = Vec::new();
    let mut unsigned_ok = false;
    let mut rest = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--unsigned" => unsigned_ok = true,
            "--key" => {
                let Some((n, path)) = args.next().and_then(|v| {
                    let (n, p) = v.split_once('=')?;
                    Some((n.parse::<u32>().ok()?, p.to_string()))
                }) else {
                    return usage();
                };
                let Ok(public) = std::fs::read(&path).map(<[u8; 32]>::try_from) else {
                    eprintln!("{path}: cannot read");
                    return ExitCode::from(2);
                };
                let Ok(public) = public else {
                    eprintln!("{path}: not a 32-byte public key");
                    return ExitCode::from(2);
                };
                keys.push(Key { number: n, public });
            }
            _ => rest.push(a),
        }
    }
    let [chip, file] = rest.as_slice() else {
        return usage();
    };
    let region_len = match chip.as_str() {
        "rp2040" => 1664 * 1024,
        "rp2350" => 3 << 20,
        _ => return usage(),
    };
    let expect = Expect {
        chip,
        family: "v2",
        region_start: 0x1000_0000,
        region_len,
    };
    if keys.is_empty() {
        keys = KEYS.to_vec();
    }
    let Ok(data) = std::fs::read(file) else {
        eprintln!("{file}: cannot read");
        return ExitCode::from(2);
    };
    let mut check = Check::new();
    let total = data.len() as u64;
    // The page's first piece is shorter (WEB-56); the check takes any
    // piece of at least its head.
    let fed = data
        .chunks(PIECE)
        .enumerate()
        .try_for_each(|(i, p)| check.feed(&expect, (i * PIECE) as u64, p, total));
    let verdict = match fed.and_then(|()| check.finish(None)) {
        Ok(v) => v,
        Err(p) => {
            println!("{file}: refused: {}", p.text());
            return ExitCode::from(1);
        }
    };
    let signed = verdict.signed(&keys);
    let how = match signed {
        Signed::Release(n) => format!("signed with release key {n}"),
        Signed::Unsigned => "not signed".into(),
        Signed::Invalid => "a signature that does not verify".into(),
    };
    println!(
        "{file}: {} for {}, {} bytes, {how}",
        verdict.record.version(),
        verdict.record.chip(),
        verdict.record.len
    );
    match signed {
        Signed::Release(_) => ExitCode::SUCCESS,
        Signed::Unsigned if unsigned_ok => ExitCode::SUCCESS,
        _ => ExitCode::from(1),
    }
}
