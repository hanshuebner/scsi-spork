//! The simulated board: SD card, board configuration, targets with their
//! counters, the RAM log, WiFi, the RAM region of BCF-48 and WEB-25 and the link,
//! with the status snapshot and its state generation (WEB-70).
//!
//! Everything sits behind one lock, as the firmware's core 0 serves one
//! job at a time. A ticker moves time on every 100 ms: joins, blank
//! images, free-space counts, activity and restarts.

use core::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use spork_config::board::{self, BoardConfig, CardLines, CardWifi, Hw, Key, Val};
use spork_config::discovery::{self, Event, Hardware, Source};
use spork_config::identity::{Platform, identity};
use spork_config::settings::{Board, Diagnostic, Settings};
use spork_config::toml::Document;
use spork_config::{DeviceType, Ini, convert};
use spork_log::{Line, Ring, Text};
use spork_web::events::Generation;
use spork_web::status::{
    self, ActivityClock, ActivityInfo, Agreement, BoardInfo, Capacity, Device, KeySource, Medium,
    Origin, RamDiskInfo, TargetInfo,
};

use crate::card::{self, Card, Volume};
use crate::json::Cap;
use crate::{Chip, Link, Options};

/// The v2 board: 8 IDs, narrow bus.
pub const BOARD: Board = Board {
    ids: 8,
    max_width: 0,
    cd_audio_default: true,
};

pub const PLATFORM: Platform<'static> = Platform {
    apple_disk_product: b"scsi-spork Pico",
    revision: b"2026",
};

/// What the status reports as the firmware's commit.
pub const COMMIT: &str = "0000000000";
/// The firmware's name (PLT-001a): the simulator names itself a
/// development build.
pub const VERSION: &str = "dev-0000000000";

/// Bytes of the status snapshot (`firmware/src/web/mod.rs`).
pub const SNAPSHOT_BYTES: usize = 4096;
/// Bytes of the RAM log (PLT-070).
const RING_BYTES: usize = 16 * 1024;
/// Bytes of `spork.toml` read at a load (SCF-5).
const CONFIG_BYTES: usize = 16 * 1024;
/// Bytes of `bluescsi.ini` read (CFG-006).
const INI_BYTES: usize = 4096;
/// The longest board configuration text (BCF-2).
pub const TEXT_MAX: usize = spork_config::board_flash::MAX_PAYLOAD;

/// The reasons a join fails (NET-13), then the chip faults that turn
/// WiFi off: `firmware/src/wifi/link.rs`.
pub const WHYS: [&str; 7] = [
    "network not found",
    "authentication failed; check [wifi] password and [wifi] security",
    "connection failed",
    "no answer within 30 s; check [wifi] security",
    "the password must have 8 to 63 characters or be a 64-digit hexadecimal key",
    "the WiFi chip did not answer",
    "the WiFi chip did not start (firmware or configuration)",
];

/// An HTTP answer.
#[derive(Debug)]
pub struct Reply {
    pub status: &'static str,
    pub ctype: &'static str,
    /// Further header lines, each ending in CRLF.
    pub extra: String,
    pub body: Vec<u8>,
    /// The connection stays open for the next request (WEB-16, WEB-170).
    pub keep: bool,
}

impl Reply {
    pub fn json(status: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Reply {
            status,
            ctype: "application/json",
            extra: String::new(),
            body: body.into(),
            keep: false,
        }
    }

    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self::json("200 OK", body)
    }

    /// `{"error":"<msg>"}`, the message written as it is, as the
    /// firmware does.
    pub fn error(status: &'static str, msg: &str) -> Self {
        Self::json(status, format!("{{\"error\":\"{msg}\"}}"))
    }

    pub fn text(status: &'static str, ctype: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Reply {
            status,
            ctype,
            extra: String::new(),
            body: body.into(),
            keep: false,
        }
    }
}

/// The timing of an upload request's pieces as the firmware reports it
/// (WEB-170): the simulator's pieces are picked up at once, and their
/// write time is the time of the simulated job.
#[derive(Clone, Copy, Debug, Default)]
pub struct UploadStats {
    pub bytes: u64,
    pub ms: u64,
    pub pieces: u32,
    pub write_us_sum: u64,
    pub write_us_max: u32,
}

impl UploadStats {
    /// `"upload":{…}` for the status.
    pub fn json(&self, w: &mut impl std::fmt::Write) {
        let _ = write!(
            w,
            "\"upload\":{{\"bytes\":{},\"ms\":{},\"pieces\":{},\"pickup_us_avg\":0,\
             \"pickup_us_max\":0,\"write_us_avg\":{},\"write_us_max\":{},\"wait_ms\":0}}",
            self.bytes,
            self.ms,
            self.pieces,
            self.write_us_sum / u64::from(self.pieces.max(1)),
            self.write_us_max
        );
    }
}

/// [`Done::error`] of a job whose JSON carries its error, as the
/// firmware's `FORMATTED`.
pub const FORMATTED: &str = "\u{1}";

/// The answer of a job: its JSON, or an error with or without JSON.
#[derive(Debug, Default)]
pub struct Done {
    pub body: String,
    pub error: String,
}

impl Done {
    pub fn ok(body: String) -> Self {
        Done {
            body,
            error: String::new(),
        }
    }

    pub fn failed(error: &str) -> Self {
        Done {
            body: String::new(),
            error: error.into(),
        }
    }

    /// Answers as `answer_job` of `firmware/src/web/http.rs`: the JSON,
    /// or with an error `status` and the JSON with `"error"` added.
    pub fn answer(self, status: &'static str) -> Reply {
        if self.error.is_empty() {
            return Reply::ok(self.body);
        }
        if self.error == FORMATTED {
            return Reply::json(status, self.body);
        }
        let mut b = self.body;
        if b.is_empty() {
            b.push_str("{\"error\":\"");
        } else {
            b.pop();
            b.push_str(",\"error\":\"");
        }
        b.push_str(&self.error);
        b.push_str("\"}");
        Reply::json(status, b)
    }
}

/// What holds the RAM region of BCF-48 (WEB-25, `firmware/src/region.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Unused,
    RamDisk,
    Wifi,
    Usb,
}

impl Use {
    pub fn name(self) -> &'static str {
        match self {
            Use::Unused => "nothing",
            Use::RamDisk => "the RAM disk",
            Use::Wifi => "WiFi",
            Use::Usb => "the USB network link",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Use::Unused => "none",
            Use::RamDisk => "ramdisk",
            Use::Wifi => "wifi",
            Use::Usb => "usb",
        }
    }
}

const OFF: [&str; 4] = [
    "",
    "turned off in the board settings",
    "the web interface is turned off",
    "this module has no WiFi chip",
];

/// The region: the use it has since boot, the use the saved board
/// configuration gives it at the next boot, and why it is unused.
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub now: Use,
    pub next: Use,
    off: usize,
}

/// The board configuration on the board's flash (BCF-2 to BCF-6).
pub struct BoardStore {
    pub cfg: BoardConfig,
    /// The stored text; `None` before the first save.
    pub(crate) stored: Option<Vec<u8>>,
    pub saves: u32,
    revision: u32,
    /// A change waits to be saved; `true` writes the text anew.
    pending: Option<bool>,
    /// A copy was loaded at boot, with this many problems.
    loaded: Option<u32>,
}

/// The card configuration's board keys from its last load (BCF-32,
/// BCF-34).
pub struct CardInfo {
    pub file: &'static str,
    pub lines: CardLines,
    pub wifi: CardWifi,
}

/// An ID with an image switch: its images, open and closed, and whether a
/// bus reset follows the switch.
type Switched = (u8, [Vec<u8>; 2], bool);

/// The medium of a target, owned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedMedium {
    File {
        path: Vec<u8>,
        origin: Origin,
        read_only: bool,
    },
    Sectors {
        first: u64,
        last: u64,
        read_only: bool,
    },
    Passthrough {
        read_only: bool,
    },
    Ram,
    /// The ROM drive in the flash (DSK-45).
    Rom,
    Ejected,
}

impl OwnedMedium {
    fn view(&self) -> Medium<'_> {
        match self {
            OwnedMedium::File {
                path,
                origin,
                read_only,
            } => Medium::File {
                path,
                origin: *origin,
                read_only: *read_only,
            },
            OwnedMedium::Sectors {
                first,
                last,
                read_only,
            } => Medium::Sectors {
                first: *first,
                last: *last,
                read_only: *read_only,
            },
            OwnedMedium::Passthrough { read_only } => Medium::Passthrough {
                read_only: *read_only,
            },
            OwnedMedium::Ram => Medium::Ram,
            OwnedMedium::Rom => Medium::Rom,
            OwnedMedium::Ejected => Medium::Ejected,
        }
    }
}

/// Counters of one target (WEB-84).
#[derive(Clone, Copy, Debug, Default)]
pub struct Counters {
    pub commands: u32,
    pub checks: u32,
    pub faults: u32,
    pub last_opcode: u8,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub initiators: u16,
}

/// A target on the bus.
#[derive(Clone, Debug)]
pub struct Target {
    pub id: u8,
    pub device: Device,
    pub vendor: [u8; 8],
    pub product: [u8; 16],
    pub revision: [u8; 4],
    pub medium: OwnedMedium,
    pub capacity: Capacity,
    pub agreement: Agreement,
    pub counters: Counters,
    pub removable: bool,
    /// The medium before an eject, for the control page's insert.
    pub ejected: Option<OwnedMedium>,
}

/// The image of an ID as loaded: its path and how it was found.
#[derive(Clone, Debug, Default)]
pub struct Noted {
    pub path: Vec<u8>,
    pub source: Option<Origin>,
    /// `enabled = false` took the ID off the bus (SCF-15).
    pub off: Option<DeviceType>,
}

