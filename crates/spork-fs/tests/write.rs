//! Creating, filling and removing files and growing directories on the
//! card images; every change is checked on a freshly mounted volume with
//! the independent checker in `common/check.rs`.

mod common;

use common::check::{Geo, check};
use common::{Card, block_on, pattern};
use spork_fs::{
    Created, DirEntry, Error, File, FsType, NAME_BUF_LEN, RemoveTree, TapeFileStore, TreeStep,
    Volume,
};

const FIXTURES: [&str; 5] = [
    "fat12-raw",
    "fat16-mbr",
    "fat32-mbr",
    "exfat-mbr",
    "exfat-gpt",
];

fn mount(card: &mut Card) -> Volume {
    block_on(Volume::mount(card)).unwrap()
}

fn names(vol: &Volume, card: &mut Card, path: &str) -> Vec<String> {
    let dir = block_on(vol.open_dir(card, path.as_bytes())).unwrap();
    let mut it = dir.iter();
    let mut name = [0u8; NAME_BUF_LEN];
    let mut out = Vec::new();
    while let Some(e) = block_on(it.next(vol, card, &mut name)).unwrap() {
        out.push(String::from_utf8(name[..e.name_len].to_vec()).unwrap());
    }
    out
}

fn create(
    card: &mut Card,
    dir: &str,
    name: &str,
    size: u64,
) -> Result<Created, Error<common::OutOfCard>> {
    let vol = mount(card);
    block_on(vol.create_file(card, dir.as_bytes(), name.as_bytes(), size))
}

/// Creates and zero fills a file; returns the progress reports.
fn create_filled(card: &mut Card, dir: &str, name: &str, size: u64) -> (Created, Vec<u64>) {
    let vol = mount(card);
    let mut c = block_on(vol.create_file(card, dir.as_bytes(), name.as_bytes(), size))
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let mut buf = vec![0x55u8; 4096];
    let mut done = Vec::new();
    block_on(vol.zero_fill(card, &mut c.entry, &mut buf, |d| done.push(d))).unwrap();
    (c, done)
}

fn lookup(card: &mut Card, path: &str) -> Result<Option<DirEntry>, Error<common::OutOfCard>> {
    let vol = mount(card);
    block_on(vol.lookup(card, path.as_bytes()))
}

fn read_all<const N: usize>(card: &mut Card, file: &File<N>) -> Vec<u8> {
    let mut buf = vec![0u8; file.size() as usize];
    block_on(file.read(card, 0, &mut buf)).unwrap();
    buf
}

fn cluster_bytes(card: &mut Card) -> u64 {
    mount(card).cluster_bytes()
}

/// A size that suits the fixture's free space.
fn image_size(name: &str) -> u64 {
    if name == "fat12-raw" {
        200_000
    } else {
        2_500_000
    }
}

#[test]
fn cfg_101_new_image_is_contiguous_and_zero_filled() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let size = image_size(name);

        // Old data in the clusters the image will take.
        let (junk, _) = create_filled(&mut card, "/", "junk.bin", size);
        let vol = mount(&mut card);
        let file: File<1> = block_on(File::open(&vol, &mut card, &junk.entry)).unwrap();
        block_on(file.write(&mut card, 0, &vec![0xAA; size as usize])).unwrap();
        let junk_range = file.sector_range().unwrap();
        block_on(vol.remove(&mut card, b"/junk.bin")).unwrap();
        assert_eq!(check(&mut card).free, before.free, "{name}");

        let (created, done) = create_filled(&mut card, "/", "HD40.bin", size);
        assert_eq!(created.fragments, 1, "{name}");
        assert_eq!(done.last(), Some(&size));
        assert!(done.windows(2).all(|w| w[0] < w[1]));

        let vol = mount(&mut card);
        let e = block_on(vol.lookup(&mut card, b"hd40.BIN"))
            .unwrap()
            .unwrap();
        assert_eq!((e.size, e.valid_size), (size, size), "{name}");
        assert_eq!(e.contiguous, vol.fs_type() == FsType::ExFat, "{name}");
        let file: File<1> = block_on(File::open(&vol, &mut card, &e)).unwrap();
        assert_eq!(file.sector_range(), Some(junk_range), "{name}");
        assert!(read_all(&mut card, &file).iter().all(|&b| b == 0), "{name}");
        block_on(file.write(&mut card, 1000, &pattern(5000, 3))).unwrap();

        // The new entry follows every existing one.
        assert_eq!(names(&vol, &mut card, "/").last().unwrap(), "HD40.bin");
        let after = check(&mut card);
        let clusters = size.div_ceil(vol.cluster_bytes()) as u32;
        assert_eq!(after.free, before.free - clusters, "{name}");
        assert_eq!(after.files, before.files + 1);
    }
}

#[test]
fn cfg_101_exfat_file_reads_zeros_before_it_is_filled() {
    for name in ["exfat-mbr", "exfat-gpt"] {
        let mut card = Card::fixture(name);
        let mut c = create(&mut card, "/", "HD41.bin", 100_000).unwrap();
        assert_eq!(c.entry.valid_size, 0);
        let vol = mount(&mut card);
        let e = block_on(vol.lookup(&mut card, b"/HD41.bin"))
            .unwrap()
            .unwrap();
        assert_eq!((e.size, e.valid_size), (100_000, 0));
        let file: File<1> = block_on(File::open(&vol, &mut card, &e)).unwrap();
        assert!(read_all(&mut card, &file).iter().all(|&b| b == 0));
        assert_eq!(
            block_on(file.write(&mut card, 0, &[1])),
            Err(Error::BeyondValidData)
        );

        // CFG-105: a copy writes the whole file, then marks it valid.
        block_on(vol.set_valid_size(&mut card, &mut c.entry, 100_000)).unwrap();
        let e = block_on(vol.lookup(&mut card, b"/HD41.bin"))
            .unwrap()
            .unwrap();
        assert_eq!(e.valid_size, 100_000);
        let file: File<1> = block_on(File::open(&vol, &mut card, &e)).unwrap();
        block_on(file.write(&mut card, 0, &pattern(100_000, 9))).unwrap();
        assert_eq!(read_all(&mut card, &file), pattern(100_000, 9));
        assert_eq!(
            block_on(vol.set_valid_size(&mut card, &mut c.entry, 100_001)),
            Err(Error::OutOfRange)
        );
        check(&mut card);
    }
}

