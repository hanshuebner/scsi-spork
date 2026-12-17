//! Mounting, directories and files on card images made by the macOS file
//! system drivers (`fixtures/make-fixtures.sh`).

mod common;

use common::{Card, block_on, pattern};
use spork_fs::{DirEntry, Error, File, FsType, NAME_BUF_LEN, Scheme, Volume};

/// Every fixture with its file system type.
const FIXTURES: [(&str, FsType); 5] = [
    ("fat12-raw", FsType::Fat12),
    ("fat16-mbr", FsType::Fat16),
    ("fat32-mbr", FsType::Fat32),
    ("exfat-mbr", FsType::ExFat),
    ("exfat-gpt", FsType::ExFat),
];

/// Files of every fixture: path, size, pattern seed.
fn files() -> Vec<(String, usize, u32)> {
    let mut v: Vec<(String, usize, u32)> = vec![
        ("HD10_512.hda".into(), 70000, 1),
        ("A long file name for an image file.img".into(), 1234, 2),
        ("hidden.img".into(), 600, 3),
        ("readonly.img".into(), 1024, 4),
        ("Sub Dir/CD3-a.iso".into(), 5000, 5),
        ("Sub Dir/Nested/deep.bin".into(), 513, 6),
        ("frag.img".into(), 141072, 7),
        ("empty.img".into(), 0, 0),
        ("Übergrößenträger.img".into(), 300, 40),
        (format!("{}.img", "n".repeat(130)), 200, 41),
    ];
    for i in 0..20 {
        v.push((format!("file{i:02}.txt"), 100, 20 + i));
    }
    v
}

fn mount(name: &str) -> (Card, Volume) {
    let mut card = Card::fixture(name);
    let vol = block_on(Volume::mount(&mut card)).unwrap();
    (card, vol)
}

fn list(vol: &Volume, card: &mut Card, path: &str) -> Vec<(String, DirEntry)> {
    let dir = block_on(vol.open_dir(card, path.as_bytes())).unwrap();
    let mut it = dir.iter();
    let mut name = [0u8; NAME_BUF_LEN];
    let mut out = Vec::new();
    while let Some(e) = block_on(it.next(vol, card, &mut name)).unwrap() {
        out.push((String::from_utf8(name[..e.name_len].to_vec()).unwrap(), e));
    }
    out
}

fn read_all<const N: usize>(card: &mut Card, file: &File<N>) -> Vec<u8> {
    let mut buf = vec![0u8; file.size() as usize];
    block_on(file.read(card, 0, &mut buf)).unwrap();
    buf
}

#[test]
fn plt_055_mounts_fat12_on_card_without_partition_table() {
    let (_, vol) = mount("fat12-raw");
    assert_eq!(vol.fs_type(), FsType::Fat12);
    assert_eq!(vol.partition().scheme, Scheme::Whole);
    assert_eq!(vol.partition().start, 0);
}

#[test]
fn plt_055_mounts_fat16_in_first_mbr_partition() {
    let (_, vol) = mount("fat16-mbr");
    assert_eq!(vol.fs_type(), FsType::Fat16);
    assert!(matches!(vol.partition().scheme, Scheme::Mbr(_)));
    assert_eq!(vol.partition().start, 1);
}

#[test]
fn plt_055_mounts_fat32_in_first_mbr_partition() {
    let (_, vol) = mount("fat32-mbr");
    assert_eq!(vol.fs_type(), FsType::Fat32);
    assert_eq!(vol.partition().scheme, Scheme::Mbr(0x0B));
}

#[test]
fn plt_055_mounts_exfat_in_first_mbr_partition() {
    let (_, vol) = mount("exfat-mbr");
    assert_eq!(vol.fs_type(), FsType::ExFat);
    assert_eq!(vol.partition().scheme, Scheme::Mbr(0x07));
}

#[test]
fn plt_055_mounts_exfat_in_gpt_basic_data_partition() {
    let (_, vol) = mount("exfat-gpt");
    assert_eq!(vol.fs_type(), FsType::ExFat);
    assert!(matches!(vol.partition().scheme, Scheme::Gpt(_)));
}

