//! The web interface (WEB-1): over the USB network link and over WiFi on
//! W modules (`crate::wifi`).
//!
//! On the RP2350, core 1 runs the USB device (CDC-NCM network adapter,
//! the CDC ACM console of `crate::usb::console` with the network status
//! key, launch drive), the network stack, the DHCP server, the mDNS
//! responder and the HTTP server in its own executor (`net`). On the
//! RP2040, core 1 runs the USB console (`crate::usb`) and, in the region
//! of BCF-48, either the USB network link (`net`) or, on a W module, the
//! WiFi link, each with two HTTP workers (WEB-25). Core 0 keeps the SCSI
//! loop and owns the SD card (WEB-3):
//!
//! - It publishes a status snapshot (card, targets, configuration source)
//!   after start-up, after every slot check and after every reload; core 1
//!   copies it under a critical section ([`SNAPSHOT`]). The snapshot's
//!   state generation ([`GENERATION`]) ends the event requests that wait
//!   on core 1 (WEB-70, WEB-71).
//! - Requests that need the card go to core 0 as a [`Job`]
//!   through [`JOBS`], with their data in the [`mailbox`]. The main loop
//!   serves them while the bus is free, at the moments it checks the slot
//!   (`service`), and answers through [`DONE`].
//! - Lines for the text log go to core 0 through [`NOTES`]; core 1 never
//!   writes the log ring itself.
//!
//! The code of this module runs from the flash (`memory/rp2350.x`).

pub(crate) mod console;
mod dhcp;
pub(crate) mod drive_files;
mod files;
pub(crate) mod form;
pub(crate) mod http;
mod images;
pub(crate) mod launch;
pub(crate) mod mdns;
#[cfg(feature = "rp2350")]
pub(crate) mod net;
#[cfg(feature = "rp2040")]
#[path = "net_rp2040.rs"]
pub(crate) mod net;
pub mod service;
pub(crate) mod usb_link;

use core::cell::UnsafeCell;
use core::fmt::Write as _;
use core::net::{Ipv4Addr, Ipv6Addr};
use core::sync::atomic::Ordering;

#[cfg(feature = "rp2350")]
use embassy_rp::Peri;
#[cfg(feature = "rp2350")]
use embassy_rp::peripherals::{CORE1, USB, WATCHDOG};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use heapless::String;
use portable_atomic::AtomicU32;

pub use service::{
    bus_reset, keep_images, note_image, note_load, note_no_room, note_off, publish, serve, wait,
};

/// A value both cores use, each access inside a critical section, which
/// on the RP2350 also holds the cross-core spinlock.
pub struct CsCell<T>(UnsafeCell<T>);

// SAFETY: every access goes through `with`, one at a time across cores.
unsafe impl<T: Send> Sync for CsCell<T> {}

impl<T> CsCell<T> {
    pub const fn new(v: T) -> Self {
        CsCell(UnsafeCell::new(v))
    }

    /// Runs `f` on the value inside a critical section; keep it short.
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        // SAFETY: the critical section excludes every other access.
        critical_section::with(|_| f(unsafe { &mut *self.0.get() }))
    }
}

/// Bytes of the status snapshot core 0 publishes.
pub const SNAPSHOT_BYTES: usize = 4096;

/// The status snapshot: JSON members (`"card":…,"targets":…`) without the
/// enclosing braces.
#[cfg_attr(feature = "rp2040", unsafe(link_section = ".scratch_data"))]
pub static SNAPSHOT: CsCell<String<SNAPSHOT_BYTES>> = CsCell::new(String::new());

/// The state generation of the last snapshot (WEB-70).
pub static GENERATION: AtomicU32 = AtomicU32::new(0);

/// Differs on every power-up and restart (WEB-71): random bits of the
/// ring oscillator, drawn at start-up.
pub static BOOT_ID: AtomicU32 = AtomicU32::new(0);

/// The web password over WiFi (WEB-32): set at start-up and by every
/// save of the board configuration, so a new one applies at once.
static WIFI_PASSWORD: CsCell<String<64>> = CsCell::new(String::new());