#[test]
fn cfg_101_names_and_collisions() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        create(&mut card, "/", "HD40.BIN", 1000).unwrap();
        assert_eq!(create(&mut card, "/", "hd40.bin", 10), Err(Error::Exists));
        assert_eq!(create(&mut card, "/", "sub dir", 10), Err(Error::Exists));
        assert_eq!(
            create(&mut card, "/", "a long file name for an image file.img", 10),
            Err(Error::Exists)
        );
        for long in [
            "A long name for a new image.img",
            "A long name for a new image 2.img",
            "A long name for a new image 3.img",
            "Größe Äpfel.img",
            "x+y=z;[1].hda",
            ".dotfile",
        ] {
            create(&mut card, "/", long, 700).unwrap_or_else(|e| panic!("{name} {long}: {e:?}"));
        }
        let max = "m".repeat(251) + ".img";
        create(&mut card, "/Sub Dir", &max, 0).unwrap();
        for bad in ["", "a/b", "what?.img", "trailing.", "c:d"] {
            assert_eq!(
                create(&mut card, "/", bad, 1),
                Err(Error::InvalidName),
                "{bad}"
            );
        }
        assert_eq!(
            create(&mut card, "/", &"m".repeat(256), 1),
            Err(Error::InvalidName)
        );
        assert_eq!(
            create(&mut card, "/missing", "x.img", 1),
            Err(Error::NotFound)
        );
        assert_eq!(
            create(&mut card, "/HD10_512.hda", "x.img", 1),
            Err(Error::NotADirectory)
        );

        let vol = mount(&mut card);
        let root = names(&vol, &mut card, "/");
        for n in [
            "HD40.BIN",
            "A long name for a new image.img",
            "A long name for a new image 2.img",
            "A long name for a new image 3.img",
            "Größe Äpfel.img",
            "x+y=z;[1].hda",
            ".dotfile",
        ] {
            assert!(root.contains(&n.to_string()), "{name}: {n} in {root:?}");
        }
        assert!(names(&vol, &mut card, "/Sub Dir").contains(&max));
        let e = block_on(vol.lookup(&mut card, format!("/sub dir/{max}").as_bytes()))
            .unwrap()
            .unwrap();
        assert_eq!((e.size, e.first_cluster), (0, 0));
        check(&mut card);
    }
}

#[test]
fn fat_short_names_are_unique_and_exact_names_have_no_long_entries() {
    for name in ["fat12-raw", "fat16-mbr", "fat32-mbr"] {
        let mut card = Card::fixture(name);
        create(&mut card, "/", "HD40.BIN", 0).unwrap();
        for i in 0..12 {
            create(&mut card, "/", &format!("Same prefix long name {i}.img"), 0).unwrap();
        }
        // The root directory's raw entries.
        let vol = mount(&mut card);
        let g = Geo::read(&card, &vol);
        let root: Vec<u8> = if g.root_cluster == 0 {
            card.data[g.fats[g.fats.len() - 1] + g.fat_bytes..g.heap].to_vec()
        } else {
            g.chain(&card, g.root_cluster)
                .into_iter()
                .flat_map(|c| g.cluster_data(&card, c).to_vec())
                .collect()
        };
        let entries: Vec<&[u8]> = root.chunks(32).collect();
        let mut shorts = Vec::new();
        let mut long_entries = 0;
        for (k, e) in entries.iter().enumerate() {
            let short = e[0] != 0 && e[0] != 0xE5 && e[11] != 0x0F;
            if short && (e[0..5] == *b"SAMEP" || e[0..11] == *b"HD40    BIN") {
                shorts.push(String::from_utf8(e[0..11].to_vec()).unwrap());
                // Long-name entries directly in front, with this checksum.
                let sum = e[0..11]
                    .iter()
                    .fold(0u8, |s, &b| s.rotate_right(1).wrapping_add(b));
                long_entries += entries[..k]
                    .iter()
                    .rev()
                    .take_while(|l| l[11] == 0x0F && l[13] == sum && l[0] != 0xE5)
                    .count();
            }
        }
        assert!(
            shorts.contains(&"HD40    BIN".to_string()),
            "{name}: {shorts:?}"
        );
        assert!(shorts.contains(&"SAMEPR~1IMG".to_string()), "{shorts:?}");
        assert!(shorts.contains(&"SAMEP~10IMG".to_string()), "{shorts:?}");
        let mut unique = shorts.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 13, "{shorts:?}");
        // 12 names of 28 characters take 3 long-name entries each.
        assert_eq!(long_entries, 36);
        check(&mut card);
    }
}

#[test]
fn cfg_071_remove_frees_entries_and_clusters() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let cb = cluster_bytes(&mut card);
        let vol = mount(&mut card);
        block_on(vol.remove(&mut card, b"/FRAG.IMG")).unwrap();
        assert_eq!(lookup(&mut card, "/frag.img"), Err(Error::NotFound));
        let after = check(&mut card);
        assert_eq!(
            after.free,
            before.free + 141072u64.div_ceil(cb) as u32,
            "{name}"
        );
        assert_eq!(after.files, before.files - 1);

        let vol = mount(&mut card);
        block_on(vol.remove(&mut card, b"/readonly.img")).unwrap();
        block_on(vol.remove(&mut card, b"/empty.img")).unwrap();
        block_on(vol.remove(&mut card, b"/Sub Dir/Nested/deep.bin")).unwrap();
        assert_eq!(
            block_on(vol.remove(&mut card, b"/Sub Dir")),
            Err(Error::IsADirectory)
        );
        assert_eq!(
            block_on(vol.remove(&mut card, b"/")),
            Err(Error::IsADirectory)
        );
        assert_eq!(
            block_on(vol.remove(&mut card, b"/missing")),
            Err(Error::NotFound)
        );
        let root = names(&vol, &mut card, "/");
        assert!(!root.contains(&"readonly.img".to_string()));
        assert!(root.contains(&"spacer2.bin".to_string()));
        // Neighbours keep their data.
        let spacer: File<1> = block_on(vol.open_file(&mut card, b"spacer2.bin")).unwrap();
        assert_eq!(read_all(&mut card, &spacer), pattern(1, 9));
        assert_eq!(check(&mut card).files, before.files - 4);

        // A removed name can be created again.
        create_filled(&mut card, "/", "frag.img", 5000);
        assert_eq!(check(&mut card).files, before.files - 3);
    }
}