/// The card's free space (WEB-161).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Free {
    Unknown,
    /// Counting ends at this moment.
    Counting(Instant),
    Known(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Writing,
    Done,
    Cancelled,
    Failed(&'static str),
}

/// A blank image being written (WEB-163).
#[derive(Clone, Debug)]
pub struct Create {
    pub path: String,
    pub size: u64,
    pub done: u64,
    pub phase: Phase,
    pub cancel: bool,
}

/// A network the fake scan finds.
#[derive(Clone, Debug)]
pub struct Network {
    pub ssid: String,
    pub rssi: i32,
    pub channel: u8,
    pub security: &'static str,
}

/// The WiFi link (`firmware/src/wifi/link.rs`): state 0 off, 1 joining,
/// 2 joined, 3 failed and waiting, 4 on without a network, 5 off after a
/// chip fault.
#[derive(Clone, Debug)]
pub struct Wifi {
    pub ready: bool,
    pub state: u8,
    pub why: u8,
    pub ssid: String,
    pub ip: [u8; 4],
    pub rssi: i32,
    pub serving: bool,
    pub ioctl_errors: u32,
    /// A join in progress ends at this moment.
    join_at: Option<Instant>,
    /// A failed join is tried again at this moment (WEB-33).
    retry_at: Option<Instant>,
    /// Joins fail with this reason (control page).
    pub fail: Option<u8>,
    /// The networks the scan finds: `default`, `none` or `many`.
    pub networks: String,
    passphrase: String,
    /// The start-up scan's answer on the RP2040's USB link (WEB-155a).
    pub boot_scan: Option<String>,
}

/// The control page's settings.
#[derive(Clone, Debug, Default)]
pub struct Control {
    /// The link answers nothing until then (a restart).
    pub down_until: Option<Instant>,
    /// The cable is pulled: the link answers nothing.
    pub unplugged: bool,
    /// Requests to `/api/` get no answer until then; the page itself
    /// loads (TST-8).
    pub api_down_until: Option<Instant>,
    /// Every answer waits this long.
    pub slow_ms: u64,
    /// Requests that need core 0 wait this long for a free bus.
    pub busy_ms: u64,
    /// Percent of requests closed without an answer.
    pub drop_percent: u32,
    /// SCSI commands run on the targets.
    pub activity: bool,
    /// Log lines appear by themselves.
    pub chatter: bool,
    restart_at: Option<Instant>,
    /// Restarts with factory defaults (BCF-70).
    reset_board: bool,
}

/// The simulated board.
pub struct Sim {
    pub opts: Options,
    pub hw: Hw,
    pub ctl: Control,
    pub scenario: String,
    pub boot_id: u32,
    booted: Instant,
    ring: Ring<RING_BYTES>,
    generation: Generation,
    pub gen_value: u32,
    snapshot: String,
    pub card: Option<Card>,
    /// The card last pulled, for the control page's insert.
    pub pulled: Option<Card>,
    pub board: BoardStore,
    pub card_info: Option<CardInfo>,
    pub targets: Vec<Target>,
    pub noted: [Noted; 8],
    /// Configuration problems of the last load (SCF-10).
    load_messages: u32,
    pub no_images: bool,
    /// The IDs the image switch selects the image of (DSK-120).
    switched: Vec<Switched>,
    /// Initiator mode (WEB-176).
    pub initiator: Option<crate::initiator::Initiator>,
    /// The card is presented whole or by range: `log.txt` is not
    /// written.
    raw: bool,
    reloads: u32,
    hosts: u16,
    bus_resets: u32,
    slot: [u32; 3],
    clock: ActivityClock,
    /// The time of day from the browser (PLT-191a): UTC milliseconds at
    /// `booted`, while set since the last restart.
    time_base: Option<i64>,
    pub wifi: Wifi,
    pub region: Region,
    pub free: Free,
    pub create: Option<Create>,
    pub http_requests: u32,
    rng: u64,
    /// The card changed since the state directory was written.
    dirty: bool,
    last_persist: Instant,
    last_slot: Instant,
    last_chatter: Instant,
    /// The web password the WiFi link asks for (WEB-32).
    served_password: Vec<u8>,
    /// The card mode of the last load (SCF-53).
    pub mode: spork_config::settings::CardMode,
    /// What discovery gave each ID at the last load.
    pub slots: Vec<Option<discovery::Slot>>,
    /// A card conversion and its outcome (SCF-85, WEB-145).
    pub conv: crate::files::Conversion,
    /// Bytes received, size and start of each unfinished upload, until
    /// a restart or a card change (WEB-170, OQ-WEB-20).
    pub uploads: std::collections::BTreeMap<String, (u64, u64, std::time::Instant)>,
    /// The figures of the last upload request (WEB-170).
    pub upload_stats: UploadStats,
    /// The ROM drive in the board's flash (DSK-44).
    pub rom: crate::rom::RomSim,
    /// The firmware update (WEB-172f, PLT-115).
    pub fw: crate::update::FwSim,
}

/// Paths the card model refers to live as long as the program: each one
/// is kept once.
fn intern(p: &[u8]) -> &'static [u8] {
    static KEPT: Mutex<Vec<&'static [u8]>> = Mutex::new(Vec::new());
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = kept.iter().find(|k| **k == p) {
        return k;
    }
    let k: &'static [u8] = Box::leak(p.to_vec().into_boxed_slice());
    kept.push(k);
    k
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

fn is_disk(t: DeviceType) -> bool {
    matches!(
        t,
        DeviceType::Fixed
            | DeviceType::Removable
            | DeviceType::Floppy
            | DeviceType::MagnetoOptical
            | DeviceType::Zip100
    )
}

fn removable(t: DeviceType) -> bool {
    !matches!(t, DeviceType::Fixed)
}

/// The board keys that apply when the targets are set up again; the
/// others after a restart (`firmware/src/bcf/cmd.rs`).
pub fn reloads(k: Key) -> bool {
    matches!(
        (k.def().table, k),
        ("ramdisk" | "passthrough", _)
            | (
                "system",
                Key::InvertStatusLed
                    | Key::DisableStatusLed
                    | Key::ScaModelLedEnable
                    | Key::Debug
                    | Key::DisableI2c,
            )
    )
}

fn networks(kind: &str) -> Vec<Network> {
    let n = |ssid: &str, rssi, channel, security| Network {
        ssid: ssid.into(),
        rssi,
        channel,
        security,
    };
    let mut list = match kind {
        "none" => Vec::new(),
        "many" => (0..24)
            .map(|i| {
                let sec = [
                    "wpa2",
                    "wpa3-wpa2",
                    "open",
                    "wpa3",
                    "wpa",
                    "wep",
                    "enterprise",
                ][i % 7];
                n(
                    &format!("network-{i:02}"),
                    -40 - (i as i32) * 2,
                    [1, 6, 11, 36, 44][i % 5],
                    sec,
                )
            })
            .collect(),
        _ => vec![
            n("lab", -48, 6, "wpa2"),
            n("Büro 2.4", -61, 1, "wpa3-wpa2"),
            n("corp", -66, 44, "enterprise"),
            n("Nachbarn", -72, 36, "wpa3"),
            n("legacy", -77, 9, "wpa"),
            n("café-guest", -80, 11, "open"),
            n("old-printer", -86, 3, "wep"),
        ],
    };
    list.sort_by_key(|x| -x.rssi);
    list
}

impl Sim {
    pub fn new(opts: Options) -> Self {
        let hw = Hw {
            ids: BOARD.ids,
            ramdisk_max: opts.chip.ramdisk_max(),
        };
        let seed = if opts.seed != 0 {
            opts.seed
        } else {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_nanos() as u64)
                | 1
        };
        let scenario = opts.scenario.clone();
        let mut card = card::scenario(&scenario)
            .unwrap_or_else(|| card::scenario("disks").expect("the default scenario exists"));
        let mut board_text = opts.board.clone();
        if let Some(dir) = &opts.state {
            let card_dir = dir.join("card");
            if card_dir.is_dir()
                && let Ok(c) = card::from_dir(&card_dir)
            {
                card = Some(c);
            }
            if let Ok(t) = std::fs::read(dir.join("board.toml")) {
                board_text = Some(t);
            }
        }
        let now = Instant::now();
        let mut sim = Sim {
            hw,
            ctl: Control::default(),
            scenario,
            initiator: opts
                .initiator
                .map(|auto| crate::initiator::Initiator::new(auto, opts.initiator_at)),
            boot_id: 0,
            booted: now,
            ring: Ring::new(),
            generation: Generation::new(),
            gen_value: 0,
            snapshot: String::new(),
            card,
            pulled: None,
            board: BoardStore {
                cfg: BoardConfig::new(),
                stored: None,
                saves: 0,
                revision: 1,
                pending: None,
                loaded: None,
            },
            card_info: None,
            targets: Vec::new(),
            noted: Default::default(),
            load_messages: 0,
            no_images: false,
            switched: Vec::new(),
            raw: false,
            reloads: 0,
            hosts: 0,
            bus_resets: 0,
            slot: [0; 3],
            clock: ActivityClock::new(),
            time_base: None,
            wifi: Wifi {
                ready: false,
                state: 0,
                why: 0,
                ssid: String::new(),
                ip: [0; 4],
                rssi: 0,
                serving: false,
                ioctl_errors: 0,
                join_at: None,
                retry_at: None,
                fail: None,
                networks: "default".into(),
                passphrase: String::new(),
                boot_scan: None,
            },
            region: Region {
                now: Use::Unused,
                next: Use::Unused,
                off: 0,
            },
            free: Free::Unknown,
            create: None,
            http_requests: 0,
            rng: seed,
            dirty: false,
            last_persist: now,
            last_slot: now,
            last_chatter: now,
            served_password: Vec::new(),
            mode: Default::default(),
            slots: vec![None; 16],
            conv: Default::default(),
            uploads: Default::default(),
            upload_stats: UploadStats::default(),
            rom: Default::default(),
            fw: crate::update::FwSim::running(opts.version.clone()),
            opts,
        };
        if let Some(t) = board_text {
            sim.board.saves = 1;
            sim.board.stored = Some(t);
        }
        if let Some(on) = sim.opts.update_check {
            sim.answer_update_check(on);
        }
        sim.boot();
        sim
    }

    pub fn random(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    pub fn shared_ram(&self) -> bool {
        self.opts.chip == Chip::Rp2040
    }

    pub fn uptime_ms(&self) -> u64 {
        self.booted.elapsed().as_millis() as u64
    }

    pub fn mailbox(&self) -> usize {
        self.opts.chip.mailbox()
    }

    pub fn workers(&self) -> usize {
        match (self.opts.workers, self.opts.link) {
            (0, Link::Usb) => self.opts.chip.usb_workers(),
            (0, Link::Wifi) => 2,
            (n, _) => n,
        }
    }

    pub fn volume(&self) -> Option<&Volume> {
        self.card.as_ref().and_then(|c| c.volume.as_ref())
    }

    pub fn volume_mut(&mut self) -> Option<&mut Volume> {
        self.dirty = true;
        self.card.as_mut().and_then(|c| c.volume.as_mut())
    }

    /// The unique name, `spork-` and the last four hex digits of the
    /// board's unique ID (WEB-41).
    pub fn unique_name(&self) -> String {
        "spork-b3c4".into()
    }

    // -----------------------------------------------------------------
    // The text log.

    pub fn log(&mut self, msg: &str) {
        let mut line = Line::<256>::new();
        let _ = line.write_str(msg);
        line.finish();
        self.ring.push(line.bytes());
        let attached = !self.raw;
        if attached && let Some(v) = self.card.as_mut().and_then(|c| c.volume.as_mut()) {
            v.append("log.txt", line.bytes());
        }
    }

    pub fn log_end(&self) -> u64 {
        self.ring.end()
    }

    /// The RAM log from `from` into at most `max` bytes (`console_read`).
    pub fn log_read(&self, from: u64, max: usize) -> (u64, Vec<u8>) {
        let at = self.ring.resume(from);
        let mut out = vec![0u8; max];
        let n = self.ring.read(at, &mut out);
        out.truncate(n);
        (at, out)
    }

    // -----------------------------------------------------------------
    // Start-up.

    /// Starts the board: a new boot identifier, the RAM log from the
    /// start, the board configuration from the flash, the region, WiFi,
    /// and the card's configuration and images.
    pub fn boot(&mut self) {
        self.boot_id = (self.random() >> 16) as u32;
        self.booted = Instant::now();
        self.ring = Ring::new();
        self.generation = Generation::new();
        self.gen_value = 0;
        self.snapshot.clear();
        self.http_requests = 0;
        self.hosts = 0;
        self.bus_resets = 1;
        self.slot = [0; 3];
        self.clock = ActivityClock::new();
        self.time_base = None;
        self.reloads = 0;
        self.targets.clear();
        self.noted = Default::default();
        self.free = Free::Unknown;
        self.create = None;
        self.board.pending = None;
        self.fw_boot();
        let chip = self.opts.chip;
        self.log(&format!(
            "scsi-spork {}, web simulator, {} at {} MHz",
            self.fw.version,
            chip.name(),
            chip.clock_khz() / 1000
        ));
        self.log(&format!(
            "Board: v2 Desktop 50-pin, {} module {}",
            chip.name(),
            if self.opts.wifi_chip {
                "with WiFi (CYW43439)"
            } else {
                "without WiFi"
            }
        ));
        self.load_board();
        self.decide_region();
        self.start_wifi();
        self.load_card();
        self.fw_startup();
        self.publish();
    }

    /// Reads the stored board configuration (BCF-5, BCF-90).
    fn load_board(&mut self) {
        let Some(text) = self.board.stored.clone() else {
            self.board.cfg = BoardConfig::new();
            self.board.loaded = None;
            self.log("Board configuration empty, using defaults");
            return;
        };
        let mut buf = text.clone();
        let mut msgs = Vec::new();
        let mut problems = 0u32;
        let doc = Document::parse(&mut buf, |e| {
            problems += 1;
            msgs.push(format!("Board configuration: line {e}"))
        });
        let c = BoardConfig::from_toml(&doc, self.hw, |d| {
            problems += u32::from(d.is_problem());
            msgs.push(format!("Board configuration: {d}"))
        });
        self.board.cfg = c;
        self.board.loaded = Some(problems);
        for m in msgs {
            self.log(&m);
        }
        self.served_password = self.stored_web_password();
        let n = self.board.cfg.count();
        let saves = self.board.saves;
        self.log(&format!("Board configuration: {n} keys, save {saves}"));
        for k in Key::ALL {
            let Some(v) = self.board.cfg.get(k) else {
                continue;
            };
            if board::default_value(k, self.hw) == Some(v) {
                continue;
            }
            let d = k.def();
            let line = if d.secret && matches!(v, Val::Str(s) if !s.is_empty()) {
                format!("-- {} = (set) (board)", d.name)
            } else {
                format!("-- {} = {} (board)", d.name, board::Toml(k, v))
            };
            self.log(&line);
        }
    }

    /// The use `board` gives the region (`firmware/src/region.rs`).
    fn choose(&self, b: &BoardConfig) -> (Use, usize) {
        let rp2350 = self.opts.chip == Chip::Rp2350;
        if b.ramdisk(self.hw).is_some() {
            return (Use::RamDisk, 0);
        }
        if self.opts.wifi_chip && (b.has_wifi() || rp2350) {
            return (Use::Wifi, 0);
        }
        if rp2350 {
            return (Use::Unused, 3);
        }
        let on = |k| !matches!(b.value(k, self.hw), Some(Val::Bool(false)));
        if !on(Key::WebEnabled) {
            (Use::Unused, 2)
        } else if !on(Key::WebUsb) {
            (Use::Unused, 1)
        } else {
            (Use::Usb, 0)
        }
    }

    fn decide_region(&mut self) {
        let (u, off) = self.choose(&self.board.cfg.clone());
        self.region = Region {
            now: u,
            next: u,
            off,
        };
        let link = self.board.cfg.wifi(self.hw).map(|l| l.serves_web());
        if !self.opts.wifi_chip && link.is_some() {
            self.log("WiFi off: [wifi] ssid is set, but this module has no WiFi chip");
        }
        if self.opts.wifi_chip {
            match link {
                None => self.log("WiFi: no [wifi] ssid on the board"),
                Some(false) => self.log("WiFi waits for [web] password; chip off"),
                Some(true) => {}
            }
            if u == Use::RamDisk && link.is_some() {
                let id = self.board.cfg.ramdisk(self.hw).map_or(0, |r| r.id);
                self.log(&format!(
                    "WiFi off: the RAM disk at SCSI ID {id} holds the RAM WiFi needs; unset ramdisk.id for WiFi (BCF-48)"
                ));
            }
        }
        if off == 1 || off == 2 {
            self.log(&format!("USB network link off: {}", OFF[off]));
        }
        let words = self.opts.chip.region_words();
        self.log(&format!("The {words} RAM region goes to {}", u.name()));
    }

    /// After a change of the board configuration: the use the region
    /// goes to after a restart (BCF-48, WEB-25).
    pub(crate) fn board_changed(&mut self) {
        let (u, _) = self.choose(&self.board.cfg.clone());
        if self.region.next == u {
            return;
        }
        self.region.next = u;
        let words = self.opts.chip.region_words();
        if u == self.region.now {
            self.log(&format!("The {words} RAM region stays with {}", u.name()));
        } else {
            self.log(&format!(
                "The {words} RAM region goes to {} after a restart; {} holds it now",
                u.name(),
                self.region.now.name()
            ));
        }
    }

    /// Why the USB link is off (WEB-25); `None` while it runs.
    pub fn usb_off(&self) -> Option<&'static str> {
        if self.opts.chip == Chip::Rp2350 {
            return None;
        }
        match self.region.now {
            Use::Usb => None,
            Use::RamDisk => Some("the RAM disk is in use"),
            Use::Wifi => Some("WiFi is in use"),
            Use::Unused => Some(OFF[self.region.off]),
        }
    }

    /// Why WiFi has no RAM (BCF-48, WEB-25); `None` while WiFi holds the region.
    pub fn wifi_off(&self) -> Option<&'static str> {
        if !self.opts.wifi_chip {
            return Some(OFF[3]);
        }
        match self.region.now {
            Use::Wifi => None,
            Use::RamDisk => Some("the RAM disk is in use"),
            Use::Usb => Some("no WiFi network is set; the USB link is in use"),
            Use::Unused => Some("no WiFi network is set"),
        }
    }

    // -----------------------------------------------------------------
    // WiFi.

    fn start_wifi(&mut self) {
        let w = &mut self.wifi;
        w.state = 0;
        w.why = 0;
        w.ip = [0; 4];
        w.rssi = 0;
        w.serving = false;
        w.join_at = None;
        w.retry_at = None;
        w.ssid.clear();
        w.ready = self.opts.wifi_chip && self.region.now == Use::Wifi;
        self.wifi.boot_scan = None;
        if self.opts.wifi_chip && self.region.now == Use::Usb {
            let (list, n) = self.start_up_scan();
            self.wifi.boot_scan = Some(list);
            self.log(&format!("WiFi: start-up scan found {n} networks; chip off"));
        }
        if self.wifi.ready {
            self.join_now();
        }
    }

    /// The start-up scan before the USB link takes the region
    /// (WEB-155a): the networks in the firmware's 1 KiB list.
    fn start_up_scan(&self) -> (String, usize) {
        let mut list = spork_web::wifi::BootScan::<1024>::new();
        for n in networks(&self.wifi.networks) {
            let security = spork_web::wifi::Security::from_name(n.security)
                .unwrap_or(spork_web::wifi::Security::Open);
            list.add(spork_web::wifi::Net {
                ssid: n.ssid.as_bytes(),
                rssi: n.rssi.clamp(-128, 127) as i8,
                channel: n.channel,
                protected: n.security != "open",
                security,
            });
        }
        let mut s = String::new();
        list.write_json(&mut s, 8 * 1024);
        (s, list.len())
    }

    /// The board's network, or on the RP2350 the card's (BCF-32).
    fn link_settings(&self) -> Option<(String, String, bool)> {
        if let Some(l) = self.board.cfg.wifi(self.hw) {
            return Some((
                String::from_utf8_lossy(l.ssid).into_owned(),
                String::from_utf8_lossy(l.passphrase).into_owned(),
                l.serves_web(),
            ));
        }
        let card = self
            .card_info
            .as_ref()
            .filter(|_| self.opts.chip == Chip::Rp2350)
            .filter(|c| !c.wifi.ssid.is_empty())?;
        let pw = matches!(self.board.cfg.value(Key::WebPassword, self.hw), Some(Val::Str(s)) if !s.is_empty());
        Some((
            String::from_utf8_lossy(&card.wifi.ssid).into_owned(),
            String::from_utf8_lossy(&card.wifi.password).into_owned(),
            pw,
        ))
    }

    /// Joins the board's network at once (WEB-156); false when WiFi has
    /// no buffer and chip at hand.
    pub fn join_now(&mut self) -> bool {
        if !self.wifi.ready {
            return false;
        }
        let Some((ssid, pass, _)) = self.link_settings() else {
            return false;
        };
        self.wifi.ssid = ssid.clone();
        self.wifi.passphrase = pass;
        self.wifi.ip = [0; 4];
        self.wifi.serving = false;
        self.wifi.retry_at = None;
        if let Some(why) = spork_web::wifi::passphrase_problem(self.wifi.passphrase.as_bytes()) {
            let _ = why;
            self.join_failed(4);
            return true;
        }
        self.wifi.state = 1;
        self.wifi.join_at = Some(Instant::now() + Duration::from_millis(2500));
        self.log(&format!("WiFi: joining \"{ssid}\""));
        true
    }

    fn join_failed(&mut self, why: u8) {
        self.wifi.state = 3;
        self.wifi.why = why;
        self.wifi.join_at = None;
        self.wifi.retry_at = Some(Instant::now() + Duration::from_secs(10));
        let ssid = self.wifi.ssid.clone();
        self.log(&format!(
            "WiFi: \"{ssid}\" not joined: {}",
            WHYS[usize::from(why)]
        ));
    }

    fn join_done(&mut self) {
        self.wifi.join_at = None;
        let found = networks(&self.wifi.networks)
            .into_iter()
            .find(|n| n.ssid == self.wifi.ssid);
        let why = match (&found, self.wifi.fail) {
            (_, Some(why)) => Some(why),
            (None, None) => Some(0),
            (Some(n), None) if n.security != "open" && self.wifi.passphrase.is_empty() => Some(1),
            _ => None,
        };
        if let Some(why) = why {
            self.join_failed(why);
            return;
        }
        let rssi = found.map_or(-60, |n| n.rssi);
        self.wifi.state = 2;
        self.wifi.ip = [192, 168, 1, 57];
        self.wifi.rssi = rssi;
        self.wifi.serving = self.link_settings().is_some_and(|l| l.2);
        let ssid = self.wifi.ssid.clone();
        self.log(&format!(
            "WiFi: joined \"{ssid}\", 192.168.1.57, {rssi} dBm"
        ));
        let urls = self.wifi_urls().join("  ");
        self.log(&format!("Web interface over WiFi: {urls}"));
    }

    /// The URLs over WiFi while joined (WEB-42).
    pub fn wifi_urls(&self) -> Vec<String> {
        if self.wifi.state != 2 || self.wifi.ip == [0; 4] {
            return Vec::new();
        }
        let ip = std::net::Ipv4Addr::from(self.wifi.ip);
        vec![
            format!("http://{ip}/"),
            format!("http://{}.local/", self.hostname()),
            format!("http://{}.local/", self.unique_name()),
        ]
    }

    /// The control page sets the WiFi state.
    pub fn wifi_control(&mut self, what: &str, why: Option<u8>) -> Result<(), String> {
        match what {
            "off" => {
                self.wifi.state = 0;
                self.wifi.join_at = None;
                self.wifi.retry_at = None;
                self.wifi.ip = [0; 4];
                self.wifi.serving = false;
            }
            "join" => {
                if !self.join_now() {
                    return Err(
                        "WiFi has no network or no RAM; set [wifi] ssid on the board".into(),
                    );
                }
            }
            "joined" => {
                if self.wifi.ssid.is_empty() {
                    self.wifi.ssid = "lab".into();
                }
                self.wifi.fail = None;
                self.join_done();
            }
            "fail" => {
                let why = why.unwrap_or(1).min(4);
                if self.wifi.ssid.is_empty() {
                    self.wifi.ssid = "lab".into();
                }
                self.join_failed(why);
            }
            "fault" => {
                let why = why.unwrap_or(5).clamp(5, 6);
                self.wifi.state = 5;
                self.wifi.why = why;
                self.wifi.ready = false;
                self.wifi.join_at = None;
                self.wifi.retry_at = None;
                self.wifi.serving = false;
                self.log(&format!(
                    "WiFi off: {}; the chip is powered down until the next restart",
                    WHYS[usize::from(why)]
                ));
            }
            "outcome" => self.wifi.fail = why,
            _ => return Err(format!("unknown WiFi action {what}")),
        }
        Ok(())
    }

    /// The scan finished (WEB-155): the chip is on.
    pub fn scanned(&mut self) -> String {
        if self.wifi.state == 0 {
            self.wifi.state = 4;
        }
        let mut s = String::from("{\"networks\":[");
        for (i, n) in networks(&self.wifi.networks).iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str("{\"ssid\":");
            spork_web::json::string(&mut s, n.ssid.as_bytes());
            let _ = write!(
                s,
                ",\"rssi\":{},\"ch\":{},\"protected\":{},\"security\":\"{}\"}}",
                n.rssi,
                n.channel,
                n.security != "open",
                n.security
            );
        }
        s.push_str("]}");
        s
    }

    pub fn hostname(&self) -> String {
        match self.board.cfg.value(Key::WebHostname, self.hw) {
            Some(Val::Str(s)) => String::from_utf8_lossy(s).into_owned(),
            _ => "spork".into(),
        }
    }

    /// The web password over WiFi (WEB-32).
    pub fn web_password(&self) -> Vec<u8> {
        self.served_password.clone()
    }

    fn stored_web_password(&self) -> Vec<u8> {
        match self.board.cfg.get(Key::WebPassword) {
            Some(Val::Str(s)) => s.to_vec(),
            _ => Vec::new(),
        }
    }

    /// Takes a web password saved over the web interface: a new one
    /// applies at once, a removed one at the next restart (WEB-32).
    pub fn save_web_password(&mut self) {
        let pw = self.stored_web_password();
        if !pw.is_empty() {
            self.served_password = pw;
        }
    }

    // -----------------------------------------------------------------
    // The board configuration's store (`firmware/src/bcf/mod.rs`).

    pub fn revision(&self) -> u32 {
        self.board.revision
    }

    /// A change: saved later, or now by [`Sim::save_now`].
    pub fn changed(&mut self, replace: bool) {
        self.board.revision += 1;
        let replace = replace || self.board.pending == Some(true);
        self.board.pending = Some(replace);
    }

    /// The text the next save writes: the stored text with the keys that
    /// changed set or removed, or the configuration written anew.
    pub fn working_text(&self) -> Result<Vec<u8>, &'static str> {
        let desired = &self.board.cfg;
        let replace = self.board.pending == Some(true);
        let too_long = "the configuration is longer than 4064 bytes";
        let Some(stored) = self.board.stored.as_ref().filter(|_| !replace) else {
            let mut w = Cap::new(TEXT_MAX);
            board::write_compact(&mut w, desired).map_err(|_| too_long)?;
            return Ok(w.s.into_bytes());
        };
        let mut a = vec![0u8; TEXT_MAX];
        let mut len = stored.len().min(TEXT_MAX);
        a[..len].copy_from_slice(&stored[..len]);
        let mut b = a[..len].to_vec();
        let doc = Document::parse(&mut b, |_| {});
        let old = BoardConfig::from_toml(&doc, self.hw, |_| {});
        for k in Key::ALL {
            let want = desired.get(k);
            if want == old.get(k) {
                continue;
            }
            let d = k.def();
            len = match want {
                Some(v) => {
                    let value = board::value_text::<96>(k, v);
                    spork_config::toml_edit::set(&mut a, len, d.table, d.key, value.as_bytes())
                        .map_err(|_| too_long)?
                }
                None => spork_config::toml_edit::unset(&mut a, len, d.table, d.key),
            };
        }
        a.truncate(len);
        Ok(a)
    }

    fn write_copy(&mut self, text: &[u8]) -> bool {
        self.board.stored = Some(text.to_vec());
        self.board.saves += 1;
        self.board.revision += 1;
        let saves = self.board.saves;
        self.log(&format!(
            "Board configuration saved: save {saves}, {} bytes, erase 21000 us, program 9000 us",
            text.len()
        ));
        if let Some(dir) = self.opts.state.clone() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("board.toml"), text);
        }
        true
    }

    /// Saves a pending change now; `true` when one was saved.
    pub fn save_now(&mut self) -> bool {
        if self.board.pending.is_none() {
            return false;
        }
        let Ok(text) = self.working_text() else {
            self.board.pending = None;
            self.log("Board configuration not saved: the configuration is longer than 4064 bytes");
            return false;
        };
        self.board.pending = None;
        let ok = self.write_copy(&text);
        if ok && self.board.cfg.export_on_change(self.hw) {
            self.export_board(false);
        }
        ok
    }

    /// Writes `text` as the next copy now (WEB-130).
    pub fn save_text(&mut self, text: &[u8]) -> bool {
        self.board.pending = None;
        let saved = self.write_copy(text);
        if saved && self.board.cfg.export_on_change(self.hw) {
            self.export_board(false);
        }
        self.board_changed();
        saved
    }

    pub fn export_text(&self, secrets: bool) -> String {
        let info = board::ExportInfo {
            firmware: &self.fw.version,
            unique_name: &self.unique_name(),
            saves: self.board.saves,
        };
        let mut s = String::new();
        let _ = board::write_export(&mut s, &self.board.cfg, self.hw, &info, secrets);
        s
    }

    /// `spork-board.toml` on the card (BCF-60, BCF-61).
    fn export_board(&mut self, secrets: bool) {
        if self.raw {
            return;
        }
        let text = self.export_text(secrets);
        if let Some(v) = self.volume_mut() {
            v.write("spork-board.toml", text.as_bytes());
            self.log("Board configuration exported to spork-board.toml");
        }
    }

    /// The key `new` must not take over because the RAM disk and WiFi
    /// share one buffer, on a module with WiFi (BCF-48, BCF-49).
    pub fn shared_buffer_conflict(&self, new: &BoardConfig) -> Option<Key> {
        if !self.opts.wifi_chip {
            return None;
        }
        new.shared_buffer_conflict(&self.board.cfg)
    }

    pub fn shared_buffer_message(&self, k: Key) -> String {
        let share = format!(
            "{} of RAM on the {}",
            self.opts.chip.region_words(),
            self.opts.chip.name()
        );
        match k {
            Key::RamdiskId => {
                format!("ramdisk.id: the RAM disk and WiFi share {share}; unset wifi.ssid first")
            }
            _ => format!("wifi.ssid: WiFi and the RAM disk share {share}; unset ramdisk.id first"),
        }
    }

    /// Sets board keys as the console's `:set` does (BCF-81), for the
    /// control page: `None` removes the key.
    pub fn console_set(&mut self, k: Key, v: Option<&str>) -> Result<(), String> {
        let before = self.board.cfg.clone();
        match v {
            None => self.board.cfg.unset(k),
            Some(text) => {
                let mut buf =
                    format!("[{}]\n{} = {}\n", k.def().table, k.def().key, text).into_bytes();
                let mut errors = Vec::new();
                let doc = Document::parse(&mut buf, |e| errors.push(format!("{e}")));
                let c = BoardConfig::from_toml(&doc, self.hw, |d| errors.push(format!("{d}")));
                if let Some(e) = errors.first() {
                    return Err(e.clone());
                }
                self.board.cfg.copy_key(&c, k);
            }
        }
        if let Some(conflict) = self.shared_buffer_conflict(&self.board.cfg.clone()) {
            let msg = self.shared_buffer_message(conflict);
            self.board.cfg = before;
            return Err(msg);
        }
        self.changed(false);
        self.save_now();
        self.board_changed();
        if reloads(k) {
            self.reload();
        }
        Ok(())
    }

    // -----------------------------------------------------------------
    // The card: configuration, discovery and targets (`firmware/src/boot.rs`).

    /// The card is pulled.
    pub fn pull_card(&mut self) {
        if self.card.is_none() {
            return;
        }
        self.persist();
        self.pulled = self.card.take();
        self.slot[1] += 1;
        self.log("SD card removed, trying to reinit");
        self.card_info = None;
        // The RAM disk and the ROM drive stay (PLT-058, DSK-46).
        self.targets
            .retain(|t| matches!(t.medium, OwnedMedium::Ram | OwnedMedium::Rom));
        self.card_changed();
        self.publish();
    }

    /// A card is inserted; one in the slot is pulled first. `None`
    /// leaves the slot empty.
    pub fn insert_card(&mut self, card: Option<Card>) {
        self.pull_card();
        let Some(card) = card else { return };
        self.card = Some(card);
        self.slot[2] += 1;
        self.dirty = true;
        self.log("SD card initialized");
        self.card_changed();
        self.reload_targets();
        self.publish();
    }

    fn card_changed(&mut self) {
        self.free = Free::Unknown;
        if self
            .create
            .as_ref()
            .is_some_and(|c| c.phase == Phase::Writing)
        {
            self.log("Blank image not finished: the SD card changed");
        }
        self.create = None;
    }

    /// The card's files changed: the free space is counted again.
    pub fn files_changed(&mut self) {
        if !matches!(self.free, Free::Counting(_)) {
            self.free = Free::Unknown;
        }
        self.dirty = true;
    }

    /// Loads the card's configuration and images at boot.
    fn load_card(&mut self) {
        if self.card.is_none() {
            self.log("No SD card");
        } else {
            self.log("SD card initialized");
        }
        self.reload_targets();
    }

    /// Applies the configuration on the card (`POST /api/reload`, a card
    /// insertion, a save with apply).
    pub fn reload(&mut self) {
        self.reload_targets();
        self.reloads += 1;
        self.publish();
    }

    fn reload_targets(&mut self) {
        // A conversion journal is completed before the card is read
        // (SCF-86).
        if let Some(v) = self.volume_mut() {
            let mut buf = vec![0u8; 64 * 1024];
            let c = spork_config::mode_convert::complete(v, &mut buf);
            self.conv.completed(c);
            if let Some(l) = crate::files::completion_line(c) {
                self.log(&l);
            }
        }
        self.convert_at_load();
        let hw = self.hw;
        let board = self.board.cfg.clone();
        let mut lines = Vec::new();
        let mut text = vec![0u8; CONFIG_BYTES];
        let has_volume = self.volume().is_some();
        let card_ready = self.card.is_some();
        let (len, file) = match self.volume() {
            Some(v) => match (v.read("spork.toml"), v.read("bluescsi.ini")) {
                (Some(t), ini) => {
                    let n = t.len().min(CONFIG_BYTES);
                    text[..n].copy_from_slice(&t[..n]);
                    lines.push(format!("Read {n} bytes of spork.toml"));
                    if ini.is_some() {
                        lines.push("bluescsi.ini ignored, spork.toml is used".into());
                    }
                    (n, Some("spork.toml"))
                }
                (None, Some(ini)) => {
                    let ini = &ini[..ini.len().min(INI_BYTES)];
                    lines.push(format!("Read {} bytes of bluescsi.ini", ini.len()));
                    let mut notes = Vec::new();
                    let r = convert::convert(&Ini::new(ini), &mut text, true, |n| {
                        notes.push(format!("bluescsi.ini: {n}"))
                    });
                    lines.extend(notes);
                    match r {
                        Ok(n) => {
                            lines.push(
                                "bluescsi.ini converted to spork.toml settings in RAM".into(),
                            );
                            (n, Some("bluescsi.ini"))
                        }
                        Err(_) => {
                            lines.push(format!(
                                "bluescsi.ini takes more than {CONFIG_BYTES} bytes converted, using defaults"
                            ));
                            (0, Some("bluescsi.ini"))
                        }
                    }
                }
                (None, None) => {
                    lines.push("bluescsi.ini not found, using defaults".into());
                    (0, None)
                }
            },
            None => (0, None),
        };
        let converted = file == Some("bluescsi.ini");
        let original = text[..len].to_vec();
        let mut messages = 0u32;
        let mut report = |d: &Diagnostic<'_>, lines: &mut Vec<String>| {
            messages += u32::from(d.is_problem());
            if !converted {
                lines.push(format!("spork.toml: {d}"));
                return;
            }
            match d.line().and_then(|l| convert::origin(&original, l)) {
                Some(o) => lines.push(format!("bluescsi.ini: {}: {}", Text(o), d.without_line())),
                None => lines.push(format!("bluescsi.ini: {}", d.without_line())),
            }
        };
        let mut syntax = Vec::new();
        let doc = Document::parse(&mut text[..len], |e| syntax.push(e));
        for e in syntax {
            report(&Diagnostic::Syntax(e), &mut lines);
        }
        let mut diags = Vec::new();
        let settings = Settings::from_toml_with(&doc, BOARD, &board, hw, |d| {
            diags.push(format!("{d}"));
            report(&d, &mut lines);
        });
        let _ = diags;
        self.card_info = file.map(|file| CardInfo {
            file,
            lines: CardLines::from_doc(&doc),
            wifi: CardWifi::from_doc(&doc, hw),
        });
        if !board.has_wifi() && !settings.system.wifi_ssid.is_empty() {
            lines.push(
                "WiFi settings taken from the SD card; store them on the board with :wifi-from-card"
                    .into(),
            );
        }

        let mut targets: Vec<Target> = Vec::new();
        let mut noted: [Noted; 8] = Default::default();
        let ram = board.ramdisk(hw);
        if let Some(r) = ram {
            let device = &settings.devices[usize::from(r.id)];
            let t = if r.removable {
                DeviceType::Removable
            } else {
                DeviceType::Fixed
            };
            let ident = identity(device, t, device.profile(), PLATFORM, b"RAMDISK");
            targets.push(Target {
                id: r.id,
                device: device_of(t),
                vendor: ident.vendor,
                product: ident.product,
                revision: ident.version,
                medium: OwnedMedium::Ram,
                capacity: Capacity::Blocks {
                    blocks: u64::from(r.bytes / r.block_size),
                    block_size: r.block_size,
                },
                agreement: Agreement::default(),
                counters: Counters::default(),
                removable: r.removable,
                ejected: None,
            });
        }
        let pt = board.passthrough(hw);
        let ram_id = ram.map(|r| r.id);
        let switched = (0..BOARD.ids)
            .filter(|_| self.opts.switch.is_some())
            .filter_map(|id| {
                let d = &settings.devices[usize::from(id)];
                let pair = settings.switch_pair(id)?.map(<[u8]>::to_vec);
                Some((id, pair, d.switch_on_reset))
            })
            .collect();
        let dhw = Hardware {
            wide: false,
            ids: BOARD.ids,
            wifi: false,
        };
        let mut no_images = false;
        let card_bytes = self.card.as_ref().map_or(0, |c| c.bytes);
        let found = if has_volume {
            let opts = discovery::Options {
                initiator: false,
                ramdisk: ram_id,
                passthrough: pt.enabled.then_some(pt.id),
                volume: self.volume().map(card::Volume::sectors),
                switch_closed: self.opts.switch == Some(true),
            };
            let v = self
                .card
                .as_mut()
                .and_then(|c| c.volume.as_mut())
                .expect("a volume");
            let mut events = Vec::new();
            let mut fs = crate::rom::LoadFs {
                fs: card::DiscoveryFs(v),
                cleared: false,
            };
            let found = discovery::discover(&mut fs, &settings, dhw, opts, |e| {
                if e == Event::NoImages {
                    no_images = true;
                }
                if let Some(l) = event_line(&e) {
                    events.push(l);
                }
            });
            lines.extend(events);
            if fs.cleared {
                self.rom_clear();
            }
            if no_images {
                lines.push(
                    "No images found on the SD card, the card is not presented on the SCSI bus"
                        .into(),
                );
                lines.push(format!(
                    "-- Looked for image names HD, CD, RE, MO, TP, FD, ZP with IDs 0 to {} in:",
                    BOARD.ids - 1
                ));
                for dir in settings.system.dirs.iter().flatten() {
                    lines.push(format!("--   {}", Text(dir)));
                }
                lines.push(format!(
                    "-- and in the image directories HD0 to ZP{}",
                    BOARD.ids - 1
                ));
                lines.push(format!(
                    "-- Configuration: {}",
                    file.unwrap_or("no configuration file")
                ));
                lines.push(
                    "SD card passthrough is off (board configuration: passthrough.enabled)".into(),
                );
            }
            found
        } else if card_ready {
            let mut found = discovery::Discovery::default();
            if !pt.enabled {
                lines.push("SD card without filesystem, SD card passthrough is off (board configuration: passthrough.enabled)".into());
            } else if ram_id == Some(pt.id) {
                lines.push(format!(
                    "SD card passthrough at SCSI ID {} is the RAM disk's ID; the card is not presented",
                    pt.id
                ));
            } else {
                lines.push(
                    "SD card without filesystem, presenting the whole card (passthrough)".into(),
                );
                found.slots[usize::from(pt.id)] = Some(discovery::raw_fallback());
            }
            found
        } else {
            discovery::Discovery::default()
        };
        let mut raw = false;
        self.mode = settings.system.card_mode;
        lines.push(format!("Card mode: {}", self.mode.toml_name()));
        self.slots = found.slots.to_vec();
        // IDs the card's images and the RAM disk take, for the ROM drive
        // (DSK-45).
        let taken = found
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.as_ref().is_some_and(|s| !s.rom))
            .fold(ram_id.map_or(0u16, |id| 1 << id), |m, (id, _)| m | 1 << id);
        let mut rom_table = None;
        let mut rom_program: Option<(String, spork_config::rom_drive::Header)> = None;
        for (id, slot) in found
            .slots
            .into_iter()
            .enumerate()
            .take(usize::from(BOARD.ids))
        {
            let Some(slot) = slot else { continue };
            let id = id as u8;
            let device = &settings.devices[usize::from(id)];
            if !device.enabled {
                lines.push(format!("SCSI ID {id}: off the bus (enabled = false)"));
                noted[usize::from(id)] = Noted {
                    path: slot.path.to_vec(),
                    source: match slot.source {
                        Source::List(index) => Some(Origin::Configured { index }),
                        Source::Directory(_) => Some(Origin::Directory),
                        Source::Scan => Some(Origin::Name),
                        Source::SectorRange => Some(Origin::Range),
                        Source::RawFallback => None,
                    },
                    off: Some(slot.device_type),
                };
                continue;
            }
            let name = slot.path.rsplit(|&b| b == b'/').next().unwrap_or(&[]);
            let ident = identity(device, slot.device_type, device.profile(), PLATFORM, name);
            let path = String::from_utf8_lossy(&slot.path).into_owned();
            let origin = match slot.source {
                Source::List(index) => Some(Origin::Configured { index }),
                Source::Directory(_) => Some(Origin::Directory),
                Source::Scan => Some(Origin::Name),
                Source::SectorRange => Some(Origin::Range),
                Source::RawFallback => None,
            };
            if slot.rom {
                if slot.path.as_slice() == b"ROM:" {
                    rom_table = Some((id, slot.device_type, slot.block_size));
                } else if rom_program.is_none() {
                    let header = spork_config::rom_drive::Header {
                        id: i32::from(id),
                        size: 0,
                        block_size: slot.block_size,
                        device_type: slot.device_type,
                    };
                    rom_program = Some((path, header));
                }
                continue;
            }
            let serve_cd = self.opts.all_devices && slot.device_type == DeviceType::Optical;
            if slot.device_type != DeviceType::Tape && !is_disk(slot.device_type) && !serve_cd {
                lines.push(format!(
                    "SCSI ID {id}: {path} is a {:?} device, not served yet",
                    slot.device_type
                ));
                continue;
            }
            noted[usize::from(id)] = Noted {
                path: slot.path.to_vec(),
                source: origin,
                off: None,
            };
            lines.push(format!(
                "SCSI ID {id}: {path}, {:?}, {}-byte blocks",
                slot.device_type, slot.block_size
            ));
            let entry = self.volume().and_then(|v| v.lookup(&path)).cloned();
            let (medium, capacity) = if slot.device_type == DeviceType::Tape {
                let bytes = match &entry {
                    Some(e) if e.dir => Some(
                        self.volume()
                            .and_then(|v| v.list(&path))
                            .map_or(0, |l| l.iter().map(|x| x.size).sum()),
                    ),
                    Some(e) => Some(e.size),
                    None => None,
                };
                let medium = match (&entry, origin) {
                    (None, _) => {
                        lines.push(format!("---- Could not open {path}"));
                        continue;
                    }
                    _ if device.start_ejected => OwnedMedium::Ejected,
                    (_, o) => OwnedMedium::File {
                        path: slot.path.to_vec(),
                        origin: o.unwrap_or(Origin::Name),
                        read_only: false,
                    },
                };
                (
                    medium,
                    Capacity::Tape {
                        bytes,
                        limit_mb: device.tape_capacity_mb,
                    },
                )
            } else if let Some((first, last)) = discovery::parse_raw(&slot.path) {
                // A sector range lies clear of the file system (SCF-95).
                raw |= slot.source != Source::SectorRange;
                let (medium, sectors) = if slot.source == Source::RawFallback {
                    (
                        OwnedMedium::Passthrough {
                            read_only: pt.read_only,
                        },
                        card_bytes / 512,
                    )
                } else {
                    let last = last.min(card_bytes / 512 - 1);
                    (
                        OwnedMedium::Sectors {
                            first,
                            last,
                            read_only: false,
                        },
                        last + 1 - first.min(last + 1),
                    )
                };
                let bs = u64::from(slot.block_size.max(512));
                (
                    medium,
                    Capacity::Blocks {
                        blocks: sectors * 512 / bs,
                        block_size: bs as u32,
                    },
                )
            } else {
                let Some(e) = entry.filter(|e| !e.dir) else {
                    lines.push(format!("---- Could not open {path}"));
                    continue;
                };
                let medium = if device.start_ejected && removable(slot.device_type) {
                    OwnedMedium::Ejected
                } else {
                    OwnedMedium::File {
                        path: slot.path.to_vec(),
                        origin: origin.unwrap_or(Origin::Name),
                        read_only: e.read_only,
                    }
                };
                (
                    medium,
                    Capacity::Blocks {
                        blocks: e.size / u64::from(slot.block_size.max(1)),
                        block_size: slot.block_size,
                    },
                )
            };
            targets.push(Target {
                id,
                device: device_of(slot.device_type),
                vendor: ident.vendor,
                product: ident.product,
                revision: ident.version,
                medium,
                capacity,
                agreement: Agreement::default(),
                counters: Counters::default(),
                removable: removable(slot.device_type),
                ejected: None,
            });
        }
        // CFG-077: a `.rom` file found by its name is programmed (PLT-122);
        // else the programmed ROM drive is served (DSK-45).
        self.rom.table = rom_table;
        for l in lines.drain(..) {
            self.log(&l);
        }
        if let Some((path, h)) = rom_program
            && self.rom.job.is_none()
            && let Err(e) = self.rom_start(
                &path,
                |_, _, size| spork_config::rom_drive::Header { size, ..h },
                true,
            )
        {
            self.log(&format!("ROM drive: {e}"));
        }
        let card_present = self.card.is_some();
        if let Some(t) = self.rom_target(&settings, taken, card_present, &mut lines) {
            targets.retain(|x| x.id != t.id);
            targets.push(t);
        }
        // Targets whose device, identity and medium stayed keep their
        // counters and agreements (WEB-132).
        for t in &mut targets {
            if let Some(old) = self.targets.iter().find(|o| {
                o.id == t.id
                    && o.device == t.device
                    && o.vendor == t.vendor
                    && o.product == t.product
                    && (o.medium == t.medium || o.ejected.as_ref() == Some(&t.medium))
            }) {
                t.counters = old.counters;
                t.agreement = old.agreement;
                t.medium = old.medium.clone();
                t.ejected = old.ejected.clone();
            }
        }
        targets.sort_by_key(|t| t.id);
        self.targets = targets;
        self.noted = noted;
        self.load_messages = messages;
        self.no_images = no_images;
        self.switched = switched;
        self.raw = raw;
        for l in lines {
            self.log(&l);
        }
    }

    // -----------------------------------------------------------------
    // The status (`firmware/src/web/service.rs`, `http.rs`).

    /// The card part of the snapshot.
    fn card_part(&self, out: &mut Cap) {
        let Some(c) = &self.card else {
            let _ = out.write_str(
                "\"card\":{\"present\":false},\"config\":{\"source\":\"defaults\",\"toml\":false,\"ini\":false}",
            );
            return;
        };
        let _ = out.write_str("\"card\":{\"present\":true,\"name\":");
        spork_web::json::string(out, c.name.as_bytes());
        let _ = write!(
            out,
            ",\"manufacturer\":{},\"bytes\":{},\"speed_class\":{},\"uhs_grade\":{},\
             \"high_speed\":{},\"clock_khz\":{}",
            c.manufacturer, c.bytes, c.speed_class, c.uhs_grade, c.high_speed, c.clock_khz
        );
        let (toml, ini) = match &c.volume {
            Some(v) => {
                let _ = write!(out, ",\"fs\":\"{}\",\"fs_bytes\":{}}}", v.kind, v.bytes);
                (
                    v.file("spork.toml").is_some(),
                    v.file("bluescsi.ini").is_some(),
                )
            }
            None => {
                let _ = out.write_str(",\"fs\":null}");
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
        let c = status::Conversion {
            running: None,
            outcome: self.conv.outcome.as_bytes(),
            journal: self.conv.stuck,
        };
        // SCF-96: devices on ranges of card sectors.
        let mode = if self
            .slots
            .iter()
            .flatten()
            .any(|s| s.source == discovery::Source::SectorRange)
        {
            "sector format"
        } else {
            self.mode.toml_name()
        };
        status::conversion(out, mode, &c);
        let _ = out.write_str("}");
    }

    fn key_source(&self, k: Key) -> KeySource {
        let card = self.card_info.as_ref().map(|c| &c.lines);
        match board::source(k, &self.board.cfg, card) {
            board::Source::Default => KeySource::Default,
            board::Source::Board => KeySource::Board,
            board::Source::Card(_) => KeySource::Card,
        }
    }

    fn board_part(&self, out: &mut Cap) {
        let b = &self.board.cfg;
        let pt = b.passthrough(self.hw);
        let _ = out.write_str("\"board\":");
        status::board(
            out,
            &BoardInfo {
                loaded: self.board.loaded.is_some(),
                messages: self.board.loaded.unwrap_or(0),
                saves: self.board.saves,
                pending: self.board.pending.is_some(),
                ramdisk: b.ramdisk(self.hw).map(|r| RamDiskInfo {
                    id: r.id,
                    bytes: r.bytes,
                    block_size: r.block_size,
                    removable: r.removable,
                }),
                ramdisk_source: self.key_source(Key::RamdiskId),
                passthrough: pt.enabled,
                passthrough_id: pt.id,
                passthrough_read_only: pt.read_only,
                passthrough_source: self.key_source(Key::PassthroughEnabled),
                sca: self.opts.sca,
            },
        );
        self.rom_part(out);
        self.update_part(out);
    }

    /// The blank image being written: `{"path","size","done","state",
    /// "error"}` or `null`.
    pub fn progress_json(&self, w: &mut dyn core::fmt::Write) {
        let Some(c) = &self.create else {
            let _ = w.write_str("null");
            return;
        };
        let _ = w.write_str("{\"path\":");
        let _ = spork_config::form::json_bytes(w, c.path.as_bytes());
        let (phase, error) = match c.phase {
            Phase::Writing => ("writing", ""),
            Phase::Done => ("done", ""),
            Phase::Cancelled => ("cancelled", ""),
            Phase::Failed(e) => ("failed", e),
        };
        let _ = write!(
            w,
            ",\"size\":{},\"done\":{},\"state\":\"{}\",\"error\":\"{}\"}}",
            c.size, c.done, phase, error
        );
    }

    /// Writes the snapshot and moves the generation when its state part
    /// changed (WEB-70).
    pub fn publish(&mut self) {
        let mut s = Cap::new(SNAPSHOT_BYTES);
        let mut card = Cap::new(512);
        self.card_part(&mut card);
        let _ = s.write_str(&card.s);
        let _ = s.write_str(",");
        self.board_part(&mut s);
        for t in &self.targets {
            self.hosts |= t.counters.initiators;
        }
        let _ = write!(
            s,
            ",\"bus\":{{\"ids\":{},\"hosts\":{},\"resets\":{}}},\
             \"load\":{{\"messages\":{},\"no_images\":{},\"switch\":",
            BOARD.ids,
            self.hosts,
            self.bus_resets.saturating_sub(1),
            self.load_messages,
            self.no_images
        );
        let ids = |f: &dyn Fn(&Switched) -> bool| {
            self.switched
                .iter()
                .filter(|x| f(x))
                .fold(0u8, |m, x| m | 1 << x.0)
        };
        let closed_image = |id: u8| {
            self.targets.iter().any(|t| {
                t.id == id
                    && matches!(&t.medium, OwnedMedium::File { origin, .. }
                        if *origin == Origin::Configured { index: 1 })
            })
        };
        status::image_switch(
            &mut s,
            &status::ImageSwitch {
                closed: self.opts.switch,
                ids: ids(&|_| true),
                used_closed: ids(&|x| closed_image(x.0)),
                on_reset: ids(&|x| x.2),
            },
        );
        let _ = s.write_str(",\"off\":[");
        // IDs taken off the bus (SCF-15, WEB-104f).
        let off = self
            .noted
            .iter()
            .enumerate()
            .filter_map(|(id, n)| n.off.map(|t| (id, n, t)));
        for (i, (id, n, t)) in off.enumerate() {
            let _ = write!(
                s,
                "{}{{\"id\":{id},\"device\":\"{}\",\"path\":",
                if i > 0 { "," } else { "" },
                device_of(t).code()
            );
            spork_web::json::string(&mut s, &n.path);
            let _ = s.write_str("}");
        }
        let _ = s.write_str("]},\"targets\":[");
        for (n, t) in self.targets.iter().enumerate() {
            if n > 0 {
                let _ = s.write_str(",");
            }
            status::target(
                &mut s,
                &TargetInfo {
                    id: t.id,
                    device: t.device,
                    vendor: &t.vendor,
                    product: &t.product,
                    revision: &t.revision,
                    medium: t.medium.view(),
                    capacity: t.capacity,
                    agreement: t.agreement,
                },
            );
        }
        let _ = s.write_str("],\"create\":");
        let mut p = String::new();
        self.progress_json(&mut p);
        let _ = s.write_str(&p);
        self.gen_value = self.generation.observe(s.s.as_bytes());
        let now = self.uptime_ms();
        let _ = s.write_str(",\"activity\":[");
        for n in 0..self.targets.len() {
            if n > 0 {
                let _ = s.write_str(",");
            }
            let t = &self.targets[n];
            let (id, c) = (t.id, t.counters);
            let at = self.clock.observe(id, c.commands, now);
            status::activity(
                &mut s,
                &ActivityInfo {
                    id,
                    commands: c.commands,
                    checks: c.checks,
                    faults: c.faults,
                    last_opcode: c.last_opcode,
                    at_ms: at,
                    bytes_in: c.bytes_in,
                    bytes_out: c.bytes_out,
                },
            );
        }
        let _ = write!(
            s,
            "],\"slot\":{{\"checks\":{},\"removals\":{},\"reinits\":{}}},\
             \"main_stack_unused\":{},\"published_ms\":{},\"reloads\":{},\"gen\":{}",
            self.slot[0],
            self.slot[1],
            self.slot[2],
            if self.opts.chip == Chip::Rp2350 {
                15012
            } else {
                2860
            },
            now,
            self.reloads,
            self.gen_value
        );
        if s.overflow {
            eprintln!(
                "websim: the status snapshot outgrows the firmware's {SNAPSHOT_BYTES} bytes and is cut short"
            );
        }
        self.snapshot = s.s;
    }

    /// `POST /api/time?ms=` (PLT-191a): the browser's time, taken unless
    /// `[time] from-browser` is off. The simulated board has no other
    /// source, so a later browser time always applies.
    pub fn browser_time(&mut self, ms: i64) -> bool {
        if !self.board.cfg.time_from_browser(self.hw) {
            return false;
        }
        self.time_base = Some(ms - self.uptime_ms() as i64);
        true
    }

    /// The status member of PLT-199 as `firmware/src/clock.rs` writes
    /// it, in the board's time zone (PLT-197b), with a comma after it.
    fn time_json(&self, w: &mut Cap) {
        let Some(base) = self.time_base else {
            let _ = w.write_str("\"time\":null,");
            return;
        };
        let ms = base + self.uptime_ms() as i64;
        let tz = self.board.cfg.time_zone();
        let _ = write!(
            w,
            "\"time\":{{\"ms\":{},\"source\":\"browser\",\"local\":\"{}\",\"offset\":{}}},",
            ms,
            spork_time::Local(spork_time::local(&tz, ms)),
            tz.offset_at(ms.div_euclid(1000))
        );
    }

    /// `GET /api/status`.
    pub fn status_json(&mut self) -> String {
        let mut w = Cap::new(self.mailbox());
        let chip = self.opts.chip;
        let ip6 = spork_web::net::link_local([0x02, 0x53, 0x50, 0x4b, 0xb3, 0xc4]);
        let _ = w.write_str("{");
        self.time_json(&mut w);
        let _ = write!(
            w,
            "\"via\":\"{}\",\"workers\":{},\"initiator\":{},\"firmware\":{{\"version\":\"{}\",\"commit\":\"{COMMIT}\"}},\
             \"boot\":\"{:08x}\",\"chip\":\"{}\",\"clock_khz\":{},\"uptime_ms\":{},\
             \"network\":{{\"hostname\":\"{}\",\"unique_name\":\"{}\",\"serial\":\"E6614103E7A2B3C4\",\
             \"ip\":\"{}\",\"ipv6\":\"{}\",\"host_ip\":\"10.83.0.2\",\"leased\":\"10.83.0.2\",\
             \"usb_configured\":true,\"http_requests\":{},\"mdns_answers\":0}},\
             \"core1_stack_unused\":1800,\"selection_gap_us\":{},\"region\":{{\"now\":\"{}\",\
             \"next\":\"{}\",\"usb_off\":",
            if self.opts.link == crate::Link::Wifi {
                "wifi"
            } else {
                "usb"
            },
            self.workers(),
            self.initiator.is_some(),
            self.fw.version,
            self.boot_id,
            chip.name(),
            chip.clock_khz(),
            self.uptime_ms(),
            self.hostname(),
            self.unique_name(),
            self.opts.device_ip,
            ip6,
            self.http_requests,
            if self.ctl.busy_ms > 0 { 2400 } else { 41 },
            self.region.now.key(),
            self.region.next.key(),
        );
        let opt = |w: &mut Cap, s: Option<&str>| match s {
            Some(s) => spork_web::json::string(w, s.as_bytes()),
            None => {
                let _ = w.write_str("null");
            }
        };
        opt(&mut w, self.usb_off());
        let _ = w.write_str(",\"wifi_off\":");
        opt(&mut w, self.wifi_off());
        let _ = w.write_str("},");
        self.upload_stats.json(&mut w);
        let _ = w.write_str(",\"wifi\":");
        self.wifi_json(&mut w);
        let _ = w.write_str(",");
        let _ = w.write_str(&self.snapshot);
        let _ = w.write_str("}");
        w.s
    }

    fn wifi_json(&self, w: &mut Cap) {
        let wi = &self.wifi;
        let serving = wi.serving && !self.web_password().is_empty();
        let _ = write!(
            w,
            "{{\"module\":{},\"ready\":{},\"serving\":{},\"state\":{},\"why\":{},\"reason\":",
            self.opts.wifi_chip, wi.ready, serving, wi.state, wi.why
        );
        if matches!(wi.state, 3 | 5) {
            spork_web::json::string(w, WHYS[usize::from(wi.why)].as_bytes());
        } else {
            let _ = w.write_str("null");
        }
        let _ = w.write_str(",\"ssid\":");
        spork_web::json::string(w, wi.ssid.as_bytes());
        let _ = write!(
            w,
            ",\"ip\":\"{}\",\"rssi\":{},\"ioctl_errors\":{},\"rx_held\":0,\"rx_dropped\":0,\"urls\":[",
            std::net::Ipv4Addr::from(wi.ip),
            wi.rssi,
            wi.ioctl_errors
        );
        let urls = self.wifi_urls();
        for (i, u) in urls.iter().enumerate() {
            if i > 0 {
                let _ = w.write_str(",");
            }
            let _ = write!(w, "\"{u}\"");
        }
        let _ = w.write_str("]}");
    }

    // -----------------------------------------------------------------
    // Time.

    /// Moves time on: called every 100 ms.
    pub fn tick(&mut self) {
        self.fw_tick();
        let now = Instant::now();
        if self.ctl.restart_at.is_some_and(|t| now >= t) {
            self.ctl.restart_at = None;
            if std::mem::take(&mut self.ctl.reset_board) {
                self.board.cfg = BoardConfig::new();
                self.changed(true);
                self.save_now();
            }
            self.persist();
            self.boot();
            return;
        }
        if self.wifi.join_at.is_some_and(|t| now >= t) {
            self.join_done();
        }
        if self.wifi.state == 3 && self.wifi.retry_at.is_some_and(|t| now >= t) {
            self.wifi.retry_at = None;
            self.join_now();
        }
        self.tick_create();
        if let Free::Counting(until) = self.free
            && now >= until
        {
            let free = self.volume().map_or(0, Volume::free);
            self.free = Free::Known(free);
            self.log(&format!("SD card: {} MB free", free / 1_000_000));
        }
        if self.ctl.activity {
            self.tick_activity();
        }
        self.tick_rom();
        if self.ctl.chatter && now - self.last_chatter >= Duration::from_millis(1500) {
            self.last_chatter = now;
            self.chatter();
        }
        if now - self.last_slot >= Duration::from_secs(1) {
            self.last_slot = now;
            if self.card.is_some() {
                self.slot[0] += 1;
            }
        }
        if self.dirty && now - self.last_persist >= Duration::from_secs(2) {
            self.persist();
        }
        self.publish();
    }

    fn tick_create(&mut self) {
        let Some(c) = &self.create else { return };
        if c.phase != Phase::Writing {
            return;
        }
        if c.cancel {
            let path = c.path.clone();
            let removed = self.volume_mut().is_some_and(|v| v.remove(&path));
            if let Some(c) = &mut self.create {
                c.phase = Phase::Cancelled;
            }
            self.log(&format!(
                "Web interface: blank image {path} cancelled{}",
                if removed { ", removed" } else { "" }
            ));
            self.free = Free::Unknown;
            return;
        }
        // 2 MB per tick: 20 MB/s.
        let path = c.path.clone();
        let c = self.create.as_mut().expect("checked");
        c.done = (c.done + 2 * 1024 * 1024).min(c.size);
        if c.done >= c.size {
            c.phase = Phase::Done;
            self.log(&format!("Web interface: blank image {path} written"));
        }
    }

    fn tick_activity(&mut self) {
        let n = self.targets.len();
        if n == 0 {
            return;
        }
        let pick = (self.random() % (n as u64 * 3)) as usize;
        let Some(i) = (pick < n).then_some(pick) else {
            return;
        };
        let r = self.random();
        let t = &mut self.targets[i];
        if t.medium == OwnedMedium::Ejected {
            t.counters.commands += 1;
            t.counters.checks += 1;
            t.counters.last_opcode = 0x00;
        } else {
            let (op, bytes) = match (t.device, r % 10) {
                (Device::Tape, 0..=6) => (0x08, 64 * 1024),
                (Device::Tape, _) => (0x0a, 64 * 1024),
                (_, 0..=5) => (0x28, 64 * 1024),
                (_, 6 | 7) => (0x2a, 32 * 1024),
                (_, 8) => (0x00, 0),
                _ => (0x12, 36),
            };
            let c = &mut t.counters;
            c.commands += 1 + (r >> 8) as u32 % 40;
            c.last_opcode = op;
            if op == 0x2a || op == 0x0a {
                c.bytes_out += bytes * u64::from(1 + (r >> 16) as u32 % 40);
            } else {
                c.bytes_in += bytes * u64::from(1 + (r >> 16) as u32 % 40);
            }
            if r % 97 == 0 {
                c.checks += 1;
            }
            if r % 997 == 0 {
                c.checks += 1;
                c.faults += 1;
            }
        }
        t.counters.initiators |= 1 << 7;
        if t.agreement.by.is_none() && t.device != Device::Tape {
            t.agreement = Agreement {
                period: 25,
                offset: 15,
                width: 0,
                by: Some(7),
            };
        }
    }

    fn chatter(&mut self) {
        let r = self.random();
        let line = match (r % 6, self.targets.first().map(|t| t.id)) {
            (0, Some(id)) => format!(
                "SCSI ID {id}: READ(10) LBA {} x {}",
                r >> 40,
                1 + (r >> 8) % 128
            ),
            (1, Some(id)) => format!(
                "SCSI ID {id}: WRITE(10) LBA {} x {}",
                r >> 40,
                1 + (r >> 8) % 64
            ),
            (2, _) => "Bus reset seen while the bus was idle".into(),
            (3, Some(id)) => {
                format!("SCSI ID {id}: synchronous agreement with ID 7: period 25, offset 15")
            }
            (4, _) => format!("USB: network link up, host 10.83.0.2 ({} ms)", r % 400),
            _ => format!(
                "Selection from ID 7, {} us after the bus went free",
                3 + r % 40
            ),
        };
        self.log(&line);
    }

    // -----------------------------------------------------------------
    // Control.

    /// The board restarts after the answer has left (WEB-134); the link
    /// is gone meanwhile, as while the USB device enumerates again.
    /// The restart of an installation (PLT-115): longer away than a plain
    /// restart.
    pub fn restart_for_install(&mut self) {
        let now = Instant::now();
        self.ctl.restart_at = Some(now + Duration::from_millis(1500));
        self.ctl.down_until = Some(now + Duration::from_millis(4000));
        self.ctl.reset_board = false;
    }

    /// The restart that loads the card again (PLT-057b): after a
    /// conversion's plan or run (SCF-81, SCF-85).
    pub fn restart_to_load(&mut self, what: &str) {
        self.log(&format!("Restarting to load {what}"));
        let now = Instant::now();
        self.ctl.restart_at = Some(now + Duration::from_millis(300));
        self.ctl.down_until = Some(now + Duration::from_millis(2500));
        self.ctl.reset_board = false;
    }

    pub fn restart(&mut self, reset_board: bool) {
        self.log(if reset_board {
            "Board configuration reset to defaults (web interface)"
        } else {
            "Web interface: restarting"
        });
        let now = Instant::now();
        self.ctl.restart_at = Some(now + Duration::from_millis(300));
        self.ctl.down_until = Some(now + Duration::from_millis(2500));
        self.ctl.reset_board = reset_board;
    }

    pub fn bus_reset(&mut self) {
        self.bus_resets += 1;
        for t in &mut self.targets {
            t.agreement = Agreement {
                by: t.agreement.by,
                ..Agreement::default()
            };
        }
        self.log("Bus reset");
        // DSK-123: the image of the switch's position.
        let Some(closed) = self.opts.switch else {
            return;
        };
        for (id, pair, _) in self.switched.clone().into_iter().filter(|x| x.2) {
            let path = pair[usize::from(closed)].clone();
            let size = self
                .volume()
                .and_then(|v| v.lookup(&String::from_utf8_lossy(&path)))
                .map(|e| e.size);
            let (Some(size), Some(t)) = (size, self.targets.iter_mut().find(|t| t.id == id)) else {
                continue;
            };
            if let Capacity::Blocks { blocks, block_size } = &mut t.capacity {
                *blocks = size / u64::from(*block_size);
            }
            t.medium = OwnedMedium::File {
                path,
                origin: Origin::Configured {
                    index: usize::from(closed),
                },
                read_only: false,
            };
        }
    }

    /// Ejects or inserts the medium of a removable target.
    pub fn eject(&mut self, id: u8) -> Result<(), String> {
        let t = self
            .targets
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| format!("no target at ID {id}"))?;
        if !t.removable {
            return Err(format!("ID {id} is not removable"));
        }
        match t.ejected.take() {
            Some(m) => {
                t.medium = m;
                self.log(&format!("SCSI ID {id}: medium inserted"));
            }
            None => {
                t.ejected = Some(std::mem::replace(&mut t.medium, OwnedMedium::Ejected));
                self.log(&format!("SCSI ID {id}: ejected"));
            }
        }
        self.publish();
        Ok(())
    }

    /// `POST /api/board/reset`: the old configuration goes to
    /// `spork-board.old` on a writable card, then the board restarts with
    /// factory defaults (BCF-70, WEB-152).
    pub fn board_reset(&mut self) {
        if !self.raw {
            let t = self.export_text(true);
            if let Some(v) = self.volume_mut() {
                v.write("spork-board.old", t.as_bytes());
                self.log("Old board configuration saved to spork-board.old");
            }
        }
        self.restart(true);
    }

    /// The link answers nothing now.
    pub fn link_down(&self) -> bool {
        // The answer to the restart request leaves before the board goes.
        self.ctl.unplugged
            || self.ctl.restart_at.is_none()
                && self.ctl.down_until.is_some_and(|t| Instant::now() < t)
    }

    /// Requests to `/api/` get no answer now (TST-8).
    pub fn api_down(&self) -> bool {
        self.ctl.api_down_until.is_some_and(|t| Instant::now() < t)
    }

    /// Writes the card and the board configuration into the state
    /// directory.
    pub fn persist(&mut self) {
        self.last_persist = Instant::now();
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let Some(dir) = self.opts.state.clone() else {
            return;
        };
        if let Some(v) = self.volume() {
            if let Err(e) = card::to_dir(v, &dir.join("card")) {
                eprintln!("websim: writing {}: {e}", dir.display());
            }
        }
    }

    pub fn state_dir(&self) -> Option<PathBuf> {
        self.opts.state.clone()
    }

    /// The control page's view of the simulation.
    pub fn sim_json(&self) -> String {
        let mut s = String::new();
        let _ = write!(
            s,
            "{{\"chip\":\"{}\",\"wifi_chip\":{},\"link\":\"{}\",\"workers\":{},\"scenario\":",
            self.opts.chip.name(),
            self.opts.wifi_chip,
            match self.opts.link {
                Link::Usb => "usb",
                Link::Wifi => "wifi",
            },
            self.workers()
        );
        spork_web::json::string(&mut s, self.scenario.as_bytes());
        let _ = write!(
            s,
            ",\"card\":{},\"boot\":\"{:08x}\",\"uptime_ms\":{},\"gen\":{},\"log\":{},\
             \"down\":{},\"unplugged\":{},\"slow_ms\":{},\"busy_ms\":{},\"drop_percent\":{},\
             \"activity\":{},\"chatter\":{},\"wifi\":{{\"state\":{},\"why\":{},\"ready\":{},\
             \"ssid\":{},\"fail\":{},\"networks\":\"{}\"}},\"region\":{{\"now\":\"{}\",\"next\":\"{}\"}},\
             \"ramdisk\":{},\"passthrough\":{},\"targets\":[",
            self.card.is_some(),
            self.boot_id,
            self.uptime_ms(),
            self.gen_value,
            self.log_end(),
            self.link_down(),
            self.ctl.unplugged,
            self.ctl.slow_ms,
            self.ctl.busy_ms,
            self.ctl.drop_percent,
            self.ctl.activity,
            self.ctl.chatter,
            self.wifi.state,
            self.wifi.why,
            self.wifi.ready,
            crate::json::string(self.wifi.ssid.as_bytes()),
            self.wifi.fail.map_or("null".to_string(), |w| w.to_string()),
            self.wifi.networks,
            self.region.now.key(),
            self.region.next.key(),
            self.board
                .cfg
                .ramdisk(self.hw)
                .map_or("null".into(), |r| r.id.to_string()),
            self.board.cfg.passthrough(self.hw).enabled,
        );
        for (i, t) in self.targets.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            let _ = write!(
                s,
                "{{\"id\":{},\"device\":\"{}\",\"removable\":{},\"ejected\":{}}}",
                t.id,
                t.device.code(),
                t.removable,
                t.medium == OwnedMedium::Ejected
            );
        }
        s.push_str("],\"scenarios\":[");
        for (i, (name, what)) in card::SCENARIOS.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            let _ = write!(
                s,
                "{{\"name\":\"{name}\",\"what\":{}}}",
                crate::json::string(what.as_bytes())
            );
        }
        s.push_str("]}");
        s
    }
}

