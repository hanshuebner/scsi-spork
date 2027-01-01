//! Conversion between the card modes (docs/requirements/
//! configuration-files.md, SCF-80 to SCF-91) against an in-memory card.

use std::collections::BTreeMap;

use spork_config::discovery::{
    Discovery, EntryInfo, Fs, Hardware, Name, NotFound, Options, Slot, discover,
};
use spork_config::identity::Platform;
use spork_config::image_name::{CreateCommand, DeviceType};
use spork_config::mode_convert::{
    self, CONFIG, CONFIG_NEW, Completion, Failure, Files, Input, IoError, JOURNAL, JOURNAL_NEW,
    Journal, NoteKind, PLAN_CONFIG, Plan, Progress, Rename, Runner, Source, TEXT_BYTES, WORK_BYTES,
    Weight, Work, compatible_name, complete, native_name, plan_into,
};
use spork_config::quirks::{DEFAULT_ON, ORIGINAL_DEFAULTS, Quirk};
use spork_config::settings::CardMode;
use spork_config::toml::Document;
use spork_config::{Board, Settings};

const V2: Board = Board {
    ids: 8,
    max_width: 0,
    cd_audio_default: false,
};
const HW: Hardware = Hardware {
    wide: false,
    ids: 8,
    wifi: false,
};
const PLATFORM: Platform<'static> = Platform {
    apple_disk_product: b"scsi-spork Pico",
    revision: b"0.1",
};

// ---------------------------------------------------------------------
// The card.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Card {
    /// Paths in on-card order; directories end without `/`.
    order: Vec<String>,
    files: BTreeMap<String, Option<Vec<u8>>>,
    /// Two names of the same data, from an interrupted rename.
    links: Vec<(String, String)>,
}

fn parent(p: &str) -> &str {
    match p.rfind('/') {
        Some(0) => "/",
        Some(i) => &p[..i],
        None => "/",
    }
}

impl Card {
    /// `name/` is a directory; files get their name as content.
    fn new(paths: &[&str]) -> Self {
        let mut c = Card::default();
        for p in paths {
            if let Some(d) = p.strip_suffix('/') {
                c.add(d, None);
            } else {
                c.add(p, Some(p.as_bytes().to_vec()));
            }
        }
        c
    }

    fn add(&mut self, path: &str, data: Option<Vec<u8>>) {
        let path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        self.order.push(path.clone());
        self.files.insert(path, data);
    }

    fn find(&self, path: &[u8]) -> Option<String> {
        let p = String::from_utf8_lossy(path);
        self.order
            .iter()
            .find(|q| q.eq_ignore_ascii_case(&p))
            .cloned()
    }

    fn text(&self, path: &str) -> Option<String> {
        self.files
            .get(path)
            .cloned()
            .flatten()
            .map(|d| String::from_utf8(d).unwrap())
    }

    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .order
            .iter()
            .filter(|p| !p.starts_with("/spork"))
            .cloned()
            .collect();
        v.sort();
        v
    }
}

impl Fs for Card {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        let dir = String::from_utf8_lossy(dir).to_string();
        let dir = if dir.len() > 1 {
            dir.trim_end_matches('/').to_string()
        } else {
            dir
        };
        if dir != "/" && !matches!(self.files.get(&dir), Some(None)) {
            return Err(NotFound);
        }
        let entry = self.order.iter().filter(|p| parent(p) == dir).nth(index);
        Ok(entry.map(|p| {
            name.clear();
            name.extend_from_slice(p.rsplit('/').next().unwrap().as_bytes())
                .unwrap();
            let data = &self.files[p];
            EntryInfo {
                is_dir: data.is_none(),
                hidden: false,
                size: data.as_ref().map_or(0, |d| d.len() as u64 + (1 << 20)),
            }
        }))
    }

    fn create_image(&mut self, _: &[u8], _: &[u8], _: &CreateCommand<'_>) -> bool {
        panic!("the plan creates nothing")
    }

    fn clear_rom(&mut self, _: &[u8]) {
        panic!("the plan clears nothing")
    }
}

impl Files for Card {
    fn exists(&mut self, path: &[u8]) -> Result<bool, IoError> {
        Ok(self.find(path).is_some())
    }

    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<(), IoError> {
        let old = self.find(from).ok_or(IoError)?;
        if self.find(to).is_some() {
            return Err(IoError);
        }
        let new = String::from_utf8_lossy(to).to_string();
        // A move into a missing folder makes it first.
        let dir = parent(&new).to_string();
        if dir != "/" && self.find(dir.as_bytes()).is_none() {
            self.add(&dir, None);
        }
        let data = self.files.remove(&old).unwrap();
        // Entries below a renamed directory move with it.
        let prefix = format!("{old}/");
        let moved: Vec<String> = self
            .order
            .iter()
            .filter(|p| p.starts_with(&prefix))
            .cloned()
            .collect();
        for p in moved {
            let q = format!("{new}/{}", &p[prefix.len()..]);
            let d = self.files.remove(&p).unwrap();
            self.files.insert(q.clone(), d);
            let at = self.order.iter().position(|x| *x == p).unwrap();
            self.order[at] = q;
        }
        let at = self.order.iter().position(|x| *x == old).unwrap();
        self.order[at] = new.clone();
        self.files.insert(new, data);
        Ok(())
    }

    fn write(&mut self, path: &[u8], data: &[u8]) -> Result<(), IoError> {
        let p = String::from_utf8_lossy(path).to_string();
        match self.find(path) {
            Some(q) => {
                self.files.insert(q, Some(data.to_vec()));
            }
            None => self.add(&p, Some(data.to_vec())),
        }
        Ok(())
    }

    fn read(&mut self, path: &[u8], buf: &mut [u8]) -> Result<Option<usize>, IoError> {
        let Some(p) = self.find(path) else {
            return Ok(None);
        };
        let d = self.files[&p].clone().unwrap_or_default();
        let n = d.len().min(buf.len());
        buf[..n].copy_from_slice(&d[..n]);
        Ok(Some(n))
    }

    fn remove(&mut self, path: &[u8]) -> Result<(), IoError> {
        if let Some(p) = self.find(path) {
            self.files.remove(&p);
            self.order.retain(|x| *x != p);
        }
        Ok(())
    }

    fn same_file(&mut self, a: &[u8], b: &[u8]) -> Result<bool, IoError> {
        let (Some(a), Some(b)) = (self.find(a), self.find(b)) else {
            return Ok(false);
        };
        Ok(self
            .links
            .iter()
            .any(|(x, y)| (*x == a && *y == b) || (*x == b && *y == a)))
    }

    fn unlink(&mut self, path: &[u8]) -> Result<(), IoError> {
        let p = self.find(path).ok_or(IoError)?;
        self.links.retain(|(x, y)| *x != p && *y != p);
        self.remove(path)
    }
}

/// A card that loses power after `budget` operations: the operation
/// that runs out writes half its data, the later ones do nothing.
struct PowerLoss<'c> {
    card: &'c mut Card,
    budget: usize,
    /// Fail renames of this path, as a card error.
    fail_rename: Option<&'static [u8]>,
}