#[test]
fn cfg_101_fragmented_when_no_contiguous_run_is_free() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let cb = cluster_bytes(&mut card);
        // Single clusters f1 g1 f2 g2 f3 g3 at the lowest free clusters,
        // the rest of the volume in one file, then the g files go: three
        // free clusters, none next to another.
        for i in 1..=3 {
            create(&mut card, "/", &format!("F{i}.BIN"), cb).unwrap();
            create(&mut card, "/", &format!("G{i}.BIN"), cb).unwrap();
        }
        let vol = mount(&mut card);
        let free = block_on(vol.free_clusters(&mut card)).unwrap();
        create(&mut card, "/", "REST.BIN", u64::from(free) * cb).unwrap();
        assert_eq!(block_on(vol.free_clusters(&mut card)).unwrap(), 0);
        assert_eq!(create(&mut card, "/", "MORE.BIN", 1), Err(Error::NoSpace));
        for i in 1..=3 {
            block_on(vol.remove(&mut card, format!("/G{i}.BIN").as_bytes())).unwrap();
        }
        check(&mut card);

        let (c, _) = create_filled(&mut card, "/", "HD50.bin", 3 * cb - 100);
        assert_eq!(c.fragments, 3, "{name}");
        assert!(!c.entry.contiguous);
        let vol = mount(&mut card);
        let file: File<4> = block_on(vol.open_file(&mut card, b"/HD50.bin")).unwrap();
        assert_eq!(file.fragments(), 3);
        assert!(read_all(&mut card, &file).iter().all(|&b| b == 0));
        block_on(file.write(&mut card, 0, &pattern(3 * cb as usize - 100, 5))).unwrap();
        let file: File<4> = block_on(vol.open_file(&mut card, b"/HD50.bin")).unwrap();
        assert_eq!(
            read_all(&mut card, &file),
            pattern(3 * cb as usize - 100, 5)
        );
        assert_eq!(check(&mut card).free, 0);

        // Removing the fragmented file frees all three clusters.
        block_on(vol.remove(&mut card, b"/HD50.bin")).unwrap();
        assert_eq!(check(&mut card).free, 3);
    }
}

#[test]
fn directories_grow_when_full() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let mut dirs = vec!["/Sub Dir"];
        if !matches!(name, "fat12-raw" | "fat16-mbr") {
            dirs.push("/");
        }
        for dir in dirs {
            let clusters = |card: &mut Card| {
                let vol = mount(card);
                let g = Geo::read(card, &vol);
                match block_on(vol.lookup(card, dir.as_bytes())).unwrap() {
                    Some(e) => g.clusters_of(card, &e).len(),
                    None => g.chain(card, g.root_cluster).len(),
                }
            };
            let before = clusters(&mut card);
            let existing = names(&mount(&mut card), &mut card, dir);
            let mut made = Vec::new();
            let mut i = 0;
            while clusters(&mut card) < before + 2 {
                let n = format!("growth file number {i:03}.img");
                let size = if i % 10 == 0 { 1000 } else { 0 };
                create(&mut card, dir, &n, size).unwrap_or_else(|e| panic!("{name} {n}: {e:?}"));
                made.push(n);
                i += 1;
            }
            let vol = mount(&mut card);
            let listed = names(&vol, &mut card, dir);
            assert_eq!(listed.len(), existing.len() + made.len(), "{name} {dir}");
            assert_eq!(listed[existing.len()..], made[..], "{name} {dir}");
            if dir != "/" {
                let e = block_on(vol.lookup(&mut card, dir.as_bytes()))
                    .unwrap()
                    .unwrap();
                if vol.fs_type() == FsType::ExFat {
                    assert_eq!(e.size, (before as u64 + 2) * vol.cluster_bytes());
                    // The clusters behind it were taken, so it moved into
                    // the FAT.
                    assert!(!e.contiguous, "{name}");
                }
            }
            check(&mut card);
        }
        let vol = mount(&mut card);
        let deep: File<1> =
            block_on(vol.open_file(&mut card, b"/Sub Dir/Nested/deep.bin")).unwrap();
        assert_eq!(read_all(&mut card, &deep), pattern(513, 6));
        let cd: File<1> = block_on(vol.open_file(&mut card, b"/Sub Dir/CD3-a.iso")).unwrap();
        assert_eq!(read_all(&mut card, &cd), pattern(5000, 5));
    }
}

#[test]
fn fat12_16_root_directory_full() {
    for name in ["fat12-raw", "fat16-mbr"] {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let mut made = 0;
        let err = loop {
            match create(
                &mut card,
                "/",
                &format!("root file number {made:03}.img"),
                1,
            ) {
                Ok(_) => made += 1,
                Err(e) => break e,
            }
        };
        assert_eq!(err, Error::DirectoryFull, "{name}");
        let after = check(&mut card);
        assert_eq!(after.files, before.files + made);
        assert_eq!(after.free, before.free - made as u32, "{name}");

        // Freed slots are used again.
        let vol = mount(&mut card);
        block_on(vol.remove(&mut card, b"/HD10_512.hda")).unwrap();
        create(&mut card, "/", "HD10.BIN", 1).unwrap();
        check(&mut card);
    }
}

/// Grows `path` to `size` and writes `data` behind its old end.
fn append(card: &mut Card, path: &str, data: &[u8]) -> DirEntry {
    let vol = mount(card);
    let mut e = block_on(vol.lookup(card, path.as_bytes()))
        .unwrap()
        .unwrap();
    let old = e.size;
    block_on(vol.set_size(card, &mut e, old + data.len() as u64)).unwrap();
    let file: File<64> = block_on(File::open(&vol, card, &e)).unwrap();
    block_on(file.write(card, old, data)).unwrap();
    e
}

#[test]
fn tap_35_files_grow_in_place_and_are_cut() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let cb = cluster_bytes(&mut card) as usize;
        create(&mut card, "/", "tape.000", 0).unwrap();
        // Pieces smaller and larger than a cluster.
        let data = pattern(3 * cb + 300, 3);
        let mut at = 0;
        for piece in [100, cb - 100, 2 * cb, 300] {
            let e = append(&mut card, "/tape.000", &data[at..at + piece]);
            at += piece;
            assert_eq!(e.size, at as u64);
            assert_eq!(e.valid_size, at as u64);
            assert!(e.contiguous || mount(&mut card).fs_type() != FsType::ExFat);
        }
        let vol = mount(&mut card);
        let file: File<1> = block_on(vol.open_file(&mut card, b"/tape.000")).unwrap();
        assert_eq!(file.fragments(), 1, "{name}");
        assert_eq!(read_all(&mut card, &file), data);
        let stats = check(&mut card);
        assert_eq!(stats.free, before.free - 4, "{name}");

        // Cut inside the second cluster, then to nothing, then grow again.
        let mut e = block_on(vol.lookup(&mut card, b"/tape.000"))
            .unwrap()
            .unwrap();
        block_on(vol.set_size(&mut card, &mut e, cb as u64 + 5)).unwrap();
        let file: File<1> = block_on(vol.open_file(&mut card, b"/tape.000")).unwrap();
        assert_eq!(read_all(&mut card, &file), data[..cb + 5]);
        assert_eq!(check(&mut card).free, before.free - 2, "{name}");
        block_on(vol.set_size(&mut card, &mut e, 0)).unwrap();
        assert_eq!(e.first_cluster, 0);
        assert_eq!(check(&mut card).free, before.free, "{name}");
        append(&mut card, "/tape.000", &data[..cb + 1]);
        let file: File<1> = block_on(vol.open_file(&mut card, b"/tape.000")).unwrap();
        assert_eq!(read_all(&mut card, &file), data[..cb + 1]);
        assert_eq!(check(&mut card).free, before.free - 2, "{name}");
    }
}

