//! Image discovery (CFG-060 to CFG-096, CFG-110): which
//! image each SCSI ID uses, from image directories, image lists and the
//! scanned directories, around the RAM disk's ID (BCF-33) and with SD
//! card passthrough (BCF-45).
//!
//! Discovery decides names and types; opening the files is the caller's.
//! It reads directories through [`Fs`], so it runs against the SD card in
//! the firmware and against an in-memory card in the tests.

use heapless::Vec;

use crate::image_name::{self, CreateCommand, CreateError, DeviceType, NameKind};
use crate::settings::{DeviceSettings, LUN_POOL, Settings};

/// Longest image path kept (CFG-064 requires 64).
pub const PATH_MAX: usize = 128;
/// Longest directory entry name read.
pub const NAME_MAX: usize = 255;

pub type Path = Vec<u8, PATH_MAX>;
pub type Name = Vec<u8, NAME_MAX>;

/// A directory entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryInfo {
    pub is_dir: bool,
    pub hidden: bool,
    pub size: u64,
}

/// The directory could not be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotFound;

/// File system access needed by discovery.
pub trait Fs {
    /// Entry `index` of `dir` in on-card order, its name in `name`;
    /// `Ok(None)` past the last entry.
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut Name,
    ) -> Result<Option<EntryInfo>, NotFound>;

    /// Creates the zero-filled image `cmd` in `dir` and deletes the command
    /// file `command` (CFG-101). `false` when the target exists or creation
    /// failed; the command file then stays.
    ///
    /// Deleting an entry moves the later entries of the directory down by
    /// one index; the new image is listed like any other entry.
    fn create_image(&mut self, dir: &[u8], command: &[u8], cmd: &CreateCommand<'_>) -> bool;

    /// Erases the ROM drive header and deletes the `CLEAR_ROM` file
    /// (CFG-071), with the same effect on entry indices as
    /// [`Fs::create_image`].
    fn clear_rom(&mut self, path: &[u8]);
}

/// How the image of an ID was found; decides how ejecting moves to the
/// next image (CFG-092, CFG-095, CFG-096).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// An image directory (CFG-090).
    Directory(Path),
    /// `IMG0` to `IMG9`; the index of the current entry (CFG-095).
    List(usize),
    /// A file found by prefix in a scanned directory (CFG-096).
    Scan,
    /// The RAW fallback (CFG-110).
    RawFallback,
    /// The ID's range of card sectors, `SectorSDBegin` to `SectorSDEnd`
    /// (SCF-95).
    SectorRange,
}

/// The image chosen for one SCSI ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub path: Path,
    pub device_type: DeviceType,
    pub block_size: u32,
    pub source: Source,
    /// The file is a `.rom` to program into the ROM drive (CFG-077).
    pub rom: bool,
}

/// Why a LUN from 1 to 7 is not served (SCF-71).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LunReason {
    /// Its table names no image, or the image is missing.
    NoImage,
    /// The ID serves no LUN 0.
    NoLunZero,
    /// The board's [`LUN_POOL`] LUNs are taken.
    Pool,
    /// No target slot is left (the firmware's).
    Slots,
    /// A device type other than a disk.
    NotADisk,
}

impl LunReason {
    pub fn text(self) -> &'static str {
        match self {
            LunReason::NoImage => "no image",
            LunReason::NoLunZero => "the ID serves no LUN 0",
            LunReason::Pool => "the board serves 4 LUN tables",
            LunReason::Slots => "no free target slot",
            LunReason::NotADisk => "only disks are served at LUNs 1 to 7",
        }
    }
}

/// A LUN from 1 to 7 and its image (SCF-71).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LunSlot {
    pub id: u8,
    pub lun: u8,
    pub slot: Slot,
}

