//! Core 0's part of the launch drive (USB-50): it measures the files
//! whose source it owns for a snapshot, and renders their sectors between
//! SCSI commands, as it serves the web interface (WEB-3): `STATUS.TXT`,
//! `spork-board.toml`, the card configuration and the offline page.
//!
//! Core 1 sends a [`Job`] through [`JOBS`]; core 0 answers through
//! [`DONE`] with the job's number, so an answer core 1 stopped waiting
//! for is told apart. A rendered sector goes into [`SECTOR`], the drive's
//! one sector buffer (USB-51).

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use embassy_futures::block_on;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use spork_fs::{File, Volume};
use spork_launch::{
    Crlf, JsStr, Kind, SECTOR as SECTOR_BYTES, Sink, cut_at, cut_note, cut_note_len, cut_search_end,
};

use super::Identity;
use crate::storage::{CardState, SdHandle, SharedBuffer, SharedCard};

/// Hash of the board's state as the launch drive shows it (USB-31): the
/// card, the configurations, the images and the targets, without
/// activity counters and bus events. Core 0 sets it with every status
/// snapshot; a change makes a change cycle due.
pub static STATE: AtomicU32 = AtomicU32::new(0);

/// The device identity, for the status (set by core 1 at USB start).
pub static IDENTITY: AtomicPtr<Identity> = AtomicPtr::new(core::ptr::null_mut());

/// Headroom of `STATUS.TXT` over its length at the snapshot (USB-30).
const STATUS_HEADROOM: u32 = 256;

/// The offline page (USB-12) before and after the board export.
const OFFLINE_HEAD: &str = include_str!(concat!(env!("OUT_DIR"), "/offline-head.html"));
const OFFLINE_TAIL: &str = include_str!(concat!(env!("OUT_DIR"), "/offline-tail.html"));

/// A card configuration file cut at `at` bytes of its `file_size`
/// (USB-15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    pub at: u32,
    /// The file's size, at most 4 GiB in what the note says.
    pub file_size: u32,
}

/// The card configuration in a snapshot.
#[derive(Clone, Copy, Debug)]
pub struct CardFile {
    pub kind: Kind,
    pub size: u32,
    pub hash: u32,
    pub cut: Option<Cut>,
}

/// The files of core 0 for a snapshot: size and hash.
#[derive(Clone, Copy, Debug)]
pub struct Measured {
    pub status: (u32, u32),
    pub board: (u32, u32),
    pub card: Option<CardFile>,
    /// The offline page, when asked for.
    pub offline: Option<(u32, u32)>,
}

/// What a sector's rendering needs of its snapshot: the uptime of
/// `STATUS.TXT`, the cut of the card file.
#[derive(Clone, Copy)]
pub struct Context {
    pub uptime_ms: u64,
    pub cut: Option<Cut>,
}

pub enum Job {
    /// The sizes for a snapshot; `offline` with the offline page.
    Measure { uptime_ms: u64, offline: bool },
    /// The sector of `kind` from `offset` (`Kind::Open`: the offline
    /// page).
    Render {
        kind: Kind,
        offset: u32,
        cx: Context,
    },
}

pub enum Done {
    Measured(Measured),
    /// The sector is in [`SECTOR`]; the file's rendered length.
    Rendered(u32),
}

pub static JOBS: Channel<CriticalSectionRawMutex, (u32, Job), 1> = Channel::new();
pub static DONE: Signal<CriticalSectionRawMutex, (u32, Done)> = Signal::new();
/// The drive's sector buffer. Core 1 owns it while [`OWNER`] is 0; it
/// lends it to a render job with [`lend`] and takes it back with
/// [`take_back`] once the answer came or the wait ended. Core 0 writes it
/// only inside a critical section that finds the job still the owner, so
/// an answer core 1 gave up on leaves it alone.
pub struct SectorBuf(UnsafeCell<[u8; SECTOR_BYTES]>);