impl PowerLoss<'_> {
    fn spend(&mut self) -> bool {
        if self.budget == 0 {
            return false;
        }
        self.budget -= 1;
        true
    }
}

impl Fs for PowerLoss<'_> {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        self.card.entry(dir, index, name)
    }

    fn create_image(&mut self, _: &[u8], _: &[u8], _: &CreateCommand<'_>) -> bool {
        panic!("the plan creates nothing")
    }

    fn clear_rom(&mut self, _: &[u8]) {
        panic!("the plan clears nothing")
    }
}

impl Files for PowerLoss<'_> {
    fn exists(&mut self, path: &[u8]) -> Result<bool, IoError> {
        self.card.exists(path)
    }

    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<(), IoError> {
        if self.fail_rename == Some(from) || self.fail_rename == Some(to) {
            return Err(IoError);
        }
        if !self.spend() {
            return Err(IoError);
        }
        if self.budget == 0 {
            // The power goes between the new name and the old one's
            // removal: both name the same data (spork-fs rename_entry).
            let old = self.card.find(from).ok_or(IoError)?;
            let data = self.card.files[&old].clone();
            let new = String::from_utf8_lossy(to).to_string();
            self.card.add(&new, data);
            self.card.links.push((old, new));
            return Err(IoError);
        }
        self.card.rename(from, to)
    }

    fn write(&mut self, path: &[u8], data: &[u8]) -> Result<(), IoError> {
        if !self.spend() {
            return Err(IoError);
        }
        if self.budget == 0 {
            // The power goes while this file is written.
            let _ = self.card.write(path, &data[..data.len() / 2]);
            return Err(IoError);
        }
        self.card.write(path, data)
    }

    fn read(&mut self, path: &[u8], buf: &mut [u8]) -> Result<Option<usize>, IoError> {
        self.card.read(path, buf)
    }

    fn remove(&mut self, path: &[u8]) -> Result<(), IoError> {
        if !self.spend() {
            return Err(IoError);
        }
        self.card.remove(path)
    }

    fn same_file(&mut self, a: &[u8], b: &[u8]) -> Result<bool, IoError> {
        self.card.same_file(a, b)
    }

    fn unlink(&mut self, path: &[u8]) -> Result<(), IoError> {
        if !self.spend() {
            return Err(IoError);
        }
        self.card.unlink(path)
    }
}

// ---------------------------------------------------------------------
// Helpers.

fn settings(text: &str) -> Settings<'static> {
    let buf: &'static mut [u8] = Box::leak(text.as_bytes().to_vec().into_boxed_slice());
    let doc: &'static Document<'static> =
        Box::leak(Box::new(Document::parse(buf, |e| panic!("{e:?}"))));
    Settings::from_toml(doc, V2, |_| {})
}

fn input(target: CardMode) -> Input<'static> {
    Input {
        target,
        board: V2,
        bcf: None,
        hw: HW,
        opts: Options::default(),
        platform: PLATFORM,
        keep_protocol: false,
        keep_names: &[],
    }
}

/// Plans on `fs` in a work area of the plan's sizes: the plan, the
/// journal's length, and the text buffer, which holds the journal.
fn plan_on<F: Fs + Files>(
    fs: &mut F,
    text: &[u8],
    source: Source,
    input: &Input<'_>,
) -> (Box<Plan>, usize, Vec<u8>) {
    let mut p = Box::new(Plan::new(input.target));
    let mut found = Box::new(Discovery::default());
    let mut buf = vec![0u8; TEXT_BYTES];
    buf[..text.len()].copy_from_slice(text);
    let mut w = Work {
        text: &mut buf,
        plan: &mut p,
        found: &mut found,
    };
    let n = plan_into(&mut w, fs, source, input);
    (p, n, buf)
}

/// Writes `text` as the card's `spork.toml` (none for an empty text) and
/// plans in a text buffer of [`TEXT_BYTES`]: the plan and the new
/// configuration the plan left on the card.
fn make_plan(card: &mut Card, text: &str, input: &Input<'_>) -> (Box<Plan>, String) {
    if !text.is_empty() {
        card.write(CONFIG, text.as_bytes()).unwrap();
    }
    let (p, n, buf) = plan_on(card, b"", Source::Card, input);
    assert!(n > 0, "the journal is on the card");
    assert_eq!(
        card.text("/spork-convert.new").unwrap().as_bytes(),
        &buf[..n]
    );
    let new = card.text("/spork-convert.cfg").unwrap();
    assert_eq!(new.len(), p.len);
    (p, new)
}

fn renames(p: &Plan) -> Vec<(String, String)> {
    p.renames()
        .map(|r| {
            (
                String::from_utf8_lossy(r.old).to_string(),
                String::from_utf8_lossy(r.new).to_string(),
            )
        })
        .collect()
}

fn slots(card: &mut Card, text: &str) -> Vec<Option<(String, DeviceType, u32)>> {
    let s = settings(text);
    let d = discover(card, &s, HW, Options::default(), |_| {});
    d.slots[..8]
        .iter()
        .map(|s: &Option<Slot>| {
            s.as_ref().map(|s| {
                let p = String::from_utf8_lossy(&s.path).to_string();
                let p = if p.starts_with('/') {
                    p
                } else {
                    format!("/{p}")
                };
                (p, s.device_type, s.block_size)
            })
        })
        .collect()
}

/// Runs the plan on the card to the end, with a work area of
/// [`WORK_BYTES`] for the journal.
fn run(card: &mut Card, p: &Plan) -> Runner {
    let mut buf = vec![0u8; WORK_BYTES];
    let mut r = Runner::new(p.rename_count());
    for _ in 0..200 {
        if r.finished() {
            break;
        }
        r.step(card, &mut buf);
    }
    r
}

fn str_name(n: Name) -> String {
    String::from_utf8(n.to_vec()).unwrap()
}

// ---------------------------------------------------------------------
// Names.

#[test]
fn scf_83_native_names_follow_the_table() {
    let t = DeviceType::Fixed;
    let cases: [(&str, bool, u8, DeviceType, bool, &str); 11] = [
        ("HD10_512.hda", false, 1, t, false, "scsi1-fixed.hda"),
        ("HD.img", false, 1, t, false, "scsi1-fixed.img"),
        ("HD1-MacOS9_512.img", false, 1, t, false, "MacOS9.img"),
        ("HDfoo.img", false, 2, t, false, "foo.img"),
        ("CD3-a.iso", false, 3, DeviceType::Optical, false, "a.iso"),
        ("cd3-b.bin", false, 3, DeviceType::Optical, false, "b.bin"),
        ("CD3", true, 3, DeviceType::Optical, false, "scsi3-cdrom"),
        ("TP0 - tape 01", true, 0, DeviceType::Tape, false, "tape 01"),
        ("HDA.hda", false, 10, t, true, "scsi10-fixed.hda"),
        ("HD2_1024 system.img", false, 2, t, false, "system.img"),
        ("HD0.hda.vhd", false, 0, t, false, "hda.vhd"),
    ];
    for (old, dir, id, ty, wide, new) in cases {
        assert_eq!(
            str_name(native_name(old.as_bytes(), dir, id, ty, wide)),
            new,
            "{old}"
        );
    }
}