/// Log events of discovery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event<'a> {
    /// CFG-061: `Could not open directory: <dir>`.
    CouldNotOpenDir(&'a [u8]),
    /// CFG-063: `-- Ignoring <path>, SCSI ID <n> is already in use!`.
    IdInUse { path: &'a [u8], id: u8 },
    /// CFG-074: `-- LUN <d> in <name> is not supported`: digits 8 and 9.
    LunNotSupported { name: &'a [u8], lun: u8 },
    /// CFG-074: `<name>: LUN <d> (the name's LUN digit)`.
    LunFromName { name: &'a [u8], lun: u8 },
    /// SCF-71: `SCSI ID <id> LUN <n> configured, not served: <reason>`.
    LunNotServed { id: u8, lun: u8, reason: LunReason },
    /// CFG-076: `-- Ignoring compressed file <name>`.
    Compressed(&'a [u8]),
    /// CFG-079: `---- Error: image file <name> is empty`.
    Empty(&'a [u8]),
    /// CFG-072: networking is not supported on this hardware.
    NetworkUnsupported(&'a [u8]),
    /// CFG-078: a `.vhd` that is not a fixed disk with 512-byte blocks.
    VhdRejected(&'a [u8]),
    /// OQ-PLT-1: an image without ID character got this ID.
    IdAssigned { path: &'a [u8], id: u8 },
    /// CFG-100: a create command that was refused or failed.
    CreateFailed {
        name: &'a [u8],
        error: Option<CreateError>,
    },
    /// CFG-090: `SCSI<n> using image directory '<dir>'`.
    ImageDirectory { id: u8, dir: &'a [u8] },
    /// CFG-090: `-- Already found an image directory, skipping '<dir>'`.
    ImageDirectoryAlreadyFound(&'a [u8]),
    /// CFG-092: `Image directory '<dir>' was empty`.
    ImageDirectoryEmpty(&'a [u8]),
    /// CFG-091: a hidden entry in an image directory.
    HiddenSkipped(&'a [u8]),
    /// CFG-110: `No images found, enabling RAW fallback partition`.
    RawFallback,
    /// CFG-110: no image on the card and passthrough off; the card is not
    /// presented on the SCSI bus.
    NoImages,
    /// BCF-33: an image for the RAM disk's ID is skipped.
    RamDiskId { path: &'a [u8], id: u8 },
    /// BCF-46: the passthrough ID is the RAM disk's; the card is not
    /// presented.
    PassthroughOnRamDisk(u8),
    /// A path longer than [`PATH_MAX`].
    PathTooLong(&'a [u8]),
    /// SCF-95: the ID takes card sectors `first` to `last`.
    SectorRange { id: u8, first: u64, last: u64 },
    /// SCF-95: the ID's range ends before it begins or overlaps the
    /// card's file system volume, and is not presented.
    SectorRangeRefused {
        id: u8,
        first: u64,
        last: u64,
        overlaps: bool,
    },
}

/// Board facts discovery depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hardware {
    /// Ultra Wide: IDs 0–15.
    pub wide: bool,
    pub ids: u8,
    pub wifi: bool,
}

/// What the board configuration and the mode decide for discovery.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Initiator mode: no RAW fallback (CFG-110).
    pub initiator: bool,
    /// The RAM disk's ID (BCF-33): images for it are skipped, and images
    /// without an ID do not take it.
    pub ramdisk: Option<u8>,
    /// The passthrough ID while SD card passthrough is on (BCF-45).
    pub passthrough: Option<u8>,
    /// The card sectors of the file system volume, first and count: a
    /// sector range of SCF-95 stays clear of them.
    pub volume: Option<(u64, u64)>,
    /// The image switch is closed (DSK-121).
    pub switch_closed: bool,
}

/// The image of every ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discovery {
    pub slots: [Option<Slot>; 16],
    /// LUNs 1 to 7 with an image (SCF-71).
    pub luns: [Option<LunSlot>; LUN_POOL],
    /// The RAM disk's ID, held while discovery runs.
    reserved: Option<u8>,
    /// An image was found, including one skipped for the RAM disk.
    any: bool,
}

impl Discovery {
    /// Makes the discovery at `p` empty in place, so that one kept in a
    /// work area is built there without a copy on the stack (SCF-91).
    ///
    /// # Safety
    ///
    /// `p` is valid for writes and aligned for `Discovery`.
    pub unsafe fn init_at(p: *mut Discovery) {
        // SAFETY: the caller's guarantee; each field is written once.
        unsafe {
            for i in 0..16 {
                core::ptr::addr_of_mut!((*p).slots[i]).write(None);
            }
            for i in 0..LUN_POOL {
                core::ptr::addr_of_mut!((*p).luns[i]).write(None);
            }
            core::ptr::addr_of_mut!((*p).reserved).write(None);
            core::ptr::addr_of_mut!((*p).any).write(false);
        }
    }

    fn taken(&self, id: u8) -> bool {
        self.slots[usize::from(id)].is_some() || self.reserved == Some(id)
    }

    /// Adds LUN `lun` of `id`; `false` when the pool is full.
    fn add_lun(&mut self, id: u8, lun: u8, slot: Slot) -> bool {
        match self.luns.iter_mut().find(|l| l.is_none()) {
            Some(free) => {
                *free = Some(LunSlot { id, lun, slot });
                true
            }
            None => false,
        }
    }

    fn lun_taken(&self, id: u8, lun: u8) -> bool {
        self.luns
            .iter()
            .flatten()
            .any(|l| l.id == id && l.lun == lun)
    }
}

/// Device types served at LUNs 1 to 7 (SCF-71).
fn lun_type(t: DeviceType) -> bool {
    matches!(
        t,
        DeviceType::Fixed
            | DeviceType::Removable
            | DeviceType::Floppy
            | DeviceType::MagnetoOptical
            | DeviceType::Zip100
    )
}

/// `name` in the directory `dir`; `None` when longer than [`PATH_MAX`].
pub fn join(dir: &[u8], name: &[u8]) -> Option<Path> {
    let mut p = Path::new();
    p.extend_from_slice(dir).ok()?;
    if !dir.ends_with(b"/") {
        p.push(b'/').ok()?;
    }
    p.extend_from_slice(name).ok()?;
    Some(p)
}

fn path_of(s: &[u8]) -> Option<Path> {
    Path::from_slice(s).ok()
}

/// The natural order of names (CFG-091, CFG-092): case-insensitive, runs
/// of digits by their numeric value, so `2-x` comes before `10-x`; names
/// equal that way (`01` and `1`) in case-insensitive byte order.
pub fn name_cmp(a: &[u8], b: &[u8]) -> core::cmp::Ordering {
    use core::cmp::Ordering;
    let digits = |s: &[u8], i: usize| s[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let o = if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (n, m) = (digits(a, i), digits(b, j));
            let x = &a[i..i + n];
            let y = &b[j..j + m];
            let x = &x[x.iter().take_while(|&&c| c == b'0').count()..];
            let y = &y[y.iter().take_while(|&&c| c == b'0').count()..];
            i += n;
            j += m;
            x.len().cmp(&y.len()).then_with(|| x.cmp(y))
        } else {
            let o = a[i].to_ascii_lowercase().cmp(&b[j].to_ascii_lowercase());
            i += 1;
            j += 1;
            o
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    (a.len() - i).cmp(&(b.len() - j)).then_with(|| {
        a.iter()
            .map(u8::to_ascii_lowercase)
            .cmp(b.iter().map(u8::to_ascii_lowercase))
    })
}

fn has_cue<F: Fs>(fs: &mut F, dir: &[u8]) -> bool {
    let mut name = Name::new();
    let mut i = 0;
    while let Ok(Some(e)) = fs.entry(dir, i, &mut name) {
        i += 1;
        if !e.is_dir && image_name::extension(&name).is_some_and(|x| x.eq_ignore_ascii_case(b"cue"))
        {
            return true;
        }
    }
    false
}

/// Tape and printer folder names (CFG-070): `TP`/`PR` plus an ID
/// character; tape folders are longer than 3 characters.
fn device_folder(name: &[u8], wide: bool) -> bool {
    let Some(img) = image_name::image_name(name, wide) else {
        return false;
    };
    match img.device_type {
        DeviceType::Tape => img.id.is_some() && name.len() > 3,
        DeviceType::Printer => img.id.is_some(),
        _ => false,
    }
}

/// `RAW:<first>:<last>` (CFG-085): the SD sector range.
pub fn parse_raw(path: &[u8]) -> Option<(u64, u64)> {
    let rest = path.strip_prefix(b"RAW:")?;
    let mut parts = rest.split(|&b| b == b':');
    let first = crate::ini::parse_int(parts.next()?)?;
    let last = crate::ini::parse_int(parts.next()?)?;
    (parts.next().is_none() && first >= 0 && last >= first).then_some((first as u64, last as u64))
}

/// Runs discovery (CFG-060) with the RAM disk and the RAW fallback of
/// `opts` (CFG-110, BCF-33, BCF-45, BCF-46).
pub fn discover<F: Fs>(
    fs: &mut F,
    settings: &Settings<'_>,
    hw: Hardware,
    opts: Options,
    event: impl FnMut(Event<'_>),
) -> Discovery {
    let mut found = Discovery::default();
    discover_in(&mut found, fs, settings, hw, opts, event);
    found
}

/// [`discover`] into `found`, which it empties first: the result is
/// built where the caller keeps it (SCF-91).
pub fn discover_in<F: Fs>(
    found: &mut Discovery,
    fs: &mut F,
    settings: &Settings<'_>,
    hw: Hardware,
    opts: Options,
    mut event: impl FnMut(Event<'_>),
) {
    for s in found.slots.iter_mut() {
        *s = None;
    }
    for l in found.luns.iter_mut() {
        *l = None;
    }
    found.reserved = opts.ramdisk;
    found.any = false;

    // Native mode assigns by the device tables alone (SCF-60, SCF-62).
    let native = settings.system.card_mode.is_native();

    // Step 1: image directories and lists per ID.
    let mut root_dirs = None;
    for id in 0..hw.ids {
        let slot = match image_directory(fs, settings, hw, id, &mut root_dirs, &mut event) {
            Some(slot) => Some(slot),
            None => image_list(settings, id, opts.switch_closed)
                .or_else(|| sector_range(settings, id, opts, &mut event)),
        };
        let Some(slot) = slot else { continue };
        found.any = true;
        if opts.ramdisk == Some(id) {
            event(Event::RamDiskId {
                path: &slot.path,
                id,
            });
        } else {
            found.slots[usize::from(id)] = Some(slot);
        }
    }

    // Step 1b: the LUN tables (SCF-70, SCF-71).
    for l in settings.luns.iter().flatten() {
        if l.id >= hw.ids {
            continue;
        }
        let slot = match l.device.img_dir {
            Some(_) => image_directory_of(
                fs,
                settings,
                &l.device,
                hw,
                l.id,
                &mut root_dirs,
                &mut event,
            ),
            None => image_list_of(settings, &l.device),
        };
        let reason = match &slot {
            None => Some(LunReason::NoImage),
            Some(s) if !lun_type(s.device_type) || s.rom => Some(LunReason::NotADisk),
            Some(_) => None,
        };
        match (slot, reason) {
            (Some(slot), None) => {
                found.add_lun(l.id, l.lun, slot);
            }
            (_, Some(reason)) => event(Event::LunNotServed {
                id: l.id,
                lun: l.lun,
                reason,
            }),
            (None, None) => {}
        }
    }

    // Step 2: scanned directories. IDs from names are claimed first; names
    // without an ID then take the lowest free ID (OQ-PLT-1).
    let dirs = settings.system.dirs;
    if native {
        // CLEAR_ROM and the create commands of the root still run; what
        // they create is assigned to no ID (SCF-63).
        scan(fs, settings, hw, b"/", Pass::Commands, found, &mut event);
    } else {
        for pass in [Pass::Named, Pass::Unnamed] {
            for dir in dirs.iter().flatten() {
                scan(fs, settings, hw, dir, pass, found, &mut event);
            }
        }
    }

    // SCF-71: a LUN is served only beside its ID's LUN 0.
    for l in found.luns.iter_mut() {
        if let Some(s) = l
            && found.slots[usize::from(s.id)].is_none()
        {
            event(Event::LunNotServed {
                id: s.id,
                lun: s.lun,
                reason: LunReason::NoLunZero,
            });
            *l = None;
        }
    }

    // Step 4: RAW fallback (the ROM drive, step 3, is the caller's).
    if !opts.initiator && !found.any && found.slots.iter().all(Option::is_none) {
        match opts.passthrough {
            Some(id) if opts.ramdisk == Some(id) => event(Event::PassthroughOnRamDisk(id)),
            Some(id) if id < hw.ids => {
                event(Event::RawFallback);
                found.slots[usize::from(id)] = Some(raw_fallback());
            }
            _ => event(Event::NoImages),
        }
    }
}

/// The whole card as a fixed disk with 512-byte blocks (CFG-110,
/// BCF-46).
pub fn raw_fallback() -> Slot {
    Slot {
        path: path_of(b"RAW:0:0xFFFFFFFF").expect("fits"),
        device_type: DeviceType::Fixed,
        block_size: 512,
        source: Source::RawFallback,
        rom: false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Named,
    Unnamed,
    /// The command files alone (native mode, SCF-63).
    Commands,
}

fn block_size(settings: &Settings<'_>, id: u8, t: DeviceType, from_name: Option<u32>) -> u32 {
    block_size_of(&settings.devices[usize::from(id)], t, from_name)
}

fn block_size_of(device: &DeviceSettings<'_>, t: DeviceType, from_name: Option<u32>) -> u32 {
    from_name
        .or(device.block_size)
        .unwrap_or_else(|| t.default_block_size())
}

fn scan<F: Fs>(
    fs: &mut F,
    settings: &Settings<'_>,
    hw: Hardware,
    dir: &[u8],
    pass: Pass,
    found: &mut Discovery,
    event: &mut impl FnMut(Event<'_>),
) {
    let mut name = Name::new();
    let mut index = 0;
    // A command file that was handled and should be gone; when it still
    // sits at its index, the scan moves past it.
    let mut handled: Option<Name> = None;
    loop {
        let info = match fs.entry(dir, index, &mut name) {
            Ok(Some(i)) => i,
            Ok(None) => return,
            Err(NotFound) => {
                if pass != Pass::Unnamed {
                    event(Event::CouldNotOpenDir(dir));
                }
                return;
            }
        };
        index += 1;
        if handled.take().is_some_and(|h| h == name) {
            continue;
        }
        if info.hidden {
            continue;
        }
        let Some(path) = join(dir, &name) else {
            event(Event::PathTooLong(&name));
            continue;
        };
        let kind = image_name::classify(&name, hw.wide);
        // Another directory is an image only with a cue sheet (CFG-070);
        // it is read only when its name makes it a candidate in this pass.
        if pass == Pass::Commands
            && (info.is_dir || !matches!(kind, NameKind::ClearRom | NameKind::Create(_)))
        {
            continue;
        }
        if info.is_dir && !device_folder(&name, hw.wide) {
            let candidate = match &kind {
                NameKind::Image(img) => (pass == Pass::Named) == img.id.is_some(),
                NameKind::Compressed => pass == Pass::Named,
                _ => false,
            };
            if !candidate || !has_cue(fs, &path) {
                continue;
            }
        }
        match kind {
            NameKind::ClearRom if pass != Pass::Unnamed && !info.is_dir => {
                fs.clear_rom(&path);
                index -= 1;
                handled = Some(name.clone());
            }
            NameKind::Create(result) if pass != Pass::Unnamed && !info.is_dir => match result {
                Ok(cmd) => {
                    if fs.create_image(dir, &name, &cmd) {
                        index -= 1;
                        handled = Some(name.clone());
                    } else {
                        event(Event::CreateFailed {
                            name: &name,
                            error: None,
                        });
                    }
                }
                Err(e) => event(Event::CreateFailed {
                    name: &name,
                    error: Some(e),
                }),
            },
            NameKind::Compressed if pass == Pass::Named => event(Event::Compressed(&name)),
            NameKind::Image(img) => {
                if pass == Pass::Commands || (pass == Pass::Named) != img.id.is_some() {
                    continue;
                }
                claim(settings, hw, &path, &name, img, info, found, event);
            }
            _ => {}
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "one call site, all inputs are distinct"
)]
fn claim(
    settings: &Settings<'_>,
    hw: Hardware,
    path: &[u8],
    name: &[u8],
    img: image_name::ImageName,
    info: EntryInfo,
    found: &mut Discovery,
    event: &mut impl FnMut(Event<'_>),
) {
    // DSK-122: the images of a switch belong to its ID, the one not
    // selected too.
    if settings
        .devices
        .iter()
        .filter_map(DeviceSettings::switch_files)
        .flatten()
        .any(|p| crate::card_files::same(p, path))
    {
        return;
    }
    // CFG-074: a LUN digit from 1 to 7 makes the image a LUN of its ID;
    // 8 and 9 are no LUN.
    let lun = img.lun.filter(|&l| l != 0);
    if let Some(l) = lun.filter(|&l| l >= 8) {
        event(Event::LunNotSupported { name, lun: l });
        return;
    }
    let id = match img.id {
        Some(id) if found.reserved == Some(id) => {
            found.any = true;
            event(Event::RamDiskId { path, id });
            return;
        }
        Some(id) if lun.is_some() => {
            if found.lun_taken(id, lun.unwrap_or(0)) {
                event(Event::IdInUse { path, id });
                return;
            }
            id
        }
        Some(id) => {
            if found.taken(id) {
                event(Event::IdInUse { path, id });
                return;
            }
            id
        }
        None => match (0..hw.ids).find(|&i| !found.taken(i)) {
            Some(id) => {
                event(Event::IdAssigned { path, id });
                id
            }
            None => return,
        },
    };
    let device = &settings.devices[usize::from(id)];
    let device_type = device.device_type.unwrap_or(img.device_type);
    if matches!(device_type, DeviceType::Network | DeviceType::AmigaNetwork) && !hw.wifi {
        event(Event::NetworkUnsupported(path));
        return;
    }
    let block_size = block_size(settings, id, device_type, img.block_size);
    if img.vhd && (device_type != DeviceType::Fixed || block_size != 512) {
        event(Event::VhdRejected(path));
        return;
    }
    if info.size == 0 && !info.is_dir && !device_type.allows_empty_image() && !img.rom {
        event(Event::Empty(name));
        return;
    }
    let slot = Slot {
        path: path_of(path).expect("joined path fits"),
        device_type,
        block_size,
        source: Source::Scan,
        rom: img.rom,
    };
    if let Some(lun) = lun {
        found.any = true;
        event(Event::LunFromName { name, lun });
        let reason = if !lun_type(device_type) || img.rom {
            Some(LunReason::NotADisk)
        } else if !found.add_lun(id, lun, slot) {
            Some(LunReason::Pool)
        } else {
            None
        };
        if let Some(reason) = reason {
            event(Event::LunNotServed { id, lun, reason });
        }
        return;
    }
    found.slots[usize::from(id)] = Some(slot);
}

/// The image directory of `id`, from `ImgDir` or a root directory named
/// after the ID (CFG-090), with its first image (CFG-091).
fn image_directory<F: Fs>(
    fs: &mut F,
    settings: &Settings<'_>,
    hw: Hardware,
    id: u8,
    root_dirs: &mut Option<RootDirs>,
    event: &mut impl FnMut(Event<'_>),
) -> Option<Slot> {
    let device = &settings.devices[usize::from(id)];
    image_directory_of(fs, settings, device, hw, id, root_dirs, event)
}

/// [`image_directory`] for the keys of `device`.
#[allow(
    clippy::too_many_arguments,
    reason = "two call sites, all inputs are distinct"
)]
fn image_directory_of<F: Fs>(
    fs: &mut F,
    settings: &Settings<'_>,
    device: &DeviceSettings<'_>,
    hw: Hardware,
    id: u8,
    root_dirs: &mut Option<RootDirs>,
    event: &mut impl FnMut(Event<'_>),
) -> Option<Slot> {
    let native = settings.system.card_mode.is_native();
    let (dir, dir_type) = match device.img_dir {
        Some(dir) => (path_of(dir)?, None),
        None if native => return None,
        None => root_dirs
            .get_or_insert_with(|| RootDirs::read(fs, hw))
            .default_image_directory(id, event)?,
    };
    event(Event::ImageDirectory { id, dir: &dir });
    let device_type = device.device_type.or(dir_type).unwrap_or(DeviceType::Fixed);
    // With IMG0 set, that entry of the directory comes first (CFG-091).
    let first = match device.images[0] {
        Some(img0) => Name::from_slice(img0).ok(),
        None => directory_image(fs, &dir, device_type, None, event),
    };
    let Some(first) = first else {
        event(Event::ImageDirectoryEmpty(&dir));
        return None;
    };
    let from_name = image_name::image_name(&first, hw.wide)
        .and_then(|n| n.block_size)
        .filter(|_| !native);
    let path = join(&dir, &first)?;
    Some(Slot {
        path,
        device_type,
        block_size: block_size_of(device, device_type, from_name),
        source: Source::Directory(dir),
        rom: false,
    })
}

/// Prefixes of the default image directories, in the order they are
/// tried (CFG-090).
const DIR_PREFIXES: [[u8; 2]; 7] = [*b"HD", *b"CD", *b"RE", *b"MO", *b"TP", *b"FD", *b"ZP"];

/// The default image directories of the root (CFG-090), from one pass
/// over it for all IDs: per ID the directories `HDn` to `ZPn` found, as
/// the index of their prefix in [`DIR_PREFIXES`] and their name.
struct RootDirs {
    ids: [Vec<(u8, [u8; 3]), 8>; 16],
}

impl RootDirs {
    fn read<F: Fs>(fs: &mut F, hw: Hardware) -> Self {
        let mut dirs = RootDirs {
            ids: Default::default(),
        };
        let mut name = Name::new();
        let mut i = 0;
        while let Ok(Some(e)) = fs.entry(b"/", i, &mut name) {
            i += 1;
            let &[a, b, c] = name.as_slice() else {
                continue;
            };
            if !e.is_dir {
                continue;
            }
            let prefix = [a.to_ascii_uppercase(), b.to_ascii_uppercase()];
            let Some(p) = DIR_PREFIXES.iter().position(|&d| d == prefix) else {
                continue;
            };
            let id = match c.to_ascii_uppercase() {
                d @ b'0'..=b'9' => d - b'0',
                d @ b'A'..=b'F' => d - b'A' + 10,
                _ => continue,
            };
            if id < hw.ids {
                // By prefix; directories of one prefix in on-card order.
                let found = &mut dirs.ids[usize::from(id)];
                let at = found.iter().position(|&(q, _)| q > p as u8);
                let _ = found.insert(at.unwrap_or(found.len()), (p as u8, [a, b, c]));
            }
        }
        dirs
    }

    /// `HDn`, `CDn`, `REn`, `MOn`, `TPn`, `FDn`, `ZPn` in the root, first
    /// found in that order (CFG-090).
    fn default_image_directory(
        &self,
        id: u8,
        event: &mut impl FnMut(Event<'_>),
    ) -> Option<(Path, Option<DeviceType>)> {
        let mut chosen: Option<(Path, Option<DeviceType>)> = None;
        for &(p, name) in &self.ids[usize::from(id)] {
            let dir = join(b"/", &name)?;
            if chosen.is_some() {
                event(Event::ImageDirectoryAlreadyFound(&dir));
            } else {
                chosen = Some((dir, DeviceType::from_prefix(DIR_PREFIXES[usize::from(p)])));
            }
        }
        chosen
    }
}

/// Whether `name` is an image candidate in an image directory (CFG-091,
/// CFG-091): files passing CFG-076, only `.cue` files in an optical directory
/// with cue sheets, subdirectories with a cue sheet, and every
/// subdirectory of a tape directory other than `/`.
fn directory_candidate<F: Fs>(
    fs: &mut F,
    dir: &[u8],
    name: &[u8],
    e: EntryInfo,
    device_type: DeviceType,
    cue_mode: bool,
) -> bool {
    if e.is_dir {
        if device_type == DeviceType::Tape && dir != b"/" {
            return true;
        }
        return join(dir, name).is_some_and(|p| has_cue(fs, &p));
    }
    if cue_mode {
        return image_name::extension(name).is_some_and(|x| x.eq_ignore_ascii_case(b"cue"));
    }
    !image_name::excluded(name)
}

/// The entry of `dir` that sorts first after `after` (or first at all),
/// case-insensitively, among the candidates (CFG-091, CFG-092).
fn directory_image<F: Fs>(
    fs: &mut F,
    dir: &[u8],
    device_type: DeviceType,
    after: Option<&[u8]>,
    event: &mut impl FnMut(Event<'_>),
) -> Option<Name> {
    let cue_mode = device_type == DeviceType::Optical && {
        let mut name = Name::new();
        let mut i = 0;
        let mut any = false;
        while let Ok(Some(e)) = fs.entry(dir, i, &mut name) {
            i += 1;
            any |= !e.is_dir
                && image_name::extension(&name).is_some_and(|x| x.eq_ignore_ascii_case(b"cue"));
        }
        any
    };
    let mut best: Option<Name> = None;
    let mut name = Name::new();
    let mut i = 0;
    while let Ok(Some(e)) = fs.entry(dir, i, &mut name) {
        i += 1;
        if e.hidden {
            if after.is_none() {
                event(Event::HiddenSkipped(&name));
            }
            continue;
        }
        let candidate = name.clone();
        if !directory_candidate(fs, dir, &candidate, e, device_type, cue_mode) {
            continue;
        }
        if after.is_some_and(|a| name_cmp(&candidate, a).is_le()) {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|b| name_cmp(&candidate, b).is_lt())
        {
            best = Some(candidate);
        }
    }
    best
}

/// The ID's range of card sectors (SCF-95): `SectorSDBegin` to
/// `SectorSDEnd` when the end is set, clear of the file system volume.
fn sector_range(
    settings: &Settings<'_>,
    id: u8,
    opts: Options,
    event: &mut impl FnMut(Event<'_>),
) -> Option<Slot> {
    let device = &settings.devices[usize::from(id)];
    let (first, last) = (device.sector_sd_begin, device.sector_sd_end);
    if last == 0 {
        return None;
    }
    let overlaps = opts
        .volume
        .is_some_and(|(start, count)| first < start + count && start <= last);
    if last < first || overlaps {
        event(Event::SectorRangeRefused {
            id,
            first,
            last,
            overlaps,
        });
        return None;
    }
    let mut text = heapless::String::<48>::new();
    core::fmt::Write::write_fmt(&mut text, format_args!("RAW:{first}:{last}")).ok()?;
    let path = path_of(text.as_bytes())?;
    let device_type = device.device_type.unwrap_or(DeviceType::Fixed);
    event(Event::SectorRange { id, first, last });
    Some(Slot {
        path,
        device_type,
        block_size: block_size_of(device, device_type, None),
        source: Source::SectorRange,
        rom: false,
    })
}

/// The first non-empty `IMGn` entry (CFG-095).
/// With an image switch, the image of its position: entry 0 open, 1
/// closed (DSK-121).
fn image_list(settings: &Settings<'_>, id: u8, closed: bool) -> Option<Slot> {
    let device = &settings.devices[usize::from(id)];
    match settings.switch_pair(id).filter(|_| closed) {
        Some([_, img]) => listed(settings, device, 1, img, 0),
        None => image_list_of(settings, device),
    }
}

/// [`image_list`] for the keys of `device`.
fn image_list_of(settings: &Settings<'_>, device: &DeviceSettings<'_>) -> Option<Slot> {
    let (index, img) = device
        .images
        .iter()
        .enumerate()
        .find_map(|(i, p)| p.map(|p| (i, p)))?;
    listed(
        settings,
        device,
        index,
        img,
        device.image_block_sizes[index],
    )
}

/// The slot of entry `index`, `img`, with its own block size (0: none).
fn listed(
    settings: &Settings<'_>,
    device: &DeviceSettings<'_>,
    index: usize,
    img: &[u8],
    own: u16,
) -> Option<Slot> {
    let device_type = device.device_type.unwrap_or(DeviceType::Fixed);
    let name = img.rsplit(|&b| b == b'/').next().unwrap_or(img);
    // An entry's own block size (SCF-61); in compatible mode the name's.
    let from_entry = Some(u32::from(own)).filter(|&b| b != 0);
    let from_name = if settings.system.card_mode.is_native() {
        None
    } else {
        image_name::image_name(name, false).and_then(|n| n.block_size)
    };
    Some(Slot {
        path: path_of(img)?,
        device_type,
        block_size: block_size_of(device, device_type, from_entry.or(from_name)),
        source: Source::List(index),
        rom: img == b"ROM:",
    })
}

/// The image after `slot` when the medium is ejected (CFG-092, CFG-095,
/// CFG-096). `None` keeps the current image.
pub fn next_image<F: Fs>(
    fs: &mut F,
    settings: &Settings<'_>,
    id: u8,
    slot: &Slot,
    wide: bool,
) -> Option<Path> {
    match &slot.source {
        Source::List(index) => {
            let images = &settings.devices[usize::from(id)].images;
            let after = images[index + 1..].iter().flatten().next();
            path_of(after.or_else(|| images.iter().flatten().next())?)
        }
        _ => following_image(fs, slot, wide, true),
    }
}

/// The entry that sorts after the image of `slot` in its image directory
/// (CFG-092) or among the scanned files of its ID prefix (CFG-096); after
/// the last one the first with `wrap`, else `None`. `None` as well for
/// image lists and the RAW fallback.
pub fn following_image<F: Fs>(fs: &mut F, slot: &Slot, wide: bool, wrap: bool) -> Option<Path> {
    let mut ignore = |_: Event<'_>| {};
    match &slot.source {
        Source::Directory(dir) => {
            let current = slot.path.rsplit(|&b| b == b'/').next()?;
            let next = directory_image(fs, dir, slot.device_type, Some(current), &mut ignore);
            let next = match next {
                Some(n) => n,
                None if wrap => directory_image(fs, dir, slot.device_type, None, &mut ignore)?,
                None => return None,
            };
            join(dir, &next)
        }
        Source::Scan => {
            let (dir, _) = split_path(&slot.path);
            let (first, next) = scan_set(fs, slot, wide)?;
            join(dir, &next.or(if wrap { first } else { None })?)
        }
        Source::List(_) | Source::RawFallback | Source::SectorRange => None,
    }
}

/// The images of a scanned slot's ID prefix (CFG-096): the one that
/// sorts first and the one that sorts after the slot's image, by name.
fn scan_set<F: Fs>(fs: &mut F, slot: &Slot, wide: bool) -> Option<(Option<Name>, Option<Name>)> {
    let (dir, current) = split_path(&slot.path);
    let prefix = current.get(..3)?;
    let mut first: Option<Name> = None;
    let mut next: Option<Name> = None;
    let mut name = Name::new();
    let mut i = 0;
    while let Ok(Some(e)) = fs.entry(dir, i, &mut name) {
        i += 1;
        if e.hidden || e.is_dir || name.len() < 3 || !name[..3].eq_ignore_ascii_case(prefix) {
            continue;
        }
        if !matches!(image_name::classify(&name, wide), NameKind::Image(_)) {
            continue;
        }
        if first.as_ref().is_none_or(|f| name_cmp(&name, f).is_lt()) {
            first = Some(name.clone());
        }
        if name_cmp(&name, current).is_gt()
            && next.as_ref().is_none_or(|n| name_cmp(&name, n).is_lt())
        {
            next = Some(name.clone());
        }
    }
    Some((first, next))
}

/// The first image of a slot's set (CDR-66): the entry of its image
/// directory or ID prefix that sorts first (CFG-091, CFG-096). `None` for
/// image lists and the RAW fallback.
fn first_of_set<F: Fs>(fs: &mut F, slot: &Slot, wide: bool) -> Option<Path> {
    let mut ignore = |_: Event<'_>| {};
    match &slot.source {
        Source::Directory(dir) => {
            let first = directory_image(fs, dir, slot.device_type, None, &mut ignore)?;
            join(dir, &first)
        }
        Source::Scan => {
            let (dir, _) = split_path(&slot.path);
            join(dir, &scan_set(fs, slot, wide)?.0?)
        }
        Source::List(_) | Source::RawFallback | Source::SectorRange => None,
    }
}

/// Bytes of image list paths [`ImageLists`] holds for all IDs together.
pub const LIST_BYTES: usize = 1024;

/// One entry of an image list: its ID, its `IMGn` index and where its path
/// lies in the bytes of [`ImageLists`].
#[derive(Clone, Copy, Debug)]
struct ListEntry {
    id: u8,
    index: u8,
    start: u16,
    len: u8,
}

/// The `IMG0` to `IMG9` lists of the IDs whose image comes from one
/// (CFG-095), kept for moving to the next image on eject after the
/// settings they come from are gone.
pub struct ImageLists {
    bytes: Vec<u8, LIST_BYTES>,
    entries: Vec<ListEntry, 80>,
}

impl Default for ImageLists {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageLists {
    pub const fn new() -> Self {
        ImageLists {
            bytes: Vec::new(),
            entries: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.bytes.clear();
        self.entries.clear();
    }

    /// Keeps the image list of `id` from `settings`, or the two images of
    /// its image switch (DSK-123), replacing the one kept before. `false` when it does not fit; the ID then keeps no
    /// list.
    pub fn record(&mut self, settings: &Settings<'_>, id: u8) -> bool {
        self.forget(id);
        let device = &settings.devices[usize::from(id)];
        let mut images = device.images;
        if let Some([_, closed]) = settings.switch_pair(id) {
            images[1] = Some(closed);
        }
        let mark = (self.bytes.len(), self.entries.len());
        for (index, path) in images.iter().enumerate() {
            let Some(path) = path else { continue };
            let entry = ListEntry {
                id,
                index: index as u8,
                start: self.bytes.len() as u16,
                len: path.len().min(PATH_MAX) as u8,
            };
            if path.len() > PATH_MAX
                || self.bytes.extend_from_slice(path).is_err()
                || self.entries.push(entry).is_err()
            {
                self.bytes.truncate(mark.0);
                self.entries.truncate(mark.1);
                return false;
            }
        }
        true
    }

    /// Drops the list of `id`.
    pub fn forget(&mut self, id: u8) {
        let mut i = 0;
        while i < self.entries.len() {
            let e = self.entries[i];
            if e.id != id {
                i += 1;
                continue;
            }
            let (start, len) = (usize::from(e.start), usize::from(e.len));
            self.bytes.copy_within(start + len.., start);
            self.bytes.truncate(self.bytes.len() - len);
            self.entries.remove(i);
            for later in self.entries.iter_mut() {
                if usize::from(later.start) > start {
                    later.start -= len as u16;
                }
            }
        }
    }

    fn path(&self, e: &ListEntry) -> &[u8] {
        &self.bytes[usize::from(e.start)..usize::from(e.start) + usize::from(e.len)]
    }

    /// The entries of `id` in index order: index and path.
    pub fn entries(&self, id: u8) -> impl Iterator<Item = (usize, &[u8])> {
        self.entries
            .iter()
            .filter(move |e| e.id == id)
            .map(|e| (usize::from(e.index), self.path(e)))
    }

    /// The first entry of `id`.
    pub fn first(&self, id: u8) -> Option<(usize, &[u8])> {
        self.entries(id).next()
    }

    /// The entry of `id` after index `index`, wrapping to the first after
    /// the last (CFG-095).
    pub fn after(&self, id: u8, index: usize) -> Option<(usize, &[u8])> {
        self.entries(id)
            .find(|&(i, _)| i > index)
            .or_else(|| self.first(id))
    }
}

/// The image a removable target moves to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    pub slot: Slot,
    /// The image is the first of the set (CDR-66): the move wrapped.
    pub first: bool,
}

/// The image after `slot` in the set of target `id` when its medium is
/// ejected (DSK-80, CDR-61, TAP-11): the next entry of its image directory
/// (CFG-092), of its ID prefix (CFG-096) or of its image list (CFG-095),
/// wrapping after the last. `None` keeps the current image: the set holds
/// no other image.
pub fn next_in_set<F: Fs>(
    fs: &mut F,
    lists: &ImageLists,
    id: u8,
    slot: &Slot,
    wide: bool,
) -> Option<Moved> {
    let (path, source, first) = match &slot.source {
        Source::List(index) => {
            let (next, path) = lists.after(id, *index)?;
            let first = lists.first(id).is_some_and(|(i, _)| i == next);
            (path_of(path)?, Source::List(next), first)
        }
        source => match following_image(fs, slot, wide, false) {
            Some(path) => (path, source.clone(), false),
            None => (following_image(fs, slot, wide, true)?, source.clone(), true),
        },
    };
    if path == slot.path && source == slot.source {
        return None;
    }
    Some(Moved {
        slot: Slot {
            path,
            source,
            ..slot.clone()
        },
        first,
    })
}

/// The first image of the set of target `id` when `slot` holds another
/// one (CDR-66); `None` when it holds the first or has no set.
pub fn first_in_set<F: Fs>(
    fs: &mut F,
    lists: &ImageLists,
    id: u8,
    slot: &Slot,
    wide: bool,
) -> Option<Slot> {
    let (path, source) = match &slot.source {
        Source::List(_) => {
            let (index, path) = lists.first(id)?;
            (path_of(path)?, Source::List(index))
        }
        source => (first_of_set(fs, slot, wide)?, source.clone()),
    };
    if path == slot.path && source == slot.source {
        return None;
    }
    Some(Slot {
        path,
        source,
        ..slot.clone()
    })
}

/// The directory of `path` and the name in it.
pub fn split_path(path: &[u8]) -> (&[u8], &[u8]) {
    match path.iter().rposition(|&b| b == b'/') {
        Some(0) => (&b"/"[..], &path[1..]),
        Some(i) => (&path[..i], &path[i + 1..]),
        None => (&b"/"[..], path),
    }
}