fn device_of(t: DeviceType) -> Device {
    device(t)
}

/// The log line of a discovery event (`firmware/src/boot.rs`).
fn event_line(e: &Event<'_>) -> Option<String> {
    Some(match e {
        Event::IdInUse { path, id } => format!(
            "-- Ignoring {}, SCSI ID {} is already in use!",
            Text(path),
            id
        ),
        Event::RawFallback => "No images found, enabling RAW fallback partition".into(),
        Event::SectorRange { id, first, last } => {
            format!("SCSI ID {id}: card sectors {first} to {last} (SectorSDBegin, SectorSDEnd)")
        }
        Event::SectorRangeRefused {
            id,
            first,
            last,
            overlaps,
        } => format!(
            "SCSI ID {id}: card sectors {first} to {last} not presented: {}",
            if *overlaps {
                "the range overlaps the card's file system"
            } else {
                "the range ends before it begins"
            }
        ),
        Event::NoImages => return None,
        Event::RamDiskId { path, id } => format!(
            "SCSI ID {id}: {} skipped, the RAM disk has this ID",
            Text(path)
        ),
        Event::CouldNotOpenDir(d) => format!("Could not open directory: {}", Text(d)),
        Event::ImageDirectory { id, dir } => {
            format!("SCSI{id} using image directory '{}'", Text(dir))
        }
        Event::ImageDirectoryEmpty(d) => format!("Image directory '{}' was empty", Text(d)),
        Event::Empty(n) => format!("---- Error: image file {} is empty", Text(n)),
        Event::IdAssigned { path, id } => {
            format!("-- {} has no ID in its name, using ID {id}", Text(path))
        }
        other => format!("{other:?}"),
    })
}