#[test]
fn scf_88_compatible_names_carry_prefix_id_block_size_and_base() {
    let n = |name: &str, dir: bool, id, t, bs, wide| {
        str_name(compatible_name(name.as_bytes(), dir, id, t, bs, wide).unwrap())
    };
    assert_eq!(
        n("MacOS9.img", false, 1, DeviceType::Fixed, 512, false),
        "HD1-MacOS9.img"
    );
    assert_eq!(
        n("scsi1-fixed.hda", false, 1, DeviceType::Fixed, 512, false),
        "HD1.hda"
    );
    assert_eq!(
        n("a.iso", false, 10, DeviceType::Optical, 2048, true),
        "CDA-a.iso"
    );
    assert_eq!(
        n("a.img", false, 2, DeviceType::Fixed, 1024, false),
        "HD2_1024-a.img"
    );
    assert_eq!(
        n("my_disk.img", false, 2, DeviceType::Fixed, 512, false),
        "HD2_512-my_disk.img"
    );
    assert_eq!(
        n("tape 01", true, 0, DeviceType::Tape, 512, false),
        "TP0-tape 01"
    );
    assert!(compatible_name(b"x.img", false, 4, DeviceType::Printer, 512, false).is_none());
    // The whole native base, even where it looks like a prefix (SCF-62).
    assert_eq!(
        n("hda.vhd", false, 0, DeviceType::Fixed, 512, false),
        "HD0-hda.vhd"
    );
    assert_eq!(
        n("HD3_1024.img", false, 1, DeviceType::Fixed, 1024, false),
        "HD1_1024-HD3_1024.img"
    );
}

#[test]
fn scf_99_native_names_survive_a_round_trip() {
    use DeviceType::{Fixed, Optical, Tape};
    let names = [
        "hda.vhd",
        "MacOS9.img",
        "scsi4-fixed.hda",
        "SCSI4-Fixed.hda",
        "my_disk.img",
        "HD3_1024.img",
        "cd1-a.iso",
        "7days.img",
        "a-2.img",
        "disk_512.hda",
        "x.y.z.img",
        "HDA.hda",
        "Hd2 system.img",
    ];
    let devices = [
        (0u8, Fixed, 512u32, false),
        (4, Fixed, 1024, false),
        (6, Tape, 512, false),
        (3, Optical, 2048, false),
        (10, Fixed, 512, true),
        (15, Optical, 512, true),
    ];
    for name in names {
        for (id, t, bs, wide) in devices {
            for dir in [false, true] {
                let c = compatible_name(name.as_bytes(), dir, id, t, bs, wide).unwrap();
                let back = str_name(native_name(&c, dir, id, t, wide));
                let c = str_name(c);
                assert_eq!(
                    back, name,
                    "{name} at ID {id} ({t:?}, {bs}, dir {dir}) via {c}"
                );
            }
        }
    }
}

#[test]
fn scf_99_compatible_names_settle_after_one_round_trip() {
    use DeviceType::{Fixed, Optical, Tape};
    let cases = [
        ("HD0.hda.vhd", 0u8, Fixed, 512u32),
        ("HD40_512.hda", 4, Fixed, 512),
        ("HD1-MacOS9_512.img", 1, Fixed, 512),
        ("HD2_1024 system.img", 2, Fixed, 1024),
        ("CD3-a.iso", 3, Optical, 2048),
        ("TP6", 6, Tape, 512),
        ("HDhda.img", 5, Fixed, 512),
    ];
    for (old, id, t, bs) in cases {
        let dir = !old.contains('.');
        let mut name = old.to_string();
        let mut seen = std::vec::Vec::new();
        for _ in 0..3 {
            let n = str_name(native_name(name.as_bytes(), dir, id, t, false));
            let c = str_name(compatible_name(n.as_bytes(), dir, id, t, bs, false).unwrap());
            seen.push((n, c.clone()));
            name = c;
        }
        assert_eq!(seen[1], seen[0], "{old}: {seen:?}");
        assert_eq!(seen[2], seen[1], "{old}: {seen:?}");
    }
}

// ---------------------------------------------------------------------
// Compatible to native.

const COMPAT: &str = "# my card\n\
[system]\n\
dirs = [\"/\"]\n\
\n\
[defaults]\n\
vendor = \"LAB\"\n\
quirks = [\"-apple-cd-audio\"]\n\
\n\
[device.2]\n\
name-from-image = true\n\
quirks = [\"vms\"]\n\
\n\
[device.5]\n\
image = \"/lists/x.img\"\n";

fn compat_card() -> Card {
    Card::new(&[
        "/spork.toml",
        "/HD10_512.hda",
        "/HD10_512.hda.ori",
        "/HD2-MacOS9_1024.img",
        "/CD3-a.iso",
        "/CD3-b.iso",
        "/CD4-game.bin",
        "/CD4-game.cue",
        "/TP6 - tape 01/",
        "/TP6 - tape 01/file1",
        "/MO7/",
        "/MO7/one.img",
        "/lists/",
        "/lists/x.img",
        "/a.iso",
    ])
}

#[test]
fn scf_82_83_compatible_to_native_renames_and_writes_the_mapping() {
    let mut card = compat_card();
    card.files
        .insert("/spork.toml".into(), Some(COMPAT.as_bytes().to_vec()));
    let before = slots(&mut card, COMPAT);
    let (p, new) = make_plan(&mut card, COMPAT, &input(CardMode::Native));
    assert!(!p.blocked(), "{:?}", p.notes().collect::<Vec<_>>());
    assert_eq!(
        renames(&p),
        [
            ("/HD10_512.hda".into(), "/scsi1-fixed.hda".into()),
            ("/HD10_512.hda.ori".into(), "/scsi1-fixed.hda.ori".into()),
            ("/HD2-MacOS9_1024.img".into(), "/MacOS9.img".into()),
            ("/CD3-a.iso".into(), "/scsi3-cdrom/a.iso".into()),
            ("/CD3-b.iso".into(), "/scsi3-cdrom/b.iso".into()),
            ("/TP6 - tape 01".into(), "/tape 01".into()),
            ("/MO7".into(), "/scsi7-mo".into()),
        ]
    );
    // The cue sheet's image keeps its name; ID 5's list stays.
    assert!(
        p.notes()
            .any(|n| n.kind == NoteKind::NamedByCue && n.id == Some(4))
    );
    assert!(
        p.notes()
            .any(|n| n.kind == NoteKind::Configured && n.id == Some(5))
    );
    // The configuration: explicit devices, [defaults] folded, quirks by
    // name, the identity name-from-image gave, scan and dirs gone.
    assert!(new.starts_with("# my card\n[system]\n"), "{new}");
    assert!(new.contains("card-mode = \"native\""), "{new}");
    assert!(
        !new.contains("[defaults]") && !new.contains("dirs ="),
        "{new}"
    );
    assert!(new.contains("[device.1]\nimage = \"/scsi1-fixed.hda\"\ntype = \"fixed\"\nblock-size = 512\nvendor = \"LAB\"\nquirks = [\"-apple-cd-audio\"]\n"), "{new}");
    assert!(new.contains("image-dir = \"/scsi3-cdrom\""), "{new}");
    assert!(
        new.contains("vendor = \"HD2-MacO\"\nproduct = \"S9_1024\""),
        "{new}"
    );
    assert!(
        new.contains("quirks = [\"-apple-cd-audio\", \"vms\"]"),
        "{new}"
    );
    assert!(new.contains("image-dir = \"/scsi7-mo\""), "{new}");
    assert!(!new.contains("name-from-image"), "{new}");
    // Native mode has the quirks on by default too (QRK-1b): not named.
    assert_eq!(
        p.quirks[0],
        settings(COMPAT).system.quirk_set.minus(DEFAULT_ON)
    );
    assert!(!new.contains("wdtr-keeps-sync"), "{new}");

    // Run it; native discovery then gives every ID its device (SCF-82).
    let r = run(&mut card, &p);
    assert_eq!(r.step, mode_convert::Step::Done);
    assert_eq!(card.text("/spork.toml").as_deref(), Some(new.as_str()));
    assert!(card.find(JOURNAL).is_none() && card.find(CONFIG_NEW).is_none());
    let after = slots(&mut card, &new);
    for id in 0..8 {
        let b = before[id]
            .clone()
            .map(|(path, t, bs)| (p.renamed(path.as_bytes()), t, bs));
        let a = after[id].clone().map(|(path, t, bs)| {
            (
                spork_config::discovery::Path::from_slice(path.as_bytes()).unwrap(),
                t,
                bs,
            )
        });
        assert_eq!(a, b, "ID {id}");
    }
}

