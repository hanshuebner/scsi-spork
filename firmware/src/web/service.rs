//! Core 0's side of the web interface: the status snapshot and the jobs
//! core 1 sends, served from the main loop while the bus is free (WEB-3).
//! The SD card and the log ring stay with core 0.

use core::fmt::Write as _;
use core::future::poll_fn;
use core::sync::atomic::Ordering;
use core::task::Poll;

use embassy_futures::block_on;
use embassy_time::Instant;
use heapless::String;
use portable_atomic::AtomicU32;
use scsi_target::{LogicalUnit, Target};
use spork_config::DeviceType;
use spork_config::board::{self, Key};
use spork_config::discovery::{Slot, Source};
use spork_disk::ImageStore;
use spork_fs::{BlockDevice, File, Volume};
use spork_tape::TapeFolder;
use spork_web::events::Generation;
use spork_web::json;
use spork_web::status::{
    self, ActivityClock, ActivityInfo, Agreement, BoardInfo, Capacity, Device, KeySource, Medium,
    Origin, RamDiskInfo, TargetInfo,
};

use super::{
    ConfigFile, DONE, Done, GENERATION, JOBS, Job, MAILBOX_BYTES, NOTES, SNAPSHOT, SNAPSHOT_BYTES,
};
use crate::bcf::LoadState;
use crate::boot::{Card, SPORK_SLOT_STATS, Targets, on_idle_stack};
use crate::storage::{CardState, Image, SdHandle, SharedCard};
use crate::textlog::{log_info, log_warn};
use crate::unit::Unit;

const TOML: &[u8] = b"spork.toml";
const INI: &[u8] = b"bluescsi.ini";
const LOG: &[u8] = b"log.txt";

/// Longest image path shown.
const PATH_BYTES: usize = 64;

/// The image of an ID as loaded: its path and how it was found.
struct Noted {
    path: heapless::Vec<u8, PATH_BYTES>,
    source: Option<Origin>,
    /// A tape or CD-ROM without a free media slot (WEB-104e).
    no_room: bool,
    /// That device is a tape, else a CD-ROM.
    tape: bool,
    /// `enabled = false` took the ID off the bus; the device it would be
    /// (SCF-15).
    off: Option<DeviceType>,
}

/// State only the main task (core 0) uses.
struct Local {
    images: [Noted; 8],
    /// The card part of the snapshot and the slot events it reflects.
    card: String<768>,
    card_events: Option<u32>,
    reloads: u32,
    /// Configuration problems of the last load (SCF-10).
    messages: u32,
    /// The last load found no images and passthrough is off (CFG-110).
    no_images: bool,
    /// Initiator IDs seen selecting since power-up (WEB-80).
    hosts: u16,
    generation: Generation,
    clock: ActivityClock,
    /// The answer of a job that waits for the reload it caused.
    after_reload: Option<Done>,
    /// Sectors per track and heads of each ID's open disk image.
    geometry: [Option<(u16, u8)>; 8],
}

#[cfg_attr(feature = "rp2040", unsafe(link_section = ".scratch_data"))]
static mut LOCAL: Local = Local {
    images: [const {
        Noted {
            path: heapless::Vec::new(),
            source: None,
            no_room: false,
            tape: false,
            off: None,
        }
    }; 8],
    card: String::new(),
    card_events: None,
    reloads: 0,
    messages: 0,
    no_images: false,
    hosts: 0,
    generation: Generation::new(),
    clock: ActivityClock::new(),
    after_reload: None,
    geometry: [None; 8],
};

fn local() -> &'static mut Local {
    let p = &raw mut LOCAL;
    // SAFETY: the main task alone uses it, and no caller keeps the
    // reference across a call that takes another.
    unsafe { &mut *p }
}

/// Runs of the main loop's bus reset procedure, the start-up cycle of
/// TGT-34 included.
static BUS_RESETS: AtomicU32 = AtomicU32::new(0);

/// The main loop ran its bus reset procedure (TGT-32, TGT-34).
pub fn bus_reset() {
    BUS_RESETS.fetch_add(1, Ordering::Relaxed);
}

/// Records the image of `id` when it is loaded.
pub fn note_image(id: u8, slot: &Slot) {
    if let Some(n) = local().images.get_mut(usize::from(id)) {
        n.path.clear();
        let _ = n
            .path
            .extend_from_slice(&slot.path[..slot.path.len().min(PATH_BYTES)]);
        n.source = match slot.source {
            Source::List(index) => Some(Origin::Configured { index }),
            Source::Directory(_) => Some(Origin::Directory),
            Source::Scan => Some(Origin::Name),
            Source::SectorRange => Some(Origin::Range),
            Source::RawFallback => None,
        };
        n.no_room = false;
        n.off = None;
    }
}

/// `enabled = false` took `id` off the bus; `slot` is the image it would
/// serve (SCF-15, WEB-104f).
pub fn note_off(id: u8, slot: &Slot) {
    note_image(id, slot);
    if let Some(n) = local().images.get_mut(usize::from(id)) {
        n.off = Some(slot.device_type);
    }
}

/// The tape (`tape`) or CD-ROM image of `id` found no free media slot
/// (WEB-104e).
pub fn note_no_room(id: u8, tape: bool) {
    if let Some(n) = local().images.get_mut(usize::from(id)) {
        n.no_room = true;
        n.tape = tape;
    }
}