#[test]
fn plt_055_whole_card_when_first_partition_has_no_filesystem() {
    // A FAT12 volume on the whole card, behind an MBR whose only entry
    // points at an empty sector range.
    let mut card = Card::fixture("fat12-raw");
    let mut mbr_card = card.data.clone();
    let entry = [0x00, 0, 0, 0, 0x06, 0, 0, 0, 100, 0, 0, 0, 10, 0, 0, 0];
    mbr_card[446..462].copy_from_slice(&entry);
    mbr_card[462..510].fill(0);
    mbr_card[100 * 512..110 * 512].fill(0);
    card.data = mbr_card;
    let vol = block_on(Volume::mount(&mut card)).unwrap();
    assert_eq!(vol.fs_type(), FsType::Fat12);
    assert_eq!(vol.partition().scheme, Scheme::Whole);
}

#[test]
fn plt_055_card_without_filesystem() {
    let mut card = Card::new(vec![0; 4 << 20]);
    assert_eq!(block_on(Volume::mount(&mut card)), Err(Error::NoFilesystem));

    // A partition table whose partition was wiped.
    let mut card = Card::fixture("fat16-mbr");
    card.data[512..1024].fill(0);
    assert_eq!(block_on(Volume::mount(&mut card)), Err(Error::NoFilesystem));
}

#[test]
fn plt_055_damaged_exfat_boot_checksum_is_rejected() {
    let mut card = Card::fixture("exfat-mbr");
    // A byte of the boot code, covered by the boot checksum.
    card.data[512 + 200] ^= 0xFF;
    assert_eq!(block_on(Volume::mount(&mut card)), Err(Error::NoFilesystem));
}

#[test]
fn plt_055_damaged_gpt_header_is_not_used() {
    let mut card = Card::fixture("exfat-gpt");
    card.data[512 + 40] ^= 0xFF;
    assert_eq!(block_on(Volume::mount(&mut card)), Err(Error::NoFilesystem));
}

#[test]
fn plt_056_volume_type_and_size() {
    for (name, fs_type) in FIXTURES {
        let (card, vol) = mount(name);
        assert_eq!(vol.fs_type(), fs_type, "{name}");
        let card_bytes = card.data.len() as u64;
        assert!(vol.size_bytes() <= card_bytes, "{name}");
        assert!(vol.size_bytes() > card_bytes * 8 / 10, "{name}");
        assert!(vol.clusters() > 0);
    }
    assert_eq!(FsType::ExFat.name(), "exFAT");
    assert_eq!(FsType::Fat32.name(), "FAT32");
}

#[test]
fn cfg_062_entries_in_on_disk_order() {
    let created: Vec<String> = [
        "HD10_512.hda",
        "A long file name for an image file.img",
        "hidden.img",
        "readonly.img",
        "Sub Dir",
        "frag.img",
        "spacer1.bin",
        "spacer2.bin",
        "empty.img",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain((0..20).map(|i| format!("file{i:02}.txt")))
    .collect();
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let names: Vec<String> = list(&vol, &mut card, "/")
            .into_iter()
            .map(|(n, _)| n)
            .filter(|n| created.contains(n))
            .collect();
        assert_eq!(names, created, "{name}");
    }
}

#[test]
fn long_names_and_unicode() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let names: Vec<String> = list(&vol, &mut card, "/")
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert!(names.contains(&"A long file name for an image file.img".to_string()));
        assert!(
            names.contains(&format!("{}.img", "n".repeat(130))),
            "{name}"
        );
        // macOS stores names decomposed or composed; both are valid UTF-8.
        assert!(
            names
                .iter()
                .any(|n| n.ends_with("ger.img") && n.starts_with('U') | n.starts_with('Ü')),
            "{name}: {names:?}"
        );
        assert!(!names.iter().any(|n| n == "." || n == ".."));
    }
}

#[test]
fn attributes_directory_hidden_read_only() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let root = list(&vol, &mut card, "/");
        let get = |n: &str| root.iter().find(|(x, _)| x == n).unwrap().1;
        assert!(get("Sub Dir").attributes.is_dir(), "{name}");
        assert!(!get("HD10_512.hda").attributes.is_dir());
        assert!(get("hidden.img").attributes.hidden(), "{name}");
        assert!(!get("HD10_512.hda").attributes.hidden());
        assert!(get("readonly.img").attributes.read_only(), "{name}");
        assert!(!get("HD10_512.hda").attributes.read_only());
        assert_eq!(get("HD10_512.hda").size, 70000);
    }
}

