//! Image discovery against an in-memory card
//! (docs/requirements/configuration-files.md, sections 8 to 10).

use std::collections::BTreeMap;

use spork_config::discovery::{
    Discovery, EntryInfo, Event, Fs, Hardware, ImageLists, Moved, Name, NotFound, Options, Slot,
    Source, discover, first_in_set, name_cmp, next_image, next_in_set, parse_raw,
};
use spork_config::image_name::CreateCommand;
use spork_config::{Board, DeviceType, Ini, Settings};

/// Directories with their entries in on-card order.
#[derive(Default)]
struct Card {
    dirs: BTreeMap<String, Vec<(String, EntryInfo)>>,
    created: Vec<(String, u64)>,
    cleared: Vec<String>,
    /// Model a card where deleting `CLEAR_ROM` fails.
    keep_clear_rom: bool,
    /// Passes over each directory: reads of its first entry.
    passes: BTreeMap<String, usize>,
}

fn file(size: u64) -> EntryInfo {
    EntryInfo {
        is_dir: false,
        hidden: false,
        size,
    }
}

const DIR: EntryInfo = EntryInfo {
    is_dir: true,
    hidden: false,
    size: 0,
};

impl Card {
    /// Paths ending in `/` are directories; files have size 1 MiB unless
    /// `size` says otherwise.
    fn new(paths: &[&str]) -> Self {
        let mut card = Card::default();
        card.dirs.insert("/".into(), Vec::new());
        for p in paths {
            card.add(p, if p.ends_with('/') { DIR } else { file(1 << 20) });
        }
        card
    }

    fn add(&mut self, path: &str, info: EntryInfo) {
        let path = path.trim_end_matches('/');
        let (parent, name) = path.rsplit_once('/').unwrap();
        let parent = if parent.is_empty() { "/" } else { parent };
        if info.is_dir {
            self.dirs.entry(path.into()).or_default();
        }
        self.dirs
            .entry(parent.into())
            .or_default()
            .push((name.into(), info));
    }

    fn with(mut self, path: &str, info: EntryInfo) -> Self {
        self.add(path, info);
        self
    }
}

impl Fs for Card {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        let dir = std::str::from_utf8(dir).unwrap();
        if index == 0 {
            *self.passes.entry(dir.into()).or_default() += 1;
        }
        let entries = self.dirs.get(dir).ok_or(NotFound)?;
        Ok(entries.get(index).map(|(n, info)| {
            name.clear();
            name.extend_from_slice(n.as_bytes()).unwrap();
            *info
        }))
    }

    fn create_image(&mut self, dir: &[u8], command: &[u8], cmd: &CreateCommand<'_>) -> bool {
        let mut target = String::from_utf8(cmd.name.to_vec()).unwrap();
        if cmd.add_bin {
            target.push_str(".bin");
        }
        let dir = std::str::from_utf8(dir).unwrap().to_string();
        let command = std::str::from_utf8(command).unwrap().to_string();
        let entries = self.dirs.get_mut(&dir).unwrap();
        entries.retain(|(n, _)| *n != command);
        entries.push((target.clone(), file(cmd.size)));
        self.created.push((target, cmd.size));
        true
    }

    fn clear_rom(&mut self, path: &[u8]) {
        let path = String::from_utf8(path.to_vec()).unwrap();
        if !self.keep_clear_rom {
            let (dir, name) = path.rsplit_once('/').unwrap();
            let dir = if dir.is_empty() { "/" } else { dir };
            self.dirs.get_mut(dir).unwrap().retain(|(n, _)| n != name);
        }
        self.cleared.push(path);
    }
}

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

/// Events rendered as strings, for comparisons.
fn run(card: &mut Card, ini: &'static str) -> (Discovery, Vec<String>) {
    let s = settings(ini);
    let mut events = Vec::new();
    let d = discover(card, &s, NARROW, PASSTHROUGH, |e| events.push(render(e)));
    (d, events)
}

/// SD card passthrough on at its default ID 1 (BCF-45), as the RAW
/// fallback of CFG-110 behaves with it.
const PASSTHROUGH: Options = Options {
    initiator: false,
    ramdisk: None,
    passthrough: Some(1),
    volume: None,
    switch_closed: false,
};

fn run_with(card: &mut Card, ini: &'static str, opts: Options) -> (Discovery, Vec<String>) {
    let s = settings(ini);
    let mut events = Vec::new();
    let d = discover(card, &s, NARROW, opts, |e| events.push(render(e)));
    (d, events)
}

