//! Mutated card images (PLT-055): corrupt boot sectors and partition
//! tables, FAT chains with loops and out-of-range clusters, damaged
//! directory entries and exFAT metadata. Mounting, listing, opening,
//! reading, writing, creating, resizing, renaming and removing must end in
//! a value or an error, never in a panic, an access outside the card or a
//! hang. Long runs: see the `spork-fuzz` crate.

mod common;

use std::collections::HashMap;
use std::sync::OnceLock;

use common::{Card, block_on};
use spork_config::discovery::{self, Fs, Hardware, Name};
use spork_config::{Board, Ini, Settings};
use spork_fs::{BlockDevice, CardFs, CardTape, DirEntry, File, NAME_BUF_LEN, SECTOR_SIZE, Volume};
use spork_fuzz::{Rng, run};

const FIXTURES: [&str; 5] = [
    "fat12-raw",
    "fat16-mbr",
    "fat32-mbr",
    "exfat-mbr",
    "exfat-gpt",
];

/// A fixture and the sectors a clean walk of its metadata reads.
struct Base {
    data: Vec<u8>,
    meta: Vec<u64>,
}

fn bases() -> &'static [Base] {
    static BASES: OnceLock<Vec<Base>> = OnceLock::new();
    BASES.get_or_init(|| {
        FIXTURES
            .iter()
            .map(|name| {
                let data = Card::fixture(name).data;
                let mut card = Overlay::new(&data);
                card.log = Some(Vec::new());
                let vol = block_on(Volume::mount(&mut card)).unwrap();
                walk(&vol, &mut card, &mut Rng::new(0), false);
                let mut meta = card.log.take().unwrap();
                meta.sort_unstable();
                meta.dedup();
                Base { data, meta }
            })
            .collect()
    })
}

/// A card that keeps changed sectors over a shared base image.
struct Overlay<'a> {
    base: &'a [u8],
    changed: HashMap<u64, [u8; SECTOR_SIZE]>,
    /// Sectors read, when logging.
    log: Option<Vec<u64>>,
    /// Sector accesses left before the test calls it a loop.
    budget: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OutOfCard;

impl<'a> Overlay<'a> {
    fn new(base: &'a [u8]) -> Self {
        Overlay {
            base,
            changed: HashMap::new(),
            log: None,
            budget: 4_000_000,
        }
    }

    fn sector(&self, lba: u64) -> [u8; SECTOR_SIZE] {
        match self.changed.get(&lba) {
            Some(s) => *s,
            None => {
                let o = lba as usize * SECTOR_SIZE;
                self.base[o..o + SECTOR_SIZE].try_into().unwrap()
            }
        }
    }

    fn sector_mut(&mut self, lba: u64) -> &mut [u8; SECTOR_SIZE] {
        let s = self.sector(lba);
        self.changed.entry(lba).or_insert(s)
    }

    fn access(&mut self, lba: u64, len: usize) -> Result<u64, OutOfCard> {
        assert_eq!(len % SECTOR_SIZE, 0, "partial sector transfer");
        assert!(len > 0, "empty transfer");
        let n = (len / SECTOR_SIZE) as u64;
        self.budget = self
            .budget
            .checked_sub(n)
            .expect("sector access budget exceeded: a loop over the card?");
        if lba.checked_add(n).is_none_or(|end| end > self.sectors()) {
            return Err(OutOfCard);
        }
        Ok(n)
    }
}

impl BlockDevice for Overlay<'_> {
    type Error = OutOfCard;

    fn sectors(&self) -> u64 {
        (self.base.len() / SECTOR_SIZE) as u64
    }

    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), OutOfCard> {
        let n = self.access(lba, buf.len())?;
        for i in 0..n {
            if let Some(log) = &mut self.log {
                log.push(lba + i);
            }
            let s = self.sector(lba + i);
            buf[i as usize * SECTOR_SIZE..][..SECTOR_SIZE].copy_from_slice(&s);
        }
        Ok(())
    }

    async fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), OutOfCard> {
        let n = self.access(lba, data.len())?;
        for i in 0..n {
            self.sector_mut(lba + i)
                .copy_from_slice(&data[i as usize * SECTOR_SIZE..][..SECTOR_SIZE]);
        }
        Ok(())
    }
}

