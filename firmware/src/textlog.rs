//! The text log (PLT-LOG): lines in the RAM ring buffer (PLT-070, PLT-071)
//! and, while a card with a file system is in the slot, appended to
//! `log.txt` in its root (PLT-072) while the bus is free, one step at a
//! time as `spork_log::schedule` decides (PLT-073, PLT-073a). Older logs
//! move on to `lastlog.txt`, `lastlog2.txt` and so on at power-up and
//! when `log.txt` reaches `[log] file-size` (PLT-072). Every line
//! also goes to defmt, so the RTT log stays complete.
//!
//! The SCSI engine's command trace and warnings arrive through
//! `spork_log`, the hook of `spork_log::hook`.
//!
//! The ring buffer and the file state are written from the main task
//! only; a line that arrives while another is being formatted (an
//! interrupt handler) is dropped. The USB console on core 1 reads the
//! ring (`console_read`).

use core::fmt::{Arguments, Write};
use core::sync::atomic::Ordering;

use embassy_futures::block_on;
use embassy_time::Instant;
use portable_atomic::AtomicBool;
use spork_fs::{BlockDevice, DirEntry, Error, File, SECTOR_SIZE, Volume};
use spork_log::schedule::{FileState, RotateOp, SECTOR, Schedule, Step, log_name, rotation};
use spork_log::{Level, Line, Ring};

use crate::boot::on_idle_stack;
use crate::storage::SdHandle;

/// Size of the ring buffer (PLT-070).
const RING_BYTES: usize = 16 * 1024;
/// Longest line, prefix and CRLF included; longer messages are cut.
const LINE_BYTES: usize = 256;
/// Extents of `log.txt` that are mapped; a log fragmented further stops
/// being written.
const EXTENTS: usize = 8;

const NAME: &[u8] = b"log.txt";

static mut RING: Ring<RING_BYTES> = Ring::new();
/// When the lines go to the card; used in critical sections, as lines
/// arrive with the ring's.
static mut SCHEDULE: Schedule = Schedule::new();
static mut LINE: Line<LINE_BYTES> = Line::new();
static BUSY: AtomicBool = AtomicBool::new(false);

/// A normal line, to defmt at info level and to the text log.
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::textlog::log(spork_log::Level::Info, format_args!($($arg)*), true)
    };
}

/// A normal line, to defmt at warning level and to the text log.
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::textlog::log(spork_log::Level::Warn, format_args!($($arg)*), true)
    };
}

/// A debug line, to defmt at debug level and, while debug logging is
/// active (PLT-074), to the text log.
macro_rules! log_debug {
    ($($arg:tt)*) => {
        $crate::textlog::log(spork_log::Level::Debug, format_args!($($arg)*), true)
    };
}

pub(crate) use {log_debug, log_info, log_warn};

/// Formats a line into the ring buffer (normal lines, and debug lines
/// while debug logging is active), and with `rtt` to defmt.
#[inline(never)]
pub fn log(level: Level, args: Arguments<'_>, rtt: bool) {
    let ring = level != Level::Debug || spork_log::debug_active();
    if !(ring || rtt) || BUSY.swap(true, Ordering::Acquire) {
        return;
    }
    // SAFETY: BUSY gives this call the line buffer and the ring alone.
    let (line, buf) = (&raw mut LINE, &raw mut RING);
    // SAFETY: as above.
    let (line, buf) = unsafe { (&mut *line, &mut *buf) };
    line.clear();
    let now = Instant::now().as_millis();
    // PLT-071: the milliseconds with debug on, and with the time of day
    // on also the local time while it is valid.
    let tod = spork_log::time_of_day();
    if spork_log::debug_on() || tod {
        let local = if tod { crate::clock::local_now() } else { None };
        let _ = write!(line, "{}", spork_log::prefix(level, now, local));
    }
    let at = line.len();
    let _ = line.write_fmt(args);
    line.finish();
    if rtt {
        let text = line.text(at);
        match level {
            Level::Debug => defmt::debug!("{=str}", text),
            Level::Info => defmt::info!("{=str}", text),
            Level::Warn => defmt::warn!("{=str}", text),
        }
    }
    if ring {
        // The USB console on core 1 reads the ring in critical sections.
        critical_section::with(|cs| {
            buf.push(line.bytes());
            schedule(cs).line_added(now);
        });
    }
    BUSY.store(false, Ordering::Release);
}