// SAFETY: the ownership rule above keeps the two cores apart.
unsafe impl Sync for SectorBuf {}

impl SectorBuf {
    /// Core 1's access.
    ///
    /// # Safety
    ///
    /// Core 1 alone calls it, while it owns the buffer, and keeps no
    /// reference across a [`lend`].
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn core1(&self) -> &mut [u8; SECTOR_BYTES] {
        // SAFETY: as the caller guarantees.
        unsafe { &mut *self.0.get() }
    }
}

pub static SECTOR: SectorBuf = SectorBuf(UnsafeCell::new([0; SECTOR_BYTES]));
static OWNER: AtomicU32 = AtomicU32::new(0);

/// Core 1 lends the sector buffer to job `n`.
pub fn lend(n: u32) {
    critical_section::with(|_| OWNER.store(n, Ordering::Relaxed));
}

/// Core 1 takes the sector buffer back.
pub fn take_back() {
    critical_section::with(|_| OWNER.store(0, Ordering::Relaxed));
}

/// Core 0 puts the sector of job `n` into the buffer, unless core 1 has
/// taken it back.
fn deliver(n: u32, b: &[u8; SECTOR_BYTES]) {
    critical_section::with(|_| {
        if OWNER.load(Ordering::Relaxed) == n {
            // SAFETY: job `n` owns the buffer and core 1 does not touch
            // it until it takes it back, which this critical section
            // keeps out.
            unsafe { *SECTOR.0.get() = *b };
        }
    });
}

const TOML: &[u8] = b"spork.toml";
const INI: &[u8] = b"bluescsi.ini";

/// Runs the waiting job, if any. Called from the main loop while the bus
/// is free.
#[inline(never)]
pub fn serve(shared: &'static SharedCard) {
    let Ok((n, job)) = JOBS.try_receive() else {
        return;
    };
    let done = crate::boot::on_idle_stack(None, || block_on(run(shared, n, job)));
    DONE.signal((n, done));
}

/// Writes a file whose source is not the card.
fn text(s: &mut Sink<'_>, kind: Kind, uptime_ms: u64) {
    match kind {
        Kind::Status => status(s, uptime_ms),
        Kind::Board => {
            let _ = crate::bcf::files::export_to(&mut Crlf(s));
        }
        Kind::Open => {
            s.bytes(OFFLINE_HEAD.as_bytes());
            let _ = crate::bcf::files::export_to(&mut JsStr(s));
            s.bytes(OFFLINE_TAIL.as_bytes());
        }
        _ => {}
    }
}

/// `STATUS.TXT` (USB-13): the status JSON goes into the transfer
/// buffer, idle while the bus is free, and is put into words.
fn status(s: &mut Sink<'_>, uptime_ms: u64) {
    let id = IDENTITY.load(Ordering::Relaxed);
    if id.is_null() {
        return;
    }
    // SAFETY: core 1 stored a `&'static Identity`.
    let id = unsafe { &*id };
    // SAFETY: the bus is free and no disk runs a command.
    let buf = unsafe { SharedBuffer::transfer_scratch() };
    let n = super::http::status_json(id, buf, "usb");
    let json = core::str::from_utf8(&buf[..n]).unwrap_or("{}");
    spork_web::status_text::write(s, spork_web::jread::J(json), uptime_ms);
}

fn measure(kind: Kind, uptime_ms: u64) -> (u32, u32) {
    let mut s = Sink::measure();
    text(&mut s, kind, uptime_ms);
    (s.len(), s.hash())
}