fn render(e: Event<'_>) -> String {
    let s = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    match e {
        Event::CouldNotOpenDir(d) => format!("no dir {}", s(d)),
        Event::IdInUse { path, id } => format!("in use {} {id}", s(path)),
        Event::LunNotSupported { name, lun } => format!("lun {} {lun}", s(name)),
        Event::LunFromName { name, lun } => format!("lun from name {} {lun}", s(name)),
        Event::LunNotServed { id, lun, reason } => {
            format!("lun not served {id} {lun}: {}", reason.text())
        }
        Event::Compressed(n) => format!("compressed {}", s(n)),
        Event::Empty(n) => format!("empty {}", s(n)),
        Event::NetworkUnsupported(p) => format!("no network {}", s(p)),
        Event::VhdRejected(p) => format!("vhd {}", s(p)),
        Event::IdAssigned { path, id } => format!("assigned {} {id}", s(path)),
        Event::CreateFailed { name, error } => format!("create failed {} {error:?}", s(name)),
        Event::ImageDirectory { id, dir } => format!("imgdir {id} {}", s(dir)),
        Event::ImageDirectoryAlreadyFound(d) => format!("imgdir again {}", s(d)),
        Event::ImageDirectoryEmpty(d) => format!("imgdir empty {}", s(d)),
        Event::HiddenSkipped(n) => format!("hidden {}", s(n)),
        Event::RawFallback => "raw fallback".into(),
        Event::NoImages => "no images".into(),
        Event::RamDiskId { path, id } => format!("ram disk {} {id}", s(path)),
        Event::PassthroughOnRamDisk(id) => format!("passthrough on ram disk {id}"),
        Event::PathTooLong(n) => format!("too long {}", s(n)),
        Event::SectorRange { id, first, last } => format!("range {id} {first} {last}"),
        Event::SectorRangeRefused {
            id,
            first,
            last,
            overlaps,
        } => format!("range refused {id} {first} {last} overlaps {overlaps}"),
    }
}

fn slot(d: &Discovery, id: usize) -> &Slot {
    d.slots[id]
        .as_ref()
        .unwrap_or_else(|| panic!("no image on ID {id}"))
}

fn path(d: &Discovery, id: usize) -> &str {
    std::str::from_utf8(&slot(d, id).path).unwrap()
}

#[test]
fn cfg_072_cfg_012_types_and_block_sizes_from_names() {
    let mut card = Card::new(&["/HD0.img", "/CD3.iso", "/HD5_1024.hda", "/MO6.img"]);
    let (d, events) = run(&mut card, "");
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(
        (slot(&d, 0).device_type, slot(&d, 0).block_size),
        (DeviceType::Fixed, 512)
    );
    assert_eq!(
        (slot(&d, 3).device_type, slot(&d, 3).block_size),
        (DeviceType::Optical, 2048)
    );
    assert_eq!(slot(&d, 5).block_size, 1024);
    assert_eq!(slot(&d, 6).device_type, DeviceType::MagnetoOptical);
    assert_eq!(slot(&d, 0).source, Source::Scan);
    assert_eq!(path(&d, 3), "/CD3.iso");
}

#[test]
fn cfg_011_cfg_012_type_key_and_block_size_key() {
    let mut card = Card::new(&["/HD2.img", "/HD4.img"]);
    let (d, _) = run(
        &mut card,
        "[SCSI]\nBlockSize=4096\n[SCSI2]\nType=1\nBlockSize=256\n",
    );
    assert_eq!(slot(&d, 2).device_type, DeviceType::Removable);
    assert_eq!(slot(&d, 2).block_size, 256);
    assert_eq!(slot(&d, 4).block_size, 4096);
}

#[test]
fn cfg_063_first_claim_wins() {
    let mut card = Card::new(&["/HD1-a.img", "/hd1-b.img"]);
    let (d, events) = run(&mut card, "");
    assert_eq!(path(&d, 1), "/HD1-a.img");
    assert_eq!(events, ["in use /hd1-b.img 1"]);
}

#[test]
fn oq_plt_1_unnamed_images_take_the_lowest_free_id_after_named_ones() {
    let mut card = Card::new(&["/HDfoo.img", "/HD.img", "/HD0.img", "/HD2.img"]);
    let (d, events) = run(&mut card, "");
    assert_eq!(path(&d, 0), "/HD0.img");
    assert_eq!(path(&d, 1), "/HDfoo.img");
    assert_eq!(path(&d, 2), "/HD2.img");
    assert_eq!(path(&d, 3), "/HD.img");
    assert_eq!(events, ["assigned /HDfoo.img 1", "assigned /HD.img 3"]);
}

#[test]
fn cfg_076_ignored_and_compressed_files() {
    let mut card = Card::new(&["/HD1.zip", "/HD2.txt", "/_HD3.img", "/notes.img"]).with(
        "/HD4.img",
        EntryInfo {
            hidden: true,
            ..file(10)
        },
    );
    let (d, events) = run(&mut card, "");
    assert_eq!(events, ["compressed HD1.zip", "raw fallback"]);
    assert_eq!(slot(&d, 1).source, Source::RawFallback);
}

