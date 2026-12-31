//! Core 0's background work for the image picker (WEB-161, WEB-163): the
//! card's free space, counted in pieces, and blank images, written in
//! pieces. Each piece reads or writes for at most about 4 ms while the
//! bus is free ([`background`]); the main loop goes on with the bus in
//! between (WEB-3).

use core::fmt::Write as _;

use embassy_futures::block_on;
use embassy_time::{Duration, Instant};
use heapless::Vec;
use spork_config::{flash, pieces};
use spork_fs::{BlockDevice as _, DirEntry, File, FreeCounter, FsType, Volume};

use super::Done;
use crate::bcf::SliceWriter;
use crate::boot::SPORK_SLOT_STATS;
use crate::storage::{CardState, SdHandle, SharedBuffer, SharedCard};
use crate::textlog::{log_info, log_warn};

/// Card time one piece takes at most (WEB-163).
const SLICE: Duration = Duration::from_millis(4);
/// Bytes written or read per device call: 16 KiB, or the transfer buffer
/// where it is smaller (8 KiB on the RP2040).
const CHUNK: usize = if crate::storage::TRANSFER < 16 * 1024 {
    crate::storage::TRANSFER
} else {
    16 * 1024
};

/// The card's free space (WEB-161).
#[derive(Clone, Copy)]
enum Free {
    Unknown,
    /// Asked for by a listing: the next background piece reads the FSInfo
    /// count or starts counting.
    Wanted,
    Counting(FreeCounter),
    /// Free bytes.
    Known(u64),
}

/// How a blank image stands (WEB-163).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Writing,
    Done,
    Cancelled,
    Failed(&'static str),
}

/// A blank image being written.
struct Create {
    path: Vec<u8, 64>,
    entry: DirEntry,
    size: u64,
    /// Bytes zeroed so far.
    done: u64,
    phase: Phase,
    cancel: bool,
}

struct State {
    /// Card insertions and removals the state belongs to.
    events: u32,
    vol: Option<Volume>,
    free: Free,
    create: Option<Create>,
}

static mut STATE: State = State {
    events: u32::MAX,
    vol: None,
    free: Free::Unknown,
    create: None,
};

fn state() -> &'static mut State {
    let p = &raw mut STATE;
    // SAFETY: the main task (core 0) alone uses it, and no caller keeps
    // the reference across a call that takes another.
    unsafe { &mut *p }
}

fn card_events() -> u32 {
    use core::sync::atomic::Ordering;
    SPORK_SLOT_STATS[3].load(Ordering::Relaxed) + SPORK_SLOT_STATS[4].load(Ordering::Relaxed)
}

/// The state, forgotten when the card changed since.
fn current() -> &'static mut State {
    let s = state();
    let ev = card_events();
    if s.events != ev {
        s.events = ev;
        s.vol = None;
        s.free = Free::Unknown;
        if s.create.as_ref().is_some_and(|c| c.phase == Phase::Writing) {
            log_warn!("Blank image not finished: the SD card changed");
        }
        s.create = None;
    }
    s
}

/// The free space for a folder listing (WEB-164): known, or `None`
/// with the count started in the background when it is unknown.
pub fn free_for_listing() -> Option<u64> {
    let s = current();
    match s.free {
        Free::Known(n) => Some(n),
        Free::Unknown => {
            s.free = Free::Wanted;
            None
        }
        _ => None,
    }
}

/// The card's files changed: the free space is counted again (WEB-161).
pub fn files_changed() {
    let s = current();
    if !matches!(s.free, Free::Counting(_)) {
        s.free = Free::Unknown;
    }
}

async fn volume(shared: &'static SharedCard) -> Option<Volume> {
    let s = current();
    if s.vol.is_none() && matches!(&*shared.borrow(), CardState::Ready(_)) {
        s.vol = Volume::mount(&mut SdHandle(shared)).await.ok();
    }
    s.vol
}

/// Writes `"free":N` (bytes) or `"free":null,"counting":true` and starts
/// counting when the free space is unknown (WEB-161).
async fn free_json(shared: &'static SharedCard, w: &mut SliceWriter<'_>) {
    let Some(vol) = volume(shared).await else {
        let _ = w.write_str("\"free\":null");
        return;
    };
    let s = current();
    if let Free::Unknown | Free::Wanted = s.free {
        // SAFETY: jobs run while the bus is free and no disk runs a command.
        let buf = unsafe { SharedBuffer::transfer_scratch() };
        let sector: &mut [u8; 512] = (&mut buf[..512]).try_into().expect("512 bytes");
        s.free = match FreeCounter::hint(&vol, &mut SdHandle(shared), sector).await {
            Ok(Some(n)) => Free::Known(u64::from(n) * vol.cluster_bytes()),
            _ => Free::Counting(FreeCounter::new()),
        };
    }
    match s.free {
        Free::Known(n) => {
            let _ = pieces!(w, "\"free\":", { n });
        }
        _ => {
            let _ = w.write_str(flash!("\"free\":null,\"counting\":true"));
        }
    }
}