/// A rename of `old` to `new` (WEB-169): an image path that is `old` or
/// lies in the renamed directory shows its new path.
pub fn renamed(old: &[u8], new: &[u8]) {
    for n in local().images.iter_mut() {
        let p = n.path.clone();
        let tail = match p.strip_prefix(old) {
            Some(t) if t.is_empty() || t[0] == b'/' => t,
            _ => continue,
        };
        n.path.clear();
        let _ = n.path.extend_from_slice(&new[..new.len().min(PATH_BYTES)]);
        let room = PATH_BYTES - n.path.len();
        let _ = n.path.extend_from_slice(&tail[..tail.len().min(room)]);
    }
    local().card_events = None;
}

/// The image each ID has open, as slots for the Images sub-tab's
/// mapping and in-use rules (WEB-165, WEB-168); `answers` gets a bit per
/// ID with an image.
pub fn open_slots(out: &mut [Option<Slot>; 16], answers: &mut u16) {
    for (id, n) in local().images.iter().enumerate() {
        out[id] = None;
        if n.no_room {
            continue;
        }
        let Some(source) = n.source else { continue };
        let Ok(path) = spork_config::discovery::Path::from_slice(&n.path) else {
            continue;
        };
        let off = n.off.is_some();
        let (dir, _) = spork_config::discovery::split_path(&path);
        let source = match source {
            Origin::Configured { index } => Source::List(index),
            Origin::Directory => Source::Directory(
                spork_config::discovery::Path::from_slice(dir).unwrap_or_default(),
            ),
            Origin::Name => Source::Scan,
            Origin::Range => Source::SectorRange,
        };
        if !off {
            *answers |= 1 << id;
        }
        out[id] = Some(Slot {
            path,
            device_type: DeviceType::Fixed,
            block_size: 512,
            source,
            rom: false,
        });
    }
}

/// Forgets the image of each ID outside `ids` (a bit per ID): a load of
/// the card configuration that leaves an ID without an image.
pub fn keep_images(ids: u16) {
    for (id, n) in local().images.iter_mut().enumerate() {
        if ids & 1 << id == 0 {
            n.path.clear();
            n.source = None;
            n.no_room = false;
            n.off = None;
        }
    }
}

/// Records the outcome of a load of the card configuration: its
/// problems (SCF-10) and whether the card stays off the bus for lack of
/// images (CFG-110).
pub fn note_load(messages: u32, no_images: bool) {
    let l = local();
    l.messages = messages;
    l.no_images = no_images;
}

fn device(t: DeviceType) -> Device {
    match t {
        DeviceType::Fixed => Device::Fixed,
        DeviceType::Removable => Device::Removable,
        DeviceType::Optical => Device::CdRom,
        DeviceType::Floppy => Device::Floppy,
        DeviceType::MagnetoOptical => Device::MagnetoOptical,
        DeviceType::Tape => Device::Tape,
        DeviceType::Zip100 => Device::Zip100,
        DeviceType::Network | DeviceType::AmigaNetwork => Device::Network,
        DeviceType::Printer => Device::Printer,
    }
}

fn file_medium<'a>(noted: &'a Noted, read_only: bool) -> Medium<'a> {
    Medium::File {
        path: &noted.path,
        origin: noted.source.unwrap_or(Origin::Name),
        read_only,
    }
}

/// The row of `target` (WEB-81 to WEB-83).
fn target_info<'a>(target: &'a Target<Unit>, noted: &'a Noted) -> TargetInfo<'a> {
    let unit = target.unit();
    let inq = unit.inquiry();
    let (device, medium, capacity) = match unit {
        Unit::Disk(d) => {
            let medium = match d.image() {
                _ if d.is_ejected() => Medium::Ejected,
                None => Medium::Ejected,
                Some(Image::Ram(_)) => Medium::Ram,
                Some(Image::Rom(_)) => Medium::Rom,
                Some(img @ Image::Raw(store, _)) if noted.source.is_some() => {
                    let (first, sectors) = store.range();
                    Medium::Sectors {
                        first,
                        last: (first + sectors).saturating_sub(1),
                        read_only: img.read_only(),
                    }
                }
                Some(img @ Image::Raw(..)) => Medium::Passthrough {
                    read_only: img.read_only(),
                },
                Some(
                    img
                    @ (Image::File(_) | Image::Vhd(_) | Image::Overlay(_) | Image::Protected(_)),
                ) => file_medium(noted, img.read_only()),
            };
            let capacity = Capacity::Blocks {
                blocks: d.capacity(),
                block_size: d.block_size(),
            };
            (device(d.config().device_type), medium, capacity)
        }
        Unit::Tape(t) => {
            let bytes = match (t.record_image(), t.raw_folder()) {
                (Some(f), _) => Some(f.size()),
                (None, Some(f)) => Some((0..f.count()).map(|i| f.size(i)).sum()),
                (None, None) => None,
            };
            let medium = if t.is_ejected() {
                Medium::Ejected
            } else {
                file_medium(noted, false)
            };
            let capacity = Capacity::Tape {
                bytes,
                limit_mb: t.config().capacity_mb,
            };
            (Device::Tape, medium, capacity)
        }
        Unit::Cd(c) => {
            let medium = match c.files() {
                Some(files) if !c.is_ejected() => file_medium(noted, files.read_only()),
                _ => Medium::Ejected,
            };
            let capacity = Capacity::Blocks {
                blocks: u64::from(c.capacity()),
                block_size: c.block_size(),
            };
            (Device::CdRom, medium, capacity)
        }
        Unit::Printer(_) => (
            Device::Printer,
            file_medium(noted, false),
            Capacity::Unknown,
        ),
        #[cfg(feature = "rp2350")]
        Unit::Net(_) => (
            Device::Network,
            file_medium(noted, false),
            Capacity::Unknown,
        ),
    };
    let (period, offset, width) = target.transfer_mode();
    TargetInfo {
        id: target.id(),
        device,
        vendor: inq.vendor,
        product: inq.product,
        revision: inq.revision,
        medium,
        capacity,
        agreement: Agreement {
            period,
            offset,
            width,
            by: target.agreed_by(),
        },
    }
}

