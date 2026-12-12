//! Image discovery and image stores on card images.

mod common;

use common::check::check;
use common::{Card, block_on, pattern};
use spork_config::discovery::{self, Fs, Hardware, Name, Source};
use spork_config::{Board, DeviceType, Ini, Settings};
use spork_disk::{ImageStore, StoreError};
use spork_fs::{CardFs, CardHooks, File, FileStore, RawStore, Volume};

const FIXTURES: [&str; 5] = [
    "fat12-raw",
    "fat16-mbr",
    "fat32-mbr",
    "exfat-mbr",
    "exfat-gpt",
];

const NARROW: Hardware = Hardware {
    wide: false,
    ids: 8,
    wifi: false,
};

fn settings(text: &'static str) -> Settings<'static> {
    let board = Board {
        ids: 8,
        max_width: 0,
        cd_audio_default: false,
    };
    Settings::from_ini(&Ini::new(text.as_bytes()), board, |_| {})
}

fn card_fs(name: &str) -> CardFs<Card> {
    let mut card = Card::fixture(name);
    let vol = block_on(Volume::mount(&mut card)).unwrap();
    CardFs::new(card, vol)
}

/// All entries of `dir` through [`Fs::entry`].
fn entries(fs: &mut impl Fs, dir: &[u8]) -> Vec<(String, discovery::EntryInfo)> {
    let mut name = Name::new();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(info) = fs.entry(dir, i, &mut name).unwrap() {
        out.push((String::from_utf8(name.to_vec()).unwrap(), info));
        i += 1;
    }
    out
}

#[test]
fn cfg_062_fs_lists_entries_in_on_disk_order() {
    for name in FIXTURES {
        let mut fs = card_fs(name);
        let root = entries(&mut fs, b"/");
        let pos = |n: &str| root.iter().position(|(x, _)| x == n).unwrap();
        assert!(pos("HD10_512.hda") < pos("frag.img"));
        assert!(pos("file00.txt") < pos("file19.txt"));
        let hidden = &root[pos("hidden.img")].1;
        assert!(hidden.hidden && !hidden.is_dir && hidden.size == 600);
        assert!(root[pos("Sub Dir")].1.is_dir);
        // A name of 134 bytes fits discovery's 255-byte names.
        assert!(root.iter().any(|(n, _)| n.len() == 134));

        // Random access by index gives the same entries.
        let mut n = Name::new();
        for i in [5, 2, 2, 17, 0] {
            fs.entry(b"/", i, &mut n).unwrap().unwrap();
            assert_eq!(n.as_slice(), root[i].0.as_bytes(), "{name} entry {i}");
        }
        assert_eq!(fs.entry(b"/", root.len(), &mut n), Ok(None));

        // macOS adds hidden `._` files for extended attributes.
        let sub: Vec<_> = entries(&mut fs, b"/sub dir/nested")
            .into_iter()
            .filter(|(n, _)| !n.starts_with("._"))
            .collect();
        assert_eq!(sub.len(), 1, "{name}: {sub:?}");
        assert_eq!(sub[0].0, "deep.bin");
        assert_eq!(fs.entry(b"/missing", 0, &mut n), Err(discovery::NotFound));
    }
}

#[test]
fn cfg_062_listing_reads_each_directory_sector_once() {
    let mut fs = card_fs("fat16-mbr");
    entries(&mut fs, b"/");
    fs.device().reads.clear();
    entries(&mut fs, b"/");
    let reads = &fs.device().reads;
    let mut sectors: Vec<u64> = reads.iter().map(|r| r.0).collect();
    sectors.sort();
    sectors.dedup();
    assert_eq!(sectors.len(), reads.len(), "{reads:?}");
}

/// A conversion's rename moves a file into a folder of the root and
/// makes the folder first (SCF-85).
#[test]
fn scf_85_rename_moves_a_file_into_a_new_folder() {
    use spork_config::mode_convert::Files;
    for name in FIXTURES {
        let mut fs = card_fs(name);
        fs.rename(b"/HD10_512.hda", b"/scsi1-fixed/1-disk.hda")
            .unwrap();
        assert!(
            !entries(&mut fs, b"/")
                .iter()
                .any(|(n, _)| n == "HD10_512.hda"),
            "{name}"
        );
        let folder = entries(&mut fs, b"/scsi1-fixed");
        assert_eq!(folder.len(), 1, "{name}");
        assert_eq!(folder[0].0, "1-disk.hda");
        // A second file goes into the folder that is there now.
        fs.rename(b"/frag.img", b"/scsi1-fixed/2-frag.img").unwrap();
        assert_eq!(entries(&mut fs, b"/scsi1-fixed").len(), 2, "{name}");
    }
}

#[test]
fn cfg_060_discovery_on_a_card() {
    for name in FIXTURES {
        let mut fs = card_fs(name);
        let s = settings("[SCSI3]\nImgDir=/Sub Dir\n");
        let mut events = Vec::new();
        let d = discovery::discover(&mut fs, &s, NARROW, discovery::Options::default(), |e| {
            events.push(format!("{e:?}"))
        });
        let slot1 = d.slots[1].as_ref().unwrap();
        assert_eq!(slot1.path.as_slice(), b"/HD10_512.hda", "{name}");
        assert_eq!(slot1.device_type, DeviceType::Fixed);
        assert_eq!(slot1.source, Source::Scan);
        let slot3 = d.slots[3].as_ref().unwrap();
        assert_eq!(slot3.path.as_slice(), b"/Sub Dir/CD3-a.iso", "{name}");
        assert!(matches!(slot3.source, Source::Directory(_)));
        // `readonly.img` reads as a removable disk without an ID.
        let slot0 = d.slots[0].as_ref().unwrap();
        assert_eq!(slot0.path.as_slice(), b"/readonly.img", "{name}");
        assert_eq!(slot0.device_type, DeviceType::Removable);
        assert_eq!(d.slots.iter().flatten().count(), 3, "{name}: {events:?}");
    }
}

/// Hook calls, in order.
#[derive(Default)]
struct Hooks(Vec<String>);

impl CardHooks for Hooks {
    fn erase_rom_header(&mut self) {
        self.0.push("erase".into());
    }

    fn create_started(&mut self, name: &[u8], size: u64, fragments: u32) {
        let name = String::from_utf8_lossy(name);
        self.0.push(format!("start {name} {size} {fragments}"));
    }

    fn create_progress(&mut self, done: u64, size: u64) {
        assert!(done <= size);
        if done == size {
            self.0.push(format!("filled {size}"));
        }
    }

    fn create_finished(&mut self, name: &[u8], ok: bool) {
        let name = String::from_utf8_lossy(name);
        self.0.push(format!("done {name} {ok}"));
    }
}

#[test]
fn cfg_101_create_command_makes_image_and_removes_command_file() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let vol = block_on(Volume::mount(&mut card)).unwrap();
        block_on(vol.create_file(&mut card, b"/", b"Create_1M_HD20.txt", 20)).unwrap();
        // A command whose target exists stays.
        block_on(vol.create_file(&mut card, b"/", b"create 1M readonly.img", 20)).unwrap();
        let buf: &'static mut [u8] = Box::leak(vec![0u8; 8192].into_boxed_slice());
        let mut fs = CardFs::new(card, vol)
            .with_fill_buffer(buf)
            .with_hooks(Hooks::default());
        let mut events = Vec::new();
        let d = discovery::discover(
            &mut fs,
            &settings(""),
            NARROW,
            discovery::Options::default(),
            |e| events.push(format!("{e:?}")),
        );
        // The new image is found in the same scan.
        let slot2 = d.slots[2].as_ref().unwrap();
        assert_eq!(slot2.path.as_slice(), b"/HD20.bin", "{name}");
        assert_eq!(
            fs.hooks().0,
            [
                "start HD20.bin 1048576 1",
                "filled 1048576",
                "done HD20.bin true"
            ]
        );
        assert_eq!(
            events.iter().filter(|e| e.contains("CreateFailed")).count(),
            1,
            "{name}: {events:?}"
        );
        let root = entries(&mut fs, b"/");
        let listed = |n: &str| root.iter().any(|(x, _)| x == n);
        assert!(!listed("Create_1M_HD20.txt"), "{name}");
        assert!(listed("create 1M readonly.img"));
        let (_, info) = root.iter().find(|(x, _)| x == "HD20.bin").unwrap();
        assert_eq!(info.size, 1 << 20);

        let mut card = fs.into_inner();
        let vol = block_on(Volume::mount(&mut card)).unwrap();
        let file: File<1> = block_on(vol.open_file(&mut card, b"/HD20.bin")).unwrap();
        assert!(file.is_contiguous());
        let mut data = vec![0xFFu8; 1 << 20];
        block_on(file.read(&mut card, 0, &mut data)).unwrap();
        assert!(data.iter().all(|&b| b == 0));
        check(&mut card);
    }
}