#[test]
fn cfg_079_empty_images_are_rejected_except_tape() {
    let mut card = Card::default();
    card.dirs.insert("/".into(), Vec::new());
    let mut card = card.with("/HD1.img", file(0)).with("/TP2.tap", file(0));
    let (d, events) = run(&mut card, "");
    assert!(d.slots[1].is_none());
    assert_eq!(slot(&d, 2).device_type, DeviceType::Tape);
    assert_eq!(events, ["empty HD1.img"]);
}

#[test]
fn cfg_078_vhd_only_as_fixed_disk_with_512_byte_blocks() {
    let mut card = Card::new(&["/HD1.vhd", "/HD2_1024.vhd", "/CD3.vhd"]);
    let (d, events) = run(&mut card, "");
    assert!(d.slots[1].is_some());
    assert_eq!(events, ["vhd /HD2_1024.vhd", "vhd /CD3.vhd"]);
}

#[test]
fn cfg_072_network_images_need_wifi() {
    let mut card = Card::new(&["/NE4.hda", "/HD1.img"]);
    let (d, events) = run(&mut card, "");
    assert!(d.slots[4].is_none());
    assert_eq!(events, ["no network /NE4.hda"]);
}

#[test]
fn cfg_074_scf_71_a_lun_digit_makes_a_lun_of_the_id() {
    let mut card = Card::new(&["/HD10.img", "/HD13.img", "/HD13_1024.img", "/HD19.img"]);
    let (d, events) = run(&mut card, "");
    assert_eq!(path(&d, 1), "/HD10.img");
    let luns: Vec<_> = d
        .luns
        .iter()
        .flatten()
        .map(|l| {
            (
                l.id,
                l.lun,
                std::str::from_utf8(&l.slot.path).unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(luns, [(1, 3, "/HD13.img".to_string())]);
    assert_eq!(
        events,
        [
            "lun from name HD13.img 3",
            "in use /HD13_1024.img 1",
            "lun HD19.img 9"
        ]
    );
}

#[test]
fn scf_71_a_lun_needs_lun_0_and_a_disk_type() {
    let mut card = Card::new(&["/HD23.img", "/CD31.iso", "/CD30.iso"]);
    let (d, events) = run(&mut card, "");
    assert!(d.luns.iter().all(Option::is_none));
    assert_eq!(
        events,
        [
            "lun from name HD23.img 3",
            "lun from name CD31.iso 1",
            "lun not served 3 1: only disks are served at LUNs 1 to 7",
            "lun not served 2 3: the ID serves no LUN 0"
        ]
    );
}

fn toml_settings(text: &str) -> Settings<'static> {
    let buf: &'static mut [u8] = Box::leak(text.as_bytes().to_vec().into_boxed_slice());
    let doc = spork_config::toml::Document::parse(buf, |_| {});
    let doc: &'static spork_config::toml::Document<'static> = Box::leak(Box::new(doc));
    let board = Board {
        ids: 8,
        max_width: 0,
        cd_audio_default: false,
    };
    Settings::from_toml(doc, board, |_| {})
}

#[test]
fn scf_70_71_lun_tables_give_their_luns_an_image() {
    let mut card = Card::new(&["/a.img", "/b.img", "/c.iso"]);
    let s = toml_settings(
        "[system]\ncard-mode = \"native\"\n\
         [device.2]\nimage = \"/a.img\"\n\
         [device.2.lun.1]\nimage = \"/b.img\"\nblock-size = 1024\n\
         [device.2.lun.2]\n\
         [device.2.lun.4]\ntype = \"cdrom\"\nimage = \"/c.iso\"\n\
         [device.5.lun.1]\nimage = \"/b.img\"\n",
    );
    let mut events = Vec::new();
    let d = discover(&mut card, &s, NARROW, PASSTHROUGH, |e| {
        events.push(render(e))
    });
    assert_eq!(path(&d, 2), "/a.img");
    let luns: Vec<_> = d
        .luns
        .iter()
        .flatten()
        .map(|l| (l.id, l.lun, l.slot.block_size))
        .collect();
    assert_eq!(luns, [(2, 1, 1024)]);
    assert_eq!(
        events,
        [
            "lun not served 2 2: no image",
            "lun not served 2 4: only disks are served at LUNs 1 to 7",
            "lun not served 5 1: the ID serves no LUN 0"
        ]
    );
}

#[test]
fn cfg_077_rom_files() {
    let mut card = Card::new(&["/HD6.rom"]);
    let (d, _) = run(&mut card, "");
    assert!(slot(&d, 6).rom);
}

#[test]
fn cfg_070_directories_in_a_scan() {
    let mut card = Card::new(&[
        "/CD3 Game/",
        "/CD3 Game/track.cue",
        "/CD3 Game/track.bin",
        "/HD4 stuff/",
        "/TP5 - tape 01/",
        "/PR6/",
    ]);
    let (d, events) = run(&mut card, "");
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(path(&d, 3), "/CD3 Game");
    assert!(d.slots[4].is_none(), "directory without a cue sheet");
    assert_eq!(slot(&d, 5).device_type, DeviceType::Tape);
    assert_eq!(slot(&d, 6).device_type, DeviceType::Printer);
}

#[test]
fn cfg_060_cfg_061_extra_scan_directories() {
    let mut card = Card::new(&["/images/", "/images/HD2.img", "/HD1.img"]);
    let (d, events) = run(&mut card, "[SCSI]\nDir1=/images\nDir2=/missing\n");
    assert_eq!(path(&d, 1), "/HD1.img");
    assert_eq!(path(&d, 2), "/images/HD2.img");
    assert_eq!(events, ["no dir /missing"]);
}

#[test]
fn cfg_090_default_image_directory_sets_type_and_first_image() {
    let mut card = Card::new(&["/CD3/", "/CD3/zeta.iso", "/CD3/Alpha.iso", "/CD3/beta.iso"]);
    let (d, events) = run(&mut card, "");
    let s = slot(&d, 3);
    assert_eq!(s.device_type, DeviceType::Optical);
    assert_eq!(path(&d, 3), "/CD3/Alpha.iso");
    assert_eq!(
        s.source,
        Source::Directory(heapless::Vec::from_slice(b"/CD3").unwrap())
    );
    assert_eq!(events, ["imgdir 3 /CD3"]);
}

#[test]
fn cfg_090_only_the_first_default_directory_counts() {
    let mut card = Card::new(&["/CD2/", "/CD2/a.iso", "/HD2/", "/HD2/a.img"]);
    let (d, events) = run(&mut card, "");
    assert_eq!(
        slot(&d, 2).device_type,
        DeviceType::Fixed,
        "HD comes before CD"
    );
    assert_eq!(events, ["imgdir again /CD2", "imgdir 2 /HD2"]);
}

#[test]
fn cfg_090_imgdir_key_and_img0() {
    let mut card = Card::new(&["/disks/", "/disks/a.img", "/disks/b.img"]);
    let (d, _) = run(&mut card, "[SCSI4]\nImgDir=/disks\nIMG0=b.img\n");
    assert_eq!(path(&d, 4), "/disks/b.img");
    let (d, _) = run(&mut card, "[SCSI4]\nImgDir=/disks\n");
    assert_eq!(path(&d, 4), "/disks/a.img");
}

#[test]
fn cfg_091_cue_sheets_replace_bin_files_in_optical_directories() {
    let mut card = Card::new(&["/CD1/", "/CD1/a.bin", "/CD1/b.cue", "/CD1/c.iso"]);
    let (d, _) = run(&mut card, "");
    assert_eq!(path(&d, 1), "/CD1/b.cue");
}

#[test]
fn cfg_092_empty_image_directory() {
    let mut card = Card::new(&["/HD1/", "/HD1/readme.txt"]);
    let (d, events) = run(&mut card, "");
    assert!(d.slots[1].is_none() || slot(&d, 1).source == Source::RawFallback);
    assert_eq!(events[..2], ["imgdir 1 /HD1", "imgdir empty /HD1"]);
}

#[test]
fn cfg_092_eject_cycles_through_an_image_directory() {
    let mut card = Card::new(&["/CD3/", "/CD3/b.iso", "/CD3/A.iso", "/CD3/c.iso"]);
    let s = settings("");
    let (d, _) = run(&mut card, "");
    let mut slot = slot(&d, 3).clone();
    let mut seen = Vec::new();
    for _ in 0..4 {
        slot.path = next_image(&mut card, &s, 3, &slot, false).unwrap();
        seen.push(String::from_utf8(slot.path.to_vec()).unwrap());
    }
    assert_eq!(
        seen,
        ["/CD3/b.iso", "/CD3/c.iso", "/CD3/A.iso", "/CD3/b.iso"]
    );
}

#[test]
fn cfg_091_cfg_092_image_directory_in_natural_order() {
    let mut card = Card::new(&[
        "/CD3/",
        "/CD3/10-c.iso",
        "/CD3/2-b.iso",
        "/CD3/1-A.iso",
        "/CD3/01-z.iso",
    ]);
    let s = settings("");
    let (d, _) = run(&mut card, "");
    assert_eq!(path(&d, 3), "/CD3/1-A.iso");
    let mut slot = slot(&d, 3).clone();
    let mut seen = Vec::new();
    for _ in 0..4 {
        slot.path = next_image(&mut card, &s, 3, &slot, false).unwrap();
        seen.push(String::from_utf8(slot.path.to_vec()).unwrap());
    }
    assert_eq!(
        seen,
        [
            "/CD3/01-z.iso",
            "/CD3/2-b.iso",
            "/CD3/10-c.iso",
            "/CD3/1-A.iso"
        ]
    );
    assert!(name_cmp(b"img2", b"IMG10").is_lt());
    assert!(name_cmp(b"a01", b"a1").is_lt() && name_cmp(b"a1", b"a01").is_gt());
}

#[test]
fn cfg_095_image_lists() {
    let mut card = Card::new(&[]);
    let ini = "[SCSI2]\nType=2\nIMG1=/a.iso\nIMG3=/c_2048.iso\n";
    let s = settings(ini);
    let (d, _) = run(&mut card, ini);
    let first = slot(&d, 2).clone();
    assert_eq!(path(&d, 2), "/a.iso");
    assert_eq!(first.device_type, DeviceType::Optical);
    assert_eq!(first.source, Source::List(1));
    let next = next_image(&mut card, &s, 2, &first, false).unwrap();
    assert_eq!(&next[..], b"/c_2048.iso");
    let wrapped = Slot {
        source: Source::List(3),
        ..first
    };
    assert_eq!(
        &next_image(&mut card, &s, 2, &wrapped, false).unwrap()[..],
        b"/a.iso"
    );
}

#[test]
fn cfg_096_eject_cycles_through_names_with_the_same_three_characters() {
    let mut card = Card::new(&["/CD3-a.iso", "/cd3-b.bin", "/CD4.iso", "/CD3-c.zip"]);
    let s = settings("");
    let (d, _) = run(&mut card, "");
    let first = slot(&d, 3).clone();
    assert_eq!(path(&d, 3), "/CD3-a.iso");
    let next = next_image(&mut card, &s, 3, &first, false).unwrap();
    assert_eq!(&next[..], b"/cd3-b.bin");
    let again = Slot {
        path: next,
        ..first
    };
    assert_eq!(
        &next_image(&mut card, &s, 3, &again, false).unwrap()[..],
        b"/CD3-a.iso"
    );
}

fn moved_path(m: &Moved) -> &str {
    std::str::from_utf8(&m.slot.path).unwrap()
}

#[test]
fn cfg_092_cdr_61_next_in_set_of_an_image_directory_wraps_to_the_first() {
    let mut card = Card::new(&["/CD3/", "/CD3/b.iso", "/CD3/A.iso"]);
    let lists = ImageLists::new();
    let (d, _) = run(&mut card, "");
    let first = slot(&d, 3).clone();
    assert_eq!(path(&d, 3), "/CD3/A.iso");
    let next = next_in_set(&mut card, &lists, 3, &first, false).unwrap();
    assert_eq!((moved_path(&next), next.first), ("/CD3/b.iso", false));
    assert_eq!(next.slot.source, first.source);
    let wrapped = next_in_set(&mut card, &lists, 3, &next.slot, false).unwrap();
    assert_eq!((moved_path(&wrapped), wrapped.first), ("/CD3/A.iso", true));
}

#[test]
fn cfg_092_next_in_set_keeps_the_only_image() {
    let mut card = Card::new(&["/CD3/", "/CD3/only.iso"]);
    let (d, _) = run(&mut card, "");
    let lists = ImageLists::new();
    assert_eq!(next_in_set(&mut card, &lists, 3, slot(&d, 3), false), None);
    assert_eq!(first_in_set(&mut card, &lists, 3, slot(&d, 3), false), None);
}

#[test]
fn cfg_095_cdr_61_image_lists_kept_for_eject() {
    let mut card = Card::new(&[]);
    let ini = "[SCSI2]\nType=2\nIMG1=/a.iso\nIMG3=/c_2048.iso\nIMG4=/d.iso\n";
    let s = settings(ini);
    let (d, _) = run(&mut card, ini);
    let mut lists = ImageLists::new();
    assert!(lists.record(&s, 2));
    let first = slot(&d, 2).clone();
    let mut slot = first.clone();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let m = next_in_set(&mut card, &lists, 2, &slot, false).unwrap();
        seen.push((moved_path(&m).to_string(), m.slot.source.clone(), m.first));
        slot = m.slot;
    }
    assert_eq!(
        seen,
        [
            ("/c_2048.iso".into(), Source::List(3), false),
            ("/d.iso".into(), Source::List(4), false),
            ("/a.iso".into(), Source::List(1), true),
        ]
    );
    // The block size stays the target's.
    assert_eq!(slot.block_size, first.block_size);
}

#[test]
fn cfg_095_image_lists_of_several_ids_and_their_limit() {
    let ini =
        "[SCSI2]\nType=2\nIMG0=/a.iso\nIMG1=/b.iso\n[SCSI3]\nType=2\nIMG0=/c.iso\nIMG2=/d.iso\n";
    let s = settings(ini);
    let mut lists = ImageLists::new();
    assert!(lists.record(&s, 2));
    assert!(lists.record(&s, 3));
    lists.forget(2);
    let three: Vec<(usize, &[u8])> = lists.entries(3).collect();
    assert_eq!(three, [(0, &b"/c.iso"[..]), (2, &b"/d.iso"[..])]);
    assert_eq!(lists.entries(2).count(), 0);
    // Recording again replaces the list.
    assert!(lists.record(&s, 3));
    assert_eq!(lists.entries(3).count(), 2);

    // Lists longer than the kept bytes stay out whole.
    let long: &'static str = Box::leak(
        (0..10)
            .map(|i| format!("IMG{i}=/{}{i}.iso\n", "x".repeat(110)))
            .collect::<String>()
            .into_boxed_str(),
    );
    let text: &'static str = Box::leak(format!("[SCSI4]\nType=2\n{long}").into_boxed_str());
    let big = settings(text);
    assert!(!lists.record(&big, 4));
    assert_eq!(lists.entries(4).count(), 0);
    assert_eq!(lists.entries(3).count(), 2);
}

