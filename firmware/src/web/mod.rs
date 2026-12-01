//! The web interface over the USB network link (WEB-1, RP2350 only).
//!
//! Core 1 runs the USB device (CDC-NCM network adapter, CDC ACM console,
//! launch drive), the network stack, the DHCP server, the mDNS responder
//! and the HTTP server in its own executor (`net`). Core 0 keeps the SCSI
//! loop and owns the SD card (WEB-3):
//!
//! - It publishes a status snapshot (card, targets, configuration source)
//!   after start-up, after every slot check and after every reload; core 1
//!   copies it under a critical section ([`SNAPSHOT`]).
//! - Requests that need the card or the log ring go to core 0 as a [`Job`]
//!   through [`JOBS`], with their data in the [`mailbox`]. The main loop
//!   serves them while the bus is free, at the moments it checks the slot
//!   (`service`), and answers through [`DONE`].
//! - Lines for the text log go to core 0 through [`NOTES`]; core 1 never
//!   writes the log ring itself.
//!
//! The code of this module runs from the flash (`memory/rp2350.x`).

mod console;
mod dhcp;
mod http;
mod launch;
mod mdns;
mod net;
pub mod service;

use core::cell::UnsafeCell;
use core::fmt::Write as _;
use core::net::{Ipv4Addr, Ipv6Addr};

use embassy_rp::Peri;
use embassy_rp::peripherals::{CORE1, USB};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use heapless::String;

pub use service::{note_image, publish, reloaded, serve, wait};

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
pub const SNAPSHOT_BYTES: usize = 3072;

/// The status snapshot: JSON members (`"card":…,"targets":…`) without the
/// enclosing braces.
pub static SNAPSHOT: CsCell<String<SNAPSHOT_BYTES>> = CsCell::new(String::new());

/// Largest `spork.toml` (SCF-5) and largest piece of a log moved at once.
pub const MAILBOX_BYTES: usize = 16 * 1024;

struct Mailbox(UnsafeCell<[u32; MAILBOX_BYTES / 4]>);

// SAFETY: the protocol of `mailbox` gives the buffer to one side at a time.
unsafe impl Sync for Mailbox {}

static MAILBOX: Mailbox = Mailbox(UnsafeCell::new([0; MAILBOX_BYTES / 4]));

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
    // SAFETY: the caller holds the buffer by the protocol above.
    unsafe { core::slice::from_raw_parts_mut(MAILBOX.0.get().cast::<u8>(), MAILBOX_BYTES) }
}

/// Which configuration file a job reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConfigFile {
    /// The file the configuration comes from (SCF-2).
    Active,
    Toml,
    Ini,
}

/// Work core 0 does for the web interface between SCSI commands.
pub enum Job {
    /// The log ring from position `from` into the mailbox.
    Log { from: u64 },
    /// `log.txt` from `offset` (the last mailbox-full when `None`).
    LogFile { offset: Option<u64> },
    /// A configuration file into the mailbox.
    ConfigGet(ConfigFile),
    /// The first `len` mailbox bytes as the new `spork.toml`.
    ConfigPut { len: usize },
    /// Removes `spork.toml`.
    ConfigDelete,
    /// Reloads settings and images as after a card insertion.
    Reload,
}

/// Core 0's answer to a [`Job`].
#[derive(Clone, Copy, Default)]
pub struct Done {
    /// Error text; empty on success.
    pub error: &'static str,
    /// Mailbox bytes of the reply.
    pub len: usize,
    /// Job-specific values: the ring start and end, the file offset and
    /// size, the configuration flags.
    pub a: u64,
    pub b: u64,
}

pub static JOBS: Channel<CriticalSectionRawMutex, Job, 1> = Channel::new();
pub static DONE: Signal<CriticalSectionRawMutex, Done> = Signal::new();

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

/// A network event line for the USB console and defmt (`say!`).
pub fn console_line(args: core::fmt::Arguments<'_>) {
    console::log_line(args);
}

/// A text log line (core 0) for the USB console.
#[inline(always)]
pub fn console_mirror(line: &[u8]) {
    console::mirror(line);
}

/// Starts core 1 with the USB device, the network and the web server.
pub fn start(core1: Peri<'static, CORE1>, usb: Peri<'static, USB>) {
    net::start(core1, usb);
}