#[test]
fn tap_35_growth_past_a_used_cluster_chains_the_file() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let cb = cluster_bytes(&mut card) as usize;
        let data = pattern(3 * cb, 8);
        create(&mut card, "/", "tape.000", 0).unwrap();
        append(&mut card, "/tape.000", &data[..cb]);
        // A second growing file takes the cluster behind the first.
        create(&mut card, "/", "tape.001", 0).unwrap();
        append(&mut card, "/tape.001", &data[..1]);
        append(&mut card, "/tape.000", &data[cb..]);
        let vol = mount(&mut card);
        let e = block_on(vol.lookup(&mut card, b"/tape.000"))
            .unwrap()
            .unwrap();
        assert!(!e.contiguous);
        let file: File<4> = block_on(vol.open_file(&mut card, b"/tape.000")).unwrap();
        assert_eq!(file.fragments(), 2, "{name}");
        assert_eq!(read_all(&mut card, &file), data);
        assert_eq!(check(&mut card).free, before.free - 4, "{name}");

        // Cutting back into the first piece frees the chained clusters.
        let mut e = e;
        block_on(vol.set_size(&mut card, &mut e, 10)).unwrap();
        let file: File<4> = block_on(vol.open_file(&mut card, b"/tape.000")).unwrap();
        assert_eq!(read_all(&mut card, &file), data[..10]);
        assert_eq!(check(&mut card).free, before.free - 2, "{name}");
        block_on(vol.remove(&mut card, b"/tape.000")).unwrap();
        assert_eq!(check(&mut card).free, before.free - 1, "{name}");
        let file: File<1> = block_on(vol.open_file(&mut card, b"/tape.001")).unwrap();
        assert_eq!(read_all(&mut card, &file), data[..1]);
    }
}

/// INI-050: a file grown in steps through its mapping (`File::grow`) is
/// mapped and filled exactly as when it is opened afresh, also when other
/// growing files take the clusters behind it, and with sizes that end
/// inside a cluster; the card ends as with growth through
/// `Volume::set_size`.
#[test]
fn ini_050_files_grow_from_their_mapping() {
    for name in FIXTURES {
        let mut stats = Vec::new();
        for through_mapping in [true, false] {
            let mut card = Card::fixture(name);
            let cb = cluster_bytes(&mut card) as usize;
            let vol = mount(&mut card);
            let mut e = create(&mut card, "/", "image.hda", 0).unwrap().entry;
            let mut f: File<64> = block_on(File::open(&vol, &mut card, &e)).unwrap();
            let data = pattern(9 * cb + 700, 5);
            let mut at = 0;
            for (i, piece) in [cb + 100, 300, 2 * cb, cb - 400, 2 * cb + 50, 650, 3 * cb]
                .iter()
                .enumerate()
            {
                let piece = (*piece).min(data.len() - at);
                if piece == 0 {
                    break;
                }
                let size = (at + piece) as u64;
                if through_mapping {
                    block_on(f.grow(&vol, &mut card, &mut e, size)).unwrap();
                    let fresh: File<64> = block_on(File::open(&vol, &mut card, &e)).unwrap();
                    assert_eq!(f.extents(), fresh.extents(), "{name} step {i}");
                } else {
                    block_on(vol.set_size(&mut card, &mut e, size)).unwrap();
                    f = block_on(File::open(&vol, &mut card, &e)).unwrap();
                }
                block_on(f.write(&mut card, at as u64, &data[at..at + piece])).unwrap();
                at += piece;
                assert_eq!(e.size, at as u64, "{name}");
                // Every other step a second file takes the cluster behind.
                if i % 2 == 0 {
                    let n = format!("other{i}.bin");
                    create(&mut card, "/", &n, 0).unwrap();
                    append(&mut card, &format!("/{n}"), &data[..1]);
                }
            }
            let file: File<64> = block_on(vol.open_file(&mut card, b"/image.hda")).unwrap();
            assert!(file.fragments() > 1, "{name}");
            assert_eq!(read_all(&mut card, &file), data[..at], "{name}");
            stats.push(check(&mut card).free);
        }
        assert_eq!(stats[0], stats[1], "{name}");
    }
}

/// OQ-PLT-27: an image written in place shows size 0 on the card until
/// it is finished; removed unfinished, it gives back its whole chain;
/// finished, it keeps the clusters of its data and records its size.
#[test]
fn oq_plt_27_unfinished_images_show_size_0_and_are_reclaimed() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let cb = cluster_bytes(&mut card);
        let vol = mount(&mut card);
        let exfat = vol.fs_type() == FsType::ExFat;
        let c = create(&mut card, "/", "image.hda", 8 * cb).unwrap();
        if exfat {
            // A NoFatChain file without its size would lose its clusters.
            assert!(matches!(
                block_on(vol.record_size(&mut card, &c.entry, 0)),
                Err(Error::Unsupported)
            ));
        } else {
            block_on(vol.record_size(&mut card, &c.entry, 0)).unwrap();
            let seen = lookup(&mut card, "/image.hda").unwrap().unwrap();
            assert_eq!(seen.size, 0, "{name}");
        }
        // Removed as it is: the eight clusters come back.
        block_on(vol.remove(&mut card, b"/image.hda")).unwrap();
        assert_eq!(check(&mut card).free, before.free, "{name}");

        // Written and finished at 3.5 clusters.
        let mut c = create(&mut card, "/", "image.hda", 8 * cb).unwrap();
        if exfat {
            // As the initiator does: preallocated with its size (INI-044).
            block_on(vol.set_valid_size(&mut card, &mut c.entry, 8 * cb)).unwrap();
        } else {
            block_on(vol.record_size(&mut card, &c.entry, 0)).unwrap();
        }
        let mut store: TapeFileStore<&mut Card, 64> =
            block_on(TapeFileStore::open(&vol, &mut card, c.entry)).unwrap();
        let data = pattern((7 * cb / 2) as usize, 4);
        block_on(spork_disk::ImageStore::write(&mut store, 0, &data)).unwrap();
        block_on(store.finish(data.len() as u64)).unwrap();
        drop(store);
        let seen = lookup(&mut card, "/image.hda").unwrap().unwrap();
        assert_eq!(seen.size, data.len() as u64, "{name}");
        let file: File<64> = block_on(vol.open_file(&mut card, b"/image.hda")).unwrap();
        assert_eq!(read_all(&mut card, &file), data, "{name}");
        assert_eq!(check(&mut card).free, before.free - 4, "{name}");
    }
}