#[test]
fn subdirectories_and_case_insensitive_lookup() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let sub: Vec<String> = list(&vol, &mut card, "/Sub Dir")
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert!(sub.contains(&"CD3-a.iso".to_string()), "{name}: {sub:?}");
        assert!(sub.contains(&"Nested".to_string()));
        let e = block_on(vol.lookup(&mut card, b"sub dir/NESTED/Deep.BIN"))
            .unwrap()
            .unwrap();
        assert_eq!(e.size, 513);
        assert_eq!(block_on(vol.lookup(&mut card, b"/")).unwrap(), None);
        assert_eq!(
            block_on(vol.lookup(&mut card, b"/Sub Dir/missing")),
            Err(Error::NotFound)
        );
        assert_eq!(
            block_on(vol.lookup(&mut card, b"/HD10_512.hda/x")),
            Err(Error::NotADirectory)
        );
        assert_eq!(
            block_on(vol.open_file::<_, 4>(&mut card, b"/Sub Dir")),
            Err(Error::IsADirectory)
        );
    }
}

#[test]
fn file_contents_through_extents() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        for (path, size, seed) in files() {
            if path.starts_with('Ü') {
                continue;
            }
            let file: File<16> = block_on(vol.open_file(&mut card, path.as_bytes()))
                .unwrap_or_else(|e| panic!("{name} {path}: {e:?}"));
            assert_eq!(file.size(), size as u64, "{name} {path}");
            assert_eq!(
                read_all(&mut card, &file),
                pattern(size, seed),
                "{name} {path}"
            );
        }
    }
}

#[test]
fn cfg_081_fragmented_file_reports_its_extents() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let frag: File<16> = block_on(vol.open_file(&mut card, b"frag.img")).unwrap();
        assert!(!frag.is_contiguous(), "{name}");
        assert_eq!(frag.fragments(), 3, "{name}: {:?}", frag.extents());
        assert_eq!(frag.sector_range(), None);
        let sectors: u64 = frag.extents().iter().map(|e| e.sectors).sum();
        assert_eq!(sectors, 141072u64.div_ceil(512));

        assert_eq!(
            block_on(vol.open_file::<_, 2>(&mut card, b"frag.img")),
            Err(Error::TooFragmented { fragments: 3 })
        );
    }
}

#[test]
fn dsk_25_contiguous_file_extends_to_its_cluster_allocation() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let mut file: File<1> = block_on(vol.open_file(&mut card, b"HD10_512.hda")).unwrap();
        let cluster = vol.cluster_bytes();
        let alloc = 70000u64.div_ceil(cluster) * cluster;
        assert_eq!(
            file.extend_to_allocation(u64::from(vol.cluster_sectors())),
            Some(alloc),
            "{name}"
        );
        assert_eq!(file.size(), alloc);
        let (first, last) = file.sector_range().unwrap();
        assert_eq!((last - first + 1) * 512, alloc);
        // The file's own data reads as before; the rest of the cluster reads.
        let mut buf = vec![0u8; alloc as usize];
        block_on(file.read(&mut card, 0, &mut buf)).unwrap();
        let plain: File<1> = block_on(vol.open_file(&mut card, b"HD10_512.hda")).unwrap();
        assert_eq!(buf[..70000], read_all(&mut card, &plain)[..]);
        // Fragmented files keep their size.
        let mut frag: File<16> = block_on(vol.open_file(&mut card, b"frag.img")).unwrap();
        assert_eq!(
            frag.extend_to_allocation(u64::from(vol.cluster_sectors())),
            None
        );
        assert_eq!(frag.size(), 141072);
    }
}