/// Every ID keeps its effective settings (SCF-82).
#[test]
fn scf_82_every_id_keeps_its_effective_settings() {
    let mut card = compat_card();
    let old = settings(COMPAT);
    let (p, new) = make_plan(&mut card, COMPAT, &input(CardMode::Native));
    let n = settings(Box::leak(new.clone().into_boxed_str()));
    assert_eq!(n.system.card_mode, CardMode::Native);
    assert_eq!(n.system.quirk_set, old.system.quirk_set);
    assert_eq!(
        n.system.enable_unit_attention,
        old.system.enable_unit_attention
    );
    for id in [1usize, 2, 3, 6, 7] {
        let (o, d) = (&old.devices[id], &n.devices[id]);
        assert_eq!(d.quirks, o.quirks, "ID {id}");
        assert!(d.vendor.resolve(DeviceType::Fixed).is_some(), "ID {id}");
        assert_eq!(d.max_sync_speed, o.max_sync_speed, "ID {id}");
        assert_eq!(d.prefetch_bytes, o.prefetch_bytes, "ID {id}");
        let after = p.after(id).unwrap();
        assert_eq!(d.device_type, after.device_type, "ID {id}");
        assert_eq!(d.block_size, Some(after.block_size), "ID {id}");
    }
    assert_eq!(n.devices[2].vendor.device, Some(&b"HD2-MacO"[..]));
    assert_eq!(n.devices[2].product.device, Some(&b"S9_1024"[..]));
}

#[test]
fn scf_84_collisions_get_a_number_and_long_names_conflict() {
    let mut card = Card::new(&["/HD1-x.img", "/x.IMG", "/HD2-x.img"]);
    let (p, _) = make_plan(&mut card, "", &input(CardMode::Native));
    assert_eq!(
        renames(&p),
        [
            ("/HD1-x.img".into(), "/x-2.img".into()),
            ("/HD2-x.img".into(), "/x-3.img".into()),
        ]
    );
    let y = "y".repeat(119);
    let (long, taken) = (format!("/HD1-{y}.img"), format!("/{y}.img"));
    let mut card = Card::new(&[long.as_str(), taken.as_str()]);
    let (p, _) = make_plan(&mut card, "", &input(CardMode::Native));
    assert!(p.blocked());
    assert!(p.notes().any(|n| n.kind == NoteKind::NameTooLong));
}

#[test]
fn scf_83_skipped_images_keep_their_names() {
    let mut card = Card::new(&["/HD1.img", "/CD1-other.iso"]);
    let (p, _) = make_plan(&mut card, "", &input(CardMode::Native));
    assert_eq!(
        renames(&p),
        [("/HD1.img".into(), "/scsi1-fixed.img".into())]
    );
    assert!(
        p.notes()
            .any(|n| n.kind == NoteKind::Skipped && n.path == b"/CD1-other.iso")
    );
}

/// A prefix cycle and an image list become an image directory: the files
/// move into a folder per ID, numbered where the name order differs from
/// theirs; cue sheets keep a list (SCF-82, SCF-83, SCF-85, CFG-091).
#[test]
fn scf_82_cycles_and_lists_become_image_directories() {
    // A cycle, starting with the image open now, under its native names.
    let mut card = Card::new(&["/HD1.img", "/HD1-other.img"]);
    let (p, new) = make_plan(&mut card, "", &input(CardMode::Native));
    assert_eq!(
        renames(&p),
        [
            ("/HD1.img".into(), "/scsi1-fixed/1-scsi1-fixed.img".into()),
            ("/HD1-other.img".into(), "/scsi1-fixed/2-other.img".into()),
        ]
    );
    assert!(
        new.contains("[device.1]\nimage-dir = \"/scsi1-fixed\"\n"),
        "{new}"
    );

    // A list keeps its names when they sort in its order; the folder name
    // takes the next free number.
    let text = "[device.2]\ntype = \"cdrom\"\nimages = [\"/disc 2.iso\", \"/games/disc 10.iso\"]\n";
    let mut card = Card::new(&[
        "/scsi2-cdrom/",
        "/disc 2.iso",
        "/games/",
        "/games/disc 10.iso",
    ]);
    let before = slots(&mut card, text);
    let (p, new) = make_plan(&mut card, text, &input(CardMode::Native));
    assert!(!p.blocked(), "{:?}", p.notes().collect::<Vec<_>>());
    assert_eq!(
        renames(&p),
        [
            ("/disc 2.iso".into(), "/scsi2-cdrom-2/disc 2.iso".into()),
            (
                "/games/disc 10.iso".into(),
                "/scsi2-cdrom-2/disc 10.iso".into()
            ),
        ]
    );
    assert!(new.contains("image-dir = \"/scsi2-cdrom-2\""), "{new}");
    assert!(!new.contains("images ="), "{new}");
    // The run makes the folder; native discovery opens the first image.
    let r = run(&mut card, &p);
    assert_eq!(r.step, mode_convert::Step::Done);
    let after = slots(&mut card, &new);
    assert_eq!(
        after[2].as_ref().map(|s| s.0.as_str()),
        Some("/scsi2-cdrom-2/disc 2.iso")
    );
    assert_eq!(
        after[2].as_ref().map(|s| s.1),
        before[2].as_ref().map(|s| s.1)
    );

    // Out of name order: numbered. A cue sheet keeps the list.
    let text = "[device.3]\ntype = \"cdrom\"\nimages = [\"/b.iso\", \"/a.iso\"]\n\n\
                [device.4]\ntype = \"cdrom\"\nimages = [\"/x.cue\", \"/y.iso\"]\n";
    let mut card = Card::new(&["/b.iso", "/a.iso", "/x.cue", "/x.bin", "/y.iso"]);
    let (p, new) = make_plan(&mut card, text, &input(CardMode::Native));
    assert_eq!(
        renames(&p),
        [
            ("/b.iso".into(), "/scsi3-cdrom/1-b.iso".into()),
            ("/a.iso".into(), "/scsi3-cdrom/2-a.iso".into()),
        ]
    );
    assert!(
        p.notes()
            .any(|n| n.kind == NoteKind::Configured && n.id == Some(4))
    );
    assert!(
        new.contains("[device.4]") && new.contains("images = "),
        "{new}"
    );
}