#[test]
fn tap_35_resize_errors() {
    let mut card = Card::fixture("fat16-mbr");
    let vol = mount(&mut card);
    let mut ro = block_on(vol.lookup(&mut card, b"/readonly.img"))
        .unwrap()
        .unwrap();
    assert_eq!(
        block_on(vol.set_size(&mut card, &mut ro, 1)),
        Err(Error::ReadOnly)
    );
    let mut e = create(&mut card, "/", "big.tap", 0).unwrap().entry;
    assert_eq!(
        block_on(vol.set_size(&mut card, &mut e, 1 << 32)),
        Err(Error::FileTooLarge)
    );
    assert_eq!(
        block_on(vol.set_size(&mut card, &mut e, vol.size_bytes())),
        Err(Error::NoSpace)
    );
    assert_eq!(e.size, 0);
    check(&mut card);
}

#[test]
fn plt_072_rename_keeps_the_data_and_replaces_the_name() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let cb = cluster_bytes(&mut card) as usize;
        create(&mut card, "/", "log.txt", 0).unwrap();
        let data = pattern(2 * cb + 77, 5);
        append(&mut card, "/log.txt", &data[..cb + 1]);
        create(&mut card, "/", "other.bin", 0).unwrap();
        append(&mut card, "/other.bin", &data[..10]);
        // The log grows past a used cluster: on exFAT it gets a FAT chain.
        let old = append(&mut card, "/log.txt", &data[cb + 1..]);
        let mid = check(&mut card);
        let vol = mount(&mut card);
        let new = block_on(vol.rename(&mut card, b"/", &old, b"lastlog.txt")).unwrap();
        assert_eq!(
            (new.size, new.valid_size, new.first_cluster, new.contiguous),
            (old.size, old.valid_size, old.first_cluster, old.contiguous),
            "{name}"
        );
        assert_eq!(
            lookup(&mut card, "/log.txt"),
            Err(Error::NotFound),
            "{name}"
        );
        let file: File<4> = block_on(vol.open_file(&mut card, b"/LASTLOG.TXT")).unwrap();
        assert_eq!(read_all(&mut card, &file), data, "{name}");
        let after = check(&mut card);
        assert_eq!(after.files, before.files + 2, "{name}");
        // The data keeps its clusters; the directory may grow by one.
        assert!(mid.free - after.free <= 1, "{name}");

        // A new log of the old name; renaming onto an existing name fails.
        let e = create(&mut card, "/", "log.txt", 0).unwrap().entry;
        assert_eq!(
            block_on(vol.rename(&mut card, b"/", &e, b"LastLog.txt")),
            Err(Error::Exists)
        );
        let vol = mount(&mut card);
        block_on(vol.remove(&mut card, b"/lastlog.txt")).unwrap();
        block_on(vol.rename(&mut card, b"/", &e, b"lastlog.txt")).unwrap();
        // The old log's 3 clusters are free again.
        assert!(after.free + 3 - check(&mut card).free <= 1, "{name}");
    }
}

/// Sectors one pass over the directory `path` reads.
fn pass_sectors(card: &mut Card, path: &str) -> usize {
    let vol = mount(card);
    let before = card.reads.len();
    names(&vol, card, path);
    card.reads[before..].iter().map(|&(_, n)| n).sum()
}

/// One start-up's log rotation (PLT-072) and one export of the board
/// configuration (BCF-4): the files the firmware replaces again and
/// again.
fn rotate_and_export(card: &mut Card) {
    let vol = mount(card);
    match block_on(vol.remove(card, b"/lastlog.txt")) {
        Ok(()) | Err(Error::NotFound) => {}
        Err(e) => panic!("{e:?}"),
    }
    if let Ok(Some(log)) = block_on(vol.lookup(card, b"/log.txt")) {
        block_on(vol.rename(card, b"/", &log, b"lastlog.txt")).unwrap();
    }
    block_on(vol.create_file_in_free_slots(card, b"/", b"log.txt", 0)).unwrap();
    block_on(vol.create_file_in_free_slots(card, b"/", b"spork-board.new", 0)).unwrap();
    match block_on(vol.remove(card, b"/spork-board.toml")) {
        Ok(()) | Err(Error::NotFound) => {}
        Err(e) => panic!("{e:?}"),
    }
    let new = block_on(vol.lookup(card, b"/spork-board.new"))
        .unwrap()
        .unwrap();
    block_on(vol.rename(card, b"/", &new, b"spork-board.toml")).unwrap();
}

#[test]
fn plt_161_replaced_files_keep_the_directory_size() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        rotate_and_export(&mut card);
        let sectors = pass_sectors(&mut card, "/");
        for _ in 0..300 {
            rotate_and_export(&mut card);
        }
        assert_eq!(pass_sectors(&mut card, "/"), sectors, "{name}");
        let after = check(&mut card);
        assert_eq!(after.files, before.files + 3, "{name}");
    }
}

#[test]
fn plt_161_deleted_entries_at_the_end_end_the_directory() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let listed = {
            let vol = mount(&mut card);
            names(&vol, &mut card, "/")
        };
        let sectors = pass_sectors(&mut card, "/");
        for i in 0..60 {
            create(
                &mut card,
                "/",
                &format!("a long file name number {i:03}.img"),
                0,
            )
            .unwrap();
        }
        assert!(pass_sectors(&mut card, "/") > sectors, "{name}");
        let vol = mount(&mut card);
        // The first half leaves holes; the second half, last one first,
        // ends the directory behind the entries of the fixture.
        for i in (0..30).chain((30..60).rev()) {
            block_on(vol.remove(
                &mut card,
                format!("/a long file name number {i:03}.img").as_bytes(),
            ))
            .unwrap();
        }
        assert_eq!(pass_sectors(&mut card, "/"), sectors, "{name}");
        assert_eq!(names(&vol, &mut card, "/"), listed, "{name}");
        check(&mut card);
        // A directory that grew keeps its clusters; new entries go behind
        // the entries in use again.
        create(&mut card, "/", "again.img", 0).unwrap();
        let mut after = listed.clone();
        after.push("again.img".into());
        assert_eq!(names(&vol, &mut card, "/"), after, "{name}");
    }
}

