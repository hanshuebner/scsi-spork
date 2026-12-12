//! Card modes and conversions on core 0 (SCF-50 to SCF-91): the mode of
//! the last load, the completion of a conversion journal at every
//! (re)initialization, the plan, and the run, one file operation per
//! step between SCSI commands (SCF-85, PLT-161).
//!
//! The conversion logic is `spork_config::mode_convert`; this module
//! gives it its work area and runs it on the SD card through
//! `spork_fs`. The work area is the RAM the PHY and the disks leave idle
//! while the bus is free (SCF-91): on the RP2040 the first 32 KiB of
//! that region, with the main stack; on the RP2350 the disks' transfer
//! buffer, with the PHY's chunk buffers as the stack. Between the steps
//! of a run only [`State`] stays in RAM; the plan and the journal are
//! on the card.

use core::fmt::Write as _;
use core::sync::atomic::Ordering;

use crate::storage::{CardState, SdHandle, SharedBuffer, SharedCard};
use crate::textlog::{log_info, log_warn};
use portable_atomic::{AtomicBool, AtomicU8, AtomicU32};
use spork_config::discovery::{self, Discovery, Path};
use spork_config::ini::Ini;
use spork_config::mode_convert::{
    self, Completion, Files as _, Journal, Plan, Progress, Runner, Source as PlanSource,
    TEXT_BYTES, WORK_BYTES,
};
use spork_config::settings::CardMode;
use spork_fs::{CardFs, Volume};
use spork_log::Text;

/// Where the configuration of the last load came from (SCF-2).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Defaults = 0,
    Toml = 1,
    Ini = 2,
}

static MODE: AtomicU8 = AtomicU8::new(0);
static SOURCE: AtomicU8 = AtomicU8::new(0);

/// A journal stayed on the card after a failed completion (SCF-87,
/// WEB-146).
static STUCK: AtomicBool = AtomicBool::new(false);
/// The rename the failed completion stopped at, and why.
static STUCK_AT: AtomicU32 = AtomicU32::new(0);

/// Records the mode and the source of a load and logs the mode (SCF-53).
pub fn note_load(mode: CardMode, source: Source) {
    MODE.store(u8::from(mode.is_native()), Ordering::Relaxed);
    SOURCE.store(source as u8, Ordering::Relaxed);
    log_info!("Card mode: {}", mode.toml_name());
}

/// The card mode of the last load.
pub fn mode() -> CardMode {
    if MODE.load(Ordering::Relaxed) == 1 {
        CardMode::Native
    } else {
        CardMode::Compatible
    }
}

/// The configuration source of the last load.
pub fn source() -> Source {
    match SOURCE.load(Ordering::Relaxed) {
        1 => Source::Toml,
        2 => Source::Ini,
        _ => Source::Defaults,
    }
}

/// A conversion journal stays on the card (WEB-146).
pub fn journal_stuck() -> bool {
    STUCK.load(Ordering::Relaxed)
}

/// Completes a conversion journal on the card (SCF-86), before kiosk
/// restore and image configuration; `buf` holds the journal and the
/// configuration texts while their CRCs are checked. `true` when a
/// journal stays on the card.
pub fn complete_at_load(vol: Volume, handle: SdHandle, buf: &mut [u8]) -> bool {
    let mut fs = CardFs::new(handle, vol);
    let c = mode_convert::complete(&mut fs, buf);
    match c {
        Completion::None => {}
        Completion::Discarded => log_info!("Card conversion plan removed; it did not run"),
        Completion::Completed { mode, done, total } => log_info!(
            "Completing card conversion to {}: {} of {} renames were done",
            mode.toml_name(),
            done,
            total
        ),
        Completion::RolledBack { mode, total } => log_warn!(
            "Card conversion to {} rolled back: the new spork.toml was incomplete; {} renames undone where done",
            mode.toml_name(),
            total
        ),
        Completion::Failed { index, why } => log_warn!(
            "Card conversion journal stays on the card: rename {} failed, {}; the card is read by its spork.toml",
            index + 1,
            why
        ),
    }
    let stuck = matches!(c, Completion::Failed { .. });
    STUCK.store(stuck, Ordering::Relaxed);
    if let Completion::Failed { index, why } = c {
        STUCK_AT.store(u32::from(index) | (why as u32) << 16, Ordering::Relaxed);
    }
    stuck
}