/// `GET /api/images/state`: the free space and the blank image being
/// written, `{"free":N|null,"counting":bool,"create":{…}|null}`.
#[inline(never)]
pub fn state_job(shared: &'static SharedCard, mb: &mut [u8]) -> Done {
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = w.write_str("{");
    block_on(free_json(shared, &mut w));
    let _ = w.write_str(",\"create\":");
    progress_json(&mut w);
    let _ = w.write_str("}");
    Done {
        len: w.len,
        ..Done::default()
    }
}

/// The blank image being written, for the status snapshot (WEB-70,
/// WEB-163): `{"path","size","done","state","error"}` or `null`.
pub fn progress_json(w: &mut dyn core::fmt::Write) {
    let Some(c) = state().create.as_ref() else {
        let _ = w.write_str("null");
        return;
    };
    let _ = w.write_str("{\"path\":");
    let _ = spork_config::form::json_bytes(w, &c.path);
    let (phase, error) = match c.phase {
        Phase::Writing => ("writing", ""),
        Phase::Done => ("done", ""),
        Phase::Cancelled => ("cancelled", ""),
        Phase::Failed(e) => ("failed", e),
    };
    let _ = pieces!(
        w,
        ",\"size\":",
        { c.size },
        ",\"done\":",
        { c.done },
        ",\"state\":\"",
        { phase },
        "\",\"error\":\"",
        { error },
        "\"}"
    );
}

/// `POST /api/images/create`: the request is the path, a line break and
/// the size in bytes. Creates the file preallocated, contiguous where the
/// file system allows, and leaves the zero fill to [`background`]
/// (WEB-163, CFG-100, CFG-101). Refused when a file is being written, the
/// name has 5 characters or fewer, the file exists, or the card lacks the
/// space.
#[inline(never)]
pub fn create_job(shared: &'static SharedCard, mb: &mut [u8], len: usize) -> Done {
    block_on(create(shared, mb, len))
}

async fn create(shared: &'static SharedCard, mb: &mut [u8], len: usize) -> Done {
    let fail = |error: &'static str| Done {
        error,
        ..Done::default()
    };
    let req = &mb[..len];
    let nl = req.iter().position(|&b| b == b'\n').unwrap_or(len);
    let path = req[..nl].trim_ascii();
    let size = core::str::from_utf8(&req[(nl + 1).min(len)..])
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let (dir, name) = match path.iter().rposition(|&b| b == b'/') {
        Some(i) => (&path[..i.max(1)], &path[i + 1..]),
        None => (&b"/"[..], path),
    };
    if current()
        .create
        .as_ref()
        .is_some_and(|c| c.phase == Phase::Writing)
    {
        return fail(flash!("another blank image is being written"));
    }
    if name.len() <= 5 || path.len() > 64 {
        return fail(flash!(
            "the name needs more than 5 characters, and the path at most 64"
        ));
    }
    if size == 0 || size % 512 != 0 {
        return fail(flash!("the size is a whole number of 512-byte sectors"));
    }
    let Some(vol) = volume(shared).await else {
        return fail(flash!("no SD card with a file system"));
    };
    let mut dev = SdHandle(shared);
    if matches!(vol.lookup(&mut dev, path).await, Ok(Some(_))) {
        return fail(flash!("a file with this name exists"));
    }
    if let Free::Known(free) = current().free
        && size > free
    {
        return fail(flash!("the SD card lacks the space"));
    }
    let created = match vol.create_file(&mut dev, dir, name, size).await {
        Ok(c) => c,
        Err(spork_fs::Error::NoSpace) => return fail(flash!("the SD card lacks the space")),
        Err(e) => {
            log_warn!("Creating a blank image failed: {:?}", e);
            return fail(flash!("creating the file failed"));
        }
    };
    log_info!(
        "Web interface: blank image {}, {} bytes, {} {}",
        spork_log::Text(path),
        size,
        created.fragments,
        if created.fragments == 1 {
            "piece (contiguous)"
        } else {
            "pieces"
        }
    );
    let s = current();
    if let Free::Known(free) = s.free {
        s.free = Free::Known(free.saturating_sub(size.next_multiple_of(vol.cluster_bytes())));
    }
    s.create = Some(Create {
        path: Vec::from_slice(path).unwrap_or_default(),
        entry: created.entry,
        size,
        done: 0,
        phase: Phase::Writing,
        cancel: false,
    });
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = pieces!(
        &mut w,
        "{\"created\":true,\"pieces\":",
        { created.fragments },
        "}"
    );
    Done {
        len: w.len,
        ..Done::default()
    }
}

