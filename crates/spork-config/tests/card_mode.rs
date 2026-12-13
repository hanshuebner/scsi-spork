//! Card modes (docs/requirements/configuration-files.md, SCF-50 to
//! SCF-71): the `card-mode` key, native-mode rules, LUN tables, and the
//! model the web page renders (WEB-102).

use std::collections::BTreeMap;

use spork_config::card_form::{Present, card_model};
use spork_config::discovery::{
    Discovery, EntryInfo, Fs, Hardware, Name, NotFound, Options, Source, discover,
};
use spork_config::identity::Platform;
use spork_config::image_name::CreateCommand;
use spork_config::quirks::{DEFAULT_ON, QuirkSet};
use spork_config::settings::CardMode;
use spork_config::toml::Document;
use spork_config::{Board, DeviceType, Diagnostic, Settings};

const V2: Board = Board {
    ids: 8,
    max_width: 0,
    cd_audio_default: false,
};

fn parse(text: &str) -> (Settings<'static>, Vec<Diagnostic<'static>>) {
    let buf: &'static mut [u8] = Box::leak(text.as_bytes().to_vec().into_boxed_slice());
    let mut diags = Vec::new();
    let doc = Document::parse(buf, |e| diags.push(Diagnostic::Syntax(e)));
    let doc: &'static Document<'static> = Box::leak(Box::new(doc));
    let s = Settings::from_toml(doc, V2, |d| diags.push(d));
    (s, diags)
}