#[test]
fn cfg_081_contiguous_file_reports_its_sector_range() {
    for (name, fs_type) in FIXTURES {
        let (mut card, vol) = mount(name);
        let file: File<1> = block_on(vol.open_file(&mut card, b"HD10_512.hda")).unwrap();
        assert!(file.is_contiguous());
        let (first, last) = file.sector_range().unwrap();
        assert_eq!(last - first + 1, 70000u64.div_ceil(512));
        let e = block_on(vol.lookup(&mut card, b"HD10_512.hda"))
            .unwrap()
            .unwrap();
        assert!(
            e.size > vol.cluster_bytes(),
            "{name}: larger than a cluster"
        );
        // macOS writes exFAT files in one piece without a FAT chain.
        assert_eq!(e.contiguous, fs_type == FsType::ExFat, "{name}");
        let empty: File<1> = block_on(vol.open_file(&mut card, b"empty.img")).unwrap();
        assert_eq!(empty.fragments(), 0);
        assert_eq!(empty.sector_range(), None);
    }
}

#[test]
fn plt_060_aligned_reads_span_whole_extents() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let file: File<4> = block_on(vol.open_file(&mut card, b"HD10_512.hda")).unwrap();
        card.reads.clear();
        let mut buf = vec![0u8; 64 * 1024];
        block_on(file.read(&mut card, 0, &mut buf)).unwrap();
        assert_eq!(card.reads, vec![(file.extents()[0].lba, 128)], "{name}");
        assert_eq!(buf, pattern(70000, 1)[..65536]);
    }
}

#[test]
fn unaligned_reads_and_writes() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let file: File<4> = block_on(vol.open_file(&mut card, b"frag.img")).unwrap();
        let mut expect = pattern(141072, 7);

        // Across both fragment boundaries, starting and ending mid-sector.
        let mut buf = vec![0u8; 70000];
        block_on(file.read(&mut card, 65000, &mut buf)).unwrap();
        assert_eq!(buf, expect[65000..135000]);

        let data: Vec<u8> = (0..70000u32).map(|i| (i * 13 + 5) as u8).collect();
        block_on(file.write(&mut card, 65001, &data)).unwrap();
        expect[65001..135001].copy_from_slice(&data);
        // A short write inside one sector.
        block_on(file.write(&mut card, 141070, &[0xAA, 0xBB])).unwrap();
        expect[141070..].copy_from_slice(&[0xAA, 0xBB]);

        // Freshly mounted, the file holds the new data and the neighbours
        // are untouched.
        let vol = block_on(Volume::mount(&mut card)).unwrap();
        let file: File<4> = block_on(vol.open_file(&mut card, b"frag.img")).unwrap();
        assert_eq!(read_all(&mut card, &file), expect, "{name}");
        let spacer: File<1> = block_on(vol.open_file(&mut card, b"spacer2.bin")).unwrap();
        assert_eq!(read_all(&mut card, &spacer), pattern(1, 9));

        assert_eq!(
            block_on(file.write(&mut card, 141072, &[0])),
            Err(Error::OutOfRange)
        );
        let mut one = [0u8];
        assert_eq!(
            block_on(file.read(&mut card, 141072, &mut one)),
            Err(Error::OutOfRange)
        );
    }
}

#[test]
fn cfg_080_read_only_file_refuses_writes() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let file: File<1> = block_on(vol.open_file(&mut card, b"readonly.img")).unwrap();
        assert!(file.read_only());
        assert_eq!(
            block_on(file.write(&mut card, 0, &[1, 2, 3])),
            Err(Error::ReadOnly)
        );
    }
}

#[test]
fn broken_fat_chain_is_corrupt() {
    let (mut card, vol) = mount("fat16-mbr");
    let file: File<4> = block_on(vol.open_file(&mut card, b"frag.img")).unwrap();
    let entry = block_on(vol.lookup(&mut card, b"frag.img"))
        .unwrap()
        .unwrap();
    // The FAT16 entry of the last cluster of the first extent becomes
    // end-of-chain.
    let last = u64::from(entry.first_cluster)
        + file.extents()[0].sectors / u64::from(vol.cluster_sectors())
        - 1;
    let reserved = u16::from_le_bytes([card.data[512 + 14], card.data[512 + 15]]);
    let at = (1 + usize::from(reserved)) * 512 + last as usize * 2;
    card.data[at..at + 2].copy_from_slice(&[0xFF, 0xFF]);
    assert_eq!(
        block_on(vol.open_file::<_, 4>(&mut card, b"frag.img")),
        Err(Error::Corrupt)
    );
}

