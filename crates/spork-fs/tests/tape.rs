//! Tape image files and folder tapes on card images (TAP-30 to TAP-37),
//! driven through the raw tape of the tape personality.

mod common;

use common::check::check;
use common::{Card, Shared, block_on, pattern};
use spork_disk::ImageStore;
use spork_fs::{CardTape, File, TapeFileStore, Volume};
use spork_tape::raw::RawTape;
use spork_tape::{NAME_MAX, TapeFolder, TapeImage};

const FIXTURES: [&str; 5] = [
    "fat12-raw",
    "fat16-mbr",
    "fat32-mbr",
    "exfat-mbr",
    "exfat-gpt",
];

type Tape = CardTape<Shared, 8, 64>;

fn mount(card: &Shared) -> Volume {
    block_on(Volume::mount(&mut card.clone())).unwrap()
}

fn file_data(card: &Shared, path: &str) -> Vec<u8> {
    let vol = mount(card);
    let mut dev = card.clone();
    let file: File<8> = block_on(vol.open_file(&mut dev, path.as_bytes())).unwrap();
    let mut buf = vec![0u8; file.size() as usize];
    block_on(file.read(&mut dev, 0, &mut buf)).unwrap();
    buf
}

fn names(card: &Shared, path: &str) -> Vec<String> {
    let vol = mount(card);
    let mut dev = card.clone();
    let dir = block_on(vol.open_dir(&mut dev, path.as_bytes())).unwrap();
    let mut it = dir.iter();
    let mut name = [0u8; spork_fs::NAME_BUF_LEN];
    let mut out = Vec::new();
    while let Some(e) = block_on(it.next(&vol, &mut dev, &mut name)).unwrap() {
        out.push(String::from_utf8(name[..e.name_len].to_vec()).unwrap());
    }
    out
}

fn last_name(t: &impl TapeFolder) -> String {
    let mut out = [0u8; NAME_MAX];
    let n = t.last_name(&mut out);
    String::from_utf8(out[..n].to_vec()).unwrap()
}

#[test]
fn tap_35_tape_file_grows_and_is_cut() {
    for name in FIXTURES {
        let card = Shared::new(Card::fixture(name));
        let vol = mount(&card);
        let e = block_on(vol.lookup(&mut card.clone(), b"/empty.img"))
            .unwrap()
            .unwrap();
        let mut f: TapeFileStore<Shared, 8> =
            block_on(TapeFileStore::open(&vol, card.clone(), e)).unwrap();
        let data = pattern(70_000, 11);
        block_on(f.write(0, &data[..30_000])).unwrap();
        block_on(f.write(30_000, &data[30_000..])).unwrap();
        // A write behind the end leaves zeros in the gap.
        block_on(f.write(80_000, &[0xAA; 10])).unwrap();
        block_on(f.flush()).unwrap();
        assert_eq!(f.size(), 80_010);
        let mut back = vec![0u8; 80_010];
        block_on(f.read(0, &mut back)).unwrap();
        assert_eq!(&back[..70_000], &data[..]);
        assert!(back[70_000..80_000].iter().all(|&b| b == 0));
        assert_eq!(file_data(&card, "/empty.img"), back, "{name}");

        block_on(f.truncate(1000)).unwrap();
        assert_eq!(f.size(), 1000);
        assert_eq!(file_data(&card, "/empty.img"), data[..1000], "{name}");
        drop(f);
        check(&mut card.0.borrow_mut());
    }
}