/// Whether a conversion journal is on the card: the `spork.new` rule of
/// WEB-130 waits for it (SCF-86).
pub fn journal_on_card(vol: Volume, handle: SdHandle) -> bool {
    let mut fs = CardFs::new(handle, vol);
    fs.exists(mode_convert::JOURNAL).unwrap_or(false)
}

/// What a conversion keeps between its steps (SCF-91).
struct State {
    /// A plan is on the card, with this fingerprint (SCF-81).
    planned: bool,
    shown: u32,
    runner: Option<Runner>,
    target: CardMode,
    vol: Option<Volume>,
    /// The run was started on the console, which shows each rename.
    console: bool,
    /// The rename that failed, for the outcome (SCF-87).
    failed: Path,
}

static mut STATE: State = State {
    planned: false,
    shown: 0,
    runner: None,
    target: CardMode::Compatible,
    vol: None,
    console: false,
    failed: Path::new(),
};

fn state() -> &'static mut State {
    let p = &raw mut STATE;
    // SAFETY: the main task alone uses it, and keeps no reference
    // across a call that takes another.
    unsafe { &mut *p }
}

/// The work area of a plan or a page (SCF-91).
///
/// # Safety
///
/// Between SCSI commands: no disk runs a command, and on the RP2040 no
/// bus phase runs, while the slice is in use.
unsafe fn work_area() -> &'static mut [u8] {
    #[cfg(feature = "rp2040")]
    // SAFETY: the caller's guarantee.
    let w = unsafe { SharedBuffer::scratch() };
    #[cfg(feature = "rp2350")]
    // SAFETY: the caller's guarantee.
    let w = unsafe { SharedBuffer::transfer_scratch() };
    let n = w.len().min(WORK_BYTES);
    &mut w[..n]
}

/// The work area cut into the text buffer, the bytes after it, and
/// places for the plan and a discovery's result in those bytes.
struct Area {
    text: &'static mut [u8],
    rest: *mut u8,
    plan: *mut Plan,
    found: *mut Discovery,
}

fn split(work: &'static mut [u8]) -> Option<Area> {
    let (text, rest) = work.split_at_mut(TEXT_BYTES);
    let base = rest.as_mut_ptr();
    let at = base.align_offset(core::mem::align_of::<Plan>());
    let end = at + core::mem::size_of::<Plan>();
    let at2 = end
        + base
            .wrapping_add(end)
            .align_offset(core::mem::align_of::<Discovery>());
    if at2 + core::mem::size_of::<Discovery>() > rest.len() {
        return None;
    }
    Some(Area {
        text,
        rest: base,
        plan: base.wrapping_add(at).cast(),
        found: base.wrapping_add(at2).cast(),
    })
}

/// Progress of the run for the status (WEB-145): renames done and
/// total.
pub fn progress() -> Option<(u16, u16)> {
    state()
        .runner
        .filter(|r| !r.finished())
        .map(|r| (r.done, r.total))
}

/// The outcome of the last run, for the web interface.
static OUTCOME: crate::web::CsCell<heapless::String<160>> =
    crate::web::CsCell::new(heapless::String::new());

pub fn outcome(out: &mut heapless::String<160>) {
    OUTCOME.with(|o| out.clone_from(o));
}

/// A successful conversion's outcome across the restart that applies it
/// (SCF-85, PLT-057b): the RAM that start-up leaves alone (TGT-42b), read
/// once by [`restore_outcome`].
#[repr(C)]
#[derive(Clone, Copy)]
struct Converted {
    magic: u32,
    crc: u32,
    native: u32,
    renamed: u32,
}

const CONVERTED_MAGIC: u32 = 0x5350_4356;

impl Converted {
    fn crc(&self) -> u32 {
        let mut b = [0u8; 8];
        b[..4].copy_from_slice(&self.native.to_le_bytes());
        b[4..].copy_from_slice(&self.renamed.to_le_bytes());
        spork_config::board_flash::crc32(&b)
    }
}

#[unsafe(link_section = ".persist.converted")]
static mut CONVERTED: core::mem::MaybeUninit<Converted> = core::mem::MaybeUninit::uninit();

