//! The simulated SD card: its registers as the status shows them and a
//! file system held in memory. Image files have a size and no content;
//! text files (`spork.toml`, `bluescsi.ini`, `log.txt`) have both.
//! Names compare without case, as on FAT and exFAT; directory entries
//! keep the order in which they were made, as on a card.

use spork_config::discovery::{self, EntryInfo, Name, NotFound};
use spork_config::image_name::CreateCommand;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;

/// One directory entry; `path` has no leading or trailing `/`.
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub read_only: bool,
    pub hidden: bool,
    pub dir: bool,
    /// The content of a text file; image files have none.
    pub data: Option<Vec<u8>>,
}

/// The file system of the card.
#[derive(Clone, Debug)]
pub struct Volume {
    /// `FAT32` or `exFAT`, as the firmware names them.
    pub kind: &'static str,
    pub bytes: u64,
    pub cluster: u64,
    pub entries: Vec<Entry>,
}

/// The card in the slot.
#[derive(Clone, Debug)]
pub struct Card {
    /// The product name of the CID register.
    pub name: String,
    pub manufacturer: u8,
    pub bytes: u64,
    pub speed_class: u8,
    pub uhs_grade: u8,
    pub high_speed: bool,
    pub clock_khz: u32,
    /// `None`: a card without a file system the firmware can mount.
    pub volume: Option<Volume>,
}

/// `path` without leading and trailing `/`.
pub fn norm(path: &str) -> &str {
    path.trim_matches('/')
}

fn parent(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..i])
}

impl Volume {
    /// Where the volume lies on the card, first sector and count: the
    /// first partition at 4 MiB, as SD cards come formatted.
    pub fn sectors(&self) -> (u64, u64) {
        (8192, self.bytes / 512)
    }

    pub fn new(kind: &'static str, bytes: u64) -> Self {
        let cluster = if kind == "exFAT" { 128 * KIB } else { 32 * KIB };
        Volume {
            kind,
            bytes,
            cluster,
            entries: Vec::new(),
        }
    }

    fn index(&self, path: &str) -> Option<usize> {
        let p = norm(path);
        self.entries
            .iter()
            .position(|e| e.path.eq_ignore_ascii_case(p))
    }

    pub fn lookup(&self, path: &str) -> Option<&Entry> {
        self.index(path).map(|i| &self.entries[i])
    }

    /// A file (no directory) named `path`.
    pub fn file(&self, path: &str) -> Option<&Entry> {
        self.lookup(path).filter(|e| !e.dir)
    }

    pub fn read(&self, path: &str) -> Option<&[u8]> {
        self.file(path).map(|e| e.data.as_deref().unwrap_or(&[]))
    }

    /// Makes the directories above `path`.
    fn parents(&mut self, path: &str) {
        let p = parent(norm(path));
        if p.is_empty() || self.lookup(p).is_some() {
            return;
        }
        self.parents(p);
        self.entries.push(Entry {
            path: p.to_string(),
            size: 0,
            read_only: false,
            hidden: false,
            dir: true,
            data: None,
        });
    }

    pub fn mkdir(&mut self, path: &str) {
        if self.lookup(path).is_none() {
            self.parents(path);
            self.entries.push(Entry {
                path: norm(path).to_string(),
                size: 0,
                read_only: false,
                hidden: false,
                dir: true,
                data: None,
            });
        }
    }

    /// Adds an image file of `size` bytes, or changes the size of one.
    pub fn image(&mut self, path: &str, size: u64, read_only: bool) {
        match self.index(path) {
            Some(i) => {
                let e = &mut self.entries[i];
                e.size = size;
                e.read_only = read_only;
            }
            None => {
                self.parents(path);
                self.entries.push(Entry {
                    path: norm(path).to_string(),
                    size,
                    read_only,
                    hidden: false,
                    dir: false,
                    data: None,
                });
            }
        }
    }

    /// Writes a text file, replacing one of that name in its place.
    pub fn write(&mut self, path: &str, data: &[u8]) {
        match self.index(path) {
            Some(i) => {
                let e = &mut self.entries[i];
                e.size = data.len() as u64;
                e.data = Some(data.to_vec());
            }
            None => {
                self.parents(path);
                self.entries.push(Entry {
                    path: norm(path).to_string(),
                    size: data.len() as u64,
                    read_only: false,
                    hidden: false,
                    dir: false,
                    data: Some(data.to_vec()),
                });
            }
        }
    }