/// `POST /api/images/cancel`: stops the blank image being written; the
/// next piece removes the partial file (WEB-163). Answers
/// `{"cancelled":B}`, `true` when an image was being written.
pub fn cancel_job(mb: &mut [u8]) -> Done {
    let writing = match current().create.as_mut() {
        Some(c) if matches!(c.phase, Phase::Writing) => {
            c.cancel = true;
            true
        }
        _ => false,
    };
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = pieces!(&mut w, "{\"cancelled\":", { writing }, "}");
    Done {
        len: w.len,
        ..Done::default()
    }
}

/// One piece of background work while the bus is free: zeroing the blank
/// image being written, else counting free space. `true` when it worked.
#[inline(never)]
pub fn background(shared: &'static SharedCard) -> bool {
    let s = current();
    let writing = s.create.as_ref().is_some_and(|c| c.phase == Phase::Writing);
    if !writing && !matches!(s.free, Free::Counting(_) | Free::Wanted) {
        return false;
    }
    crate::boot::on_idle_stack(None, || block_on(piece(shared, writing)));
    true
}

async fn piece(shared: &'static SharedCard, writing: bool) {
    let Some(vol) = volume(shared).await else {
        let s = current();
        s.free = Free::Unknown;
        if let Some(c) = s.create.as_mut() {
            c.phase = Phase::Failed(flash!("the SD card is gone"));
        }
        return;
    };
    let mut dev = SdHandle(shared);
    // SAFETY: background work runs while the bus is free and no disk runs
    // a command.
    let buf = unsafe { SharedBuffer::transfer_scratch() };
    let buf = &mut buf[..CHUNK];
    let start = Instant::now();
    if writing {
        zero_piece(&vol, &mut dev, buf, start).await;
        return;
    }
    if let Free::Wanted = current().free {
        let sector: &mut [u8; 512] = (&mut buf[..512]).try_into().expect("512 bytes");
        current().free = match FreeCounter::hint(&vol, &mut dev, sector).await {
            Ok(Some(n)) => Free::Known(u64::from(n) * vol.cluster_bytes()),
            _ => Free::Counting(FreeCounter::new()),
        };
        return;
    }
    while start.elapsed() < SLICE {
        let Free::Counting(mut c) = current().free else {
            return;
        };
        current().free = match c.step(&vol, &mut dev, buf).await {
            Ok(Some(n)) => {
                log_info!(
                    "SD card: {} MB free",
                    u64::from(n) * vol.cluster_bytes() / 1_000_000
                );
                Free::Known(u64::from(n) * vol.cluster_bytes())
            }
            Ok(None) => Free::Counting(c),
            Err(_) => Free::Unknown,
        };
        if !matches!(current().free, Free::Counting(_)) {
            return;
        }
    }
}

/// Zeroes the next part of the blank image for at most [`SLICE`]; ends
/// it, or removes it when cancelled.
async fn zero_piece(vol: &Volume, dev: &mut SdHandle, buf: &mut [u8], start: Instant) {
    let Some(c) = current().create.as_mut() else {
        return;
    };
    if c.cancel {
        let r = vol.remove(dev, &c.path).await;
        c.phase = Phase::Cancelled;
        log_info!(
            "Web interface: blank image {} cancelled{}",
            spork_log::Text(&c.path),
            if r.is_ok() { ", removed" } else { "" }
        );
        current().free = Free::Unknown;
        return;
    }
    buf.fill(0);
    // The file's extents, mapped once per piece.
    let file: File<{ crate::storage::EXTENTS }> = match File::open(vol, dev, &c.entry).await {
        Ok(f) => f,
        Err(_) => {
            c.phase = Phase::Failed(flash!("the new file cannot be read back"));
            return;
        }
    };
    // At least one write per piece: on FAT the map of a large file takes
    // longer than the slice, and a slice that only maps never ends.
    let mut first = true;
    while c.done < c.size && (first || start.elapsed() < SLICE) {
        first = false;
        let sector = c.done / 512;
        let Some(e) = file
            .extents()
            .iter()
            .find(|e| e.file_sector <= sector && sector < e.file_sector + e.sectors)
        else {
            c.phase = Phase::Failed(flash!("the new file is fragmented beyond its map"));
            return;
        };
        let run = (e.sectors - (sector - e.file_sector))
            .min((c.size - c.done) / 512)
            .min((buf.len() / 512) as u64);
        let lba = e.lba + (sector - e.file_sector);
        if dev.write(lba, &buf[..run as usize * 512]).await.is_err() {
            c.phase = Phase::Failed(flash!("writing the SD card failed"));
            return;
        }
        c.done += run * 512;
    }
    if c.done >= c.size {
        let _ = dev.flush().await;
        if vol.fs_type() == FsType::ExFat {
            let _ = vol.set_valid_size(dev, &mut c.entry, c.size).await;
        }
        c.phase = Phase::Done;
        log_info!(
            "Web interface: blank image {} written",
            spork_log::Text(&c.path)
        );
    }
}