fn texts(d: &[Diagnostic<'_>]) -> Vec<String> {
    d.iter().map(ToString::to_string).collect()
}

#[test]
fn scf_51_card_mode_key_defaults_to_compatible() {
    let (s, d) = parse("");
    assert_eq!(s.system.card_mode, CardMode::Compatible);
    assert!(d.is_empty());
    let (s, _) = parse("[system]\ncard-mode = \"native\"\n");
    assert_eq!(s.system.card_mode, CardMode::Native);
    let (s, _) = parse("[system]\ncard-mode = \"Compatible\"\n");
    assert_eq!(s.system.card_mode, CardMode::Compatible);
    // An unknown value is reported and the card is read in compatible mode.
    let (s, d) = parse("[system]\ncard-mode = \"nativ\"\n");
    assert_eq!(s.system.card_mode, CardMode::Compatible);
    assert!(
        matches!(
            d[..],
            [Diagnostic::UnknownName {
                line: 2,
                key: "card-mode",
                closest: Some("native"),
                ..
            }]
        ),
        "{d:?}"
    );
    assert!(d[0].is_problem());
}

#[test]
fn scf_51_card_mode_applies_to_keys_before_it() {
    // The mode is read first, whatever its place in [system].
    let (s, d) = parse("[system]\nscan = false\ncard-mode = \"native\"\n");
    assert_eq!(s.system.card_mode, CardMode::Native);
    assert_eq!(
        texts(&d),
        ["line 2: [system] scan has no meaning in native card mode; ignored"]
    );
}

#[test]
fn scf_62_native_mode_ignores_defaults_scan_and_dirs() {
    let (s, d) = parse(
        "[system]\ncard-mode = \"native\"\ndirs = [\"/images\"]\n\
         [defaults]\nvendor = \"LAB\"\nproduct = \"X\"\n\
         [device.1]\nimage = \"a.img\"\ntype = \"fixed\"\n",
    );
    assert_eq!(s.system.dirs, [None; 10]);
    assert_eq!(s.devices[1].vendor.global, None);
    assert_eq!(
        texts(&d),
        [
            "line 3: [system] dirs has no meaning in native card mode; ignored",
            "line 5: [defaults] has no meaning in native card mode; ignored",
        ]
    );
    assert!(d.iter().all(Diagnostic::is_problem));
    // Compatible mode reads them.
    let (s, d) = parse("[system]\ndirs = [\"/images\"]\n[defaults]\nvendor = \"LAB\"\n");
    assert_eq!(s.system.dirs[0], Some(&b"/images"[..]));
    assert_eq!(s.devices[1].vendor.global, Some(&b"LAB"[..]));
    assert!(d.is_empty());
}

#[test]
fn scf_54_qrk_1b_native_mode_has_only_the_default_quirks_without_a_key_or_preset() {
    let (s, _) = parse("[system]\ncard-mode = \"native\"\n");
    assert_eq!(s.system.quirk_set, DEFAULT_ON);
    assert_eq!(s.devices[0].quirks, DEFAULT_ON);
    let (s, _) = parse("[system]\ncard-mode = \"native\"\nsystem = \"mac\"\n");
    assert_eq!(
        s.system.quirk_set,
        QuirkSet::named(b"apple").unwrap().union(DEFAULT_ON)
    );
    let (s, _) = parse("[system]\ncard-mode = \"native\"\nquirks = [\"vms\"]\n");
    assert_eq!(
        s.system.quirk_set,
        QuirkSet::named(b"vms").unwrap().union(DEFAULT_ON)
    );
    let (s, _) = parse("");
    assert!(
        s.system
            .quirk_set
            .intersects(QuirkSet::named(b"apple").unwrap())
    );
}

#[test]
fn scf_61_images_entries_as_inline_tables_with_a_block_size() {
    let (s, d) = parse(
        "[system]\ncard-mode = \"native\"\n[device.3]\ntype = \"cdrom\"\n\
         images = [\"a.iso\", { path = \"b.bin\", block-size = 2352 }, { path = \"c.iso\" }]\n",
    );
    assert!(d.is_empty(), "{d:?}");
    let dev = &s.devices[3];
    assert_eq!(
        dev.images[..3],
        [Some(&b"a.iso"[..]), Some(b"b.bin"), Some(b"c.iso")]
    );
    assert_eq!(dev.image_block_sizes[..3], [0, 2352, 0]);
    // A bad block size and an unknown key are reported; a table without
    // a path is a bad value.
    let (_, d) = parse("[device.3]\nimages = [{ path = \"a.iso\", block-size = 3, size = 1 }]\n");
    assert_eq!(
        texts(&d),
        [
            "line 2: invalid value for block-size, ignored",
            "line 2: unknown key size in [images]",
        ]
    );
    let (s, d) = parse("[device.3]\nimages = [{ block-size = 512 }]\n");
    assert_eq!(s.devices[3].images[0], None);
    assert_eq!(texts(&d), ["line 2: invalid value for images, ignored"]);
}

#[test]
fn scf_61_native_device_with_an_image_and_no_type_is_warned() {
    let (s, d) = parse("[system]\ncard-mode = \"native\"\n[device.2]\nimage = \"x.img\"\n");
    assert_eq!(s.devices[2].device_type, None);
    assert_eq!(
        texts(&d),
        ["line 4: [device.2] has an image and no type; it is a fixed disk"]
    );
    assert!(!d[0].is_problem());
    // Compatible mode takes the type from elsewhere and says nothing.
    let (_, d) = parse("[device.2]\nimage = \"x.img\"\n");
    assert!(d.is_empty());
}

#[test]
fn scf_70_71_lun_tables_are_kept_checked_and_logged_once_per_lun() {
    let (s, d) = parse(
        "[device.2]\ntype = \"cdrom\"\n\
         [device.2.lun.1]\nimage = \"a.iso\"\nvendor = \"X\"\nmax-sync-speed = 10\nblock-size = 3\n\
         [device.2.lun.3]\nimage = \"b.iso\"\n\
         [device.2.lun.0]\nvendor = \"ZERO\"\n\
         [device.2.lun.9]\nimage = \"c.iso\"\n",
    );
    assert_eq!(s.devices[2].luns, 0b1010);
    assert_eq!(s.devices[2].vendor.device, Some(&b"ZERO"[..]));
    // LUN tables do not change LUN 0.
    assert_eq!(s.devices[2].images[0], None);
    assert_eq!(s.devices[2].max_sync_speed, None);
    // SCF-71: each LUN keeps its table, with LUN 0's keys but the image.
    let l1 = s.lun(2, 1).expect("LUN 1 is kept");
    assert_eq!(l1.images[0], Some(&b"a.iso"[..]));
    assert_eq!(l1.vendor.device, Some(&b"X"[..]));
    assert_eq!(l1.max_sync_speed, None);
    let l3 = s.lun(2, 3).expect("LUN 3 is kept");
    assert_eq!(l3.images[0], Some(&b"b.iso"[..]));
    assert_eq!(l3.vendor.device, Some(&b"ZERO"[..]));
    assert_eq!(l3.device_type, s.devices[2].device_type);
    assert_eq!(
        texts(&d),
        [
            "line 6: max-sync-speed acts on the whole target and belongs in [device.<id>]; ignored in a LUN table",
            "line 7: invalid value for block-size, ignored",
            "line 13: unknown key 9 in [device]",
        ]
    );
    assert!(d[0].is_problem());
}

#[test]
fn scf_71_the_board_keeps_four_lun_tables() {
    let (s, d) = parse(
        "[device.1]\nimage = \"a.img\"\n\
         [device.1.lun.1]\nimage = \"b.img\"\n\
         [device.1.lun.2]\nimage = \"c.img\"\n\
         [device.3.lun.1]\nimage = \"d.img\"\n\
         [device.1.lun.3]\nimage = \"e.img\"\n\
         [device.4.lun.5]\nimage = \"f.img\"\n",
    );
    let kept: Vec<_> = s.luns.iter().flatten().map(|l| (l.id, l.lun)).collect();
    assert_eq!(kept, [(1, 1), (1, 2), (3, 1), (1, 3)]);
    assert_eq!(s.lun(4, 5), None);
    assert_eq!(
        texts(&d),
        ["line 11: SCSI ID 4 LUN 5 configured, not served: the board serves 4 LUN tables"]
    );
    assert!(!d[0].is_problem());
}

#[test]
fn scf_70_an_empty_lun_table_configures_its_lun() {
    let (s, d) = parse(
        "[device.2]\ntype = \"cdrom\"\n\n[device.2.lun.2]\n\n[ device.2.lun.5 ]\n# none yet\n\
         [device.2.lun.1]\nvendor = \"X\"\n[device.9.lun.1]\n",
    );
    assert_eq!(s.devices[2].luns, 0b10_0110);
    assert_eq!(s.devices[2].images[0], None);
    assert!(d.is_empty());
    // An empty table configures its LUN with LUN 0's keys and no image.
    let l2 = s.lun(2, 2).expect("LUN 2 is kept");
    assert_eq!(l2.images[0], None);
    assert_eq!(l2.device_type, s.devices[2].device_type);
    assert_eq!(s.lun(2, 1).unwrap().vendor.device, Some(&b"X"[..]));
}

#[test]
fn scf_63_the_sca_table_is_read_on_a_board_without_sca() {
    let (s, d) = parse("[device.sca]\nimage = \"SCA_HD.hda\"\nvendr = \"X\"\n");
    assert!(s.devices.iter().all(|d| d.images[0].is_none()));
    assert_eq!(
        texts(&d),
        [
            "line 2: [device.sca] configured, this board has no SCA connector",
            "line 3: unknown key vendr in [device], did you mean vendor?",
        ]
    );
    assert!(!d[0].is_problem());
}

// ---------------------------------------------------------------------
// Discovery in native mode.

#[derive(Default)]
struct Card {
    dirs: BTreeMap<String, Vec<(String, EntryInfo)>>,
    created: Vec<String>,
}

impl Card {
    fn new(paths: &[&str]) -> Self {
        let mut card = Card::default();
        card.dirs.insert("/".into(), Vec::new());
        for p in paths {
            let dir = p.ends_with('/');
            let path = p.trim_end_matches('/');
            let (parent, name) = path.rsplit_once('/').unwrap();
            let parent = if parent.is_empty() { "/" } else { parent };
            if dir {
                card.dirs.entry(path.into()).or_default();
            }
            card.dirs.entry(parent.into()).or_default().push((
                name.into(),
                EntryInfo {
                    is_dir: dir,
                    hidden: false,
                    size: if dir { 0 } else { 1 << 20 },
                },
            ));
        }
        card
    }
}

impl Fs for Card {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        let entries = self
            .dirs
            .get(std::str::from_utf8(dir).unwrap())
            .ok_or(NotFound)?;
        Ok(entries.get(index).map(|(n, info)| {
            name.clear();
            name.extend_from_slice(n.as_bytes()).unwrap();
            *info
        }))
    }

    fn create_image(&mut self, dir: &[u8], command: &[u8], cmd: &CreateCommand<'_>) -> bool {
        let dir = std::str::from_utf8(dir).unwrap();
        let command = std::str::from_utf8(command).unwrap();
        let name = String::from_utf8(cmd.name.to_vec()).unwrap();
        let entries = self.dirs.get_mut(dir).unwrap();
        entries.retain(|(n, _)| n != command);
        entries.push((
            name.clone(),
            EntryInfo {
                is_dir: false,
                hidden: false,
                size: cmd.size,
            },
        ));
        self.created.push(name);
        true
    }

    fn clear_rom(&mut self, _path: &[u8]) {}
}