    pub fn append(&mut self, path: &str, data: &[u8]) {
        match self.index(path) {
            Some(i) => {
                let e = &mut self.entries[i];
                let d = e.data.get_or_insert_with(Vec::new);
                d.extend_from_slice(data);
                e.size = d.len() as u64;
            }
            None => self.write(path, data),
        }
    }

    /// Removes a file; `false` when there is none.
    pub fn remove(&mut self, path: &str) -> bool {
        match self.index(path) {
            Some(i) if !self.entries[i].dir => {
                self.entries.remove(i);
                true
            }
            _ => false,
        }
    }

    pub fn rename(&mut self, from: &str, to: &str) -> bool {
        let Some(i) = self.index(from) else {
            return false;
        };
        self.remove(to);
        let i = self.index(from).unwrap_or(i);
        self.entries[i].path = norm(to).to_string();
        true
    }

    /// The entries of directory `dir` in on-card order; `None` when it is
    /// no directory.
    pub fn list(&self, dir: &str) -> Option<Vec<&Entry>> {
        let d = norm(dir);
        if !d.is_empty() && !self.lookup(d).is_some_and(|e| e.dir) {
            return None;
        }
        Some(
            self.entries
                .iter()
                .filter(|e| parent(&e.path).eq_ignore_ascii_case(d))
                .collect(),
        )
    }

    /// Bytes in use: every file rounded up to whole clusters.
    pub fn used(&self) -> u64 {
        self.entries
            .iter()
            .map(|e| e.size.next_multiple_of(self.cluster).max(self.cluster))
            .sum()
    }

    pub fn free(&self) -> u64 {
        self.bytes.saturating_sub(self.used())
    }
}

/// The card's file system as image discovery reads it (CFG-060).
pub struct DiscoveryFs<'a>(pub &'a mut Volume);

impl discovery::Fs for DiscoveryFs<'_> {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        let dir = core::str::from_utf8(dir).map_err(|_| NotFound)?;
        let list = self.0.list(dir).ok_or(NotFound)?;
        let Some(e) = list.get(index) else {
            return Ok(None);
        };
        name.clear();
        let base = e.path.rsplit('/').next().unwrap_or("");
        let _ = name.extend_from_slice(&base.as_bytes()[..base.len().min(name.capacity())]);
        Ok(Some(EntryInfo {
            is_dir: e.dir,
            hidden: e.hidden,
            size: e.size,
        }))
    }

    fn create_image(&mut self, dir: &[u8], command: &[u8], cmd: &CreateCommand<'_>) -> bool {
        let dir = String::from_utf8_lossy(dir).into_owned();
        let mut target = String::from_utf8_lossy(cmd.name).into_owned();
        if cmd.add_bin {
            target.push_str(".bin");
        }
        let target = format!("{}/{}", norm(&dir), target);
        if self.0.lookup(&target).is_some() || cmd.size > self.0.free() {
            return false;
        }
        self.0.image(&target, cmd.size, false);
        let command = format!("{}/{}", norm(&dir), String::from_utf8_lossy(command));
        self.0.remove(&command);
        true
    }

    fn clear_rom(&mut self, path: &[u8]) {
        self.0.remove(&String::from_utf8_lossy(path));
    }
}

/// The cards the simulator offers; `--scenario` and the control page
/// pick one by name.
pub const SCENARIOS: [(&str, &str); 12] = [
    (
        "disks",
        "image files found by their names: three hard disks (one read-only), a CD-ROM, a tape and a disk in a folder that is not scanned; no configuration file",
    ),
    (
        "spork-toml",
        "spork.toml with a system preset, an image list, an image directory and comments",
    ),
    (
        "ini",
        "only bluescsi.ini: the SD card tab shows it converted, read-only",
    ),
    (
        "both",
        "spork.toml and bluescsi.ini: the ini file is ignored",
    ),
    (
        "sector-format",
        "bluescsi.ini with ranges of card sectors behind the file system (SectorSDBegin, SectorSDEnd)",
    ),
    (
        "errors",
        "spork.toml with an unknown key, a bad value and an image that is missing",
    ),
    (
        "empty",
        "a card without image files: not presented unless passthrough is on",
    ),
    (
        "many",
        "200 image files in two folders, for the paged image list",
    ),
    (
        "native",
        "spork.toml in native card mode: configured disks, a CD-ROM list, a LUN table, an image without type, an unused image named HD6",
    ),
    (
        "switch",
        "spork.toml in native card mode with two images at ID 0 that a switch at the board selects",
    ),
    ("unformatted", "a card without a file system"),
    ("no-card", "the slot is empty"),
];