/// Damages `card` in sectors of `meta`.
fn damage(rng: &mut Rng, card: &mut Overlay<'_>, meta: &[u64]) {
    for _ in 0..rng.range(1, 6) {
        let lba = if rng.one_in(10) {
            rng.below(card.sectors())
        } else {
            *rng.pick(meta)
        };
        match rng.below(10) {
            0 => {
                let fill = *rng.pick(&[0u8, 0xFF, 0xE5, 0x20]);
                card.sector_mut(lba).fill(fill);
            }
            1 => {
                let other = card.sector(*rng.pick(meta));
                *card.sector_mut(lba) = other;
            }
            2..=5 => {
                // A number in a field: cluster numbers, sizes, counts.
                let width = *rng.pick(&[1usize, 2, 2, 4, 4, 8]);
                let at = rng.index(SECTOR_SIZE / width) * width;
                let v = match rng.below(3) {
                    0 => rng.range(0, 64),
                    1 => rng.number(),
                    _ => rng.number() & 0x0FFF_FFFF,
                };
                card.sector_mut(lba)[at..at + width].copy_from_slice(&v.to_le_bytes()[..width]);
            }
            _ => {
                let s = card.sector_mut(lba);
                for _ in 0..rng.range(1, 8) {
                    let i = rng.index(SECTOR_SIZE);
                    s[i] = if rng.bool() {
                        rng.u8()
                    } else {
                        s[i] ^ (1 << rng.below(8))
                    };
                }
            }
        }
    }
}

/// Lists every directory down to a depth, opens and reads files; with
/// `write`, also changes the volume.
fn walk(vol: &Volume, card: &mut Overlay<'_>, rng: &mut Rng, write: bool) {
    let mut dirs: Vec<(Vec<u8>, u32)> = vec![(b"/".to_vec(), 0)];
    let mut files: Vec<(Vec<u8>, Vec<u8>, DirEntry)> = Vec::new();
    let mut name = [0u8; NAME_BUF_LEN];
    while let Some((path, depth)) = dirs.pop() {
        let Ok(dir) = block_on(vol.open_dir(card, &path)) else {
            continue;
        };
        let mut it = dir.iter();
        let mut count = 0u32;
        loop {
            let e = match block_on(it.next(vol, card, &mut name)) {
                Ok(Some(e)) => e,
                Ok(None) => break,
                Err(spork_fs::Error::NameTooLong) => continue,
                Err(_) => break,
            };
            count += 1;
            // A looping chain ends after as many clusters as the volume
            // has.
            let most = (u64::from(vol.clusters()) + 1) * vol.cluster_bytes() / 32 + 65_536;
            assert!(u64::from(count) <= most, "directory {path:?} does not end");
            assert!(e.name_len <= NAME_BUF_LEN);
            let n = name[..e.name_len].to_vec();
            if n == b"." || n == b".." {
                continue;
            }
            let mut full = path.clone();
            if full.last() != Some(&b'/') {
                full.push(b'/');
            }
            full.extend_from_slice(&n);
            if e.attributes.is_dir() {
                if depth < 4 && dirs.len() < 64 {
                    dirs.push((full, depth + 1));
                }
            } else if files.len() < 64 {
                files.push((path.clone(), full, e));
            }
        }
    }
    for (_, path, e) in &files {
        let _ = block_on(vol.lookup(card, path));
        if let Ok(f) = block_on(File::<8>::open(vol, card, e)) {
            check_file(&f, e);
            let size = f.size();
            let mut buf = vec![0u8; rng.len(3000)];
            let off = if size == 0 { 0 } else { rng.below(size) };
            let _ = block_on(f.read(card, off, &mut buf));
            let _ = f.sector_range();
            if write && rng.one_in(3) {
                let n = rng.len(1500);
                let data = rng.bytes(n);
                let _ = block_on(f.write(card, off, &data));
            }
        }
        // A damaged directory may hold two entries of one name; the path
        // finds the first.
        if let Ok(f) = block_on(vol.open_file::<_, 1>(card, path)) {
            assert!(f.valid_size() <= f.size());
        }
    }
    if !write {
        return;
    }
    let mut buf = [0u8; 2048];
    for _ in 0..rng.range(1, 6) {
        match rng.below(7) {
            0 => {
                let _ = block_on(vol.free_clusters(card));
            }
            1 if !files.is_empty() => {
                let (_, path, _) = rng.pick(&files);
                let _ = block_on(vol.remove(card, path));
            }
            2 if !files.is_empty() => {
                let (dir, _, e) = rng.pick(&files);
                let to = format!("R{}.img", rng.below(1000));
                let _ = block_on(vol.rename(card, dir, e, to.as_bytes()));
            }
            3 if !files.is_empty() => {
                let (_, _, e) = rng.pick(&files);
                let mut e = *e;
                let size = new_size(rng);
                let _ = block_on(vol.set_size(card, &mut e, size));
                let _ = block_on(vol.set_valid_size(card, &mut e, size / 2));
            }
            _ => {
                let dir: &[u8] = if files.is_empty() || rng.bool() {
                    b"/"
                } else {
                    &rng.pick(&files).0
                };
                let name = format!("N{}.img", rng.below(1000));
                let size = new_size(rng);
                if let Ok(c) = block_on(vol.create_file(card, dir, name.as_bytes(), size)) {
                    let mut e = c.entry;
                    if rng.bool() {
                        let _ = block_on(vol.zero_fill(card, &mut e, &mut buf, |_| {}));
                    }
                    if let Ok(f) = block_on(File::<4>::open(vol, card, &e)) {
                        check_file(&f, &e);
                    }
                }
            }
        }
    }
}

