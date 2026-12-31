//! Card modes and conversions on core 0 (SCF-50 to SCF-91): the mode of
//! the last load, the completion of a conversion journal at every
//! (re)initialization, and the conversion's plan and run, both in the
//! start-up after a restart (SCF-81, SCF-85, PLT-057b).
//!
//! The web interface and the console write the request
//! (`spork_config::convert_request`) to the card and restart the board;
//! the start-up computes the plan before the card is loaded, and for a
//! run compares it with the plan shown and runs it to its end. The
//! conversion logic is `spork_config::mode_convert`; this module gives
//! it its work area and runs it on the SD card through `spork_fs`. The
//! work area is the RAM the PHY and the disks leave idle while the card
//! loads (SCF-91): on the RP2040 the first 32 KiB of that region, with
//! the load's stack; on the RP2350 the disks' transfer buffer, with the
//! PHY's chunk buffers as the stack. Between the plan and the dialog
//! only [`State`] stays in RAM; the plan is on the card.

use core::fmt::Write as _;
use core::sync::atomic::Ordering;

use crate::storage::{CardState, SdHandle, SharedBuffer, SharedCard};
use crate::textlog::{log_info, log_warn};
use portable_atomic::{AtomicBool, AtomicU8, AtomicU32};
use spork_config::convert_request::{self, REQUEST, REQUEST_BYTES};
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

/// The last load presents a device from a range of card sectors: the
/// card is in sector format (SCF-96).
static SECTOR_FORMAT: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

/// Records whether the load presents a sector range (SCF-96).
pub fn note_sector_format(on: bool) {
    SECTOR_FORMAT.store(on, Ordering::Relaxed);
    if on {
        log_info!("Card mode: sector format (devices on ranges of card sectors)");
    }
}

/// The name of the card's mode in the status: `sector format` for a card
/// with sector ranges (SCF-96), else that of [`mode`].
pub fn mode_name() -> &'static str {
    if SECTOR_FORMAT.load(Ordering::Relaxed) {
        "sector format"
    } else {
        mode().toml_name()
    }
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

/// What the start-up's plan leaves for the dialog and the console
/// (SCF-81).
struct State {
    /// A plan is on the card, with this fingerprint.
    planned: bool,
    shown: u32,
    target: CardMode,
    /// Why the start-up's plan failed, for the dialog.
    error: &'static str,
}

static mut STATE: State = State {
    planned: false,
    shown: 0,
    target: CardMode::Compatible,
    error: "",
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
/// Between SCSI commands or while the card loads: no disk runs a
/// command, and on the RP2040 no bus phase runs, while the slice is in
/// use.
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

/// This start-up carried out a conversion request.
static CARRIED_OUT: AtomicBool = AtomicBool::new(false);

/// This start-up made a plan or ran one, whose result the dialog or the
/// console shows next (INI-009).
pub fn carried_out() -> bool {
    CARRIED_OUT.load(Ordering::Relaxed)
}

/// The outcome of the last run, for the web interface.
static OUTCOME: crate::web::CsCell<heapless::String<160>> =
    crate::web::CsCell::new(heapless::String::new());

pub fn outcome(out: &mut heapless::String<160>) {
    OUTCOME.with(|o| out.clone_from(o));
}

fn set_outcome(args: core::fmt::Arguments<'_>) {
    let mut s = heapless::String::<160>::new();
    let _ = s.write_fmt(args);
    log_info!("{}", s.as_str());
    OUTCOME.with(|o| *o = s);
}

/// What the plan is computed with.
pub struct Request<'a> {
    pub target: CardMode,
    pub keep_protocol: bool,
    pub keep_names: &'a [&'a [u8]],
}

/// Asks for a plan, or with `run` the run of the plan with that
/// fingerprint: writes the request to the card and restarts the board,
/// whose start-up carries it out (SCF-81, SCF-85, PLT-057b). Runs on
/// the idle stack (`boot::on_idle_stack`).
pub fn request(
    shared: &'static SharedCard,
    req: &Request<'_>,
    run: Option<u32>,
    console: bool,
) -> Result<(), &'static str> {
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return Err("no SD card");
    }
    if crate::bcf::raw_active() {
        return Err("a RAW mapping of the card is presented (CFG-111)");
    }
    if SECTOR_FORMAT.load(Ordering::Relaxed) {
        return Err("the card is in sector format (SCF-98)");
    }
    if journal_stuck() {
        return Err("a conversion journal is on the card; complete it first");
    }
    let mut handle = SdHandle(shared);
    let vol = embassy_futures::block_on(Volume::mount(&mut handle))
        .map_err(|_| "the SD card has no file system")?;
    if journal_on_card(vol, handle) {
        return Err("a conversion journal is on the card");
    }
    let r = convert_request::Request {
        target: req.target,
        keep_protocol: req.keep_protocol,
        keep: req
            .keep_names
            .iter()
            .copied()
            .take(convert_request::KEEP_MAX)
            .collect(),
        run,
        console,
    };
    let mut text = [0u8; REQUEST_BYTES];
    let n = r.write(&mut text).ok_or("a name to keep is too long")?;
    let mut fs = CardFs::new(handle, vol);
    fs.write(REQUEST, &text[..n])
        .map_err(|_| "writing the conversion request to the SD card failed")?;
    crate::boot::restart_to_load(if run.is_some() {
        "the card conversion"
    } else {
        "the conversion plan"
    });
    Ok(())
}