#[test]
fn exfat_bytes_past_valid_data_length_read_as_zeros() {
    let mut card = Card::fixture("exfat-mbr");
    // The entry set of HD10_512.hda: file entry, stream extension, one
    // name entry holding the 12 characters.
    let utf16: Vec<u8> = "HD10_512.hda"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let name_at = card
        .data
        .windows(utf16.len())
        .position(|w| w == utf16)
        .unwrap();
    let set = name_at - 2 - 64;
    assert_eq!(card.data[set], 0x85);
    assert_eq!(card.data[set + 32], 0xC0);
    card.data[set + 32 + 8..set + 32 + 16].copy_from_slice(&1000u64.to_le_bytes());
    let mut sum = 0u16;
    for (k, &b) in card.data[set..set + 96].iter().enumerate() {
        if k != 2 && k != 3 {
            sum = sum.rotate_right(1).wrapping_add(u16::from(b));
        }
    }
    card.data[set + 2..set + 4].copy_from_slice(&sum.to_le_bytes());

    let vol = block_on(Volume::mount(&mut card)).unwrap();
    let file: File<1> = block_on(vol.open_file(&mut card, b"HD10_512.hda")).unwrap();
    assert_eq!(file.size(), 70000);
    assert_eq!(file.valid_size(), 1000);
    let mut buf = vec![0xFFu8; 2000];
    block_on(file.read(&mut card, 0, &mut buf)).unwrap();
    assert_eq!(buf[..1000], pattern(1000, 1)[..]);
    assert!(buf[1000..].iter().all(|&b| b == 0));
    block_on(file.write(&mut card, 0, &[1; 1000])).unwrap();
    assert_eq!(
        block_on(file.write(&mut card, 999, &[1; 2])),
        Err(Error::BeyondValidData)
    );

    // A set whose checksum does not match is skipped.
    card.data[set + 2] ^= 1;
    assert_eq!(
        block_on(vol.lookup(&mut card, b"HD10_512.hda")),
        Err(Error::NotFound)
    );
}

#[test]
fn name_longer_than_the_buffer_is_skipped() {
    for (name, _) in FIXTURES {
        let (mut card, vol) = mount(name);
        let mut it = vol.root().iter();
        let mut buf = [0u8; 64];
        let mut fitting = 0;
        let mut too_long = 0;
        loop {
            match block_on(it.next(&vol, &mut card, &mut buf)) {
                Ok(Some(_)) => fitting += 1,
                Ok(None) => break,
                Err(Error::NameTooLong) => too_long += 1,
                Err(e) => panic!("{e:?}"),
            }
        }
        let all = list(&vol, &mut card, "/");
        let long = all.iter().filter(|(n, _)| n.len() > 64).count();
        assert!(long >= 1);
        assert_eq!(too_long, long, "{name}");
        assert_eq!(fitting + long, all.len());
    }
}

#[test]
fn plt_055_directory_with_looping_chain_ends_corrupt_at_the_loop() {
    let mut card = Card::fixture("fat32-mbr");
    let vol = block_on(Volume::mount(&mut card)).unwrap();
    // The root directory's first cluster points back to itself.
    let start = vol.partition().start as usize * 512;
    let bpb = &card.data[start..start + 512];
    let reserved = u16::from_le_bytes([bpb[14], bpb[15]]) as usize;
    let root = u32::from_le_bytes([bpb[44], bpb[45], bpb[46], bpb[47]]);
    let entry = start + reserved * 512 + root as usize * 4;
    card.data[entry..entry + 4].copy_from_slice(&root.to_le_bytes());
    card.reads.clear();
    let mut it = vol.root().iter();
    let mut name = [0u8; NAME_BUF_LEN];
    let end = loop {
        match block_on(it.next(&vol, &mut card, &mut name)) {
            Ok(Some(_)) | Err(Error::NameTooLong) => {}
            other => break other,
        }
    };
    assert_eq!(end, Err(Error::Corrupt));
    let sectors: usize = card.reads.iter().map(|&(_, n)| n).sum();
    assert!(sectors < 64, "{sectors} sectors read");
}