/// Runs the operations of the tests above on one card; the result is
/// what `fsck` checks.
fn scenario(name: &str) -> Card {
    let mut card = Card::fixture(name);
    let cb = cluster_bytes(&mut card);
    create_filled(&mut card, "/", "HD40.bin", image_size(name));
    create(&mut card, "/", "Größe Äpfel.img", 700).unwrap();
    create(&mut card, "/", "HD41.BIN", 0).unwrap();
    let vol = mount(&mut card);
    block_on(vol.remove(&mut card, b"/frag.img")).unwrap();
    block_on(vol.remove(&mut card, b"/readonly.img")).unwrap();
    for i in 0..40 {
        create(
            &mut card,
            "/Sub Dir",
            &format!("growth file number {i:03}.img"),
            cb,
        )
        .unwrap();
    }
    for i in (0..40).step_by(2) {
        block_on(vol.remove(
            &mut card,
            format!("/Sub Dir/growth file number {i:03}.img").as_bytes(),
        ))
        .unwrap();
    }
    // A full volume with three single free clusters apart, then a file
    // across them.
    for i in 1..=3 {
        create(&mut card, "/", &format!("F{i}.BIN"), cb).unwrap();
        create(&mut card, "/", &format!("G{i}.BIN"), cb).unwrap();
    }
    let free = block_on(vol.free_clusters(&mut card)).unwrap();
    create(&mut card, "/", "REST.BIN", u64::from(free) * cb).unwrap();
    for i in 1..=3 {
        block_on(vol.remove(&mut card, format!("/G{i}.BIN").as_bytes())).unwrap();
    }
    let (c, _) = create_filled(&mut card, "/", "HD50.bin", 3 * cb);
    assert_eq!(c.fragments, 3);
    // Tape files that grew and were cut (TAP-35); the volume is full, so
    // two of them first give back clusters.
    block_on(vol.remove(&mut card, b"/REST.BIN")).unwrap();
    for name in ["tape.000", "tape.001"] {
        create(&mut card, "/", name, 0).unwrap();
    }
    let data = pattern(5 * cb as usize + 17, 4);
    append(&mut card, "/tape.000", &data[..cb as usize + 3]);
    append(&mut card, "/tape.001", &data[..10]);
    append(&mut card, "/tape.000", &data[cb as usize + 3..]);
    let mut e = block_on(vol.lookup(&mut card, b"/tape.000"))
        .unwrap()
        .unwrap();
    block_on(vol.set_size(&mut card, &mut e, 2 * cb + 1)).unwrap();
    block_on(vol.rename(&mut card, b"/", &e, b"lastlog.txt")).unwrap();
    // Replaced files reuse slots; deleted entries at the end of a
    // directory become end-of-directory slots.
    for _ in 0..5 {
        rotate_and_export(&mut card);
    }
    for i in 0..30 {
        create(
            &mut card,
            "/Sub Dir",
            &format!("trimmed file {i:02}.img"),
            0,
        )
        .unwrap();
    }
    for i in (0..30).rev() {
        block_on(vol.remove(
            &mut card,
            format!("/Sub Dir/trimmed file {i:02}.img").as_bytes(),
        ))
        .unwrap();
    }
    // A folder tree removed one entry per step (WEB-171).
    make_tree(&mut card, "/Tree", cb);
    remove_tree(&mut card, "/Tree");
    check(&mut card);
    card
}

/// Makes a folder with files and folders in it three levels deep:
/// 13 files of one cluster and 4 folders below `path`.
fn make_tree(card: &mut Card, path: &str, cb: u64) {
    let (dir, name) = path.rsplit_once('/').unwrap();
    let vol = mount(card);
    let dir = if dir.is_empty() { "/" } else { dir };
    block_on(vol.make_dir(card, dir.as_bytes(), name.as_bytes())).unwrap();
    for i in 0..5 {
        create(card, path, &format!("top file {i}.img"), cb).unwrap();
    }
    for sub in ["Sub A", "Sub B"] {
        let vol = mount(card);
        block_on(vol.make_dir(card, path.as_bytes(), sub.as_bytes())).unwrap();
        let p = format!("{path}/{sub}");
        for i in 0..3 {
            create(card, &p, &format!("file {i}.img"), cb).unwrap();
        }
    }
    let vol = mount(card);
    let deep = format!("{path}/Sub A");
    block_on(vol.make_dir(card, deep.as_bytes(), b"Deeper")).unwrap();
    let deep = format!("{deep}/Deeper");
    block_on(vol.make_dir(card, deep.as_bytes(), b"Deepest")).unwrap();
    create(card, &format!("{deep}/Deepest"), "last.img", cb).unwrap();
    create(card, &deep, "x.img", cb).unwrap();
}

/// Removes the folder at `path` step by step; the steps taken.
fn remove_tree(card: &mut Card, path: &str) -> (RemoveTree<96>, usize) {
    let vol = mount(card);
    let mut t = RemoveTree::<96>::new(path.as_bytes()).unwrap();
    let mut steps = 0;
    loop {
        steps += 1;
        assert!(steps < 1000, "{path}: no end");
        if block_on(t.step(&vol, card)).unwrap() == TreeStep::Done {
            return (t, steps);
        }
    }
}

/// Checks the changed cards with the macOS file system checkers:
/// `cargo test -p spork-fs --test write -- --ignored`.
#[test]
#[ignore = "needs macOS fsck_msdos, fsck_exfat and hdiutil"]
fn fsck_accepts_changed_volumes() {
    use std::process::Command;
    let dir = std::env::temp_dir().join(format!("spork-fs-fsck-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in FIXTURES {
        let mut card = scenario(name);
        let vol = mount(&mut card);
        let p = vol.partition();
        let start = p.start as usize * 512;
        let part = &card.data[start..start + p.sectors as usize * 512];
        let img = dir.join(format!("{name}.img"));
        std::fs::write(&img, part).unwrap();
        let out = if vol.fs_type() == FsType::ExFat {
            let attach = Command::new("hdiutil")
                .args([
                    "attach",
                    "-nomount",
                    "-imagekey",
                    "diskimage-class=CRawDiskImage",
                ])
                .arg(&img)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&attach.stdout).to_string();
            let disk = text.split_whitespace().next().unwrap().to_string();
            let out = Command::new("fsck_exfat")
                .args(["-n", &disk])
                .output()
                .unwrap();
            Command::new("hdiutil")
                .args(["detach", &disk])
                .output()
                .unwrap();
            out
        } else {
            Command::new("fsck_msdos")
                .arg("-n")
                .arg(&img)
                .output()
                .unwrap()
        };
        let log = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name}:\n{log}");
        assert!(
            !log.contains("CORRECT") && !log.contains("FIX") && !log.contains("orphan"),
            "{name}:\n{log}"
        );
        eprintln!("{name}:\n{log}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// WEB-161: the count in pieces agrees with the full scan, before and
/// after files take clusters, and FSInfo gives FAT32's count at once.
#[test]
fn web_161_free_space_counted_in_pieces() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let cb = cluster_bytes(&mut card);
        for round in 0..2 {
            if round == 1 {
                create(&mut card, "/", "BIG.BIN", 5 * cb).unwrap();
            }
            let vol = mount(&mut card);
            let full = block_on(vol.free_clusters(&mut card)).unwrap();
            let mut counter = spork_fs::FreeCounter::new();
            let mut buf = [0u8; 1024];
            let counted = loop {
                match block_on(counter.step(&vol, &mut card, &mut buf)) {
                    Ok(Some(n)) => break Some(n),
                    Ok(None) => {}
                    Err(Error::Unsupported) if vol.fs_type() == FsType::Fat12 => break None,
                    Err(e) => panic!("{name}: {e:?}"),
                }
            };
            if let Some(n) = counted {
                assert_eq!(n, full, "{name} round {round}");
            }
            let mut sector = [0u8; 512];
            let hint = block_on(spork_fs::FreeCounter::hint(&vol, &mut card, &mut sector)).unwrap();
            if let Some(h) = hint {
                assert_eq!(vol.fs_type(), FsType::Fat32);
                assert!(h <= vol.clusters());
            }
        }
    }
}