/// What the snapshot shows of the card's registers.
struct CardSummary {
    cid: spork_sd::reg::Cid,
    sectors: u64,
    speed_class: u8,
    uhs_grade: u8,
    high_speed: bool,
    clock_hz: u32,
}

/// The card part: the card, its file system and the configuration files.
async fn card_part(shared: &'static SharedCard, out: &mut String<768>) {
    out.clear();
    let info = match &*shared.borrow() {
        CardState::Ready(card) => {
            let i = card.0.info();
            Some(CardSummary {
                cid: i.cid,
                sectors: i.sectors,
                speed_class: i.speed_class,
                uhs_grade: i.uhs_grade,
                high_speed: i.high_speed,
                clock_hz: i.clock_hz,
            })
        }
        CardState::Absent(_) => None,
    };
    let Some(i) = info else {
        let _ = out.push_str(
            "\"card\":{\"present\":false},\"config\":{\"source\":\"defaults\",\"toml\":false,\"ini\":false}",
        );
        return;
    };
    let _ = write!(out, "\"card\":{{\"present\":true,\"name\":");
    json::string(out, &i.cid.name);
    let _ = write!(
        out,
        ",\"manufacturer\":{},\"bytes\":{},\"speed_class\":{},\"uhs_grade\":{},\
         \"high_speed\":{},\"clock_khz\":{}",
        i.cid.manufacturer,
        i.sectors * 512,
        i.speed_class,
        i.uhs_grade,
        i.high_speed,
        i.clock_hz / 1000
    );
    let mut dev = SdHandle(shared);
    let (toml, ini) = match Volume::mount(&mut dev).await {
        Ok(vol) => {
            let _ = write!(
                out,
                ",\"fs\":\"{}\",\"fs_bytes\":{}}}",
                vol.fs_type().name(),
                vol.size_bytes()
            );
            (
                exists(&vol, &mut dev, TOML).await,
                exists(&vol, &mut dev, INI).await,
            )
        }
        Err(_) => {
            let _ = out.push_str(",\"fs\":null}");
            (false, false)
        }
    };
    let _ = write!(
        out,
        ",\"config\":{{\"source\":\"{}\",\"toml\":{},\"ini\":{}",
        if toml {
            "spork.toml"
        } else if ini {
            "bluescsi.ini"
        } else {
            "defaults"
        },
        toml,
        ini
    );
    let mut outcome = String::<160>::new();
    crate::convert::outcome(&mut outcome);
    let c = status::Conversion {
        running: None,
        outcome: outcome.as_bytes(),
        journal: crate::convert::journal_stuck(),
    };
    status::conversion(out, crate::convert::mode_name(), &c);
    let _ = out.push('}');
}

async fn exists(vol: &Volume, dev: &mut SdHandle, name: &[u8]) -> bool {
    matches!(vol.lookup(dev, name).await, Ok(Some(e)) if !e.attributes.is_dir())
}

fn key_source(k: Key) -> KeySource {
    let card = crate::bcf::card().map(|c| &c.lines);
    match board::source(k, crate::bcf::board(), card) {
        board::Source::Default => KeySource::Default,
        board::Source::Board => KeySource::Board,
        board::Source::Card(_) => KeySource::Card,
    }
}

/// The board configuration in effect (WEB-80, BCF-91).
fn board_part(out: &mut String<SNAPSHOT_BYTES>) {
    let b = crate::bcf::status();
    let (loaded, messages) = match b.load {
        LoadState::Loaded { messages } => (true, messages),
        LoadState::Empty | LoadState::Invalid(_) => (false, 0),
    };
    let _ = out.push_str("\"board\":");
    status::board(
        out,
        &BoardInfo {
            loaded,
            messages,
            saves: b.saves,
            pending: b.pending,
            ramdisk: b.ramdisk.map(|r| RamDiskInfo {
                id: r.id,
                bytes: r.bytes,
                block_size: r.block_size,
                removable: r.removable,
            }),
            ramdisk_source: key_source(Key::RamdiskId),
            passthrough: b.passthrough.enabled,
            passthrough_id: b.passthrough.id,
            passthrough_read_only: b.passthrough.read_only,
            passthrough_source: key_source(Key::PassthroughEnabled),
            sca: crate::board::current::SCA,
        },
    );
    rom_part(out);
    update_part(out);
}

