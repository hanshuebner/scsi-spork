//! `spork-board`: the board configuration region (BCF-1, BCF-2,
//! PLT-120) as a flash image, for writing with a debug probe.
//!
//! ```text
//! spork-board image FILE.toml OUT.bin   8 KiB region image: the copy of
//!                                       FILE.toml in the first sector,
//!                                       the second erased
//! spork-board address rp2040|rp2350 [FLASH_BYTES]
//!                                       the region's XIP address
//! ```
//!
//! The image goes to the region with
//! `probe-rs download --binary-format bin --base-address <address>`.
//! The text is checked with the firmware's parser first; a key the
//! firmware would report fails the tool.

use std::process::ExitCode;

use spork_config::board::{BoardConfig, Hw};
use spork_config::board_flash::{MAX_PAYLOAD, SECTOR, sector_image};
use spork_config::toml::Document;

/// XIP address of the flash on both chips.
const XIP_BASE: u32 = 0x1000_0000;

/// The region's offset from the start of a flash of `flash_bytes`.
fn region_offset(flash_bytes: u32) -> u32 {
    flash_bytes - 2 * SECTOR as u32
}

/// The flash size of a chip's builds (PLT-120, OQ-BCF-4).
fn flash_bytes(chip: &str) -> Option<u32> {
    match chip.to_ascii_lowercase().as_str() {
        "rp2040" => Some(2 << 20),
        "rp2350" | "rp235x" => Some(4 << 20),
        _ => None,
    }
}

/// The region image of `text`: its copy with sequence number 1 in the
/// first sector, the second sector erased, so the copy is the one in use.
fn region_image(text: &[u8]) -> Result<Vec<u8>, String> {
    if text.len() > MAX_PAYLOAD {
        return Err(format!(
            "{} bytes, the board configuration holds at most {MAX_PAYLOAD}",
            text.len()
        ));
    }
    let mut buf = text.to_vec();
    let mut problems = Vec::new();
    let doc = Document::parse(&mut buf, |e| problems.push(e.to_string()));
    // The RAM disk size is checked against the larger buffer; the firmware
    // clamps it to its own (BCF-41).
    let hw = Hw {
        ids: 8,
        ramdisk_max: 128 * 1024,
    };
    BoardConfig::from_toml(&doc, hw, |d| problems.push(d.to_string()));
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    let mut image = sector_image(1, text).expect("length checked").to_vec();
    image.resize(2 * SECTOR, 0xFF);
    Ok(image)
}

fn run(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, input, output] if cmd == "image" => {
            let text = std::fs::read(input).map_err(|e| format!("{input}: {e}"))?;
            let image = region_image(&text).map_err(|e| format!("{input}: {e}"))?;
            std::fs::write(output, image).map_err(|e| format!("{output}: {e}"))
        }
        [cmd, chip, rest @ ..] if cmd == "address" && rest.len() <= 1 => {
            let bytes = match rest.first() {
                Some(n) => parse_number(n).ok_or_else(|| format!("bad flash size {n}"))?,
                None => flash_bytes(chip).ok_or_else(|| format!("unknown chip {chip}"))?,
            };
            println!("0x{:08X}", XIP_BASE + region_offset(bytes));
            Ok(())
        }
        _ => Err(
            "usage: spork-board image FILE.toml OUT.bin | address rp2040|rp2350 [FLASH_BYTES]"
                .into(),
        ),
    }
}

fn parse_number(s: &str) -> Option<u32> {
    match s.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("spork-board: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spork_config::board_flash::{BoardFlash, Found, find, read_payload};

    struct Image(Vec<u8>);

    impl BoardFlash for Image {
        type Error = ();
        fn read(&mut self, sector: usize, offset: usize, buf: &mut [u8]) -> Result<(), ()> {
            let at = sector * SECTOR + offset;
            buf.copy_from_slice(&self.0[at..at + buf.len()]);
            Ok(())
        }
        fn erase(&mut self, _: usize) -> Result<(), ()> {
            Err(())
        }
        fn program(&mut self, _: usize, _: usize, _: &[u8]) -> Result<(), ()> {
            Err(())
        }
    }

    #[test]
    fn tst_7_region_image_holds_the_copy_in_use() {
        let text = b"[ramdisk]\nid = 3\n";
        let mut img = Image(region_image(text).unwrap());
        assert_eq!(img.0.len(), 2 * SECTOR);
        assert!(img.0[SECTOR..].iter().all(|&b| b == 0xFF));
        let Found::Valid(copy) = find(&mut img) else {
            panic!("no valid copy")
        };
        assert_eq!((copy.sector, copy.sequence), (0, 1));
        let mut buf = [0u8; MAX_PAYLOAD];
        assert_eq!(read_payload(&mut img, &copy, &mut buf).unwrap(), text);
    }

    #[test]
    fn tst_7_bad_text_is_refused() {
        assert!(region_image(b"[ramdisk]\nid = 9\n").is_err());
        assert!(region_image(b"[ramdsk]\nid = 3\n").is_err());
        assert!(region_image(&[b' '; MAX_PAYLOAD + 1]).is_err());
    }

    #[test]
    fn plt_120_region_addresses() {
        assert_eq!(
            XIP_BASE + region_offset(flash_bytes("rp2040").unwrap()),
            0x101F_E000
        );
        assert_eq!(
            XIP_BASE + region_offset(flash_bytes("RP235x").unwrap()),
            0x103F_E000
        );
    }
}