#[test]
fn scf_85_rename_entry_moves_files_and_directories_by_name() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let data = pattern(3000, 9);
        create(&mut card, "/", "Conv10_512.hda", 0).unwrap();
        let old = append(&mut card, "/Conv10_512.hda", &data);
        let vol = mount(&mut card);
        let new = block_on(vol.rename_entry(&mut card, b"/", &old, b"scsi1-fixed.hda")).unwrap();
        assert_eq!(new.first_cluster, old.first_cluster, "{name}");
        assert_eq!(
            lookup(&mut card, "/Conv10_512.hda"),
            Err(Error::NotFound),
            "{name}"
        );
        let file: File<4> = block_on(vol.open_file(&mut card, b"/scsi1-fixed.hda")).unwrap();
        assert_eq!(read_all(&mut card, &file), data, "{name}");
        let after = check(&mut card);
        assert_eq!(after.files, before.files + 1, "{name}");

        // A directory keeps its entries under the new name.
        let vol = mount(&mut card);
        let dir = names(&vol, &mut card, "/").into_iter().find(
            |n| matches!(lookup(&mut card, &format!("/{n}")), Ok(Some(e)) if e.attributes.is_dir()),
        );
        let Some(dir) = dir else { continue };
        let inside = names(&vol, &mut card, &format!("/{dir}"));
        let e = lookup(&mut card, &format!("/{dir}")).unwrap().unwrap();
        let vol = mount(&mut card);
        let moved = block_on(vol.rename_entry(&mut card, b"/", &e, b"scsi3-cdrom")).unwrap();
        assert!(moved.attributes.is_dir(), "{name}");
        assert_eq!(names(&vol, &mut card, "/scsi3-cdrom"), inside, "{name}");
        assert_eq!(
            lookup(&mut card, &format!("/{dir}")),
            Err(Error::NotFound),
            "{name}"
        );
        check(&mut card);

        // The old name of an interrupted rename goes without its data.
        let e = lookup(&mut card, "/scsi1-fixed.hda").unwrap().unwrap();
        let vol = mount(&mut card);
        block_on(vol.create_file_in_free_slots(&mut card, b"/", b"again.hda", 0)).unwrap();
        block_on(vol.unlink(&mut card, b"/again.hda")).unwrap();
        assert_eq!(
            lookup(&mut card, "/again.hda"),
            Err(Error::NotFound),
            "{name}"
        );
        assert_eq!(
            lookup(&mut card, "/scsi1-fixed.hda")
                .unwrap()
                .unwrap()
                .first_cluster,
            e.first_cluster
        );
        check(&mut card);
    }
}

#[test]
fn scf_85_a_conversion_runs_on_the_card_images() {
    use spork_config::Board;
    use spork_config::discovery::{Hardware, Options};
    use spork_config::mode_convert::{self, Files as _, Input, Plan, Runner, Source, Step};
    use spork_config::settings::CardMode;
    use spork_fs::CardFs;

    let text = b"[system]\ndirs = [\"/\"]\n".to_vec();
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        for f in ["Conv2_1024.hda", "CD3-a.iso"] {
            create(&mut card, "/", f, 4096).unwrap();
        }
        let vol = mount(&mut card);
        let mut fs = CardFs::new(&mut card, vol);
        let board = Board {
            ids: 8,
            max_width: 0,
            cd_audio_default: false,
        };
        let input = Input {
            target: CardMode::Native,
            board,
            bcf: None,
            hw: Hardware {
                wide: false,
                ids: 8,
                wifi: false,
            },
            opts: Options::default(),
            platform: spork_config::identity::Platform {
                apple_disk_product: b"P",
                revision: b"1",
            },
            keep_protocol: false,
            keep_names: &[],
        };
        // The plan in its fixed budget: the text buffer and the plan.
        let mut p = Box::new(Plan::new(CardMode::Native));
        let mut found = Box::<spork_config::discovery::Discovery>::default();
        let mut buf = vec![0u8; mode_convert::TEXT_BYTES];
        buf[..text.len()].copy_from_slice(&text);
        let mut w = mode_convert::Work {
            text: &mut buf,
            plan: &mut p,
            found: &mut found,
        };
        let n = mode_convert::plan_into(&mut w, &mut fs, Source::Text(text.len()), &input);
        assert!(n > 0, "{name}");
        assert!(!p.blocked(), "{name}: {:?}", p.notes().collect::<Vec<_>>());
        assert!(
            p.renames()
                .any(|r| r.old == b"/CD3-a.iso" && r.new == b"/a.iso"),
            "{name}"
        );
        let mut new = vec![0u8; mode_convert::TEXT_BYTES];
        let len = fs
            .read(mode_convert::PLAN_CONFIG, &mut new)
            .unwrap()
            .unwrap();
        new.truncate(len);
        let mut work = vec![0u8; mode_convert::WORK_BYTES];
        let mut r = Runner::new(p.rename_count());
        while !r.finished() {
            r.step(&mut fs, &mut work);
        }
        assert_eq!(r.step, Step::Done, "{name}: {r:?}");
        drop(fs);
        assert!(lookup(&mut card, "/a.iso").unwrap().is_some(), "{name}");
        assert_eq!(
            lookup(&mut card, "/CD3-a.iso"),
            Err(Error::NotFound),
            "{name}"
        );
        assert_eq!(
            lookup(&mut card, "/spork-convert.toml"),
            Err(Error::NotFound),
            "{name}"
        );
        let vol = mount(&mut card);
        let file: File<4> = block_on(vol.open_file(&mut card, b"/spork.toml")).unwrap();
        let got = read_all(&mut card, &file);
        assert_eq!(got, new, "{name}");
        for f in ["/spork-convert.new", "/spork-convert.cfg", "/spork.new"] {
            assert_eq!(lookup(&mut card, f), Err(Error::NotFound), "{name} {f}");
        }
        check(&mut card);
    }
}