/// Takes the board's `[web] password` for the WiFi link (WEB-32).
pub fn set_wifi_password(board: &spork_config::board::BoardConfig) {
    use spork_config::board::{Key, Val};
    let pw = match board.get(Key::WebPassword) {
        Some(Val::Str(s)) => s,
        _ => &[][..],
    };
    WIFI_PASSWORD.with(|p| {
        p.clear();
        let _ = p.push_str(core::str::from_utf8(pw).unwrap_or(""));
    });
}

/// Takes a `[web] password` saved over the web interface: a new one
/// applies at once, a removed one at the next restart, so the page that
/// removed it can still restart the board (WEB-32).
pub fn save_wifi_password(board: &spork_config::board::BoardConfig) {
    use spork_config::board::{Key, Val};
    if matches!(board.get(Key::WebPassword), Some(Val::Str(s)) if !s.is_empty()) {
        set_wifi_password(board);
    }
}

/// A web password for the WiFi link is set (WEB-32).
pub fn wifi_password_set() -> bool {
    WIFI_PASSWORD.with(|p| !p.is_empty())
}

/// The request header carries the WiFi link's web password (WEB-32).
pub fn wifi_authorized(head: &str) -> bool {
    let mut pw = String::<64>::new();
    WIFI_PASSWORD.with(|p| pw.clone_from(p));
    !pw.is_empty() && spork_web::auth::authorized(head, pw.as_bytes())
}

/// Largest request body and largest piece of a log moved at once:
/// 16 KiB on the RP2350, 8 KiB on the RP2040 (WEB-56).
#[cfg(feature = "rp2350")]
pub const MAILBOX_BYTES: usize = 16 * 1024;
#[cfg(feature = "rp2040")]
pub const MAILBOX_BYTES: usize = 8 * 1024;

/// The answer to a request body longer than `MAILBOX_BYTES`.
#[cfg(feature = "rp2350")]
pub fn body_limited() -> &'static str {
    const _: () = assert!(MAILBOX_BYTES == 16 * 1024);
    spork_config::flash!("the body is limited to 16 KiB")
}
#[cfg(feature = "rp2040")]
pub fn body_limited() -> &'static str {
    const _: () = assert!(MAILBOX_BYTES == 8 * 1024);
    spork_config::flash!("the body is limited to 8 KiB")
}

#[cfg(feature = "rp2350")]
struct Mailbox(UnsafeCell<[u32; MAILBOX_BYTES / 4]>);

// SAFETY: the protocol of `mailbox` gives the buffer to one side at a time.
#[cfg(feature = "rp2350")]
unsafe impl Sync for Mailbox {}

#[cfg(feature = "rp2350")]
static MAILBOX: Mailbox = Mailbox(UnsafeCell::new([0; MAILBOX_BYTES / 4]));

/// On the RP2040 the mailbox lives in the region of BCF-48 (WEB-56),
/// placed when the USB or the WiFi link starts; null before.
#[cfg(feature = "rp2040")]
static MAILBOX: portable_atomic::AtomicPtr<u32> =
    portable_atomic::AtomicPtr::new(core::ptr::null_mut());

/// Hands the mailbox to the web interface (RP2040: from the region).
#[cfg(feature = "rp2040")]
pub fn set_mailbox(mb: &'static mut [u32; MAILBOX_BYTES / 4]) {
    MAILBOX.store(mb.as_mut_ptr(), Ordering::Release);
}

/// Held by the HTTP worker that uses the mailbox.
pub static MAILBOX_LOCK: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());

/// The mailbox: request and reply data of a [`Job`], word aligned for the
/// SD card's DMA.
///
/// # Safety
///
/// On core 1 only while holding [`MAILBOX_LOCK`] and no job is in flight;
/// on core 0 only while serving a job, between receiving it from [`JOBS`]
/// and signalling [`DONE`].
pub unsafe fn mailbox() -> &'static mut [u8] {
    #[cfg(feature = "rp2350")]
    // SAFETY: the caller holds the buffer by the protocol above.
    unsafe {
        core::slice::from_raw_parts_mut(MAILBOX.0.get().cast::<u8>(), MAILBOX_BYTES)
    }
    #[cfg(feature = "rp2040")]
    {
        let p = MAILBOX.load(Ordering::Acquire).cast::<u8>();
        if p.is_null() {
            return &mut [];
        }
        // SAFETY: as above; the region keeps the buffer for good.
        unsafe { core::slice::from_raw_parts_mut(p, MAILBOX_BYTES) }
    }
}