#[test]
fn cfg_071_clear_rom_erases_the_header_then_deletes_the_file() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let vol = block_on(Volume::mount(&mut card)).unwrap();
        block_on(vol.create_file(&mut card, b"/", b"CLEAR_ROM", 0)).unwrap();
        let mut fs = CardFs::new(card, vol).with_hooks(Hooks::default());
        assert!(!fs.clear_rom_requested());
        discovery::discover(
            &mut fs,
            &settings(""),
            NARROW,
            discovery::Options::default(),
            |_| {},
        );
        assert!(fs.clear_rom_requested());
        assert_eq!(fs.hooks().0, ["erase"]);
        let root = entries(&mut fs, b"/");
        assert!(!root.iter().any(|(x, _)| x == "CLEAR_ROM"), "{name}");
        check(&mut fs.into_inner());
    }
}

fn file_store(name: &str, path: &[u8]) -> FileStore<Card, 8> {
    let mut card = Card::fixture(name);
    let vol = block_on(Volume::mount(&mut card)).unwrap();
    let file: File<8> = block_on(vol.open_file(&mut card, path)).unwrap();
    FileStore::new(card, file)
}

#[test]
fn image_store_on_a_file() {
    for name in FIXTURES {
        let mut store = file_store(name, b"frag.img");
        assert_eq!(store.size(), 141072);
        assert!(!store.read_only());
        let mut buf = vec![0u8; 4096];
        block_on(store.read(65536 - 1000, &mut buf)).unwrap();
        assert_eq!(buf, pattern(141072, 7)[64536..68632], "{name}");
        block_on(store.write(512, &[9; 1024])).unwrap();
        block_on(store.read(0, &mut buf)).unwrap();
        assert_eq!(buf[512..1536], [9; 1024]);
        assert_eq!(buf[..512], pattern(512, 7)[..]);
        assert_eq!(
            block_on(store.read(141072 - 10, &mut buf)),
            Err(StoreError::Seek)
        );
        assert_eq!(block_on(store.write(141072, &[0])), Err(StoreError::Seek));

        // A VHD presents the data in front of its footer.
        let mut vhd = file_store(name, b"frag.img").with_size(141072 - 512);
        assert_eq!(vhd.size(), 140560);
        assert_eq!(
            block_on(vhd.read(140560 - 1, &mut [0u8; 2])),
            Err(StoreError::Seek)
        );
    }
}

