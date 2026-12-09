//! `cargo run -p spork-update --example check -- FILE CHIP KEY1.pub.bin [KEY2.pub.bin]`:
//! runs the board's check (PLT-114, PLT-114b) over a release image in
//! 8 KiB pieces and prints the verdict.

use spork_update::sig::Key;
use spork_update::{Check, Expect};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let file = std::fs::read(&args[1]).expect("image");
    let chip = args[2].as_str();
    let keys: Vec<Key> = args[3..]
        .iter()
        .enumerate()
        .map(|(i, p)| Key {
            number: i as u32 + 1,
            public: std::fs::read(p).expect("key").try_into().expect("32 bytes"),
        })
        .collect();
    let expect = Expect {
        chip,
        family: "v2",
        region_start: 0x1000_0000,
        region_len: if chip == "rp2040" {
            1664 * 1024
        } else {
            3 * 1024 * 1024
        },
    };
    let mut c = Check::new();
    for (i, p) in file.chunks(8192).enumerate() {
        if let Err(e) = c.feed(&expect, (i * 8192) as u64, p, file.len() as u64) {
            println!("refused: {}", e.text());
            return;
        }
    }
    match c.finish(None) {
        Ok(v) => println!("{} {:?}", v.record.version(), v.signed(&keys)),
        Err(e) => println!("refused: {}", e.text()),
    }
}