async fn run(shared: &'static SharedCard, n: u32, job: Job) -> Done {
    match job {
        Job::Measure { uptime_ms, offline } => {
            let (len, hash) = measure(Kind::Status, uptime_ms);
            Done::Measured(Measured {
                status: (len + STATUS_HEADROOM, hash),
                board: measure(Kind::Board, 0),
                card: measure_card(shared).await,
                offline: offline.then(|| measure(Kind::Open, 0)),
            })
        }
        Job::Render { kind, offset, cx } => {
            let mut b = [0u8; SECTOR_BYTES];
            let mut s = Sink::window(&mut b, offset);
            match kind {
                Kind::CardToml | Kind::CardIni => render_card(shared, kind, cx.cut, &mut s).await,
                k => text(&mut s, k, cx.uptime_ms),
            }
            let len = s.len();
            deliver(n, &b);
            Done::Rendered(len)
        }
    }
}

async fn mount(shared: &'static SharedCard) -> Option<(Volume, SdHandle)> {
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return None;
    }
    let mut dev = SdHandle(shared);
    let vol = Volume::mount(&mut dev).await.ok()?;
    Some((vol, dev))
}

/// The card configuration source (USB-15): `spork.toml`, else
/// `bluescsi.ini`; its size in the snapshot, cut when the file is over
/// 64 KiB.
async fn measure_card(shared: &'static SharedCard) -> Option<CardFile> {
    let (vol, mut dev) = mount(shared).await?;
    let mut found = None;
    for (name, kind) in [(TOML, Kind::CardToml), (INI, Kind::CardIni)] {
        if let Ok(Some(e)) = vol.lookup(&mut dev, name).await
            && !e.attributes.is_dir()
        {
            found = Some((e, kind));
            break;
        }
    }
    let (e, kind) = found?;
    let hash = (e.size as u32)
        ^ (u32::from(e.modified.date) << 16)
        ^ u32::from(e.modified.time)
        ^ (e.size >> 32) as u32;
    let Some(end) = cut_search_end(e.size) else {
        return Some(CardFile {
            kind,
            size: e.size as u32,
            hash,
            cut: None,
        });
    };
    let mut tail = [0u8; SECTOR_BYTES];
    let start = end - SECTOR_BYTES as u32;
    let file: File<{ crate::storage::EXTENTS }> = File::open(&vol, &mut dev, &e).await.ok()?;
    file.read(&mut dev, u64::from(start), &mut tail)
        .await
        .ok()?;
    let at = cut_at(&tail, start);
    Some(CardFile {
        kind,
        size: at + cut_note_len(e.size),
        hash,
        cut: Some(Cut {
            at,
            file_size: e.size.min(u64::from(u32::MAX)) as u32,
        }),
    })
}

/// The bytes of the card file of `kind` in the window of `s`; nothing
/// when it has become unreadable, so the sector reads as padding.
async fn render_card(shared: &'static SharedCard, kind: Kind, cut: Option<Cut>, s: &mut Sink<'_>) {
    let Some((vol, mut dev)) = mount(shared).await else {
        return;
    };
    let name = if kind == Kind::CardToml { TOML } else { INI };
    let Ok(Some(e)) = vol.lookup(&mut dev, name).await else {
        return;
    };
    let Ok(file) = File::<{ crate::storage::EXTENTS }>::open(&vol, &mut dev, &e).await else {
        return;
    };
    let offset = s.start();
    let limit = cut.map_or(e.size, |c| u64::from(c.at)).min(e.size);
    let n = limit
        .saturating_sub(u64::from(offset))
        .min(SECTOR_BYTES as u64) as usize;
    let mut buf = [0u8; SECTOR_BYTES];
    if n > 0 {
        if file
            .read(&mut dev, u64::from(offset), &mut buf[..n])
            .await
            .is_err()
        {
            return;
        }
        s.skip_to(offset);
        s.bytes(&buf[..n]);
    }
    if let Some(c) = cut {
        s.skip_to(c.at);
        cut_note(s, u64::from(c.file_size));
    }
}

/// A job from core 1 waits.
pub fn pending() -> bool {
    !JOBS.is_empty()
}

/// The next job number of core 1.
pub fn next_job() -> u32 {
    static N: portable_atomic::AtomicU32 = portable_atomic::AtomicU32::new(0);
    N.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}