#[test]
fn cdr_66_first_in_set_for_directories_prefixes_and_lists() {
    let mut card = Card::new(&[
        "/CD3/",
        "/CD3/b.iso",
        "/CD3/A.iso",
        "/CD4-x.iso",
        "/cd4-a.iso",
    ]);
    let ini = "[SCSI5]\nType=2\nIMG2=/p.iso\nIMG5=/q.iso\n";
    let s = settings(ini);
    let mut lists = ImageLists::new();
    assert!(lists.record(&s, 5));
    let (d, _) = run(&mut card, ini);
    let dir = slot(&d, 3).clone();
    assert_eq!(first_in_set(&mut card, &lists, 3, &dir, false), None);
    let on_b = Slot {
        path: discovery_path("/CD3/b.iso"),
        ..dir.clone()
    };
    let back = first_in_set(&mut card, &lists, 3, &on_b, false).unwrap();
    assert_eq!(&back.path[..], b"/CD3/A.iso");

    let scanned = Slot {
        path: discovery_path("/CD4-x.iso"),
        device_type: DeviceType::Optical,
        block_size: 2048,
        source: Source::Scan,
        rom: false,
    };
    let back = first_in_set(&mut card, &lists, 4, &scanned, false).unwrap();
    assert_eq!(&back.path[..], b"/cd4-a.iso");

    let listed = slot(&d, 5).clone();
    assert_eq!(listed.source, Source::List(2));
    assert_eq!(first_in_set(&mut card, &lists, 5, &listed, false), None);
    let on_q = Slot {
        path: discovery_path("/q.iso"),
        source: Source::List(5),
        ..listed.clone()
    };
    assert_eq!(
        first_in_set(&mut card, &lists, 5, &on_q, false),
        Some(listed)
    );
}