// ---------------------------------------------------------------------
// Native to compatible.

const NATIVE: &str = "[system]\n\
card-mode = \"native\"\n\
\n\
[device.1]\n\
type = \"fixed\"\n\
image = \"MacOS9.img\"\n\
vendor = \"X\"\n\
\n\
[device.2]\n\
type = \"cdrom\"\n\
images = [\"a.iso\", \"b.iso\"]\n\
\n\
[device.3]\n\
type = \"fixed\"\n\
image = \"HD2.img\"\n\
\n\
[device.4]\n\
type = \"cdrom\"\n\
image-dir = \"/discs\"\n\
\n\
[device.5]\n\
image = \"scsi5-fixed.hda\"\n\
type = \"fixed\"\n\
block-size = 1024\n";

fn native_card() -> Card {
    Card::new(&[
        "/MacOS9.img",
        "/a.iso",
        "/b.iso",
        "/HD2.img",
        "/discs/",
        "/discs/x.iso",
        "/scsi5-fixed.hda",
        "/HD6.img",
        "/reboot.img",
    ])
}

#[test]
fn scf_88_native_to_compatible_renames_hides_and_keeps() {
    let mut card = native_card();
    let (p, new) = make_plan(&mut card, NATIVE, &input(CardMode::Compatible));
    assert!(!p.blocked(), "{:?}", p.notes().collect::<Vec<_>>());
    assert_eq!(
        renames(&p),
        [
            ("/MacOS9.img".into(), "/HD1-MacOS9.img".into()),
            ("/HD2.img".into(), "/HD3-HD2.img".into()),
            ("/discs".into(), "/CD4".into()),
            ("/scsi5-fixed.hda".into(), "/HD5_1024.hda".into()),
            ("/reboot.img".into(), "/_reboot.img".into()),
            ("/HD6.img".into(), "/_HD6.img".into()),
        ]
    );
    assert!(!new.contains("[device.3]"), "{new}");
    assert!(new.contains("[device.1]\nvendor = \"X\"\n"), "{new}");
    assert!(
        new.contains("[device.2]\ntype = \"cdrom\"\nimages = [\"a.iso\", \"b.iso\"]"),
        "{new}"
    );
    assert!(
        !new.contains("image-dir") && !new.contains("scsi5"),
        "{new}"
    );
    assert!(new.contains("card-mode = \"compatible\""), "{new}");
    let kept: Vec<_> = p
        .notes()
        .filter(|n| n.kind == NoteKind::KeptInConfig)
        .filter_map(|n| n.id)
        .collect();
    assert_eq!(kept, [2]);
    let hidden: Vec<_> = p
        .notes()
        .filter(|n| n.kind == NoteKind::Hidden)
        .map(|n| String::from_utf8_lossy(n.path).to_string())
        .collect();
    assert_eq!(hidden, ["/reboot.img", "/HD6.img"]);
    // The quirks of original-defaults come into effect.
    for (id, q) in p.quirks.iter().enumerate().take(6).skip(1) {
        assert!(q.intersects(ORIGINAL_DEFAULTS), "ID {id}");
    }

    // After the run, compatible discovery reproduces the mapping.
    let r = run(&mut card, &p);
    assert_eq!(r.step, mode_convert::Step::Done);
    let got = slots(&mut card, &new);
    assert_eq!(got[1].as_ref().unwrap().0, "/HD1-MacOS9.img");
    assert_eq!(got[2].as_ref().unwrap().0, "/a.iso");
    assert_eq!(got[3].as_ref().unwrap().0, "/HD3-HD2.img");
    assert_eq!(got[4].as_ref().unwrap().0, "/CD4/x.iso");
    assert_eq!(
        got[5].as_ref().unwrap(),
        &("/HD5_1024.hda".into(), DeviceType::Fixed, 1024)
    );
    assert!(got[6].is_none() && got[0].is_none());
}

#[test]
fn scf_88_keep_switches_keep_names_and_protocol() {
    let mut card = native_card();
    let mut i = input(CardMode::Compatible);
    i.keep_names = &[b"/HD6.img"];
    i.keep_protocol = true;
    let (p, new) = make_plan(&mut card, NATIVE, &i);
    assert!(!renames(&p).iter().any(|r| r.0 == "/HD6.img"));
    assert!(
        p.notes()
            .any(|n| n.kind == NoteKind::KeptName && n.id == Some(6))
    );
    // The quirks are written as removals; nothing comes into effect.
    assert!(new.contains("quirks = [\"-"), "{new}");
    let s = settings(Box::leak(new.into_boxed_str()));
    assert_eq!(s.devices[1].quirks, DEFAULT_ON);
}

#[test]
fn scf_82_scf_88_qrk_1b_a_removed_default_quirk_stays_removed() {
    // Compatible to native: the removal is written, and native mode
    // reads it.
    let text = "[system]\nquirks = [\"-wdtr-keeps-sync\"]\n";
    assert!(
        !settings(text)
            .system
            .quirk_set
            .contains(Quirk::WdtrKeepsSync)
    );
    let mut card = Card::new(&["/spork.toml", "/HD10_512.hda"]);
    card.files
        .insert("/spork.toml".into(), Some(text.as_bytes().to_vec()));
    let (p, new) = make_plan(&mut card, text, &input(CardMode::Native));
    assert!(!p.blocked(), "{:?}", p.notes().collect::<Vec<_>>());
    assert!(new.contains("\"-wdtr-keeps-sync\""), "{new}");
    assert!(!p.quirks[0].contains(Quirk::WdtrKeepsSync));
    let s = settings(Box::leak(new.into_boxed_str()));
    assert_eq!(s.system.card_mode, CardMode::Native);
    assert!(!s.system.quirk_set.contains(Quirk::WdtrKeepsSync));
    assert!(!s.devices[1].quirks.contains(Quirk::WdtrKeepsSync));

    // Native to compatible, keeping the protocol: the removal stays, and
    // the quirk never comes into effect.
    let text = "[system]\ncard-mode = \"native\"\nquirks = [\"-wdtr-keeps-sync\"]\n\
                [device.1]\ntype = \"fixed\"\nimage = \"a.img\"\n";
    let mut card = Card::new(&["/a.img"]);
    let mut i = input(CardMode::Compatible);
    i.keep_protocol = true;
    let (p, new) = make_plan(&mut card, text, &i);
    assert!(!p.blocked(), "{:?}", p.notes().collect::<Vec<_>>());
    assert!(p.quirks.iter().all(|q| !q.contains(Quirk::WdtrKeepsSync)));
    assert!(new.contains("\"-wdtr-keeps-sync\""), "{new}");
    let s = settings(Box::leak(new.into_boxed_str()));
    assert_eq!(s.system.card_mode, CardMode::Compatible);
    assert!(!s.devices[1].quirks.contains(Quirk::WdtrKeepsSync));
}