/// Lines of the library crates (`spork_log::hook`); they have sent their
/// own defmt output.
#[unsafe(no_mangle)]
pub fn spork_log(level: Level, args: Arguments<'_>) {
    log(level, args, false);
}

/// Copies the ring from position `from` into `out`, for the USB console
/// on core 1: the position of the first byte copied and the count. A
/// position the ring no longer holds continues at a line start (PLT-075).
pub fn console_read(from: u64, out: &mut [u8]) -> (u64, usize) {
    critical_section::with(|_| {
        let r = ring();
        let at = r.resume(from);
        (at, r.read(at, out))
    })
}

/// The newest lines of the ring, at most `limit` bytes, for the launch
/// drive's `LOG-TAIL.TXT` (USB-16): the position of the first line start
/// in them and the end.
pub fn tail_range(limit: u64) -> (u64, u64) {
    critical_section::with(|_| {
        let r = ring();
        let end = r.end();
        let from = end.saturating_sub(limit.min(RING_BYTES as u64));
        if from == 0 {
            return (0, end);
        }
        let u = r.since(from - 1);
        let start = u
            .first
            .iter()
            .chain(u.second)
            .position(|&b| b == b'\n')
            .map_or(end, |i| u.start + i as u64 + 1);
        (start, end)
    })
}

/// Copies the ring from position `from` into `out`; bytes the ring no
/// longer holds read as spaces (USB-30).
pub fn copy_at(from: u64, out: &mut [u8]) {
    critical_section::with(|_| {
        let u = ring().since(from);
        let lost = ((u.start - from) as usize).min(out.len());
        out[..lost].fill(b' ');
        let mut at = lost;
        for part in [u.first, u.second] {
            let n = part.len().min(out.len() - at);
            out[at..at + n].copy_from_slice(&part[..n]);
            at += n;
        }
    })
}

/// The ring's end position, for the web interface on core 1 (WEB-71).
pub fn shared_end() -> u64 {
    critical_section::with(|_| ring_end())
}

/// `log.txt` while it is open.
struct Open {
    vol: Volume,
    dev: SdHandle,
    /// The directory entry as on the card.
    entry: DirEntry,
    /// Bytes written; the entry records them when the file needs another
    /// cluster and after 2 s without a command (PLT-073).
    size: u64,
    /// The file's clusters, all of them.
    map: File<EXTENTS>,
    /// The file ends at a line end (PLT-072).
    ends_line: bool,
}

struct State {
    open: Option<Open>,
    /// `log.txt` has been opened since power-up: later opens append
    /// (PLT-072).
    rotated: bool,
    /// Ring position up to which the lines are in the file.
    flushed: u64,
    /// The next operation of a rotation by size (PLT-072), while one runs.
    rotating: Option<u32>,
    /// [`FileState::fit`] and the file size and ring end it holds for:
    /// the ring is scanned once per change, not on every look.
    fit: (u64, u64, u64),
}

static mut STATE: State = State {
    open: None,
    rotated: false,
    flushed: 0,
    rotating: None,
    fit: (u64::MAX, u64::MAX, u64::MAX),
};

/// `[log] file-size` and `[log] keep` (PLT-072).
fn limits() -> (u64, u32) {
    let b = crate::bcf::board();
    (u64::from(b.log_file_size(crate::HW)), b.log_keep(crate::HW))
}

/// The file's last sector, its bytes so far at the start; word aligned
/// for the SD card's DMA.
static mut TAIL: [u32; SECTOR_SIZE / 4] = [0; SECTOR_SIZE / 4];

fn tail() -> &'static mut [u8; SECTOR_SIZE] {
    // SAFETY: the words as bytes, same size; the main task alone uses the
    // buffer, one flush or open at a time.
    unsafe { &mut *(&raw mut TAIL).cast::<[u8; SECTOR_SIZE]>() }
}

fn state() -> &'static mut State {
    let p = &raw mut STATE;
    // SAFETY: the main task alone uses the state, and no caller keeps a
    // reference across a call that takes another.
    unsafe { &mut *p }
}

fn ring() -> &'static Ring<RING_BYTES> {
    let p = &raw const RING;
    // SAFETY: reads from the main task, which alone writes the ring, or
    // from core 1 in a critical section, which excludes the write; no
    // reference is kept across a line being logged.
    unsafe { &*p }
}