#[test]
fn cfg_080_read_only_attribute_makes_the_store_read_only() {
    for name in FIXTURES {
        let mut store = file_store(name, b"readonly.img");
        assert!(store.read_only(), "{name}");
        assert_eq!(block_on(store.write(0, &[1])), Err(StoreError::Write));
        let mut buf = vec![0u8; 1024];
        block_on(store.read(0, &mut buf)).unwrap();
        assert_eq!(buf, pattern(1024, 4));
    }
}

#[test]
fn cfg_085_raw_sector_range() {
    let card = Card::new((0..64 * 512).map(|i| (i / 512) as u8).collect());
    let mut raw = RawStore::new(card, 4, 9);
    assert!(!raw.clamped());
    assert_eq!(raw.size(), 6 * 512);
    let mut buf = [0u8; 600];
    block_on(raw.read(500, &mut buf)).unwrap();
    assert!(buf[..12].iter().all(|&b| b == 4));
    assert!(buf[12..524].iter().all(|&b| b == 5));
    block_on(raw.write(510, &[0xEE; 4])).unwrap();
    assert_eq!(block_on(raw.read(6 * 512, &mut [0])), Err(StoreError::Seek));
    let card = raw.into_inner();
    assert_eq!(
        &card.data[4 * 512 + 509..4 * 512 + 515],
        &[4, 0xEE, 0xEE, 0xEE, 0xEE, 5]
    );

    // CFG-110: RAW:0:0xFFFFFFFF covers the whole card.
    let raw = RawStore::new(card, 0, 0xFFFF_FFFF);
    assert!(raw.clamped());
    assert_eq!(raw.range(), (0, 64));
}