/// Part of the mailbox: `len` bytes from `start`. An upload hands one
/// half to core 0 while core 1 fills the other (WEB-56, WEB-170).
///
/// # Safety
///
/// As [`mailbox`], for the part: core 1 uses a part that no job in
/// flight uses, core 0 the part of the job it serves.
pub unsafe fn mailbox_part(start: usize, len: usize) -> &'static mut [u8] {
    #[cfg(feature = "rp2350")]
    let p = MAILBOX.0.get().cast::<u8>();
    #[cfg(feature = "rp2040")]
    let p = MAILBOX.load(Ordering::Acquire).cast::<u8>();
    if p.is_null() {
        return &mut [];
    }
    let end = (start + len).min(MAILBOX_BYTES);
    let start = start.min(end);
    // SAFETY: within the mailbox; the caller holds the part by the
    // protocol above, so no other reference covers it.
    unsafe { core::slice::from_raw_parts_mut(p.add(start), end - start) }
}

/// Timing of the last upload piece core 0 served (WEB-170): from its
/// hand-over to core 0's start, and core 0's time writing it, in µs.
pub static PIECE_PICKUP_US: AtomicU32 = AtomicU32::new(0);
pub static PIECE_WRITE_US: AtomicU32 = AtomicU32::new(0);

/// Which configuration file a job reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConfigFile {
    /// The file the configuration comes from (SCF-2).
    Active,
    Toml,
    Ini,
    /// `bluescsi.ini` converted to `spork.toml` text (SCF-30, WEB-140).
    Converted,
}

/// Work core 0 does for the web interface between SCSI commands.
pub enum Job {
    /// `log.txt` from `offset` (the last mailbox-full when `None`).
    LogFile { offset: Option<u64> },
    /// A configuration file into the mailbox.
    ConfigGet(ConfigFile),
    /// Applies the operations of the first `len` mailbox bytes to their
    /// `spork.toml` text and checks it (WEB-115, WEB-126); the answer's
    /// bytes from `at` on (WEB-56).
    ConfigCheck { len: usize, at: usize },
    /// Saves the first `len` mailbox bytes as `spork.toml` when the file
    /// on the card has revision `rev`; with `apply` the configuration is
    /// applied (WEB-116, WEB-130). The answer's bytes from `at` on
    /// (WEB-56).
    ConfigSave {
        len: usize,
        rev: u32,
        apply: bool,
        at: usize,
    },
    /// Writes `spork.toml` converted from `bluescsi.ini` (SCF-4, WEB-140).
    ConfigConvert,
    /// The image candidates of the directories in the first `len`
    /// mailbox bytes, from entry `from` on (WEB-160).
    Images { len: usize, from: u32 },
    /// The free space and the blank image being written (WEB-161,
    /// WEB-163).
    ImagesState,
    /// Creates the blank image the first `len` mailbox bytes describe
    /// (WEB-163).
    CreateImage { len: usize },
    /// Stops the blank image being written (WEB-163).
    CancelImage,
    /// Imports the board configuration in the first `len` mailbox bytes;
    /// with `apply` it is saved (WEB-152, BCF-64).
    BoardImport {
        len: usize,
        apply: bool,
        /// The request came over WiFi (PLT-114b).
        wifi: bool,
    },
    /// Returns the board configuration to factory defaults and restarts
    /// (WEB-152, BCF-70).
    BoardReset,
    /// Stores the card's WiFi settings on the board (WEB-151, BCF-32).
    WifiFromCard,
    /// Removes `spork.toml`.
    ConfigDelete,
    /// Reloads settings and images as after a card insertion.
    Reload,
    /// The board configuration's working copy, messages and model as
    /// JSON into the mailbox (WEB-151).
    Board,
    /// Applies the operations of the first `len` mailbox bytes to their
    /// text and checks it (WEB-115, WEB-126).
    BoardCheck { len: usize },
    /// Saves the first `len` mailbox bytes as the board configuration
    /// when its revision is `rev` (WEB-116, WEB-130); with `join`, WiFi
    /// joins the saved network at once (WEB-156).
    BoardSave {
        len: usize,
        rev: u32,
        join: bool,
        /// The request came over WiFi (PLT-114b).
        wifi: bool,
    },
    /// Restarts the device (WEB-134).
    Restart,
    /// A request of the conversion dialog or the Images sub-tab: its
    /// query in the first `qlen` mailbox bytes (WEB-145, WEB-164 to
    /// WEB-171).
    Api { api: files::Api, qlen: usize },
    /// A piece of an upload request (WEB-170): the query in the first
    /// `qlen` mailbox bytes, the piece's `len` bytes for file position
    /// `at` from mailbox byte `half` on, handed over at `sent` (µs since
    /// start-up); the request's `last` piece completes the card's write.
    /// Core 0 uses only the query's 512 bytes and this half, so core 1
    /// fills the other half meanwhile.
    Upload {
        qlen: usize,
        half: usize,
        len: usize,
        at: u64,
        last: bool,
        sent: u64,
    },
}