#[test]
fn tap_30_folder_tape_order_and_members() {
    for name in FIXTURES {
        let card = Shared::new(Card::fixture(name));
        let vol = mount(&card);
        let t: Tape = block_on(CardTape::folder(&vol, card.clone(), b"/")).unwrap();
        assert!(t.is_folder());
        let sizes: Vec<u64> = (0..t.count()).map(|i| t.size(i)).collect();
        let mut order = vec!["A long file name for an image file.img", "empty.img"];
        let numbered: Vec<String> = (0..20).map(|i| format!("file{i:02}.txt")).collect();
        order.extend(numbered.iter().map(String::as_str));
        let long = format!("{}.img", "n".repeat(130));
        order.extend(["frag.img", "HD10_512.hda", &long, "readonly.img"]);
        order.extend(["spacer1.bin", "spacer2.bin", "Übergrößenträger.img"]);
        let expect: Vec<u64> = order
            .iter()
            .map(|n| {
                let path = format!("/{n}");
                block_on(vol.lookup(&mut card.clone(), path.as_bytes()))
                    .unwrap()
                    .unwrap()
                    .size
            })
            .collect();
        assert_eq!(sizes, expect, "{name}");
        assert_eq!(last_name(&t), "Übergrößenträger.img");

        let small: Result<CardTape<Shared, 8, 4>, _> =
            block_on(CardTape::folder(&vol, card.clone(), b"/"));
        assert_eq!(
            small.err(),
            Some(spork_fs::Error::TooFragmented { fragments: 29 })
        );
    }
}

#[test]
fn tap_31_tap_34_tap_35_tap_36_folder_tape_on_a_card() {
    for name in FIXTURES {
        let card = Shared::new(Card::fixture(name));
        let vol = mount(&card);
        block_on(vol.remove(&mut card.clone(), b"/Sub Dir/Nested/deep.bin")).unwrap();
        let t: Tape = block_on(CardTape::folder(&vol, card.clone(), b"/Sub Dir/Nested")).unwrap();
        assert_eq!(t.count(), 0);
        // TAP-31: an empty folder tape gets tape.000.
        let mut raw = block_on(RawTape::open(t)).ok().unwrap();
        assert_eq!(raw.count(), 1);
        let bs = 512;
        let data = pattern(3 * 512, 12);
        block_on(raw.prepare_write(bs)).unwrap();
        block_on(raw.write_at_head(bs, 0, &data)).unwrap();
        raw.forward(3, bs);
        // TAP-52: the second filemark is stored as an empty file.
        assert_eq!(block_on(raw.write_filemarks(2, bs, false)).unwrap(), 0);
        // TAP-34: data behind the last filemark goes into a new file.
        block_on(raw.prepare_write(bs)).unwrap();
        block_on(raw.write_at_head(bs, 0, &data[..512])).unwrap();
        raw.forward(1, bs);
        block_on(raw.flush()).unwrap();
        let t = block_on(raw.close());
        assert_eq!(t.count(), 3);
        assert_eq!(last_name(&t), "tape.002");
        assert_eq!(file_data(&card, "/Sub Dir/Nested/tape.000"), data);
        assert_eq!(file_data(&card, "/Sub Dir/Nested/tape.001"), b"");
        assert_eq!(file_data(&card, "/Sub Dir/Nested/tape.002"), data[..512]);

        // Read from the card again; TAP-35: a write in the first file cuts
        // it and removes the files behind it, and the next file name
        // follows the remaining last file.
        let t: Tape = block_on(CardTape::folder(&vol, card.clone(), b"/Sub Dir/Nested")).unwrap();
        assert_eq!(t.count(), 3);
        assert_eq!(last_name(&t), "tape.002");
        let mut raw = block_on(RawTape::open(t)).ok().unwrap();
        raw.forward(1, bs);
        block_on(raw.prepare_write(bs)).unwrap();
        assert_eq!(raw.count(), 1);
        block_on(raw.write_filemarks(2, bs, false)).unwrap();
        let t = block_on(raw.close());
        assert_eq!(t.count(), 2);
        assert_eq!(last_name(&t), "tape.001");
        assert_eq!(
            names(&card, "/Sub Dir/Nested"),
            ["._deep.bin", "tape.000", "tape.001"],
            "{name}"
        );
        assert_eq!(file_data(&card, "/Sub Dir/Nested/tape.000"), data[..512]);
        assert_eq!(file_data(&card, "/Sub Dir/Nested/tape.001"), b"");
        drop(t);
        check(&mut card.0.borrow_mut());
    }
}