#[test]
fn scf_88_a_mapping_discovery_cannot_reproduce_is_a_conflict() {
    // A kept HD1.img comes first on the card and takes ID 1 from the
    // renamed image.
    let mut card = Card::new(&["/HD1.img", "/a.img"]);
    let text =
        "[system]\ncard-mode = \"native\"\n[device.1]\ntype = \"fixed\"\nimage = \"a.img\"\n";
    let mut i = input(CardMode::Compatible);
    i.keep_names = &[b"/HD1.img"];
    let (p, _) = make_plan(&mut card, text, &i);
    assert_eq!(renames(&p), [("/a.img".into(), "/HD1-a.img".into())]);
    assert!(p.blocked(), "{:?}", p.notes().collect::<Vec<_>>());
    assert!(
        p.notes()
            .any(|n| n.kind == NoteKind::NotReproduced && n.id == Some(1))
    );
    // Without the switch it gets a leading `_`.
    let (p, _) = make_plan(&mut card, text, &input(CardMode::Compatible));
    assert!(!p.blocked(), "{:?}", p.notes().collect::<Vec<_>>());
    assert_eq!(renames(&p)[1], ("/HD1.img".into(), "/_HD1.img".into()));
}

#[test]
fn scf_82_an_image_switch_and_its_block_size_go_to_native_mode() {
    let mut card = Card::new(&["/HD0_256.hda", "/HD1_256.hda"]);
    let text = "[device.0]\nimage = \"HD0_256.hda\"\nswitch-image = \"HD1_256.hda\"\nswitch-on-reset = true\n";
    let (p, new) = make_plan(&mut card, text, &input(CardMode::Native));
    assert!(!p.blocked(), "{:?}", p.notes().collect::<Vec<_>>());
    assert_eq!(renames(&p), []);
    let s = settings(&new);
    assert_eq!(
        s.switch_pair(0),
        Some([&b"HD0_256.hda"[..], &b"HD1_256.hda"[..]])
    );
    assert!(s.devices[0].switch_on_reset);
    assert_eq!(s.devices[0].block_size, Some(256));
    assert_eq!(s.devices[0].device_type, Some(DeviceType::Fixed));
    assert!(s.devices[1].images[0].is_none());
}

#[test]
fn scf_88_compatible_mode_keeps_the_image_of_the_open_switch() {
    let text = "[system]\ncard-mode = \"native\"\n\n[device.0]\ntype = \"fixed\"\nimage = \"cpm.img\"\nswitch-image = \"HD1.img\"\nswitch-on-reset = true\nblock-size = 256\n";
    for closed in [false, true] {
        let mut card = Card::new(&["/cpm.img", "/HD1.img"]);
        let mut i = input(CardMode::Compatible);
        i.opts.switch_closed = closed;
        let (p, new) = make_plan(&mut card, text, &i);
        assert!(!p.blocked(), "{:?}", p.notes().collect::<Vec<_>>());
        assert_eq!(
            renames(&p),
            [
                ("/cpm.img".into(), "/HD0_256-cpm.img".into()),
                ("/HD1.img".into(), "/_HD1.img".into()),
            ]
        );
        assert!(!new.contains("switch-"), "{new}");
        let n = p
            .notes()
            .find(|n| n.kind == NoteKind::SwitchDropped)
            .expect("a warning");
        assert_eq!(
            (n.weight, n.id, n.path),
            (Weight::Warning, Some(0), &b"/HD1.img"[..])
        );
    }
}

#[test]
fn scf_80_88_round_trip_keeps_the_mapping() {
    let mut card = compat_card();
    let before = slots(&mut card, COMPAT);
    let (p, native) = make_plan(&mut card, COMPAT, &input(CardMode::Native));
    run(&mut card, &p);
    let native: &'static str = Box::leak(native.into_boxed_str());
    let (q, compat) = make_plan(&mut card, native, &input(CardMode::Compatible));
    assert!(!q.blocked(), "{:?}", q.notes().collect::<Vec<_>>());
    run(&mut card, &q);
    let after = slots(&mut card, &compat);
    for id in 0..8 {
        assert_eq!(
            after[id].as_ref().map(|s| (s.1, s.2)),
            before[id].as_ref().map(|s| (s.1, s.2)),
            "ID {id}"
        );
    }
    assert_eq!(after[1].as_ref().unwrap().0, "/HD1.hda");
}

// ---------------------------------------------------------------------
// The journal and the run.

#[test]
fn scf_85_journal_round_trip() {
    let renames = [
        Rename {
            old: b"/HD1.img",
            new: b"/scsi1-fixed.img",
        },
        Rename {
            old: b"/a b.img",
            new: b"/c.img",
        },
    ];
    let mut text = String::new();
    mode_convert::write_journal(
        &mut text,
        CardMode::Native,
        Some(spork_config::board_flash::crc32(b"old")),
        spork_config::board_flash::crc32(b"new"),
        &renames,
    )
    .unwrap();
    let j = Journal::new(text.as_bytes()).unwrap();
    assert_eq!(j.mode(), Some(CardMode::Native));
    assert_eq!(j.old_crc(), Some(spork_config::board_flash::crc32(b"old")));
    assert_eq!(j.new_crc(), Some(spork_config::board_flash::crc32(b"new")));
    assert_eq!(j.count(), 2);
    assert_eq!(j.rename(1), Some(renames[1]));
    let mut buf = text.as_bytes().to_vec();
    Document::parse(&mut buf, |e| panic!("{e:?}"));
    assert_eq!(buf, text.as_bytes());
}

/// The plan's journal holds the plan as shown (SCF-81, SCF-85): read
/// back, it gives the renames, devices, notes and quirks of the plan.
#[test]
fn scf_81_85_the_journal_holds_the_plan_as_shown() {
    let (card, p, new) = sample_run();
    let text = card.text("/spork-convert.new").unwrap();
    let mut buf = text.as_bytes().to_vec();
    Document::parse(&mut buf, |e| panic!("{e:?}"));
    assert_eq!(buf, text.as_bytes(), "the journal is canonical");
    let j = Journal::new(text.as_bytes()).unwrap();
    assert_eq!(j.mode(), Some(CardMode::Native));
    assert_eq!(j.fingerprint(), Some(p.fingerprint));
    assert_eq!(p.fingerprint, p.fingerprint_of(new.as_bytes()));
    assert_eq!(
        j.new_crc(),
        Some(spork_config::board_flash::crc32(new.as_bytes()))
    );
    assert_eq!(
        j.old_crc(),
        Some(spork_config::board_flash::crc32(COMPAT.as_bytes()))
    );
    assert!(!j.blocked());
    assert!(j.renames().eq(p.renames()));
    assert!(j.notes().eq(p.notes()));
    for (id, b, a) in j.devices() {
        let id = usize::from(id);
        assert_eq!(b, p.before(id), "ID {id}");
        assert_eq!(a, p.after(id), "ID {id}");
    }
    assert_eq!(
        j.devices().count(),
        (0..16)
            .filter(|&i| p.before(i).is_some() || p.after(i).is_some())
            .count()
    );
    assert_eq!(j.quirks().collect::<Vec<_>>(), [(0, p.quirks[0])]);
}