fn converted() -> &'static mut Converted {
    // SAFETY: core 0 is the one user (the conversion's end and start-up),
    // and every bit pattern is a valid `Converted`; the magic and CRC tell
    // a written record from leftover RAM.
    unsafe { &mut *(&raw mut CONVERTED).cast::<Converted>() }
}

/// After the restart that applies a conversion: its outcome, for the web
/// interface and the console as before the restart (WEB-146).
pub fn restore_outcome() {
    let c = converted();
    if c.magic != CONVERTED_MAGIC || c.crc != c.crc() {
        return;
    }
    c.magic = 0;
    let target = if c.native != 0 {
        CardMode::Native
    } else {
        CardMode::Compatible
    };
    let mut s = heapless::String::<160>::new();
    let _ = write!(
        s,
        "Converted to {} mode: {} files renamed",
        target.toml_name(),
        c.renamed
    );
    OUTCOME.with(|o| *o = s);
}

fn set_outcome(args: core::fmt::Arguments<'_>) {
    let mut s = heapless::String::<160>::new();
    let _ = s.write_fmt(args);
    log_info!("{}", s.as_str());
    if state().console {
        crate::bcf::cmd::say(format_args!("{}\r\n", s.as_str()));
    }
    OUTCOME.with(|o| *o = s);
}

/// What the plan is computed with.
pub struct Request<'a> {
    pub target: CardMode,
    pub keep_protocol: bool,
    pub keep_names: &'a [&'a [u8]],
}

/// Computes the plan of converting the card (SCF-81) and writes it onto
/// the card; images and the configuration stay as they are. Runs
/// between commands. `f` gets the plan and its journal while they are
/// in the work area.
pub fn plan<R>(
    shared: &'static SharedCard,
    req: &Request<'_>,
    f: impl FnOnce(&Plan, &[u8]) -> R,
) -> Result<R, &'static str> {
    if running() {
        return Err("a conversion is running");
    }
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return Err("no SD card");
    }
    if crate::bcf::raw_active() {
        return Err("a RAW mapping of the card is presented (CFG-111)");
    }
    let mut handle = SdHandle(shared);
    let vol = embassy_futures::block_on(Volume::mount(&mut handle))
        .map_err(|_| "the SD card has no file system")?;
    if journal_on_card(vol, handle) {
        return Err("a conversion journal is on the card");
    }
    // SAFETY: no disk runs a command and no bus phase runs while the plan
    // is computed and `f` reads it.
    let work = unsafe { work_area() };
    let area = split(work).ok_or("the plan does not fit the work area")?;
    // SAFETY: the bytes after the text buffer take the `.ini` text before
    // the plan is placed there.
    let ini_buf = unsafe { core::slice::from_raw_parts_mut(area.rest, 4096) };
    let text = area.text;
    let board = crate::bcf::board();
    let passthrough = board.passthrough(crate::HW);
    let input = mode_convert::Input {
        target: req.target,
        board: crate::BOARD,
        bcf: Some((board, crate::HW)),
        hw: discovery::Hardware {
            wide: false,
            ids: crate::BOARD.ids,
            wifi: false,
        },
        opts: discovery::Options {
            initiator: false,
            ramdisk: board.ramdisk(crate::HW).map(|r| r.id),
            passthrough: passthrough.enabled.then_some(passthrough.id),
        },
        platform: crate::PLATFORM,
        keep_protocol: req.keep_protocol,
        keep_names: req.keep_names,
    };
    let mut fs = CardFs::new(handle, vol);
    let (plan_at, found_at) = (area.plan, area.found);
    let target = req.target;
    let len = run_plan(|| {
        // The card configuration's source is read on the plan's stack too:
        // its file reads would take the main stack's room (PLT-154).
        let source = source_of(vol, handle, &mut *text, ini_buf, target)?;
        // SAFETY: both places are aligned, inside the work area, apart
        // from the text buffer and from each other, and initialized
        // here; the discovery's default is built on the plan's stack.
        let (plan, found) = unsafe {
            Plan::init_at(plan_at);
            found_at.write(Discovery::default());
            (&mut *plan_at, &mut *found_at)
        };
        let mut w = mode_convert::Work {
            text: &mut *text,
            plan,
            found,
        };
        Ok(mode_convert::plan_into(&mut w, &mut fs, source, &input))
    })?;
    // SAFETY: made valid above; nothing else uses the work area until `f`
    // returns.
    let plan = unsafe { &*plan_at };
    let st = state();
    st.vol = Some(vol);
    st.planned = len > 0;
    st.shown = plan.fingerprint;
    st.target = plan.target;
    if len == 0 {
        return Err("the plan could not be written to the SD card");
    }
    Ok(f(plan, &text[..len]))
}

