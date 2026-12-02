//! The text log (PLT-LOG): lines in the RAM ring buffer (PLT-070, PLT-071)
//! and, while a card with a file system is in the slot, appended to
//! `log.txt` in its root (PLT-072) between commands (PLT-073). Every line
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
use embassy_time::{Duration, Instant};
use portable_atomic::AtomicBool;
use spork_fs::{BlockDevice, DirEntry, Error, File, SECTOR_SIZE, Volume};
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
const LAST_NAME: &[u8] = b"lastlog.txt";

/// Flushes with debug off are at least this far apart (PLT-073).
const FLUSH_INTERVAL: Duration = Duration::from_secs(1);
/// Pending lines are flushed after the bus has been idle this long
/// (PLT-073).
const IDLE_FLUSH: Duration = Duration::from_secs(2);

static mut RING: Ring<RING_BYTES> = Ring::new();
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
    if spork_log::debug_on() {
        let _ = write!(
            line,
            "{}",
            spork_log::prefix(level, Instant::now().as_millis())
        );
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
        critical_section::with(|_| buf.push(line.bytes()));
    }
    BUSY.store(false, Ordering::Release);
}

/// Lines of the library crates (`spork_log::hook`); they have sent their
/// own defmt output.
#[unsafe(no_mangle)]
pub fn spork_log(level: Level, args: Arguments<'_>) {
    log(level, args, false);
}

/// Copies the ring from position `from` (or the oldest byte it holds)
/// into `out`: the position of the first byte copied and the count.
#[cfg(feature = "rp2350")]
pub fn read_ring(from: u64, out: &mut [u8]) -> (u64, usize) {
    let r = ring();
    (r.since(from).start, r.read(from, out))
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

/// `log.txt` while it is open.
struct Open {
    vol: Volume,
    dev: SdHandle,
    /// The directory entry as on the card.
    entry: DirEntry,
    /// Bytes written; the entry records them at most once a second, or
    /// when the file needs another cluster, or after an idle flush.
    size: u64,
    recorded: Instant,
    /// The file's clusters, all of them.
    map: File<EXTENTS>,
}

struct State {
    open: Option<Open>,
    /// `log.txt` has been opened since power-up: later opens append
    /// (PLT-072).
    rotated: bool,
    /// Ring position up to which the lines are in the file.
    flushed: u64,
    last_flush: Instant,
    /// End of the last command or flush, for the idle flush.
    last_activity: Instant,
}

static mut STATE: State = State {
    open: None,
    rotated: false,
    flushed: 0,
    last_flush: Instant::from_ticks(0),
    last_activity: Instant::from_ticks(0),
};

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

/// Lines wait to go to an open `log.txt`.
#[inline(always)]
fn pending() -> bool {
    let s = state();
    match &s.open {
        Some(o) => s.flushed != ring_end() || o.size != o.entry.size,
        None => false,
    }
}

/// After a command: whether to flush now (PLT-073), on every command
/// with debug on, at most once a second otherwise.
#[inline(always)]
pub fn due_after_command() -> bool {
    let now = Instant::now();
    state().last_activity = now;
    pending() && (spork_log::debug_on() || now >= state().last_flush + FLUSH_INTERVAL)
}

/// When the idle flush is due; far in the future while nothing waits.
#[inline(always)]
pub fn idle_deadline() -> Instant {
    if pending() {
        state().last_activity + IDLE_FLUSH
    } else {
        Instant::MAX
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
    state().open = None;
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
        Some(e) => {
            match vol.remove(&mut dev, LAST_NAME).await {
                Ok(()) | Err(Error::NotFound) => {}
                Err(e) => return Err(e),
            }
            vol.rename(&mut dev, b"/", &e, LAST_NAME).await?;
            vol.create_file(&mut dev, b"/", NAME, 0).await?.entry
        }
        None => vol.create_file(&mut dev, b"/", NAME, 0).await?.entry,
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
        recorded: Instant::now(),
        entry,
    })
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

/// Appends the lines not yet in `log.txt`, while the bus is free, on the
/// idle stack. A failure closes the file until the next card is mounted.
#[inline(never)]
pub fn flush() {
    let s = state();
    let now = Instant::now();
    let idle = now >= s.last_activity + IDLE_FLUSH;
    s.last_flush = now;
    s.last_activity = now;
    if !pending() {
        return;
    }
    if let Err(e) = on_idle_stack(None, || block_on(append(idle))) {
        state().open = None;
        log_warn!("Writing log.txt failed: {:?}; the log stays in RAM", e);
    }
}

async fn append(idle: bool) -> Result<(), Error<<SdHandle as BlockDevice>::Error>> {
    let Some(mut o) = state().open.take() else {
        return Ok(());
    };
    if let Err(e) = write_out(&mut o, idle).await {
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

async fn write_out(
    o: &mut Open,
    idle: bool,
) -> Result<(), Error<<SdHandle as BlockDevice>::Error>> {
    let (start, end) = {
        let u = ring().since(state().flushed);
        (u.start, u.start + u.len() as u64)
    };
    let mut at = o.size;
    let end_size = at + (end - start);
    let cb = o.vol.cluster_bytes();
    let now = Instant::now();
    // Data goes into allocated clusters; the entry records the size when
    // the file grows by a cluster, and otherwise at most once a second or
    // on an idle flush.
    let grow = end_size.div_ceil(cb) > o.entry.size.div_ceil(cb);
    if grow {
        o.vol.set_size(&mut o.dev, &mut o.entry, end_size).await?;
        o.recorded = now;
        o.map = map_clusters(&o.vol, &mut o.dev, &o.entry).await?;
    }
    let mut pos = start;
    while pos < end {
        let fill = (at % SECTOR_SIZE as u64) as usize;
        let n = (SECTOR_SIZE - fill).min((end - pos) as usize);
        let tail = tail();
        let got = ring().read(pos, &mut tail[fill..fill + n]);
        tail[fill + got..].fill(0);
        let lba = lba_of(&o.map, at / SECTOR_SIZE as u64).ok_or(Error::Corrupt)?;
        o.dev.write(lba, tail).await.map_err(Error::Device)?;
        at += n as u64;
        pos += n as u64;
    }
    o.size = end_size;
    state().flushed = end;
    if o.entry.size != o.size && (idle || now >= o.recorded + FLUSH_INTERVAL) {
        o.vol.set_size(&mut o.dev, &mut o.entry, o.size).await?;
        o.recorded = now;
    }
    Ok(())
}

/// The device sector of file sector `sector`.
fn lba_of(map: &File<EXTENTS>, sector: u64) -> Option<u64> {
    map.extents()
        .iter()
        .find(|e| (e.file_sector..e.file_sector + e.sectors).contains(&sector))
        .map(|e| e.lba + (sector - e.file_sector))
}