/// In the start-up, after a journal's completion (SCF-86) and before
/// the card configuration is read: carries out a conversion request on
/// the card. A plan stays on the card for the dialog and the console; a
/// run whose plan is still the one shown converts the card, whose new
/// configuration the start-up then loads. Out of line: its frame is not
/// part of the load's other paths (PLT-154).
#[inline(never)]
pub fn at_load(vol: Volume, handle: SdHandle) {
    let mut text = [0u8; REQUEST_BYTES];
    // On the RP2350 on the chunk buffers: the file operations' frames
    // would take the main stack's room.
    let Some(n) = crate::boot::on_idle_stack(None, || take_request(vol, handle, &mut text)) else {
        return;
    };
    CARRIED_OUT.store(true, Ordering::Relaxed);
    let Some(r) = convert_request::Request::parse(&text[..n]) else {
        log_warn!("Card conversion request not understood; it is not carried out");
        return;
    };
    let req = Request {
        target: r.target,
        keep_protocol: r.keep_protocol,
        keep_names: &r.keep,
    };
    let console = r.console;
    let planned = plan(vol, handle, &req, |plan, _| {
        if console && r.run.is_none() {
            log_plan(plan);
        }
        (plan.blocked(), plan.fingerprint, plan.rename_count())
    });
    let (blocked, fingerprint, total) = match planned {
        Ok(p) => p,
        Err(e) => {
            state().error = e;
            log_warn!("Card conversion plan: {}", e);
            return;
        }
    };
    let Some(shown) = r.run else {
        log_info!(
            "Card conversion to {} planned: {} renames{}",
            req.target.toml_name(),
            total,
            if blocked { ", conflicts block it" } else { "" }
        );
        if console {
            log_info!(
                "{}",
                if blocked {
                    "Conflicts block the conversion"
                } else if req.target == CardMode::Native {
                    "Type :convert native y to convert"
                } else {
                    "Type :convert compatible y to convert"
                }
            );
        }
        return;
    };
    if blocked {
        set_outcome(format_args!(
            "Not converted: conflicts block the conversion"
        ));
        return;
    }
    if fingerprint != shown {
        // The new plan stays on the card for the dialog.
        set_outcome(format_args!(
            "Not converted: the card changed, the plan differs from the one shown"
        ));
        return;
    }
    // On the RP2350 on the PHY's chunk buffers as its stack.
    crate::boot::on_idle_stack(Some("Card conversion"), || {
        run(vol, handle, req.target, total)
    });
}

/// Reads the request on the card into `text` and removes it: a request
/// runs once, whatever happens to it. Its length.
#[inline(never)]
fn take_request(vol: Volume, handle: SdHandle, text: &mut [u8]) -> Option<usize> {
    let mut fs = CardFs::new(handle, vol);
    let n = match fs.read(REQUEST, text) {
        Ok(Some(n)) => n,
        _ => return None,
    };
    if fs.remove(REQUEST).is_err() {
        log_warn!("Removing the card conversion request failed; it is not carried out");
        return None;
    }
    Some(n)
}

/// Logs the plan as the console shows it, for a console whose session
/// the restart ended (SCF-90).
fn log_plan(plan: &Plan) {
    struct Lines(heapless::String<160>);
    impl core::fmt::Write for Lines {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for c in s.chars() {
                match c {
                    '\r' => {}
                    '\n' => {
                        log_info!("{}", self.0.as_str());
                        self.0.clear();
                    }
                    c => {
                        let _ = self.0.push(c);
                    }
                }
            }
            Ok(())
        }
    }
    let mut l = Lines(heapless::String::new());
    let _ = mode_convert::write_plan(&mut l, plan);
    if !l.0.is_empty() {
        log_info!("{}", l.0.as_str());
    }
}