/// Present on the bus, for the card model (WEB-104).
pub fn present(sim: &Sim, id: u8) -> spork_config::card_form::Present<'static> {
    let n = sim.noted.get(usize::from(id)).cloned().unwrap_or_default();
    let ram = sim.board.cfg.ramdisk(sim.hw).is_some_and(|r| r.id == id);
    let answers = sim.targets.iter().any(|t| t.id == id);
    spork_config::card_form::Present {
        answers,
        path: intern(&n.path),
        by_name: n.source == Some(Origin::Name),
        ram,
        // The whole card (CFG-110) answers with the RAW fallback's slot,
        // which has no source, or with no slot on a card without a file
        // system (BCF-47).
        passthrough: answers && !ram && n.source.is_none(),
        no_room: false,
        off: n.off.is_some(),
        geometry: sim.targets.iter().find(|t| t.id == id).and_then(geometry),
    }
}

/// The geometry a disk target reports for its capacity (DSK-49, DSK-50).
fn geometry(t: &Target) -> Option<(u16, u8)> {
    let Capacity::Blocks { blocks, block_size } = t.capacity else {
        return None;
    };
    let g = match t.device {
        Device::Floppy => spork_disk::FloppyFormat::of(blocks, block_size, None).geometry,
        Device::Fixed | Device::Removable | Device::MagnetoOptical | Device::Zip100
            if blocks > 0 =>
        {
            spork_disk::Geometry::derive(blocks)
        }
        _ => return None,
    };
    Some((
        g.sectors_per_track.min(0xFFFF) as u16,
        g.heads.min(255) as u8,
    ))
}