/// Records the kiosk restore's reports.
#[derive(Default)]
struct KioskHooks(Vec<String>, u64);

impl CardHooks for KioskHooks {
    fn create_progress(&mut self, _done: u64, _size: u64) {
        self.1 += 1;
    }

    fn kiosk_started(&mut self, name: &[u8], size: u64) {
        self.0
            .push(format!("start {} {size}", String::from_utf8_lossy(name)));
    }

    fn kiosk_progress(&mut self, done: u64, size: u64) {
        self.0.push(format!("progress {done}/{size}"));
    }

    fn kiosk_finished(&mut self, name: &[u8], ok: bool) {
        self.0
            .push(format!("done {} {ok}", String::from_utf8_lossy(name)));
    }
}

fn write_file(card: &mut Card, vol: &Volume, name: &[u8], data: &[u8]) {
    let mut c = block_on(vol.create_file(card, b"/", name, data.len() as u64)).unwrap();
    block_on(vol.set_valid_size(card, &mut c.entry, data.len() as u64)).unwrap();
    let mut path = b"/".to_vec();
    path.extend_from_slice(name);
    let f: File<4> = block_on(vol.open_file(card, &path)).unwrap();
    block_on(f.write(card, 0, data)).unwrap();
}

fn read_file(card: &mut Card, vol: &Volume, path: &[u8]) -> Vec<u8> {
    let f: File<4> = block_on(vol.open_file(card, path)).unwrap();
    let mut data = vec![0u8; f.size() as usize];
    block_on(f.read(card, 0, &mut data)).unwrap();
    data
}

#[test]
fn cfg_105_kiosk_restore_copies_every_ori_file() {
    for name in FIXTURES {
        let mut card = Card::fixture(name);
        let vol = block_on(Volume::mount(&mut card)).unwrap();
        let disk: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
        let cd: Vec<u8> = (0..4096).map(|i| (i % 13) as u8).collect();
        write_file(&mut card, &vol, b"HD1.hda.ori", &disk);
        // A changed copy of another size goes and is made anew.
        write_file(&mut card, &vol, b"HD1.hda", &[0xEE; 1000]);
        write_file(&mut card, &vol, b"CD3.iso.ori", &cd);
        // A changed copy of the same size is written over.
        write_file(&mut card, &vol, b"CD3.iso", &[0x55; 4096]);
        let buf: &'static mut [u8] = Box::leak(vec![0u8; 8192].into_boxed_slice());
        let mut fs = CardFs::new(card, vol)
            .with_fill_buffer(buf)
            .with_hooks(KioskHooks::default());
        let restored = block_on(fs.kiosk_restore());
        assert_eq!(restored, 2, "{name}");
        let events = fs.hooks().0.clone();
        assert!(
            events.contains(&"start HD1.hda 300000".to_string()),
            "{name}: {events:?}"
        );
        assert!(events.contains(&"progress 300000/300000".to_string()));
        assert!(events.contains(&"done HD1.hda true".to_string()));
        assert!(events.contains(&"done CD3.iso true".to_string()));
        // The LED toggles per piece of 8 KiB.
        assert!(fs.hooks().1 >= 300_000 / 8192);
        let mut card = fs.into_inner();
        let vol = block_on(Volume::mount(&mut card)).unwrap();
        assert_eq!(read_file(&mut card, &vol, b"/HD1.hda"), disk, "{name}");
        assert_eq!(read_file(&mut card, &vol, b"/CD3.iso"), cd, "{name}");
        // The originals stay.
        assert_eq!(read_file(&mut card, &vol, b"/HD1.hda.ori"), disk);
        check(&mut card);
    }
}