fn discovery_path(s: &str) -> spork_config::discovery::Path {
    spork_config::discovery::Path::from_slice(s.as_bytes()).unwrap()
}

#[test]
fn cfg_110_bcf_45_raw_fallback_with_passthrough_unless_initiator() {
    let mut card = Card::new(&[]);
    let (d, events) = run(&mut card, "");
    assert_eq!(path(&d, 1), "RAW:0:0xFFFFFFFF");
    assert_eq!(slot(&d, 1).source, Source::RawFallback);
    assert_eq!(events, ["raw fallback"]);
    let opts = Options {
        initiator: true,
        ..PASSTHROUGH
    };
    let (d, events) = run_with(&mut card, "", opts);
    assert!(d.slots.iter().all(Option::is_none));
    assert!(events.is_empty());
}

#[test]
fn cfg_110_bcf_45_card_without_images_not_presented_by_default() {
    let mut card = Card::new(&["/notes.txt"]);
    let (d, events) = run_with(&mut card, "", Options::default());
    assert!(d.slots.iter().all(Option::is_none));
    assert_eq!(events, ["no images"]);
}

#[test]
fn bcf_46_passthrough_id() {
    let mut card = Card::new(&[]);
    let opts = Options {
        passthrough: Some(5),
        ..Options::default()
    };
    let (d, _) = run_with(&mut card, "", opts);
    assert_eq!(path(&d, 5), "RAW:0:0xFFFFFFFF");
    let opts = Options {
        ramdisk: Some(5),
        passthrough: Some(5),
        ..Options::default()
    };
    let (d, events) = run_with(&mut card, "", opts);
    assert!(d.slots.iter().all(Option::is_none));
    assert_eq!(events, ["passthrough on ram disk 5"]);
}