/// What the page needs for the firmware update on every load (WEB-172a,
/// WEB-172b, WEB-172i, WEB-172j): the check's answer (`null` before the
/// opt-in), the feed, the board number and the board family.
fn update_part(out: &mut String<SNAPSHOT_BYTES>) {
    let b = crate::bcf::board();
    let _ = out.push_str(",\"update\":{\"check\":");
    let _ = out.push_str(match b.get(Key::WebUpdateCheck) {
        Some(board::Val::Bool(true)) => "true",
        Some(_) => "false",
        None => "null",
    });
    let str_of = |k| match b.value(k, crate::HW) {
        Some(board::Val::Str(v)) => v,
        _ => &[][..],
    };
    let _ = out.push_str(",\"feed\":");
    spork_web::json::string(out, str_of(Key::WebUpdateFeed));
    let _ = out.push_str(",\"id\":");
    spork_web::json::string(out, str_of(Key::WebUpdateId));
    let _ = write!(
        out,
        ",\"family\":\"{}\",\"chip\":\"{}\",\"install\":{}}}",
        crate::update::FAMILY,
        crate::update::CHIP,
        crate::update::INSTALLS
    );
}

/// The ROM drive (WEB-80, PLT-121, PLT-122).
fn rom_part(out: &mut String<SNAPSHOT_BYTES>) {
    let job = crate::romdrive::programming();
    let r = status::RomDrive {
        capacity: crate::romdrive::capacity(),
        content: crate::romdrive::content().map(|h| status::RomInfo {
            id: u8::try_from(h.id).ok().filter(|&id| id < crate::BOARD.ids),
            bytes: h.size,
            block_size: h.block_size,
            device: device(h.device_type),
        }),
        active: crate::romdrive::active(),
        programming: job.as_ref().map(|(p, _)| *p),
    };
    let _ = out.push_str(",\"rom\":");
    status::rom_drive(out, &r, job.as_ref().map_or(&[][..], |(_, path)| path));
}

/// Writes the snapshot into `s`: first its state part, whose changes
/// move the generation (WEB-70), then activity counters and diagnostics.
fn snapshot(l: &mut Local, targets: &Targets, s: &mut String<SNAPSHOT_BYTES>) {
    let _ = s.push_str(&l.card);
    let _ = s.push_str(",");
    board_part(s);
    // The launch drive's state (USB-31): this part and the one from the
    // load on, without the bus counters and the image creation's
    // progress.
    let board_end = s.len();
    for t in targets.targets.iter() {
        l.hosts |= t.activity().initiators;
    }
    let _ = write!(
        s,
        ",\"bus\":{{\"ids\":{},\"hosts\":{},\"resets\":{}}},\
         \"load\":{{\"messages\":{},\"no_images\":{},\"media_slots\":{},\"switch\":",
        crate::BOARD.ids,
        l.hosts,
        BUS_RESETS.load(Ordering::Relaxed).saturating_sub(1),
        l.messages,
        l.no_images,
        crate::unit::MEDIA_SLOTS
    );
    let used = l
        .images
        .iter()
        .enumerate()
        .filter(|(_, x)| x.source == Some(Origin::Configured { index: 1 }))
        .fold(0u8, |m, (id, _)| m | 1 << id);
    status::image_switch(
        s,
        &status::ImageSwitch {
            closed: crate::buttons::image_switch(),
            ids: targets.switched,
            used_closed: used & targets.switched,
            on_reset: targets.switch_reset,
        },
    );
    let _ = s.push_str(",\"unserved\":[");
    // Tapes and CD-ROMs without a media slot (WEB-104e, WEB-81a).
    for (n, (id, x)) in l
        .images
        .iter()
        .enumerate()
        .filter(|(_, x)| x.no_room)
        .enumerate()
    {
        let _ = write!(
            s,
            "{}{{\"id\":{},\"device\":\"{}\",\"path\":",
            if n > 0 { "," } else { "" },
            id,
            if x.tape { "tape" } else { "cdrom" }
        );
        json::string(s, &x.path);
        let _ = s.push_str("}");
    }
    // IDs taken off the bus (SCF-15, WEB-104f).
    let _ = s.push_str("],\"off\":[");
    for (n, (id, x, t)) in l
        .images
        .iter()
        .enumerate()
        .filter_map(|(id, x)| x.off.map(|t| (id, x, t)))
        .enumerate()
    {
        let _ = write!(
            s,
            "{}{{\"id\":{},\"device\":\"{}\",\"path\":",
            if n > 0 { "," } else { "" },
            id,
            device(t).code()
        );
        json::string(s, &x.path);
        let _ = s.push_str("}");
    }
    let _ = s.push_str("]},\"targets\":[");
    // Ascending ID order (WEB-81): each ID with the index of its target.
    let order =
        (0..16u8).filter_map(|id| targets.ids.iter().position(|&x| x == id).map(|i| (id, i)));
    for (n, (id, i)) in order.clone().enumerate() {
        if n > 0 {
            let _ = s.push_str(",");
        }
        let noted = l.images.get(usize::from(id)).unwrap_or(&NO_IMAGE);
        status::target(s, &target_info(&targets.targets[i], noted));
    }
    // The geometry of each open disk image, for the card model (WEB-107).
    l.geometry = [None; 8];
    for (id, i) in order.clone() {
        let mode = targets.targets[i].unit().mode_parameters();
        if let (Some(g), Some(slot)) = (
            mode.filter(|p| p.blocks > 0).and_then(|p| p.geometry),
            l.geometry.get_mut(usize::from(id)),
        ) {
            *slot = Some((g.sectors_per_track, g.heads));
        }
    }
    // The LUNs 1 to 7 served (WEB-104c, SCF-71).
    let _ = s.push_str("],\"luns\":[");
    for (n, &(id, lun)) in targets.luns.iter().enumerate() {
        let _ = write!(
            s,
            "{}{{\"id\":{},\"lun\":{},\"path\":",
            if n > 0 { "," } else { "" },
            id,
            lun
        );
        json::string(s, crate::media::image_path(id, lun).map_or(&[][..], |p| p));
        let _ = s.push_str("}");
    }
    // The overlays in use and the blocks they hold (DSK-112).
    let _ = s.push_str("],\"overlays\":[");
    let mut n = 0;
    for t in targets.targets.iter() {
        if let Unit::Disk(d) = t.unit()
            && let Some((blocks, kiosk)) = d.image().and_then(crate::overlays::held)
        {
            let _ = write!(
                s,
                "{}{{\"id\":{},\"lun\":{},\"blocks\":{},\"kiosk\":{}}}",
                if n > 0 { "," } else { "" },
                t.id(),
                t.lun(),
                blocks,
                kiosk
            );
            n += 1;
        }
    }
    let create_at = s.len();
    let _ = s.push_str("],\"create\":");
    super::images::progress_json(s);
    {
        let load_at = s[board_end..]
            .find(",\"load\":")
            .map_or(create_at, |i| board_end + i);
        let b = s.as_bytes();
        super::drive_files::STATE.store(
            spork_web::events::fnv1a(&b[..board_end])
                ^ spork_web::events::fnv1a(&b[load_at..create_at]).rotate_left(1),
            Ordering::Relaxed,
        );
    }
    let generation = l.generation.observe(s.as_bytes());
    let now = Instant::now().as_millis();
    let _ = s.push_str(",\"activity\":[");
    for (n, (id, i)) in order.enumerate() {
        if n > 0 {
            let _ = s.push_str(",");
        }
        let a = targets.targets[i].activity();
        status::activity(
            s,
            &ActivityInfo {
                id,
                commands: a.commands,
                checks: a.checks,
                faults: a.faults,
                last_opcode: a.last_opcode,
                at_ms: l.clock.observe(id, a.commands, now),
                bytes_in: a.bytes_in,
                bytes_out: a.bytes_out,
            },
        );
    }
    let st = &SPORK_SLOT_STATS;
    let _ = write!(
        s,
        "],\"slot\":{{\"checks\":{},\"removals\":{},\"reinits\":{}}},\
         \"main_stack_unused\":{},\"published_ms\":{},\"reloads\":{},\"gen\":{}",
        st[0].load(Ordering::Relaxed),
        st[3].load(Ordering::Relaxed),
        st[4].load(Ordering::Relaxed),
        crate::stack::unused(),
        now,
        l.reloads,
        generation
    );
}