/// The card left the slot: unfinished uploads start again (WEB-170).
pub fn card_changed() {
    files::card_changed();
}

/// [`Done::error`] of a job whose mailbox holds `{"error":"…"}` with a
/// message made for the request.
pub const FORMATTED: &str = "\u{1}";

/// Core 0's answer to a [`Job`].
#[derive(Clone, Copy, Default)]
pub struct Done {
    /// Error text; empty on success.
    pub error: &'static str,
    /// Mailbox bytes of the reply.
    pub len: usize,
    /// Job-specific values: the file offset and size, the configuration
    /// flags.
    pub a: u64,
    pub b: u64,
}

pub static JOBS: Channel<CriticalSectionRawMutex, Job, 1> = Channel::new();
pub static DONE: Signal<CriticalSectionRawMutex, Done> = Signal::new();

/// The gate in front of [`JOBS`] (INI-007), closed while the initiator
/// uses the SCSI bus.
static GATE: critical_section::Mutex<core::cell::RefCell<spork_web::gate::Gate>> =
    critical_section::Mutex::new(core::cell::RefCell::new(spork_web::gate::Gate::new()));

/// Runs `f` on the gate; both cores wait for each other here.
fn with_gate<R>(f: impl FnOnce(&mut spork_web::gate::Gate) -> R) -> R {
    critical_section::with(|cs| f(&mut GATE.borrow_ref_mut(cs)))
}

/// Core 0 serves jobs from now on.
pub fn open_gate() {
    with_gate(|g| g.open());
}

/// Core 0 stops serving jobs; `false` while a request is inside, which
/// core 0 serves first.
pub fn close_gate() -> bool {
    with_gate(|g| g.close())
}

/// A request that needs core 0 comes in, until [`leave_gate`]; `false`
/// while the gate is closed.
fn enter_gate() -> bool {
    with_gate(|g| g.enter())
}

fn leave_gate() {
    with_gate(|g| g.leave());
}

/// A line for the text log, from core 1.
pub type Note = String<120>;
pub static NOTES: Channel<CriticalSectionRawMutex, Note, 4> = Channel::new();

/// Formats a line for the text log; dropped while the queue is full.
pub fn note(args: core::fmt::Arguments<'_>) {
    let mut s = Note::new();
    let _ = s.write_fmt(args);
    let _ = NOTES.try_send(s);
}

/// Addresses and names of this device, fixed at start-up.
pub struct Identity {
    pub chip_id: u64,
    pub serial: String<16>,
    pub hostname: &'static str,
    pub unique_name: String<16>,
    pub device_ip: Ipv4Addr,
    /// IPv6 link-local address (WEB-44).
    pub device_ip6: Ipv6Addr,
    pub host_ip: Ipv4Addr,
}

/// Starts core 1 with the USB device, the network and the web server.
#[cfg(feature = "rp2350")]
pub fn start(
    core1: Peri<'static, CORE1>,
    usb: Peri<'static, USB>,
    watchdog: Peri<'static, WATCHDOG>,
) {
    BOOT_ID.store(embassy_rp::clocks::RoscRng.next_u32(), Ordering::Relaxed);
    set_wifi_password(crate::bcf::board());
    net::start(core1, usb, watchdog);
}

/// Readies the web interface on the RP2040, whose core 1 runs the USB
/// console from the start; the USB or the WiFi link starts it once the
/// region is handed over (WEB-25).
#[cfg(feature = "rp2040")]
pub fn start() {
    BOOT_ID.store(embassy_rp::clocks::RoscRng.next_u32(), Ordering::Relaxed);
    set_wifi_password(crate::bcf::board());
}