const HW: Hardware = Hardware {
    wide: false,
    ids: 8,
    wifi: false,
};

fn found(card: &mut Card, text: &str) -> Discovery {
    let (s, _) = parse(text);
    discover(card, &s, HW, Options::default(), |_| {})
}

#[test]
fn scf_62_native_discovery_assigns_by_the_device_tables_alone() {
    let mut card = Card::new(&[
        "/HD0_1024.hda",
        "/CD3/",
        "/CD3/a.iso",
        "/disk.img",
        "/discs/",
        "/discs/b.iso",
    ]);
    let d = found(
        &mut card,
        "[system]\ncard-mode = \"native\"\n\
         [device.1]\nimage = \"HD0_1024.hda\"\n\
         [device.4]\ntype = \"cdrom\"\nimage-dir = \"/discs\"\n",
    );
    // HD0 and CD3 assign nothing by their names.
    assert!(d.slots[0].is_none() && d.slots[3].is_none());
    let one = d.slots[1].as_ref().unwrap();
    assert_eq!(one.path.as_slice(), b"HD0_1024.hda");
    assert_eq!((one.device_type, one.block_size), (DeviceType::Fixed, 512));
    let four = d.slots[4].as_ref().unwrap();
    assert_eq!(four.path.as_slice(), b"/discs/b.iso");
    assert_eq!(four.block_size, 2048);
    assert!(matches!(four.source, Source::Directory(_)));
    // The same card in compatible mode.
    let d = found(&mut card, "");
    assert_eq!(d.slots[0].as_ref().unwrap().block_size, 1024);
    assert!(d.slots[3].is_some());
}