const SPORK_TOML: &str = r#"# spork.toml of the lab Macintosh
[system]
system = "mac-plus"
debug = false

[defaults]
vendor = "LAB"

# The boot disk.
[device.0]
image = "disks/System7.hda"
product = "HARDDRIVE"

[device.3]
type = "cdrom"
images = ["cd/MacOS-7.6.iso", "cd/Utilities.iso"]
block-size = 2048

[device.4]
image-dir = "tapes"
type = "tape"
device = "tz30"
"#;

const INI: &str = "[SCSI]\r\nSystem=Mac\r\nSelectionDelay=255\r\nEnableSCSI2=1\r\nWiFiSSID=lab\r\nWiFiPassword=secret123\r\n\r\n[SCSI0]\r\nVendor=QUANTUM\r\nProduct=FIREBALL1080S\r\n\r\n[SCSI2]\r\nIMG0=CD2_2048.iso\r\nIMG1=extra/Tools.iso\r\n";

/// SCF-95: two disks on ranges of card sectors past the simulated
/// card's 4 GiB volume, which starts at sector 8192.
const SECTOR_INI: &str = "[SCSI]\r\nSystem=Mac\r\n\r\n[SCSI5]\r\nSectorSDBegin=8400000\r\nSectorSDEnd=8599999\r\n\r\n[SCSI6]\r\nSectorSDBegin=8600000\r\nSectorSDEnd=8799999\r\nProduct=RANGE6\r\n";

const ERRORS_TOML: &str = r#"[system]
selction-delay = 255
max-volume = 120

[device.0]
image = "disks/missing.hda"
block-size = 520

[device.1]
image = "HD1_512.hda"
"#;

const NATIVE_TOML: &str = r#"# A card in native mode: the configuration assigns every device.
[system]
card-mode = "native"
quirks = ["apple"]

[device.0]
type = "fixed"
image = "MacOS9.img"
vendor = "QUANTUM"

[device.2]
type = "cdrom"
images = ["discs/a.iso", { path = "discs/b.bin", block-size = 2352 }]

[device.2.lun.1]
image = "discs/extra.iso"

[device.5]
image = "scratch.hda"
"#;

const SWITCH_TOML: &str = r#"[system]
card-mode = "native"

[device.0]
type = "fixed"
image = "cpm.img"
switch-image = "dos.img"
block-size = 256
"#;

/// A card of 32 GB as SanDisk ships it.
fn card32(volume: Option<Volume>) -> Card {
    Card {
        name: "SC32G".into(),
        manufacturer: 3,
        bytes: 31_914_983_424,
        speed_class: 10,
        uhs_grade: 1,
        high_speed: true,
        clock_khz: 50_000,
        volume,
    }
}

fn exfat() -> Volume {
    Volume::new("exFAT", 31_902_400_512)
}