fn sample_run() -> (Card, Box<Plan>, String) {
    let mut card = compat_card();
    let (p, new) = make_plan(&mut card, COMPAT, &input(CardMode::Native));
    (card, p, new)
}

fn old_state(card: &Card) -> bool {
    card.text("/spork.toml").as_deref() == Some(COMPAT) && card.find(b"/HD10_512.hda").is_some()
}

fn new_state(card: &Card, p: &Plan, new: &str) -> bool {
    card.text("/spork.toml").as_deref() == Some(new)
        && p.renames()
            .all(|r| card.find(r.new).is_some() && card.find(r.old).is_none())
}

/// No file of the conversion is left on the card.
fn clean(card: &Card) -> bool {
    [JOURNAL, JOURNAL_NEW, CONFIG_NEW, PLAN_CONFIG]
        .iter()
        .all(|f| card.find(f).is_none())
}

/// The card before the run: its configuration and every rename's old
/// name.
fn before_run(card: &Card, p: &Plan, old: &str) -> bool {
    card.text("/spork.toml").as_deref() == Some(old)
        && p.renames()
            .all(|r| card.find(r.old).is_some() && card.find(r.new).is_none())
}

/// Runs the plan on `start` with a power loss after each number of file
/// operations, then the completion of the next start-up (SCF-85,
/// SCF-86): the card is as before or as after, with no file of the
/// conversion left. The number of operations of the whole run.
fn power_loss_at_every_step(start: &Card, p: &Plan, old: &str, new: &str) -> usize {
    let mut ops = 0;
    loop {
        let mut card = start.clone();
        let mut lost = false;
        {
            let mut fs = PowerLoss {
                card: &mut card,
                budget: ops,
                fail_rename: None,
            };
            let mut buf = vec![0u8; WORK_BYTES];
            let mut r = Runner::new(p.rename_count());
            while !r.finished() {
                if fs.budget == 0 {
                    lost = true;
                    break;
                }
                r.step(&mut fs, &mut buf);
            }
        }
        // The next start-up completes the journal (SCF-86).
        let mut buf = vec![0u8; WORK_BYTES];
        let c = complete(&mut card, &mut buf);
        assert!(clean(&card), "{ops}: {c:?} {:?}", card.order);
        assert!(
            before_run(&card, p, old) || new_state(&card, p, new),
            "{ops}: {c:?} {:?}",
            card.names()
        );
        match c {
            Completion::Completed { mode, done, total } => {
                assert_eq!(mode, p.target);
                assert_eq!(usize::from(total), p.rename_count());
                assert!(done <= total);
                assert!(new_state(&card, p, new));
            }
            Completion::None => {}
            Completion::RolledBack { .. } | Completion::Discarded => {
                assert!(before_run(&card, p, old), "{ops}: {c:?}");
            }
            Completion::Failed { .. } => panic!("{ops}: {c:?}"),
        }
        if !lost {
            assert!(new_state(&card, p, new));
            return ops;
        }
        ops += 1;
    }
}

#[test]
fn scf_85_86_power_loss_at_every_step_completes_or_rolls_back() {
    let (start, p, new) = sample_run();
    let ops = power_loss_at_every_step(&start, &p, COMPAT, &new);
    assert!(ops >= p.rename_count() + 5);
    assert!(old_state(&start));
}

/// The same to compatible mode, with renames that hide files (SCF-88).
#[test]
fn scf_85_86_88_power_loss_to_compatible_mode() {
    let mut start = native_card();
    let (p, new) = make_plan(&mut start, NATIVE, &input(CardMode::Compatible));
    assert!(!p.blocked());
    assert!(p.notes().any(|n| n.kind == NoteKind::Hidden));
    let ops = power_loss_at_every_step(&start, &p, NATIVE, &new);
    assert!(ops >= p.rename_count() + 5);
}

/// A power loss while the plan writes its files leaves the card as it
/// was; the next start-up removes the plan's files (SCF-81, SCF-86).
#[test]
fn scf_81_86_power_loss_while_planning_changes_nothing() {
    for target in [CardMode::Native, CardMode::Compatible] {
        let (text, base) = match target {
            CardMode::Native => (COMPAT, compat_card()),
            CardMode::Compatible => (NATIVE, native_card()),
        };
        let mut start = base;
        start.write(CONFIG, text.as_bytes()).unwrap();
        let names = start.names();
        let mut ops = 0;
        loop {
            let mut card = start.clone();
            let lost = {
                let mut fs = PowerLoss {
                    card: &mut card,
                    budget: ops,
                    fail_rename: None,
                };
                plan_on(&mut fs, b"", Source::Card, &input(target));
                fs.budget == 0
            };
            let mut buf = vec![0u8; WORK_BYTES];
            let c = complete(&mut card, &mut buf);
            assert!(
                matches!(c, Completion::Discarded | Completion::None),
                "{ops}: {c:?}"
            );
            assert!(clean(&card), "{ops}: {:?}", card.order);
            assert_eq!(card.names(), names, "{ops}");
            assert_eq!(card.text("/spork.toml").as_deref(), Some(text), "{ops}");
            if !lost {
                break;
            }
            ops += 1;
        }
        // Planning writes the configuration in passes.
        assert!(ops >= 2, "{target:?}: {ops}");
    }
}

#[test]
fn scf_87_a_failed_rename_is_undone() {
    let (mut card, p, _) = sample_run();
    // The third rename finds both names.
    card.add("/MacOS9.img", Some(vec![1]));
    let r = run(&mut card, &p);
    assert_eq!(r.step, mode_convert::Step::Undone);
    assert_eq!(r.failure, Some((2, Failure::BothExist)));
    assert!(old_state(&card), "{:?}", card.names());
    assert!(card.find(b"/HD2-MacOS9_1024.img").is_some());
    assert!(clean(&card), "{:?}", card.order);
}

#[test]
fn scf_87_a_failed_undo_keeps_the_journal_and_completes_later() {
    let (start, p, new) = sample_run();
    let mut card = start.clone();
    {
        // The fourth rename fails, and so does undoing the first.
        let mut fs = PowerLoss {
            card: &mut card,
            budget: usize::MAX,
            fail_rename: Some(b"/CD3-a.iso"),
        };
        let mut buf = vec![0u8; WORK_BYTES];
        let mut r = Runner::new(p.rename_count());
        let mut failed = None;
        while !r.finished() {
            if let Progress::Failed(i, why) = r.step(&mut fs, &mut buf) {
                failed = Some((i, why));
                fs.fail_rename = Some(b"/scsi1-fixed.hda");
            }
        }
        assert_eq!(failed, Some((3, Failure::Io)));
        assert_eq!(r.step, mode_convert::Step::Stuck);
    }
    assert!(card.find(JOURNAL).is_some());
    // "Try again" runs the completion (WEB-146).
    let mut buf = vec![0u8; WORK_BYTES];
    let c = complete(&mut card, &mut buf);
    assert!(matches!(c, Completion::Completed { .. }), "{c:?}");
    assert!(new_state(&card, &p, &new), "{:?}", card.names());
    assert!(clean(&card), "{:?}", card.order);
}

