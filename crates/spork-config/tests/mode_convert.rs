//! Conversion between the card modes (docs/requirements/
//! configuration-files.md, SCF-80 to SCF-89) against an in-memory card.

use std::collections::BTreeMap;

use spork_config::discovery::{EntryInfo, Fs, Hardware, Name, NotFound, Options, Slot, discover};
use spork_config::identity::Platform;
use spork_config::image_name::{CreateCommand, DeviceType};
use spork_config::mode_convert::{
    self, CONFIG, CONFIG_NEW, Completion, Failure, Files, Input, IoError, JOURNAL, JOURNAL_NEW,
    Journal, NoteKind, Plan, Progress, Rename, Runner, Weight, compatible_name, complete,
    native_name, plan,
};
use spork_config::quirks::{ORIGINAL_DEFAULTS, QuirkSet};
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
        hw: HW,
        opts: Options::default(),
        platform: PLATFORM,
        keep_protocol: false,
        keep_names: &[],
    }
}

fn make_plan(card: &mut Card, text: &str, input: &Input<'_>) -> (Plan, String) {
    let s = settings(text);
    let mut out = vec![0u8; 16 * 1024];
    let mut scratch = vec![0u8; 16 * 1024];
    let p = plan(card, text.as_bytes(), &s, input, &mut out, &mut scratch);
    let new = String::from_utf8(out[..p.len].to_vec()).unwrap();
    (p, new)
}