/// An ID without a recorded image.
static NO_IMAGE: Noted = Noted {
    path: heapless::Vec::new(),
    source: None,
    no_room: false,
    tape: false,
    off: None,
};

/// Publishes the status snapshot and its generation. The card part is
/// read again when the slot saw a removal or reinit, or after a reload.
#[inline(never)]
pub fn publish(card: &Card, targets: &Targets) {
    let events = SPORK_SLOT_STATS[3].load(Ordering::Relaxed)
        + SPORK_SLOT_STATS[4].load(Ordering::Relaxed)
        + local().reloads;
    let shared = card.shared();
    on_idle_stack(None, || {
        let l = local();
        if l.card_events != Some(events) {
            block_on(card_part(shared, &mut l.card));
            l.card_events = Some(events);
        }
        let mut s = String::<SNAPSHOT_BYTES>::new();
        snapshot(l, targets, &mut s);
        SNAPSHOT.with(|snap| {
            snap.clear();
            let _ = snap.push_str(&s);
        });
        GENERATION.store(l.generation.value(), Ordering::Release);
    });
}

/// One piece of the image picker's background work while the bus is
/// free (WEB-161, WEB-163); `true` when it worked.
pub fn background(card: &Card) -> bool {
    super::images::background(card.shared())
}

/// A job or a log line from core 1 waits.
pub fn pending() -> bool {
    !JOBS.is_empty() || !NOTES.is_empty() || launch_pending()
}

/// A sector or a snapshot of the launch drive waits (USB-50).
fn launch_pending() -> bool {
    super::drive_files::pending()
}