#[test]
fn scf_61_native_list_entries_take_their_own_block_size() {
    let mut card = Card::new(&["/a_1024.iso", "/b.bin"]);
    let d = found(
        &mut card,
        "[system]\ncard-mode = \"native\"\n[device.2]\ntype = \"cdrom\"\nblock-size = 2048\n\
         images = [{ path = \"b.bin\", block-size = 2352 }, \"a_1024.iso\"]\n",
    );
    let s = d.slots[2].as_ref().unwrap();
    assert_eq!((s.path.as_slice(), s.block_size), (&b"b.bin"[..], 2352));
    let d = found(
        &mut card,
        "[system]\ncard-mode = \"native\"\n[device.2]\ntype = \"cdrom\"\nimages = [\"a_1024.iso\"]\n",
    );
    assert_eq!(d.slots[2].as_ref().unwrap().block_size, 2048);
    let d = found(
        &mut card,
        "[system]\ncard-mode = \"native\"\n[device.2]\nimage = \"ROM:\"\n",
    );
    assert!(d.slots[2].as_ref().unwrap().rom);
}

#[test]
fn scf_63_native_mode_runs_create_commands_and_assigns_no_id() {
    let mut card = Card::new(&["/CREATE 10M HD5.img"]);
    let d = found(&mut card, "[system]\ncard-mode = \"native\"\n");
    assert_eq!(card.created, ["HD5.img"]);
    assert!(d.slots.iter().all(Option::is_none));
}

