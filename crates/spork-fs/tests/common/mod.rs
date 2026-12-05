//! Test card images: the gzipped fixtures built by
//! `fixtures/make-fixtures.sh`, held in memory as a block device.

#![allow(dead_code)]

pub mod check;

use std::io::Read;

use spork_fs::{BlockDevice, SECTOR_SIZE};

/// Byte `i` of a fixture file with `seed` (as in `make-fixtures.sh`).
pub fn pattern(size: usize, seed: u32) -> Vec<u8> {
    (0..size)
        .map(|i| (((i >> 9) as u32 * 31 + (i & 511) as u32 * 7 + seed) & 0xFF) as u8)
        .collect()
}

/// A card in memory that records its device calls.
pub struct Card {
    pub data: Vec<u8>,
    /// (lba, sectors) of each read call.
    pub reads: Vec<(u64, usize)>,
    /// (lba, sectors) of each write call.
    pub writes: Vec<(u64, usize)>,
    /// Writes before one that fails; `None` for none. The failing write
    /// changes nothing, as a card that rejects one block; the writes after
    /// it work.
    pub writes_left: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfCard;

impl Card {
    pub fn new(data: Vec<u8>) -> Self {
        assert_eq!(data.len() % SECTOR_SIZE, 0);
        Card {
            data,
            reads: Vec::new(),
            writes: Vec::new(),
            writes_left: None,
        }
    }

    /// The fixture `tests/fixtures/<name>.img.gz`.
    pub fn fixture(name: &str) -> Self {
        let path = format!(
            "{}/tests/fixtures/{name}.img.gz",
            env!("CARGO_MANIFEST_DIR")
        );
        let gz = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let mut data = Vec::new();
        flate2::read::GzDecoder::new(&gz[..])
            .read_to_end(&mut data)
            .unwrap();
        Card::new(data)
    }

    fn range(&self, lba: u64, len: usize) -> Result<std::ops::Range<usize>, OutOfCard> {
        assert_eq!(len % SECTOR_SIZE, 0, "partial sector transfer");
        assert!(len > 0, "empty transfer");
        let start = lba as usize * SECTOR_SIZE;
        if start + len > self.data.len() {
            return Err(OutOfCard);
        }
        Ok(start..start + len)
    }
}

impl BlockDevice for Card {
    type Error = OutOfCard;

    fn sectors(&self) -> u64 {
        (self.data.len() / SECTOR_SIZE) as u64
    }

    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), OutOfCard> {
        let r = self.range(lba, buf.len())?;
        self.reads.push((lba, buf.len() / SECTOR_SIZE));
        buf.copy_from_slice(&self.data[r]);
        Ok(())
    }

    async fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), OutOfCard> {
        let r = self.range(lba, data.len())?;
        if let Some(left) = &mut self.writes_left {
            if *left == 0 {
                self.writes_left = None;
                return Err(OutOfCard);
            }
            *left -= 1;
        }
        self.writes.push((lba, data.len() / SECTOR_SIZE));
        self.data[r].copy_from_slice(data);
        Ok(())
    }
}

pub use embassy_futures::block_on;

/// A card shared by several handles, as the firmware shares the SD card.
#[derive(Clone)]
pub struct Shared(pub std::rc::Rc<std::cell::RefCell<Card>>);

impl Shared {
    pub fn new(card: Card) -> Self {
        Shared(std::rc::Rc::new(std::cell::RefCell::new(card)))
    }
}

impl BlockDevice for Shared {
    type Error = OutOfCard;

    fn sectors(&self) -> u64 {
        self.0.borrow().sectors()
    }

    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), OutOfCard> {
        // The card in memory completes at once.
        block_on(self.0.borrow_mut().read(lba, buf))
    }

    async fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), OutOfCard> {
        block_on(self.0.borrow_mut().write(lba, data))
    }
}