fn ring_end() -> u64 {
    ring().end()
}

fn schedule(_: critical_section::CriticalSection<'_>) -> &'static mut Schedule {
    let p = &raw mut SCHEDULE;
    // SAFETY: the critical section gives the caller the schedule alone,
    // and no caller keeps the reference beyond it.
    unsafe { &mut *p }
}

/// The ring position of the first line not in the file: `flushed`, or
/// the oldest line the ring still holds.
fn unwritten_start() -> u64 {
    critical_section::with(|_| ring().since(state().flushed).start)
}

/// What decides the next step, while `log.txt` is open.
#[inline(always)]
fn file_state() -> Option<FileState> {
    let start = unwritten_start();
    let s = state();
    let o = s.open.as_ref()?;
    let end = critical_section::with(|_| ring_end());
    let unwritten = end - start;
    let limit = limits().0;
    let fit = if limit == 0 || o.size + unwritten <= limit {
        u64::MAX
    } else if (s.fit.0, s.fit.1) == (o.size, end) {
        s.fit.2
    } else {
        let f = fit(start, unwritten, limit.saturating_sub(o.size), o.ends_line);
        s.fit = (o.size, end, f);
        f
    };
    Some(FileState {
        written: o.size,
        recorded: o.entry.size,
        cluster_bytes: o.vol.cluster_bytes(),
        unwritten,
        ring_bytes: RING_BYTES as u64,
        limit,
        fit,
    })
}

/// The bytes of the `unwritten` text from ring position `start` that go
/// into a file with `room` bytes left below its limit (PLT-072): up to
/// the last line end within the room; with none there, the rest of the
/// line the file ends in, or nothing when it ends at a line end.
#[inline(never)]
fn fit(start: u64, unwritten: u64, room: u64, ends_line: bool) -> u64 {
    let (mut last, mut first) = (0, None);
    let mut buf = [0u8; 64];
    let mut at = 0;
    while at < unwritten {
        let n = critical_section::with(|_| ring().read(start + at, &mut buf));
        if n == 0 {
            break;
        }
        for (i, &b) in buf[..n].iter().enumerate() {
            if b == b'\n' {
                let end = at + i as u64 + 1;
                first.get_or_insert(end);
                if end <= room {
                    last = end;
                }
            }
        }
        at += n as u64;
        if at > room && first.is_some() {
            break;
        }
    }
    match (last, ends_line) {
        (0, false) => first.unwrap_or(0),
        (l, _) => l,
    }
}

/// The bytes of `log.txt` on the card when `e` is its entry: the written
/// text reaches past the size the entry records until the next record
/// step (PLT-073), and a download reads all of it (PLT-073b).
pub fn written_size(e: &DirEntry) -> Option<u64> {
    let o = state().open.as_ref()?;
    (o.entry.first_cluster == e.first_cluster && e.first_cluster != 0).then_some(o.size)
}

/// A connection ended (PLT-073).
#[inline(always)]
pub fn command_ended() {
    let now = Instant::now().as_millis();
    critical_section::with(|cs| schedule(cs).command_ended(now));
}

/// When the next step of writing the log falls due; far in the future
/// while nothing waits.
#[inline(always)]
pub fn deadline() -> Instant {
    file_state()
        .and_then(|f| critical_section::with(|cs| schedule(cs).deadline(&f)))
        .map_or(Instant::MAX, Instant::from_millis)
}

/// Performs the step of writing the log that is due, if any, while the
/// bus is free; whether it did one (PLT-073, PLT-073a).
#[inline(never)]
pub fn step() -> bool {
    let Some(f) = file_state() else {
        return false;
    };
    let now = Instant::now().as_millis();
    let Some(step) = critical_section::with(|cs| schedule(cs).next(now, &f)) else {
        return false;
    };
    perform(step);
    true
}

/// Writes all pending lines at once, at start-up and before a restart
/// (PLT-073).
#[inline(never)]
pub fn flush() {
    while let Some(f) = file_state()
        && let Some(step) = Schedule::next_now(&f)
    {
        if !perform(step) {
            break;
        }
    }
    // The card takes the last write as part of an open multi-block write;
    // ending it keeps the write through a restart that follows.
    if let Some(mut dev) = state().open.as_ref().map(|o| o.dev) {
        let _ = on_idle_stack(None, || block_on(dev.flush()));
    }
}

/// Opens `log.txt` on the card that was just mounted: the first open
/// since power-up renames an existing one to `lastlog.txt` and starts a
/// new one, later opens append (PLT-072). With a RAW mapping the card
/// stays untouched (CFG-111). Runs while the bus is free, on the idle
/// stack.
#[inline(never)]
pub fn attach(vol: Volume, dev: SdHandle, raw: bool) {
    let s = state();
    s.open = None;
    if raw {
        log_info!("RAW mapping active, log.txt is not written");
        return;
    }
    let rotate = !s.rotated;
    match on_idle_stack(Some("Opening log.txt"), || block_on(open(vol, dev, rotate))) {
        Ok(o) => {
            let s = state();
            s.open = Some(o);
            s.rotated = true;
        }
        Err(e) => log_warn!("Could not open log.txt: {:?}", e),
    }
}

/// The card is gone: the log stays in RAM until the next one is mounted.
pub fn detach() {
    let s = state();
    s.open = None;
    s.rotating = None;
}

async fn open(
    vol: Volume,
    mut dev: SdHandle,
    rotate: bool,
) -> Result<Open, Error<<SdHandle as BlockDevice>::Error>> {
    let found = match vol.lookup(&mut dev, NAME).await {
        Ok(e) => e,
        Err(Error::NotFound) => None,
        Err(e) => return Err(e),
    };
    let entry = match found {
        Some(e) if !rotate => e,
        Some(_) => {
            // PLT-072: the whole rotation at once, before the bus starts.
            let keep = limits().1;
            let mut created = None;
            let mut i = 1;
            while let Some(op) = rotation(i, keep) {
                created = file_op(&vol, &mut dev, op).await?.or(created);
                i += 1;
            }
            created.ok_or(Error::NotFound)?
        }
        None => {
            vol.create_file_in_free_slots(&mut dev, b"/", NAME, 0)
                .await?
                .entry
        }
    };
    if entry.attributes.is_dir() {
        return Err(Error::IsADirectory);
    }
    let map: File<EXTENTS> = File::open(&vol, &mut dev, &entry).await?;
    let part = (entry.size % SECTOR_SIZE as u64) as usize;
    if part > 0 {
        map.read(&mut dev, entry.size - part as u64, &mut tail()[..part])
            .await?;
    }
    Ok(Open {
        map: map_clusters(&vol, &mut dev, &entry).await?,
        vol,
        dev,
        size: entry.size,
        ends_line: part == 0 || tail()[part - 1] == b'\n',
        entry,
    })
}

/// One file operation of a rotation (PLT-072) that needs no open file:
/// the new `log.txt`'s entry after [`RotateOp::Create`].
async fn file_op(
    vol: &Volume,
    dev: &mut SdHandle,
    op: RotateOp,
) -> Result<Option<DirEntry>, Error<<SdHandle as BlockDevice>::Error>> {
    let mut a = [0u8; 16];
    let mut b = [0u8; 16];
    match op {
        RotateOp::Record => {}
        RotateOp::Remove(n) => {
            if let Some(e) = found(vol.lookup(dev, log_name(n, &mut a)).await)? {
                vol.remove_entry(dev, &e).await?;
            }
        }
        RotateOp::Rename(n) => {
            if let Some(e) = found(vol.lookup(dev, log_name(n, &mut a)).await)? {
                vol.rename(dev, b"/", &e, log_name(n + 1, &mut b)).await?;
            }
        }
        RotateOp::Create => {
            return Ok(Some(
                vol.create_file_in_free_slots(dev, b"/", NAME, 0)
                    .await?
                    .entry,
            ));
        }
    }
    Ok(None)
}

/// A file that is there, `None` for one that is not.
fn found(
    r: Result<Option<DirEntry>, Error<<SdHandle as BlockDevice>::Error>>,
) -> Result<Option<DirEntry>, Error<<SdHandle as BlockDevice>::Error>> {
    match r {
        Ok(Some(e)) if !e.attributes.is_dir() => Ok(Some(e)),
        Ok(_) | Err(Error::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Maps all clusters of `entry`, also those behind its recorded size.
async fn map_clusters(
    vol: &Volume,
    dev: &mut SdHandle,
    entry: &DirEntry,
) -> Result<File<EXTENTS>, Error<<SdHandle as BlockDevice>::Error>> {
    let mut whole = *entry;
    whole.size = entry.size.div_ceil(vol.cluster_bytes()) * vol.cluster_bytes();
    whole.valid_size = whole.size;
    File::open(vol, dev, &whole).await
}

/// Performs one step on the idle stack; whether it succeeded. A failure
/// closes the file until the next card is mounted.
fn perform(step: Step) -> bool {
    let rotating = state().rotating.is_some();
    if let Err(e) = on_idle_stack(None, || block_on(run(step))) {
        state().rotating = None;
        log_warn!("Writing log.txt failed: {:?}; the log stays in RAM", e);
        return false;
    }
    if rotating && state().rotating.is_none() {
        log_info!(
            "Log continued from lastlog.txt, firmware {}",
            crate::update::VERSION
        );
    }
    let now = Instant::now().as_millis();
    let f = file_state();
    critical_section::with(|cs| {
        if state().flushed == ring_end() {
            schedule(cs).caught_up();
        }
        if let Some(f) = &f {
            schedule(cs).performed(now, f);
        }
    });
    true
}

async fn run(step: Step) -> Result<(), Error<<SdHandle as BlockDevice>::Error>> {
    let Some(mut o) = state().open.take() else {
        return Ok(());
    };
    if let Err(e) = write_step(&mut o, step).await {
        // The lines behind the size the entry records go to the file again
        // when it is reopened.
        let s = state();
        s.flushed = s
            .flushed
            .saturating_sub(o.size.saturating_sub(o.entry.size));
        return Err(e);
    }
    state().open = Some(o);
    Ok(())
}

async fn write_step(
    o: &mut Open,
    step: Step,
) -> Result<(), Error<<SdHandle as BlockDevice>::Error>> {
    match step {
        Step::Grow { size } => {
            o.vol.set_size(&mut o.dev, &mut o.entry, size).await?;
            stamp(o).await?;
            o.map = map_clusters(&o.vol, &mut o.dev, &o.entry).await?;
        }
        Step::Write { at, len } => {
            let start = unwritten_start();
            let fill = (at % SECTOR) as usize;
            let n = len as usize;
            let tail = tail();
            let got = critical_section::with(|_| ring().read(start, &mut tail[fill..fill + n]));
            tail[fill + got..].fill(0);
            let lba = lba_of(&o.map, at / SECTOR).ok_or(Error::Corrupt)?;
            o.dev.write(lba, tail).await.map_err(Error::Device)?;
            if fill + got > 0 {
                o.ends_line = tail[fill + got - 1] == b'\n';
            }
            o.size = at + len;
            state().flushed = start + len;
        }
        Step::Record => {
            o.vol.set_size(&mut o.dev, &mut o.entry, o.size).await?;
            stamp(o).await?;
        }
        Step::Rotate => {
            let i = state().rotating.unwrap_or(0);
            let op = rotation(i, limits().1).unwrap_or(RotateOp::Create);
            if op == RotateOp::Record {
                o.vol.set_size(&mut o.dev, &mut o.entry, o.size).await?;
                stamp(o).await?;
            }
            state().rotating = Some(i + 1);
            if let Some(entry) = file_op(&o.vol, &mut o.dev, op).await? {
                o.map = map_clusters(&o.vol, &mut o.dev, &entry).await?;
                o.size = 0;
                o.ends_line = true;
                o.entry = entry;
                state().rotating = None;
            }
        }
    }
    Ok(())
}

/// PLT-198: the size record gives `log.txt` the current modification
/// time while the time is valid, at most once a minute; the start-up
/// estimate reads it back (PLT-191b).
async fn stamp(o: &mut Open) -> Result<(), Error<<SdHandle as BlockDevice>::Error>> {
    let Some(s) = crate::clock::stamp() else {
        return Ok(());
    };
    if (s.date, s.time >> 5) == (o.entry.modified.date, o.entry.modified.time >> 5) {
        return Ok(());
    }
    o.vol.set_modified(&mut o.dev, &mut o.entry, s).await
}

/// The device sector of file sector `sector`.
fn lba_of(map: &File<EXTENTS>, sector: u64) -> Option<u64> {
    map.extents()
        .iter()
        .find(|e| (e.file_sector..e.file_sector + e.sectors).contains(&sector))
        .map(|e| e.lba + (sector - e.file_sector))
}