/// The card of scenario `name`; `Some(None)` for the empty slot, `None`
/// for an unknown name.
pub fn scenario(name: &str) -> Option<Option<Card>> {
    let mut v = exfat();
    match name {
        "disks" => {
            v.image("HD0_512.hda", 1024 * MIB, false);
            v.image("HD1_512.hda", 200 * MIB, false);
            v.image("HD2_512.hda", 40 * MIB, true);
            v.image("images/HD5_512.hda", 60 * MIB, false);
            v.image("CD3_2048.iso", 650 * MIB, true);
            v.image("TP4.tap", 150 * MIB, false);
            v.image("notes.txt", 3 * KIB, false);
        }
        "spork-toml" => {
            v.write("spork.toml", SPORK_TOML.as_bytes());
            v.image("disks/System7.hda", 80 * MIB, false);
            v.image("disks/Scratch.hda", 500 * MIB, false);
            v.image("cd/MacOS-7.6.iso", 640 * MIB, true);
            v.image("cd/Utilities.iso", 120 * MIB, true);
            v.image("tapes/backup-1994.tap", 60 * MIB, false);
            v.image("tapes/backup-1995.tap", 70 * MIB, false);
            v.image("HD5_512.hda", 100 * MIB, false);
        }
        "ini" => {
            v.write("bluescsi.ini", INI.as_bytes());
            v.image("HD0_512.hda", 1024 * MIB, false);
            v.image("CD2_2048.iso", 600 * MIB, true);
            v.image("extra/Tools.iso", 90 * MIB, true);
        }
        "sector-format" => {
            // The card's first 4 GiB hold the file system, the rest the
            // ranges.
            v.bytes = 4 << 30;
            v.write("bluescsi.ini", SECTOR_INI.as_bytes());
            v.image("HD0_512.hda", 100 * MIB, false);
        }
        "both" => {
            v.write("spork.toml", SPORK_TOML.as_bytes());
            v.write("bluescsi.ini", INI.as_bytes());
            v.image("disks/System7.hda", 80 * MIB, false);
            v.image("cd/MacOS-7.6.iso", 640 * MIB, true);
            v.image("cd/Utilities.iso", 120 * MIB, true);
            v.mkdir("tapes");
        }
        "errors" => {
            v.write("spork.toml", ERRORS_TOML.as_bytes());
            v.image("HD1_512.hda", 200 * MIB, false);
            v.image("HD3_512.hda", 100 * MIB, false);
        }
        "native" => {
            v.write("spork.toml", NATIVE_TOML.as_bytes());
            v.image("MacOS9.img", 500 * MIB, false);
            v.image("discs/a.iso", 600 * MIB, true);
            v.image("discs/b.bin", 700 * MIB, true);
            v.image("discs/extra.iso", 100 * MIB, true);
            v.image("scratch.hda", 100 * MIB, false);
            v.image("HD6.img", 20 * MIB, false);
            v.write("README.txt", b"Images of the lab.\r\n");
        }
        "switch" => {
            v.write("spork.toml", SWITCH_TOML.as_bytes());
            v.image("cpm.img", 10 * MIB, false);
            v.image("dos.img", 20 * MIB, false);
        }
        "empty" => {
            v.write("README.txt", b"An empty card.\r\n");
        }
        "many" => {
            for i in 0..120 {
                v.image(&format!("archive/disk-{i:03}.hda"), (20 + i) * MIB, false);
            }
            for i in 0..80 {
                v.image(&format!("cds/cd-{i:02}.iso"), (300 + i) * MIB, true);
            }
            v.image("HD0_512.hda", 500 * MIB, false);
            let mut t = String::from("[system]\ndirs = [\"/\", \"archive\", \"cds\"]\n");
            t.push_str("\n[device.1]\nimage-dir = \"archive\"\n");
            v.write("spork.toml", t.as_bytes());
        }
        "unformatted" => return Some(Some(card32(None))),
        "no-card" => return Some(None),
        _ => return None,
    }
    Some(Some(card32(Some(v))))
}

/// Reads a card from a directory of the host (`--state`): files and
/// folders with their sizes; files up to 64 KiB with a text extension
/// keep their content.
pub fn from_dir(root: &std::path::Path) -> std::io::Result<Card> {
    fn walk(v: &mut Volume, root: &std::path::Path, rel: &str) -> std::io::Result<()> {
        let mut names: Vec<_> = std::fs::read_dir(root.join(rel))?
            .filter_map(Result::ok)
            .collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let meta = e.metadata()?;
            if meta.is_dir() {
                v.mkdir(&path);
                walk(v, root, &path)?;
            } else if text_file(&name) && meta.len() <= 64 * KIB {
                v.write(&path, &std::fs::read(e.path())?);
            } else {
                v.image(&path, meta.len(), meta.permissions().readonly());
            }
        }
        Ok(())
    }
    let mut v = exfat();
    walk(&mut v, root, "")?;
    Ok(card32(Some(v)))
}

/// Files whose content the simulator keeps.
pub fn text_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".toml", ".ini", ".txt", ".old", ".new"]
        .iter()
        .any(|x| lower.ends_with(x))
}

/// Writes the card into a directory of the host: text files with their
/// content, image files as sparse files of their size.
pub fn to_dir(v: &Volume, root: &std::path::Path) -> std::io::Result<()> {
    if root.exists() {
        std::fs::remove_dir_all(root)?;
    }
    std::fs::create_dir_all(root)?;
    for e in &v.entries {
        let p = root.join(&e.path);
        if e.dir {
            std::fs::create_dir_all(&p)?;
            continue;
        }
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match &e.data {
            Some(d) => std::fs::write(&p, d)?,
            None => std::fs::File::create(&p)?.set_len(e.size)?,
        }
        if e.read_only {
            let mut perm = std::fs::metadata(&p)?.permissions();
            perm.set_readonly(true);
            std::fs::set_permissions(&p, perm)?;
        }
    }
    Ok(())
}