#[test]
fn bcf_43_ramdisk_is_not_an_image_for_the_fallback() {
    let mut card = Card::new(&[]);
    let opts = Options {
        ramdisk: Some(3),
        ..PASSTHROUGH
    };
    let (d, events) = run_with(&mut card, "", opts);
    assert_eq!(path(&d, 1), "RAW:0:0xFFFFFFFF");
    assert_eq!(events, ["raw fallback"]);
}

#[test]
fn bcf_33_images_for_the_ramdisk_id_are_skipped() {
    let mut card = Card::new(&["/HD3.img", "/HDdisk.img", "/HD0.img", "/HD2.img"]);
    let opts = Options {
        ramdisk: Some(1),
        ..PASSTHROUGH
    };
    let mut card2 = Card::new(&["/HD1.img"]);
    let (d, events) = run_with(&mut card2, "", opts);
    assert!(d.slots.iter().all(Option::is_none), "no passthrough either");
    assert_eq!(events, ["ram disk /HD1.img 1"]);
    // An image without an ID takes the lowest ID the RAM disk leaves free.
    let (d, events) = run_with(&mut card, "", opts);
    assert_eq!(path(&d, 3), "/HD3.img");
    assert_eq!(path(&d, 4), "/HDdisk.img");
    assert!(d.slots[1].is_none());
    assert_eq!(events, ["assigned /HDdisk.img 4"]);
    // An image list for that ID is skipped too.
    let mut card3 = Card::new(&["/b.img"]);
    let (d, events) = run_with(&mut card3, "[SCSI1]\nIMG0=b.img\n", opts);
    assert!(d.slots[1].is_none());
    assert_eq!(events, ["ram disk b.img 1"]);
}