// ---------------------------------------------------------------------
// The model (WEB-102, WEB-104a, WEB-104c).

fn model(text: &str, present: &dyn Fn(u8) -> Present<'static>) -> String {
    let (s, _) = parse(text);
    let mut out = String::new();
    card_model(
        &mut out,
        text.as_bytes(),
        &s,
        V2,
        Platform {
            apple_disk_product: b"P",
            revision: b"1",
        },
        present,
        &|_| false,
    )
    .unwrap();
    out
}

fn by_name(id: u8) -> Present<'static> {
    match id {
        0 => Present {
            answers: true,
            path: b"HD0_1024.hda",
            by_name: true,
            ..Present::default()
        },
        2 => Present {
            answers: true,
            path: b"/CD2/a.iso",
            by_name: true,
            ..Present::default()
        },
        _ => Present::default(),
    }
}

#[test]
fn web_102_model_carries_the_mode_and_the_name_derived_keys() {
    let m = model(
        "[device.2]\ntype = \"cdrom\"\n[device.2.lun.4]\nimage = \"x.iso\"\n",
        &by_name,
    );
    assert!(m.contains("\"mode\":\"compatible\""), "{m}");
    assert!(
        m.contains("\"named\":[\"image\",\"type\",\"block-size\"],\"luns\":[]"),
        "{m}"
    );
    // ID 2's table sets the type; its directory's name gives the image.
    assert!(m.contains("{\"id\":2,\"state\":\"name\""), "{m}");
    assert!(m.contains("\"named\":[\"image\"],\"luns\":[4]"), "{m}");

    let m = model(
        "[system]\ncard-mode = \"native\"\n[device.0]\nimage = \"HD0_1024.hda\"\n",
        &by_name,
    );
    assert!(m.contains("\"mode\":\"native\""), "{m}");
    assert!(!m.contains("\"state\":\"name\""), "{m}");
    assert!(!m.contains("\"named\":[\"image\""), "{m}");
    assert!(
        m.contains("{\"id\":0,\"state\":\"configured\",\"type\":\"fixed\",\"block_size\":512"),
        "{m}"
    );
}

#[test]
fn web_104e_a_cd_rom_without_a_media_slot_shows_its_type_and_no_room() {
    // A VAX card: the tape at ID 3 took the slot, the CD-ROM at ID 4 got
    // none, and bluescsi.ini has a section for ID 4.
    let present = |id: u8| match id {
        4 => Present {
            path: b"/CD40_512.iso",
            by_name: true,
            no_room: true,
            ..Present::default()
        },
        _ => Present::default(),
    };
    let m = model("[device.4]\nvendor = \"DEC\"\n", &present);
    assert!(
        m.contains("{\"id\":4,\"state\":\"noroom\",\"type\":\"cdrom\",\"block_size\":512"),
        "{m}"
    );
    assert!(m.contains("\"/CD40_512.iso\""), "{m}");
}

#[test]
fn scf_15_enabled_false_takes_the_id_off_the_bus() {
    let (s, d) = parse(
        "[device.4]\ntype = \"tape\"\nenabled = false\n\
         [device.4.lun.1]\nenabled = false\n",
    );
    assert!(!s.devices[4].enabled);
    assert!(s.devices[3].enabled);
    // `enabled` acts on the whole target: a LUN table does not take it.
    assert!(
        texts(&d)
            .iter()
            .any(|t| t.contains("enabled acts on the whole target")),
        "{:?}",
        texts(&d)
    );

    // The model's state is "off", with the image found by its name.
    let off = |id| match id {
        4 => Present {
            path: b"TP4.tap",
            by_name: true,
            off: true,
            ..Present::default()
        },
        _ => Present::default(),
    };
    let m = model("[device.4]\nenabled = false\n", &off);
    assert!(
        m.contains("{\"id\":4,\"state\":\"off\",\"type\":\"tape\""),
        "{m}"
    );
    let m = model("[device.4]\nenabled = true\n", &by_name);
    assert!(!m.contains("\"state\":\"off\""), "{m}");
}