fn new_size(rng: &mut Rng) -> u64 {
    match rng.below(4) {
        0 => rng.number(),
        1 => 0,
        _ => rng.below(300_000),
    }
}

/// A mapped file's extents cover its size inside the card.
fn check_file<const N: usize>(f: &File<N>, e: &DirEntry) {
    assert_eq!(f.size(), e.size);
    assert!(f.valid_size() <= f.size());
}

/// Discovery and tape folders through the adapters on a damaged card.
fn adapters(vol: Volume, card: Overlay<'_>, rng: &mut Rng) {
    let mut fs = CardFs::new(card, vol);
    let mut name = Name::new();
    for i in 0..rng.range(0, 40) as usize {
        if fs.entry(b"/", i, &mut name).is_err() {
            break;
        }
    }
    let board = Board {
        ids: 8,
        max_width: 0,
        cd_audio_default: false,
    };
    let s = Settings::from_ini(&Ini::new(b"[SCSI]\nDir1=/Sub Dir\n"), board, |_| {});
    let hw = Hardware {
        wide: false,
        ids: 8,
        wifi: false,
    };
    let _ = discovery::discover(&mut fs, &s, hw, discovery::Options::default(), |_| {});
    let card = fs.into_inner();
    let path: &[u8] = rng.pick(&[&b"/"[..], b"/Sub Dir", b"/Sub Dir/Nested"]);
    let _ = block_on(CardTape::<_, 4, 8>::folder(&vol, card, path));
}

#[test]
fn plt_055_damaged_card_images() {
    run("fs", 400, |rng| {
        let i = rng.index(FIXTURES.len());
        let base = &bases()[i];
        let mut card = Overlay::new(&base.data);
        damage(rng, &mut card, &base.meta);
        let Ok(vol) = block_on(Volume::mount(&mut card)) else {
            return;
        };
        let _ = (vol.clusters(), vol.cluster_bytes(), vol.size_bytes());
        let write = rng.bool();
        walk(&vol, &mut card, rng, write);
        if rng.one_in(3) {
            adapters(vol, card, rng);
        }
    });
}