#[test]
fn cfg_085_raw_paths() {
    assert_eq!(parse_raw(b"RAW:0:0xFFFFFFFF"), Some((0, 0xFFFF_FFFF)));
    assert_eq!(parse_raw(b"RAW:2048:4095"), Some((2048, 4095)));
    assert_eq!(parse_raw(b"RAW:5:4"), None);
    assert_eq!(parse_raw(b"RAW:1"), None);
    assert_eq!(parse_raw(b"HD1.img"), None);
}

#[test]
fn cfg_100_cfg_071_create_and_clear_rom() {
    let mut card = Card::new(&["/create 2M HD1.img", "/CLEAR_ROM", "/create x"]);
    let (d, events) = run(&mut card, "");
    assert_eq!(card.created, [("HD1.img".to_string(), 2 << 20)]);
    assert_eq!(card.cleared, ["/CLEAR_ROM"]);
    // The created image is used in the same scan.
    assert_eq!(path(&d, 1), "/HD1.img");
    assert!(events.contains(&"create failed create x Some(Size)".to_string()));
}

#[test]
fn cfg_071_scan_moves_on_when_a_handled_file_stays() {
    let mut card = Card::new(&["/CLEAR_ROM", "/HD2.img"]);
    card.keep_clear_rom = true;
    let (d, _) = run(&mut card, "");
    assert_eq!(card.cleared, ["/CLEAR_ROM"]);
    assert_eq!(path(&d, 2), "/HD2.img");
}

#[test]
fn plt_161_discovery_reads_the_root_three_times_and_skips_other_directories() {
    let mut paths = vec![
        "/later/",
        "/HD3/",
        "/HD3/a.img",
        "/hd3/",
        "/CD3/",
        "/TP5 - tape/",
    ];
    let names: Vec<String> = (0..200).map(|i| format!("/later/file{i}.txt")).collect();
    paths.extend(names.iter().map(String::as_str));
    paths.extend(["/CD2 Game/", "/CD2 Game/t.cue", "/HD4.img", "/notes.txt"]);
    let mut card = Card::new(&paths);
    let (d, events) = run(&mut card, "");
    assert_eq!(path(&d, 3), "/HD3/a.img");
    assert_eq!(path(&d, 2), "/CD2 Game");
    assert_eq!(path(&d, 4), "/HD4.img");
    assert_eq!(slot(&d, 5).device_type, DeviceType::Tape);
    assert_eq!(
        events,
        ["imgdir again /hd3", "imgdir again /CD3", "imgdir 3 /HD3"],
        "the order of a pass per ID and prefix"
    );
    // The default image directories of all IDs from one pass, and one
    // pass per scan pass (CFG-060).
    assert_eq!(card.passes["/"], 3);
    assert!(
        !card.passes.contains_key("/later"),
        "a directory without an image name is not read"
    );
    assert_eq!(card.passes["/CD2 Game"], 1);
}