/// The run names each rename it does from the journal it read.
#[test]
fn scf_85_each_rename_is_read_from_the_journal_on_the_card() {
    let (mut card, p, _) = sample_run();
    let mut buf = vec![0u8; WORK_BYTES];
    let mut r = Runner::new(p.rename_count());
    let mut seen = Vec::new();
    while !r.finished() {
        if let Progress::Renamed(i) = r.step(&mut card, &mut buf) {
            let n = r.names(&buf).unwrap();
            seen.push((i, n.old.to_vec(), n.new.to_vec()));
        }
    }
    let want: Vec<_> = p
        .renames()
        .enumerate()
        .map(|(i, r)| (i as u16, r.old.to_vec(), r.new.to_vec()))
        .collect();
    assert_eq!(seen, want);
}

#[test]
fn scf_86_a_plan_that_did_not_run_is_discarded() {
    let mut card = Card::new(&[
        "/spork-convert.new",
        "/spork-convert.cfg",
        "/spork.new",
        "/spork.toml",
    ]);
    let mut buf = vec![0u8; 4096];
    assert_eq!(complete(&mut card, &mut buf), Completion::Discarded);
    assert!(card.find(JOURNAL_NEW).is_none() && card.find(PLAN_CONFIG).is_none());
    // `spork.new` follows the rule of WEB-130.
    assert!(card.find(CONFIG).is_some() && card.find(CONFIG_NEW).is_some());
    assert_eq!(complete(&mut card, &mut buf), Completion::None);
}

#[test]
fn scf_85_weights_of_notes() {
    let mut card = Card::new(&["/HD1.img", "/HD1-b.img"]);
    let (p, new) = make_plan(&mut card, "", &input(CardMode::Native));
    assert!(p.notes().all(|n| n.weight == Weight::Warning));
    assert_eq!(p.fingerprint, p.fingerprint_of(new.as_bytes()));
    // The same card plans to the same fingerprint (SCF-81).
    let (q, _) = make_plan(&mut card, "", &input(CardMode::Native));
    assert_eq!(p.fingerprint, q.fingerprint);
}

// ---------------------------------------------------------------------
// The budget (SCF-91).

#[test]
fn scf_91_the_plan_and_the_text_fit_the_work_area() {
    let plan = core::mem::size_of::<Plan>() + core::mem::align_of::<Plan>();
    let found = core::mem::size_of::<Discovery>() + core::mem::align_of::<Discovery>();
    assert!(plan + found <= WORK_BYTES - TEXT_BYTES, "{plan} {found}");
    const { assert!(mode_convert::JOURNAL_BYTES < WORK_BYTES - TEXT_BYTES) };
}

/// A converted `bluescsi.ini` is planned from the text buffer and passes
/// through the plan's configuration file (SCF-80, SCF-91).
#[test]
fn scf_80_91_a_converted_ini_plans_from_the_text_buffer() {
    let mut card = Card::new(&["/HD1.img", "/bluescsi.ini"]);
    let text = b"# converted\n[system]\n";
    let (p, n, _) = plan_on(
        &mut card,
        text,
        Source::Text(text.len()),
        &input(CardMode::Native),
    );
    assert!(n > 0);
    assert_eq!(p.old_crc, None);
    let new = card.text("/spork-convert.cfg").unwrap();
    assert!(new.starts_with("# converted\n[system]\n"), "{new}");
    assert!(new.contains("card-mode = \"native\""), "{new}");
    assert!(new.contains("image = \"/scsi1-fixed.img\""), "{new}");
    assert!(card.find(CONFIG).is_none());
    let j = Journal::new(card.text("/spork-convert.new").unwrap().as_bytes())
        .unwrap()
        .old_crc();
    assert_eq!(j, None);
}

/// More renames than the plan holds are a conflict (SCF-91).
#[test]
fn scf_91_more_renames_than_the_plan_holds_conflict() {
    // Eight prefix cycles of nine images: 72 renames.
    let paths: Vec<String> = (0..8)
        .flat_map(|id| (0..9).map(move |k| format!("/HD{id}-image{k}.img")))
        .collect();
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let mut card = Card::new(&refs);
    let (p, _) = make_plan(&mut card, "", &input(CardMode::Native));
    assert!(p.blocked());
    assert!(p.notes().any(|n| n.kind == NoteKind::TooManyRenames));
    assert_eq!(p.rename_count(), mode_convert::MAX_RENAMES);
}

// ---------------------------------------------------------------------
// The plan in pages (WEB-145).

/// The four arrays of a page of the plan, their items as text, and its
/// `next`.
fn page_parts(page: &str) -> ([String; 4], Option<usize>) {
    let marks = [
        "\"renames\":[",
        "],\"devices\":[",
        "],\"notes\":[",
        "],\"quirks\":[",
        "],\"next\":",
    ];
    let at: Vec<usize> = marks.iter().map(|m| page.find(m).unwrap()).collect();
    let parts = core::array::from_fn(|i| page[at[i] + marks[i].len()..at[i + 1]].to_string());
    let next = page[at[4] + marks[4].len()..].split(',').next().unwrap();
    (parts, next.parse().ok())
}

/// Pages of any size give the whole plan once, in order.
#[test]
fn web_145_the_plan_pages_through_the_journal() {
    let (card, _, _) = sample_run();
    let text = card.text("/spork-convert.new").unwrap();
    let j = Journal::new(text.as_bytes()).unwrap();
    let mut whole = vec![0u8; 64 * 1024];
    let n = spork_config::card_files::plan_page(&mut whole, &j, 0, true).unwrap();
    let whole = String::from_utf8(whole[..n].to_vec()).unwrap();
    assert!(whole.ends_with(",\"next\":null,\"ini\":true}"), "{whole}");
    assert!(
        whole.contains(&format!("\"total\":{}", j.count())),
        "{whole}"
    );
    let (all, next) = page_parts(&whole);
    assert_eq!(next, None);
    for size in [700usize, 1000, 1500] {
        let mut merged: [Vec<String>; 4] = Default::default();
        let mut from = 0;
        let mut pages = 0;
        loop {
            let mut buf = vec![0u8; size];
            let n = spork_config::card_files::plan_page(&mut buf, &j, from, true)
                .unwrap_or_else(|| panic!("{size} from {from}"));
            let page = String::from_utf8(buf[..n].to_vec()).unwrap();
            let (parts, next) = page_parts(&page);
            assert!(parts.iter().any(|p| !p.is_empty()), "{page}");
            for (m, p) in merged.iter_mut().zip(parts) {
                if !p.is_empty() {
                    m.push(p);
                }
            }
            pages += 1;
            match next {
                Some(next) => from = next,
                None => break,
            }
        }
        assert!(pages > 1, "{size}");
        for (m, a) in merged.iter().zip(&all) {
            assert_eq!(&m.join(","), a, "{size}");
        }
    }
}