fn renames(p: &Plan) -> Vec<(String, String)> {
    p.renames
        .iter()
        .map(|r| {
            (
                String::from_utf8_lossy(&r.old).to_string(),
                String::from_utf8_lossy(&r.new).to_string(),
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

/// Runs the plan to the end on `card`.
fn run(card: &mut Card, p: &Plan, new: &str, old: Option<&str>) -> Runner {
    let journal: String =
        mode_convert::journal_text::<8192>(p, new.as_bytes(), old.map(str::as_bytes))
            .unwrap()
            .to_string();
    let mut r = Runner::new(p.renames.len());
    for _ in 0..200 {
        if r.finished() {
            break;
        }
        r.step(card, journal.as_bytes(), new.as_bytes());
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
    let cases: [(&str, bool, u8, DeviceType, bool, &str); 10] = [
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
    assert!(!p.blocked(), "{:?}", p.notes);
    assert_eq!(
        renames(&p),
        [
            ("/HD10_512.hda".into(), "/scsi1-fixed.hda".into()),
            ("/HD10_512.hda.ori".into(), "/scsi1-fixed.hda.ori".into()),
            ("/HD2-MacOS9_1024.img".into(), "/MacOS9.img".into()),
            ("/CD3-a.iso".into(), "/a-2.iso".into()),
            ("/CD3-b.iso".into(), "/b.iso".into()),
            ("/TP6 - tape 01".into(), "/tape 01".into()),
            ("/MO7".into(), "/scsi7-mo".into()),
        ]
    );
    // The cue sheet's image keeps its name; ID 5's list stays.
    assert!(
        p.notes
            .iter()
            .any(|n| n.kind == NoteKind::NamedByCue && n.id == Some(4))
    );
    assert!(
        p.notes
            .iter()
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
    assert!(new.contains("images = [\"/a-2.iso\", \"/b.iso\"]"), "{new}");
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
    assert_eq!(p.quirks[0], settings(COMPAT).system.quirk_set);

    // Run it; native discovery then gives every ID its device (SCF-82).
    let r = run(&mut card, &p, &new, Some(COMPAT));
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
        let after = p.after[id].as_ref().unwrap();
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
    assert!(p.notes.iter().any(|n| n.kind == NoteKind::NameTooLong));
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
        p.notes
            .iter()
            .any(|n| n.kind == NoteKind::Skipped && n.path.as_slice() == b"/CD1-other.iso")
    );
    // Files with one prefix cycle on eject (CFG-096) and become a list.
    let mut card = Card::new(&["/HD1.img", "/HD1-other.img"]);
    let (p, new) = make_plan(&mut card, "", &input(CardMode::Native));
    assert_eq!(renames(&p).len(), 2);
    assert!(
        new.contains("images = [\"/scsi1-fixed.img\", \"/other.img\"]"),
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
    assert!(!p.blocked(), "{:?}", p.notes);
    assert_eq!(
        renames(&p),
        [
            ("/MacOS9.img".into(), "/HD1-MacOS9.img".into()),
            ("/HD2.img".into(), "/HD3.img".into()),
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
        .notes
        .iter()
        .filter(|n| n.kind == NoteKind::KeptInConfig)
        .filter_map(|n| n.id)
        .collect();
    assert_eq!(kept, [2]);
    let hidden: Vec<_> = p
        .notes
        .iter()
        .filter(|n| n.kind == NoteKind::Hidden)
        .map(|n| String::from_utf8_lossy(&n.path).to_string())
        .collect();
    assert_eq!(hidden, ["/reboot.img", "/HD6.img"]);
    // The quirks of original-defaults come into effect.
    for (id, q) in p.quirks.iter().enumerate().take(6).skip(1) {
        assert!(q.intersects(ORIGINAL_DEFAULTS), "ID {id}");
    }

    // After the run, compatible discovery reproduces the mapping.
    let r = run(&mut card, &p, &new, Some(NATIVE));
    assert_eq!(r.step, mode_convert::Step::Done);
    let got = slots(&mut card, &new);
    assert_eq!(got[1].as_ref().unwrap().0, "/HD1-MacOS9.img");
    assert_eq!(got[2].as_ref().unwrap().0, "/a.iso");
    assert_eq!(got[3].as_ref().unwrap().0, "/HD3.img");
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
        p.notes
            .iter()
            .any(|n| n.kind == NoteKind::KeptName && n.id == Some(6))
    );
    // The quirks are written as removals; nothing comes into effect.
    assert!(new.contains("quirks = [\"-"), "{new}");
    let s = settings(Box::leak(new.into_boxed_str()));
    assert_eq!(s.devices[1].quirks, QuirkSet::EMPTY);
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
    assert!(p.blocked(), "{:?}", p.notes);
    assert!(
        p.notes
            .iter()
            .any(|n| n.kind == NoteKind::NotReproduced && n.id == Some(1))
    );
    // Without the switch it gets a leading `_`.
    let (p, _) = make_plan(&mut card, text, &input(CardMode::Compatible));
    assert!(!p.blocked(), "{:?}", p.notes);
    assert_eq!(renames(&p)[1], ("/HD1.img".into(), "/_HD1.img".into()));
}

#[test]
fn scf_80_88_round_trip_keeps_the_mapping() {
    let mut card = compat_card();
    let before = slots(&mut card, COMPAT);
    let (p, native) = make_plan(&mut card, COMPAT, &input(CardMode::Native));
    run(&mut card, &p, &native, Some(COMPAT));
    let native: &'static str = Box::leak(native.into_boxed_str());
    let (q, compat) = make_plan(&mut card, native, &input(CardMode::Compatible));
    assert!(!q.blocked(), "{:?}", q.notes);
    run(&mut card, &q, &compat, Some(native));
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
    let mut p =
        Plan::clone(&make_plan(&mut Card::new(&["/HD1.img"]), "", &input(CardMode::Native)).0);
    p.renames
        .push(Rename {
            old: spork_config::discovery::Path::from_slice(b"/a b.img").unwrap(),
            new: spork_config::discovery::Path::from_slice(b"/c.img").unwrap(),
        })
        .unwrap();
    let text = mode_convert::journal_text::<4096>(&p, b"new", Some(b"old")).unwrap();
    let j = Journal::new(text.as_bytes()).unwrap();
    assert_eq!(j.mode(), Some(CardMode::Native));
    assert_eq!(j.old_crc(), Some(spork_config::board_flash::crc32(b"old")));
    assert_eq!(j.new_crc(), Some(spork_config::board_flash::crc32(b"new")));
    assert_eq!(j.count(), 2);
    assert_eq!(j.rename(1), Some((&b"/a b.img"[..], &b"/c.img"[..])));
    let mut buf = text.as_bytes().to_vec();
    Document::parse(&mut buf, |e| panic!("{e:?}"));
    assert_eq!(buf, text.as_bytes());
}

fn sample_run() -> (Card, Plan, String) {
    let mut card = compat_card();
    card.files
        .insert("/spork.toml".into(), Some(COMPAT.as_bytes().to_vec()));
    let (p, new) = make_plan(&mut card, COMPAT, &input(CardMode::Native));
    (card, p, new)
}

fn old_state(card: &Card) -> bool {
    card.text("/spork.toml").as_deref() == Some(COMPAT) && card.find(b"/HD10_512.hda").is_some()
}

fn new_state(card: &Card, p: &Plan, new: &str) -> bool {
    card.text("/spork.toml").as_deref() == Some(new)
        && p.renames
            .iter()
            .all(|r| card.find(&r.new).is_some() && card.find(&r.old).is_none())
}

#[test]
fn scf_85_86_power_loss_at_every_step_completes_or_rolls_back() {
    let (start, p, new) = sample_run();
    let journal =
        mode_convert::journal_text::<8192>(&p, new.as_bytes(), Some(COMPAT.as_bytes())).unwrap();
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
            let mut r = Runner::new(p.renames.len());
            while !r.finished() {
                if fs.budget == 0 {
                    lost = true;
                    break;
                }
                r.step(&mut fs, journal.as_bytes(), new.as_bytes());
            }
        }
        // The next start-up completes the journal (SCF-86).
        let mut buf = vec![0u8; 48 * 1024];
        let c = complete(&mut card, &mut buf);
        assert!(card.find(JOURNAL).is_none(), "{ops}: {c:?}");
        assert!(card.find(JOURNAL_NEW).is_none(), "{ops}: {c:?}");
        assert!(card.find(CONFIG_NEW).is_none(), "{ops}: {c:?}");
        assert!(
            old_state(&card) || new_state(&card, &p, &new),
            "{ops}: {c:?} {:?}",
            card.names()
        );
        match c {
            Completion::Completed { mode, done, total } => {
                assert_eq!(mode, CardMode::Native);
                assert_eq!(usize::from(total), p.renames.len());
                assert!(done <= total);
                assert!(new_state(&card, &p, &new));
            }
            Completion::None => {}
            Completion::RolledBack { .. } | Completion::Discarded => {
                assert!(old_state(&card), "{ops}: {c:?}");
            }
            Completion::Failed { .. } => panic!("{ops}: {c:?}"),
        }
        if !lost {
            assert!(new_state(&card, &p, &new));
            break;
        }
        ops += 1;
    }
    assert!(ops > p.renames.len() + 4);
}

#[test]
fn scf_87_a_failed_rename_is_undone() {
    let (mut card, p, new) = sample_run();
    // The third rename finds both names.
    card.add("/MacOS9.img", Some(vec![1]));
    let r = run(&mut card, &p, &new, Some(COMPAT));
    assert_eq!(r.step, mode_convert::Step::Undone);
    assert_eq!(r.failure, Some((2, Failure::BothExist)));
    assert!(old_state(&card), "{:?}", card.names());
    assert!(card.find(b"/HD2-MacOS9_1024.img").is_some());
    assert!(card.find(JOURNAL).is_none() && card.find(CONFIG_NEW).is_none());
}

#[test]
fn scf_87_a_failed_undo_keeps_the_journal_and_completes_later() {
    let (start, p, new) = sample_run();
    let journal =
        mode_convert::journal_text::<8192>(&p, new.as_bytes(), Some(COMPAT.as_bytes())).unwrap();
    let mut card = start.clone();
    {
        // The fourth rename fails, and so does undoing the first.
        let mut fs = PowerLoss {
            card: &mut card,
            budget: usize::MAX,
            fail_rename: Some(b"/CD3-a.iso"),
        };
        let mut r = Runner::new(p.renames.len());
        let mut failed = None;
        while !r.finished() {
            if let Progress::Failed(i, why) = r.step(&mut fs, journal.as_bytes(), new.as_bytes()) {
                failed = Some((i, why));
                fs.fail_rename = Some(b"/scsi1-fixed.hda");
            }
        }
        assert_eq!(failed, Some((3, Failure::Io)));
        assert_eq!(r.step, mode_convert::Step::Stuck);
    }
    assert!(card.find(JOURNAL).is_some());
    // "Try again" runs the completion (WEB-146).
    let mut buf = vec![0u8; 48 * 1024];
    let c = complete(&mut card, &mut buf);
    assert!(matches!(c, Completion::Completed { .. }), "{c:?}");
    assert!(new_state(&card, &p, &new), "{:?}", card.names());
}

#[test]
fn scf_86_journal_being_written_is_discarded() {
    let mut card = Card::new(&["/spork-convert.new", "/spork.new", "/spork.toml"]);
    let mut buf = vec![0u8; 4096];
    assert_eq!(complete(&mut card, &mut buf), Completion::Discarded);
    assert_eq!(card.names(), Vec::<String>::new());
    assert!(card.find(CONFIG).is_some());
    assert_eq!(complete(&mut card, &mut buf), Completion::None);
}

#[test]
fn scf_85_weights_of_notes() {
    let mut card = Card::new(&["/HD1.img", "/HD1-b.img"]);
    let (p, _) = make_plan(&mut card, "", &input(CardMode::Native));
    assert!(p.notes.iter().all(|n| n.weight == Weight::Warning));
    assert_eq!(p.fingerprint(b""), p.clone().fingerprint(b""));
}