/// Runs the plan on its stack: on the RP2350 the PHY's chunk buffers, on
/// the RP2040 the main stack. Logs the stack it left unused.
fn run_plan<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "rp2350")]
    {
        // SAFETY: no bus phase runs while the plan is computed.
        let stack = unsafe { SharedBuffer::chunk_scratch() };
        crate::stack::fill(stack);
        let n = crate::stack::on_stack(stack, f);
        crate::textlog::log_debug!(
            "Conversion plan: {} of {} stack bytes never used",
            crate::stack::untouched(stack),
            stack.len()
        );
        n
    }
    #[cfg(feature = "rp2040")]
    {
        let n = f();
        crate::textlog::log_debug!(
            "Conversion plan: {} bytes of the main stack never used",
            crate::stack::unused()
        );
        n
    }
}

/// Where the plan's configuration comes from: `spork.toml`, or with only
/// `bluescsi.ini` its conversion (SCF-30) for a conversion to native
/// mode (SCF-80), converted into `text`; `ini_buf` takes the `.ini`
/// text.
fn source_of(
    vol: Volume,
    handle: SdHandle,
    text: &mut [u8],
    ini_buf: &mut [u8],
    target: CardMode,
) -> Result<PlanSource, &'static str> {
    let mut fs = CardFs::new(handle, vol);
    if fs
        .exists(mode_convert::CONFIG)
        .map_err(|_| "reading spork.toml failed")?
    {
        return Ok(PlanSource::Card);
    }
    if target != CardMode::Native {
        return Err("the card has no spork.toml");
    }
    let n = match fs.read(b"/bluescsi.ini", ini_buf) {
        Ok(Some(n)) => n,
        Ok(None) => 0,
        Err(_) => return Err("reading bluescsi.ini failed"),
    };
    let ini = Ini::new(&ini_buf[..n]);
    let n = spork_config::convert::convert(&ini, text, true, |_| {})
        .map_err(|_| "bluescsi.ini takes more than 16 KiB converted")?;
    Ok(PlanSource::Text(n))
}

/// Writes a page of the plan on the card for the dialog (WEB-145): the
/// items from `from` on, for the plan with the fingerprint `shown`.
pub fn page(
    shared: &'static SharedCard,
    shown: Option<u32>,
    from: usize,
    out: &mut [u8],
) -> Result<usize, &'static str> {
    let mut handle = SdHandle(shared);
    let vol = embassy_futures::block_on(Volume::mount(&mut handle))
        .map_err(|_| "the SD card has no file system")?;
    // SAFETY: between commands, as `plan`.
    let work = unsafe { work_area() };
    let mut fs = CardFs::new(handle, vol);
    let n = match fs.read(mode_convert::JOURNAL_NEW, work) {
        Ok(Some(n)) if n < work.len() => n,
        _ => return Err("no plan on the card; plan again"),
    };
    let j = Journal::new(&work[..n]).ok_or("no plan on the card; plan again")?;
    if shown.is_none() || shown != j.fingerprint() {
        return Err("the card changed: the plan differs from the one shown");
    }
    let ini = ini_on_card(vol, handle);
    spork_config::card_files::plan_page(out, &j, from, ini)
        .ok_or("the plan does not fit the answer")
}

/// `bluescsi.ini` is on the card (WEB-145).
pub fn ini_on_card(vol: Volume, mut handle: SdHandle) -> bool {
    embassy_futures::block_on(vol.lookup(&mut handle, b"bluescsi.ini"))
        .ok()
        .flatten()
        .is_some()
}