#[test]
fn web_171_folders_are_made_and_removed() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let vol = mount(&mut card);
        let d = block_on(vol.make_dir(&mut card, b"/", b"New Folder")).unwrap();
        assert!(d.attributes.is_dir(), "{name}");
        check(&mut card);
        assert_eq!(
            block_on(vol.make_dir(&mut card, b"/", b"new folder")),
            Err(Error::Exists),
            "{name}"
        );
        // A file in it, and a folder in that.
        create(&mut card, "/New Folder", "a.img", 3000).unwrap();
        let vol = mount(&mut card);
        block_on(vol.make_dir(&mut card, b"/New Folder", b"sub")).unwrap();
        check(&mut card);
        let mut inside = names(&vol, &mut card, "/New Folder");
        inside.retain(|n| n != "." && n != "..");
        assert_eq!(inside, ["a.img", "sub"], "{name}");
        assert_eq!(
            block_on(vol.remove_dir(&mut card, b"/New Folder")),
            Err(Error::Exists),
            "{name}"
        );
        block_on(vol.remove_dir(&mut card, b"/New Folder/sub")).unwrap();
        block_on(vol.remove(&mut card, b"/New Folder/a.img")).unwrap();
        block_on(vol.remove_dir(&mut card, b"/New Folder")).unwrap();
        assert_eq!(
            lookup(&mut card, "/New Folder"),
            Err(Error::NotFound),
            "{name}"
        );
        let after = check(&mut card);
        assert_eq!(after.files, before.files, "{name}");
        assert!(before.free - after.free <= 1, "{name}");
    }
}

#[test]
fn web_171_folders_are_removed_with_their_content_at_any_depth() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let before = check(&mut card);
        let cb = cluster_bytes(&mut card);
        make_tree(&mut card, "/Tree", cb);
        let made = check(&mut card);
        assert_eq!(made.files, before.files + 13, "{name}");
        let (t, steps) = remove_tree(&mut card, "/Tree");
        assert_eq!((t.files, t.bytes, t.folders), (13, 13 * cb, 5), "{name}");
        // One step per file, two per folder (into it, then out).
        assert_eq!(steps, 13 + 2 * 5 - 1, "{name}");
        assert!(t.done(), "{name}");
        assert_eq!(lookup(&mut card, "/Tree"), Err(Error::NotFound), "{name}");
        let after = check(&mut card);
        assert_eq!(after.files, before.files, "{name}");
        assert!(before.free - after.free <= 1, "{name}");
    }
}

#[test]
fn web_171_each_request_removes_an_entry_when_its_time_is_over_at_once() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let cb = cluster_bytes(&mut card);
        make_tree(&mut card, "/Tree", cb);
        let vol = mount(&mut card);
        let mut requests = 0;
        loop {
            requests += 1;
            assert!(requests < 1000, "{name}: no end");
            let mut t = RemoveTree::<96>::new(b"/Tree").unwrap();
            block_on(t.steps(&vol, &mut card, || true)).unwrap();
            assert_eq!(t.files + t.folders, 1, "{name}");
            if t.done() {
                break;
            }
        }
        assert!(!names(&vol, &mut card, "/").iter().any(|n| n == "Tree"));
    }
}

#[test]
fn web_171_tree_removal_resumes_and_keeps_bounds() {
    let mut card = Card::fixture("fat32-mbr");
    let cb = cluster_bytes(&mut card);
    make_tree(&mut card, "/Tree", cb);
    // A removal broken off after some steps: a new one from the same
    // path finishes it, as a repeated request does.
    let vol = mount(&mut card);
    let mut t = RemoveTree::<96>::new(b"/Tree/").unwrap();
    for _ in 0..9 {
        block_on(t.step(&vol, &mut card)).unwrap();
    }
    check(&mut card);
    let (rest, _) = remove_tree(&mut card, "/Tree");
    assert_eq!(t.files + rest.files, 13);
    assert_eq!(lookup(&mut card, "/Tree"), Err(Error::NotFound));
    check(&mut card);
    // The root is never a tree to remove; a path longer than the buffer
    // stops before anything is removed below it.
    assert!(RemoveTree::<96>::new(b"/").is_none());
    make_tree(&mut card, "/Tree", cb);
    let vol = mount(&mut card);
    let mut short = RemoveTree::<12>::new(b"/Tree").unwrap();
    let mut r = Ok(TreeStep::Working);
    for _ in 0..20 {
        r = block_on(short.step(&vol, &mut card));
        if r.is_err() {
            break;
        }
    }
    assert_eq!(r, Err(Error::NameTooLong));
    check(&mut card);
    // A file is no folder.
    create(&mut card, "/", "plain.img", cb).unwrap();
    let vol = mount(&mut card);
    let mut f = RemoveTree::<96>::new(b"/plain.img").unwrap();
    assert_eq!(block_on(f.step(&vol, &mut card)), Err(Error::NotADirectory));
}

/// A card that rejects a write while a folder is made leaves the folder
/// complete or absent, never a file in its place (WEB-171): every write
/// of `make_dir` is made to fail in turn, once.
#[test]
fn web_171_failed_make_dir_leaves_no_file() {
    for name in FIXTURES {
        let mut n = 0;
        loop {
            let mut card = Card::fixture(name);
            let vol = mount(&mut card);
            card.writes_left = Some(n);
            let r = block_on(vol.make_dir(&mut card, b"/", b"TP5"));
            card.writes_left = None;
            match lookup(&mut card, "/TP5").unwrap_or(None) {
                Some(e) => {
                    assert!(r.is_ok(), "{name}: write {n} failed, {e:?} left");
                    assert!(e.attributes.is_dir(), "{name}: TP5 is not a folder");
                }
                None => assert!(r.is_err(), "{name}: make_dir succeeded without a folder"),
            }
            if r.is_ok() {
                // A failed write may leave lost clusters, never a file on
                // free clusters; the volume is checked after the folder is
                // made.
                check(&mut card);
                break;
            }
            n += 1;
            assert!(n < 200, "{name}: make_dir never succeeds");
        }
        assert!(n > 2, "{name}: only {n} writes");
    }
}

#[test]
fn plt_198_modification_time_is_written_and_read_back() {
    let tz = spork_time::Tz::parse(b"CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
    // 2026-12-09 14:35:13.34 local.
    let stamp = spork_time::FatStamp::of(&tz, 1_796_823_313_345).unwrap();
    for name in FIXTURES {
        if name == "fat12-raw" {
            continue;
        }
        let mut card = Card::fixture(name);
        let mut c = create(&mut card, "/", "log.txt", 1000).unwrap();
        let vol = mount(&mut card);
        block_on(vol.set_modified(&mut card, &mut c.entry, stamp)).unwrap();
        // A fresh lookup also checks the exFAT entry set checksum.
        let e = lookup(&mut card, "/log.txt").unwrap().unwrap();
        assert_eq!(e.modified, c.entry.modified, "{name}");
        assert_eq!(
            (e.modified.date, e.modified.time),
            (stamp.date, stamp.time),
            "{name}"
        );
        let back = e.modified.utc_ms(&tz).unwrap();
        if name.starts_with("exfat") {
            assert_eq!(back, 1_796_823_313_340, "{name}");
        } else {
            // FAT keeps even seconds of local time.
            assert_eq!(back, 1_796_823_312_000, "{name}");
        }
        assert_eq!(e.size, 1000, "{name}");
        check(&mut card);
    }
}