/// Runs the plan on the card to its end (SCF-85): installs the journal
/// and the new configuration, then the renames; a failed rename undoes
/// those done (SCF-87).
#[inline(never)]
fn run(vol: Volume, handle: SdHandle, target: CardMode, total: usize) {
    log_info!(
        "Converting the card to {} mode: {} renames",
        target.toml_name(),
        total
    );
    let mut fs = CardFs::new(handle, vol);
    // SAFETY: the card loads; no disk runs a command and no bus phase
    // runs.
    let buf = unsafe { work_area() };
    let mut runner = Runner::new(total);
    let mut failed = Path::new();
    loop {
        match runner.step(&mut fs, buf) {
            Progress::Working | Progress::Undid(_) => {}
            Progress::Renamed(_) => {
                if let Some(r) = runner.names(buf) {
                    log_info!("Renamed {} to {}", Text(r.old), Text(r.new));
                }
            }
            Progress::Failed(_, why) => {
                failed.clear();
                let name = runner.names(buf).map_or(&b"spork.new"[..], |r| r.old);
                let _ = failed.extend_from_slice(name);
                log_warn!(
                    "Card conversion: renaming {} failed: {}; undoing the renames done",
                    Text(&failed),
                    why
                );
            }
            Progress::Done => {
                set_outcome(format_args!(
                    "Converted to {} mode: {} files renamed",
                    target.toml_name(),
                    runner.total
                ));
                return;
            }
            Progress::Undone => {
                let (_, why) = runner.failure.unwrap_or((0, mode_convert::Failure::Io));
                set_outcome(format_args!(
                    "Not converted: renaming {} failed: {}; the renames were undone",
                    mode_convert::Shown(&failed),
                    why
                ));
                return;
            }
            Progress::Stuck => {
                STUCK.store(true, Ordering::Relaxed);
                set_outcome(format_args!(
                    "Not converted, and undoing failed: the journal stays on the card; try again to complete it"
                ));
                return;
            }
        }
    }
}

/// Computes the plan of converting the card (SCF-81) and writes it onto
/// the card; images and the configuration stay as they are. `f` gets
/// the plan and its journal while they are in the work area.
#[inline(never)]
fn plan<R>(
    vol: Volume,
    handle: SdHandle,
    req: &Request<'_>,
    f: impl FnOnce(&Plan, &[u8]) -> R,
) -> Result<R, &'static str> {
    // SAFETY: the card loads: no disk runs a command and no bus phase
    // runs while the plan is computed and `f` reads it.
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
            volume: Some((vol.partition().start, vol.partition().sectors)),
            switch_closed: crate::buttons::image_switch() == Some(true),
        },
        platform: crate::PLATFORM,
        keep_protocol: req.keep_protocol,
        keep_names: req.keep_names,
    };
    let mut fs = CardFs::new(handle, vol);
    let (plan_at, found_at) = (area.plan, area.found);
    let target = req.target;
    let len = run_plan(|| {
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
    st.planned = len > 0;
    st.shown = plan.fingerprint;
    st.target = plan.target;
    st.error = "";
    if len == 0 {
        return Err("the plan could not be written to the SD card");
    }
    Ok(f(plan, &text[..len]))
}

/// Runs the plan on its stack: on the RP2350 the PHY's chunk buffers, on
/// the RP2040 the load's stack. Logs the stack it left unused.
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
        f()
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
/// items from `from` on, of the plan with the fingerprint `shown`, or of
/// the start-up's plan for `None`.
pub fn page(
    shared: &'static SharedCard,
    target: CardMode,
    shown: Option<u32>,
    from: usize,
    out: &mut [u8],
) -> Result<usize, &'static str> {
    let st = state();
    if shown.is_none() {
        if !st.error.is_empty() {
            return Err(st.error);
        }
        if !st.planned || st.target != target {
            return Err("no plan on the card; plan again");
        }
    }
    let shown = shown.unwrap_or(st.shown);
    let mut handle = SdHandle(shared);
    let vol = embassy_futures::block_on(Volume::mount(&mut handle))
        .map_err(|_| "the SD card has no file system")?;
    // SAFETY: between commands: no disk runs a command and no bus phase
    // runs while the page is written.
    let work = unsafe { work_area() };
    let mut fs = CardFs::new(handle, vol);
    let n = match fs.read(mode_convert::JOURNAL_NEW, work) {
        Ok(Some(n)) if n < work.len() => n,
        _ => return Err("no plan on the card; plan again"),
    };
    let j = Journal::new(&work[..n]).ok_or("no plan on the card; plan again")?;
    if Some(shown) != j.fingerprint() {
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

/// The fingerprint of the start-up's plan for the console's `y`
/// (SCF-90).
pub fn planned(target: CardMode) -> Option<u32> {
    let st = state();
    (st.planned && st.target == target).then_some(st.shown)
}

/// Completes a journal left on the card (WEB-146): the start-up after
/// the restart runs the completion of SCF-86 again (PLT-057b).
pub fn try_again() {
    crate::boot::restart_to_load("the conversion journal");
}