/// Starts the run of the plan shown (`shown`, the console's own when
/// `None`) after computing it again: the run stops before any change
/// when the plan differs (SCF-81). The number of renames.
pub fn start(
    shared: &'static SharedCard,
    req: &Request<'_>,
    shown: Option<u32>,
    console: bool,
) -> Result<u16, &'static str> {
    let before = state();
    let shown = match shown {
        Some(s) => s,
        None if before.planned => before.shown,
        None => return Err("plan the conversion first"),
    };
    let (blocked, fingerprint, total) = plan(shared, req, |p, _| {
        (p.blocked(), p.fingerprint, p.rename_count())
    })?;
    if blocked {
        return Err("conflicts block the conversion");
    }
    if fingerprint != shown {
        return Err("the card changed: the plan differs from the one shown");
    }
    let st = state();
    st.console = console;
    st.runner = Some(Runner::new(total));
    st.failed.clear();
    OUTCOME.with(|o| o.clear());
    log_info!(
        "Converting the card to {} mode: {} renames",
        st.target.toml_name(),
        total
    );
    Ok(total as u16)
}

/// One step of a running conversion while the bus is free (SCF-85):
/// `Some(true)` when it ended with the configuration to apply,
/// `Some(false)` for another step, `None` without a run.
#[inline(never)]
pub fn step(shared: &'static SharedCard) -> Option<bool> {
    let st = state();
    let runner = st.runner.as_mut().filter(|r| !r.finished())?;
    let vol = st.vol?;
    let mut fs = CardFs::new(SdHandle(shared), vol);
    // SAFETY: called while the bus is free, between commands; the journal
    // read into it is used within this step.
    let buf = unsafe { work_area() };
    let progress = runner.step(&mut fs, buf);
    let target = st.target.toml_name();
    match progress {
        Progress::Working | Progress::Undid(_) => Some(false),
        Progress::Renamed(_) => {
            if let Some(r) = runner.names(buf) {
                log_info!("Renamed {} to {}", Text(r.old), Text(r.new));
                if st.console {
                    crate::bcf::cmd::say(format_args!(
                        "{} -> {}\r\n",
                        mode_convert::Shown(r.old),
                        mode_convert::Shown(r.new)
                    ));
                }
                crate::web::service::renamed(r.old, r.new);
            }
            Some(false)
        }
        Progress::Failed(_, why) => {
            st.failed.clear();
            let name = runner.names(buf).map_or(&b"spork.new"[..], |r| r.old);
            let _ = st.failed.extend_from_slice(name);
            log_warn!(
                "Card conversion: renaming {} failed: {}; undoing the renames done",
                Text(&st.failed),
                why
            );
            Some(false)
        }
        Progress::Done => {
            let n = runner.total;
            st.planned = false;
            set_outcome(format_args!(
                "Converted to {target} mode: {n} files renamed"
            ));
            let c = converted();
            c.native = u32::from(st.target == CardMode::Native);
            c.renamed = n as u32;
            c.crc = c.crc();
            c.magic = CONVERTED_MAGIC;
            Some(true)
        }
        Progress::Undone => {
            let (_, why) = runner.failure.unwrap_or((0, mode_convert::Failure::Io));
            st.planned = false;
            let failed = st.failed.clone();
            set_outcome(format_args!(
                "Not converted: renaming {} failed: {}; the renames were undone",
                mode_convert::Shown(&failed),
                why
            ));
            Some(false)
        }
        Progress::Stuck => {
            STUCK.store(true, Ordering::Relaxed);
            st.planned = false;
            set_outcome(format_args!(
                "Not converted, and undoing failed: the journal stays on the card; try again to complete it"
            ));
            Some(false)
        }
    }
}

/// A conversion runs: its journal is not completed by a reload.
pub fn running() -> bool {
    state().runner.is_some_and(|r| !r.finished())
}

/// Runs the completion of a journal left on the card (WEB-146).
pub fn try_again(shared: &'static SharedCard) -> Result<bool, &'static str> {
    let mut handle = SdHandle(shared);
    let vol = embassy_futures::block_on(Volume::mount(&mut handle))
        .map_err(|_| "the SD card has no file system")?;
    // SAFETY: between commands, as `plan`. On the RP2350 this runs on the
    // PHY's chunk buffers as its stack, so the journal and the
    // configuration it checks go into the transfer buffer behind them
    // (32 KiB: a journal of JOURNAL_BYTES and a `spork.toml` of 16 KiB).
    #[cfg(feature = "rp2040")]
    let region = unsafe { SharedBuffer::scratch() };
    #[cfg(feature = "rp2350")]
    let region = unsafe { SharedBuffer::transfer_scratch() };
    Ok(!complete_at_load(vol, handle, region))
}