/// A card whose file system lies at sectors 8192 to 8192 + 65535.
const VOLUME: Options = Options {
    initiator: false,
    ramdisk: None,
    passthrough: None,
    volume: Some((8192, 65536)),
    switch_closed: false,
};

#[test]
fn scf_95_sector_ranges_present_ids_without_images() {
    let mut card = Card::new(&["/HD0.img", "/HD2.img"]);
    let ini = "[SCSI1]\nSectorSDBegin=100000\nSectorSDEnd=199999\n\
               [SCSI2]\nSectorSDBegin=200000\nSectorSDEnd=299999\nIMG0=HD2.img\n\
               [SCSI3]\nSectorSDBegin=300000\nSectorSDEnd=0x5FFFF\nType=2\n";
    let (d, events) = run_with(&mut card, ini, VOLUME);
    assert_eq!(path(&d, 0), "/HD0.img");
    // A range takes its ID; an image list of the same ID comes first.
    assert_eq!(path(&d, 1), "RAW:100000:199999");
    assert_eq!(slot(&d, 1).source, Source::SectorRange);
    assert_eq!(slot(&d, 1).device_type, DeviceType::Fixed);
    assert_eq!(path(&d, 2), "HD2.img");
    assert_eq!(path(&d, 3), "RAW:300000:393215");
    assert_eq!(slot(&d, 3).device_type, DeviceType::Optical);
    assert!(
        events.contains(&"range 1 100000 199999".to_string()),
        "{events:?}"
    );
}

#[test]
fn scf_95_sector_ranges_clear_of_the_file_system_and_in_order() {
    let mut card = Card::new(&["/HD0.img"]);
    // The ST32430N preset maps sectors 0 to 4397055, over the volume.
    let ini = "[SCSI1]\nDevice=ST32430N\n[SCSI2]\nSectorSDBegin=500\nSectorSDEnd=400\n\
               [SCSI3]\nSectorSDBegin=73728\nSectorSDEnd=80000\n";
    let (d, events) = run_with(&mut card, ini, VOLUME);
    assert!(d.slots[1].is_none() && d.slots[2].is_none());
    assert_eq!(path(&d, 3), "RAW:73728:80000");
    assert!(
        events.contains(&"range refused 1 0 4397055 overlaps true".to_string()),
        "{events:?}"
    );
    assert!(
        events.contains(&"range refused 2 500 400 overlaps false".to_string()),
        "{events:?}"
    );
}

#[test]
fn dsk_121_dsk_122_the_switch_selects_the_image_and_both_stay_with_the_id() {
    for native in [true, false] {
        switch_discovery(native);
    }
}

fn switch_discovery(native: bool) {
    let mode = if native { "native" } else { "compatible" };
    let text = format!(
        "[system]\ncard-mode = \"{mode}\"\n[device.0]\nimage = \"HD0.img\"\nswitch-image = \"/HD1.img\"\n"
    );
    let buf: &'static mut [u8] = Box::leak(text.as_bytes().to_vec().into_boxed_slice());
    let doc: &'static spork_config::toml::Document<'static> =
        Box::leak(Box::new(spork_config::toml::Document::parse(buf, |e| {
            panic!("{e:?}")
        })));
    let board = spork_config::Board {
        ids: 8,
        max_width: 0,
        cd_audio_default: false,
    };
    let s = Settings::from_toml(doc, board, |_| {});
    for closed in [false, true] {
        // DSK-120a: compatible mode serves the open switch's image.
        let served = closed && native;
        let image = if served { "/HD1.img" } else { "HD0.img" };
        let mut card = Card::new(&["/HD0.img", "/HD1.img"]);
        let opts = Options {
            switch_closed: closed,
            ..Options::default()
        };
        let d = discover(&mut card, &s, NARROW, opts, |_| {});
        assert_eq!(path(&d, 0), image);
        assert_eq!(slot(&d, 0).source, Source::List(usize::from(served)));
        // The image the switch does not select is not found by its name.
        assert_eq!(d.slots[1], None);
    }
    // DSK-123: both paths stay for a change at a bus reset.
    let mut lists = ImageLists::new();
    assert!(lists.record(&s, 0));
    let kept: Vec<(usize, &[u8])> = lists.entries(0).collect();
    let both = [(0, &b"HD0.img"[..]), (1, &b"/HD1.img"[..])];
    assert_eq!(kept, both[..if native { 2 } else { 1 }]);
}