/// Resolves when a job or a log line from core 1 arrives.
pub async fn wait() {
    poll_fn(|cx| {
        let job = JOBS.poll_ready_to_receive(cx).is_ready();
        let note = NOTES.poll_ready_to_receive(cx).is_ready();
        let job = job
            | super::drive_files::JOBS
                .poll_ready_to_receive(cx)
                .is_ready();
        if job || note {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await
}

/// Logs the lines from core 1; their buffer is off the jobs' stack paths
/// (PLT-154).
#[inline(never)]
fn log_notes() {
    while let Ok(line) = NOTES.try_receive() {
        log_info!("{}", line.as_str());
    }
}

/// Logs the lines from core 1 and runs the waiting job. Called from the
/// main loop while the bus is free; runs to the end before the loop goes
/// on. `true` when the job is a reload: the main loop then reloads the
/// card (`Card::reload`) and calls [`reloaded`].
#[inline(never)]
pub fn serve(card: &mut Card, targets: &mut Targets) -> bool {
    log_notes();
    super::drive_files::serve(card.shared());
    let Ok(job) = JOBS.try_receive() else {
        return false;
    };
    match job {
        Job::Upload { .. } => {
            serve_upload(card, targets, job);
            false
        }
        // The conversion's path is the deepest of the main stack (PLT-154):
        // it runs outside the frame of the other jobs.
        Job::Api {
            api:
                api @ (super::files::Api::ConvertPlan
                | super::files::Api::ConvertAsk
                | super::files::Api::ConvertRun
                | super::files::Api::ConvertRetry),
            qlen,
        } => {
            serve_convert(card, targets, api, qlen);
            false
        }
        job => serve_job(card, targets, job),
    }
}

/// Plans or runs a conversion (WEB-169) and publishes the state.
#[inline(never)]
fn serve_convert(card: &mut Card, targets: &mut Targets, api: super::files::Api, qlen: usize) {
    // SAFETY: core 0 holds the mailbox from receiving the job until DONE.
    let mb = unsafe { super::mailbox() };
    // A plan or a run restarts the board, whose start-up carries it out
    // (SCF-81, SCF-85, PLT-057b).
    let (done, restart) = super::files::serve_convert(card.shared(), api, mb, qlen);
    if restart {
        RESTARTING.store(true, core::sync::atomic::Ordering::Relaxed);
    }
    DONE.signal(done);
    local().card_events = None;
    publish(card, targets);
}

/// Runs any other job than an upload's piece or a conversion.
#[inline(never)]
fn serve_job(card: &mut Card, targets: &mut Targets, job: Job) -> bool {
    // WEB-171b: a job that only reads leaves the card's part of the
    // snapshot as it is.
    let reads_only = {
        use super::files::Api;
        matches!(
            job,
            Job::Api {
                api: Api::List | Api::Download | Api::UploadState,
                ..
            } | Job::ImagesState
                | Job::Board
                | Job::BoardCheck { .. }
        )
    };
    // SAFETY: core 0 holds the mailbox from receiving the job until DONE.
    let mb = unsafe { super::mailbox() };
    let done = match job {
        Job::Reload => {
            super::files::forget_part();
            log_info!("Web interface: reloading the configuration");
            return true;
        }
        Job::Restart => {
            log_info!("Web interface: restarting");
            DONE.signal(Done::default());
            // The answer leaves on core 1 while this core waits.
            crate::spin::cycles(embassy_rp::clocks::clk_sys_freq() / 10 * 3);
            crate::bcf::restart(crate::bcf::Restart::Normal)
        }
        Job::ImagesState => {
            let shared = card.shared();
            on_idle_stack(None, || super::images::state_job(shared, mb))
        }
        Job::CreateImage { len } => {
            let shared = card.shared();
            on_idle_stack(Some("Web blank image"), || {
                super::images::create_job(shared, mb, len)
            })
        }
        Job::CancelImage => super::images::cancel_job(mb),
        Job::BoardImport { len, apply, wifi } => {
            let (done, reload) = on_idle_stack(Some("Web board import"), || {
                super::form::board_import(mb, len, apply, wifi)
            });
            if reload {
                local().after_reload = Some(done);
                return true;
            }
            done
        }
        Job::BoardReset => {
            DONE.signal(Done::default());
            // The answer leaves on core 1 while this core waits.
            crate::spin::cycles(embassy_rp::clocks::clk_sys_freq() / 10 * 3);
            on_idle_stack(None, || run_board_reset())
        }
        Job::WifiFromCard => on_idle_stack(None, || super::form::wifi_from_card(mb)),
        Job::Api { api, qlen } => {
            use super::files::Api;
            let shared = card.shared();
            // The retry of a journal runs on the idle region inside
            // `files::serve` (PLT-154).
            let done = on_idle_stack(Some("Web files"), || {
                super::files::serve(shared, api, mb, qlen)
            });
            // A rename or deletion can change what names assign
            // (WEB-162, WEB-171); a conversion's end applies itself.
            // A deletion reloads when it removed references or ended.
            // Initiator mode presents no devices, so names and references
            // take effect at its next start (INI-008).
            let names = !crate::initiator::active();
            let reload = match api {
                Api::Rename => names && done.error.is_empty() && done.a & 1 != 0,
                Api::Delete => names && done.a & 1 != 0,
                Api::Overlay => done.error.is_empty() && done.a & 1 != 0,
                _ => false,
            };
            if reload {
                local().after_reload = Some(done);
                return true;
            }
            done
        }
        Job::Board => on_idle_stack(Some("Web board form"), || super::form::get(mb)),
        Job::BoardCheck { len } => {
            on_idle_stack(Some("Web board check"), || super::form::check(mb, len))
        }
        Job::BoardSave {
            len,
            rev,
            join,
            wifi,
        } => {
            let (done, reload) = on_idle_stack(Some("Web board save"), || {
                super::form::save(mb, len, rev, join, wifi)
            });
            if reload {
                local().after_reload = Some(done);
                return true;
            }
            done
        }
        job => {
            let shared = card.shared();
            let apply = matches!(job, Job::ConfigSave { apply: true, .. });
            let writes = matches!(
                job,
                Job::ConfigSave { .. } | Job::ConfigConvert | Job::ConfigDelete
            );
            let answers = targets.ids.iter().fold(0u16, |m, &id| m | 1 << id);
            let done = on_idle_stack(Some("Web card job"), || {
                run_card_job(shared, job, mb, answers)
            });
            if writes {
                super::images::files_changed();
            }
            if !done.error.is_empty() {
                // A formatted answer's job logs its error itself.
                if done.error != super::FORMATTED {
                    log_warn!("Web interface: {}", done.error);
                }
            } else if apply {
                local().after_reload = Some(done);
                return true;
            }
            done
        }
    };
    DONE.signal(done);
    if reads_only {
        return false;
    }
    // A changed configuration file shows in the snapshot.
    local().card_events = None;
    publish(card, targets);
    false
}

/// Writes a piece of an upload (WEB-170) and answers it; publishes the
/// state after a request's last piece.
#[inline(never)]
fn serve_upload(card: &mut Card, targets: &mut Targets, job: Job) {
    let Job::Upload {
        qlen,
        half,
        len,
        at,
        last,
        sent,
    } = job
    else {
        return;
    };
    let start = embassy_time::Instant::now().as_micros();
    super::PIECE_PICKUP_US.store(
        u32::try_from(start.saturating_sub(sent)).unwrap_or(u32::MAX),
        Ordering::Relaxed,
    );
    // SAFETY: core 0 holds the query's part and the piece's half from
    // receiving the job until DONE; core 1 fills the other half.
    let (front, data) = unsafe {
        (
            super::mailbox_part(0, spork_web::upload::QUERY_MAX),
            super::mailbox_part(half, len),
        )
    };
    let shared = card.shared();
    let done = on_idle_stack(None, || {
        super::files::upload_piece(shared, front, data, qlen, at, last)
    });
    DONE.signal(done);
    if last || !done.error.is_empty() {
        local().card_events = None;
        publish(card, targets);
    }
}

/// Ends the reload job [`serve`] handed to the main loop.
#[inline(never)]
pub fn restarting(targets: &Targets) {
    RESTARTING.store(true, core::sync::atomic::Ordering::Relaxed);
    let done = local().after_reload.take().unwrap_or(Done {
        a: targets.ids.len() as u64,
        ..Done::default()
    });
    // The answer leaves on core 1 while the bus loop waits before the
    // restart (`boot::restart_pending`).
    DONE.signal(done);
}

/// The board restarts after the answer being sent (WEB-132, PLT-057b).
static RESTARTING: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

/// Answers carry `X-Spork-Restarting` from here on.
pub fn restarting_now() -> bool {
    RESTARTING.load(core::sync::atomic::Ordering::Relaxed)
}

/// An answer that says the board restarts has reached the client
/// (its data acknowledged), so the restart may come (WEB-132).
static ANSWER_SENT: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

/// The HTTP worker sent an answer while a restart is pending.
pub fn answer_sent() {
    ANSWER_SENT.store(true, core::sync::atomic::Ordering::Relaxed);
}

/// Core 0 before a restart to load: a restart the web interface asked
/// for waits until its answer has reached the client, at most 3 s;
/// another waits 0.3 s for answers that leave meanwhile. A fixed 0.3 s
/// lost the answer over WiFi at times, and the client waited for its
/// timeout (the rig's card mode suite, 60 s).
pub fn wait_before_restart() {
    let t = embassy_time::Instant::now();
    let limit = if restarting_now() {
        embassy_time::Duration::from_secs(3)
    } else {
        embassy_time::Duration::from_millis(300)
    };
    while t.elapsed() < limit {
        if restarting_now() && ANSWER_SENT.load(core::sync::atomic::Ordering::Relaxed) {
            // The FIN and the client's last ACK follow at once.
            crate::spin::cycles(embassy_rp::clocks::clk_sys_freq() / 20);
            return;
        }
        crate::spin::cycles(embassy_rp::clocks::clk_sys_freq() / 1000);
    }
}

fn failed(error: &'static str) -> Done {
    Done {
        error,
        ..Done::default()
    }
}

type FsError = spork_fs::Error<<SdHandle as BlockDevice>::Error>;

/// What ID `id` has on the bus, for the card model (WEB-104).
fn present(id: u8, answers: u16) -> spork_config::card_form::Present<'static> {
    let l = local();
    let n = l.images.get(usize::from(id)).unwrap_or(&NO_IMAGE);
    let ram = crate::bcf::board()
        .ramdisk(crate::HW)
        .is_some_and(|r| r.id == id);
    let answers = answers & 1 << id != 0;
    spork_config::card_form::Present {
        answers,
        path: &n.path,
        by_name: n.source == Some(Origin::Name),
        ram,
        // The whole card (CFG-110) answers with the RAW fallback's slot,
        // which has no source, or with no slot on a card without a file
        // system (BCF-47).
        passthrough: answers && !ram && n.source.is_none(),
        no_room: n.no_room,
        off: n.off.is_some(),
        geometry: l.geometry.get(usize::from(id)).copied().flatten(),
    }
}

/// Resets the board configuration in a frame of its own, as
/// [`run_card_job`] does.
#[inline(never)]
fn run_board_reset() -> ! {
    block_on(crate::bcf::files::reset("web interface"))
}

/// Runs [`card_job`] in a frame of its own: its future takes several KiB,
/// which the other jobs of [`serve_job`] have for their own work (PLT-154).
#[inline(never)]
fn run_card_job(shared: &'static SharedCard, job: Job, mb: &mut [u8], answers: u16) -> Done {
    block_on(card_job(shared, job, mb, answers))
}

async fn card_job(shared: &'static SharedCard, job: Job, mb: &mut [u8], answers: u16) -> Done {
    let mut dev = SdHandle(shared);
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return failed("no SD card");
    }
    let Ok(vol) = Volume::mount(&mut dev).await else {
        return failed("the SD card has no file system");
    };
    match job {
        Job::LogFile { offset } => match read_tail(&vol, &mut dev, LOG, offset, mb).await {
            Ok(Some((off, size, n))) => Done {
                len: n,
                a: off,
                b: size,
                ..Done::default()
            },
            Ok(None) => failed("no log.txt on the card"),
            Err(_) => failed("reading log.txt failed"),
        },
        Job::ConfigGet(ConfigFile::Converted) => {
            let mut done = super::form::card_converted(&vol, &mut dev, mb).await;
            done.a = u64::from(exists(&vol, &mut dev, TOML).await) | 2;
            done
        }
        Job::ConfigGet(which) => {
            let toml = exists(&vol, &mut dev, TOML).await;
            let ini = exists(&vol, &mut dev, INI).await;
            let file = match which {
                ConfigFile::Toml => toml.then_some((TOML, 1)),
                ConfigFile::Ini => ini.then_some((INI, 2)),
                ConfigFile::Active if toml => Some((TOML, 1)),
                ConfigFile::Active | ConfigFile::Converted => ini.then_some((INI, 2)),
            };
            let mut done = Done {
                a: u64::from(toml) | u64::from(ini) << 1,
                ..Done::default()
            };
            if let Some((name, code)) = file {
                match read_tail(&vol, &mut dev, name, Some(0), mb).await {
                    Ok(Some((_, _, n))) => {
                        done.len = n;
                        // The revision of spork.toml (WEB-116) above the
                        // file's code.
                        let rev = if name == TOML {
                            super::form::revision(Some(&mb[..n]))
                        } else {
                            0
                        };
                        done.b = code | u64::from(rev) << 8;
                        // Passwords never leave the board (WEB-111).
                        if name == TOML {
                            done.len =
                                spork_config::form::hide_card_secrets(mb, n, None).unwrap_or(n);
                            spork_config::form::hide_ini_secrets(&mut mb[..done.len]);
                        } else {
                            spork_config::form::hide_ini_secrets(&mut mb[..n]);
                        }
                    }
                    _ => return failed("reading the configuration failed"),
                }
            }
            done
        }
        Job::ConfigCheck { len, at } => {
            super::form::card_check(&vol, &mut dev, mb, len, at, &|id| present(id, answers)).await
        }
        Job::ConfigSave { len, rev, at, .. } => {
            let present = |id| present(id, answers);
            super::form::card_save(&vol, &mut dev, mb, len, rev, at, &present).await
        }
        Job::ConfigConvert => super::form::card_convert(&vol, &mut dev, mb).await,
        Job::Images { len, from } => super::form::images(&vol, &mut dev, mb, len, from).await,
        Job::ConfigDelete => match vol.remove(&mut dev, TOML).await {
            Ok(()) | Err(spork_fs::Error::NotFound) => {
                log_info!("Web interface: spork.toml removed");
                Done::default()
            }
            Err(e) => {
                log_warn!("Removing spork.toml failed: {:?}", e);
                failed("removing spork.toml failed")
            }
        },
        Job::ImagesState
        | Job::CreateImage { .. }
        | Job::CancelImage
        | Job::BoardImport { .. }
        | Job::BoardReset
        | Job::WifiFromCard => failed("not a card job"),
        Job::Reload
        | Job::Restart
        | Job::Board
        | Job::BoardCheck { .. }
        | Job::BoardSave { .. }
        | Job::Api { .. }
        | Job::Upload { .. } => failed("not a card job"),
    }
}

/// Reads the file `name` from `offset` (the last mailbox-full when `None`)
/// into `buf`: the offset, the file size and the bytes read; `None` when
/// the file is missing.
async fn read_tail(
    vol: &Volume,
    dev: &mut SdHandle,
    name: &[u8],
    offset: Option<u64>,
    buf: &mut [u8],
) -> Result<Option<(u64, u64, usize)>, FsError> {
    let entry = match vol.lookup(dev, name).await {
        Ok(Some(e)) if !e.attributes.is_dir() => e,
        Ok(_) | Err(spork_fs::Error::NotFound) => return Ok(None),
        Err(e) => return Err(e),
    };
    let size = entry.size;
    let off = offset
        .unwrap_or(size.saturating_sub(MAILBOX_BYTES as u64))
        .min(size);
    let n = ((size - off) as usize).min(buf.len());
    let file: File<{ crate::storage::EXTENTS }> = File::open(vol, dev, &entry).await?;
    file.read(dev, off, &mut buf[..n]).await?;
    Ok(Some((off, size, n)))
}
