//! Card modes and conversions on core 0 (SCF-50 to SCF-90): the mode of
//! the last load, the completion of a conversion journal at every
//! (re)initialization, and on the RP2350 the plan and the run, one file
//! operation per step between SCSI commands (SCF-85, PLT-161).
//!
//! The conversion logic is `spork_config::mode_convert`; this module
//! holds its buffers and runs it on the SD card through `spork_fs`.

use core::sync::atomic::Ordering;

use crate::storage::SdHandle;
use crate::textlog::{log_info, log_warn};
use portable_atomic::{AtomicBool, AtomicU8, AtomicU32};
use spork_config::mode_convert::{self, Completion, Files as _};
use spork_config::settings::CardMode;
use spork_fs::{CardFs, Volume};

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
        Completion::Discarded => {
            log_info!("Card conversion journal removed; no rename had started")
        }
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

#[cfg(feature = "rp2350")]
pub use run::*;

/// The plan and the run, on the RP2350.
#[cfg(feature = "rp2350")]
mod run {
    use super::*;
    use crate::storage::{CardState, SharedBuffer, SharedCard};
    use core::fmt::Write as _;
    use spork_config::mode_convert::{Plan, Progress, Runner};
    use spork_config::toml::Document;
    use spork_config::{Settings, discovery, ini::Ini};
    use spork_log::Text;

    /// Bytes of a configuration text (SCF-5).
    const TEXT_BYTES: usize = 16 * 1024;
    /// Bytes of a journal.
    const JOURNAL_BYTES: usize = 12 * 1024;

    /// The working memory of a conversion, in the RAM region while
    /// neither the RAM disk nor WiFi holds it (BCF-48, OQ-CFG-13).
    struct Work {
        plan: Plan,
        /// The new configuration of the plan.
        config: [u8; TEXT_BYTES],
        /// The plan's scratch space.
        scratch: [u8; TEXT_BYTES],
        /// The configuration on the card and its parsed copy.
        text: [u8; TEXT_BYTES],
        doc: [u8; TEXT_BYTES],
        journal: [u8; JOURNAL_BYTES],
        journal_len: usize,
    }

    /// What a conversion keeps between its steps.
    struct State {
        work: *mut Work,
        planned: bool,
        runner: Option<Runner>,
        vol: Option<Volume>,
        /// The fingerprint of the plan last shown (SCF-81).
        shown: u32,
        /// The run was started on the console, which shows each rename.
        console: bool,
    }

    static mut STATE: State = State {
        work: core::ptr::null_mut(),
        planned: false,
        runner: None,
        vol: None,
        shown: 0,
        console: false,
    };

    fn state() -> &'static mut State {
        let p = &raw mut STATE;
        // SAFETY: the main task alone uses it, and keeps no reference
        // across a call that takes another.
        unsafe { &mut *p }
    }

    fn work() -> Option<&'static mut Work> {
        let p = state().work;
        // SAFETY: `set_region` made it a valid `Work` that only this
        // module uses, from the main task.
        (!p.is_null()).then(|| unsafe { &mut *p })
    }

    /// Gives the conversion the RAM region nothing else holds.
    pub fn set_region(buf: &'static mut [u8]) {
        let align = core::mem::align_of::<Work>();
        let start = buf.as_mut_ptr().align_offset(align);
        if start + core::mem::size_of::<Work>() > buf.len() {
            return;
        }
        let p = buf[start..].as_mut_ptr().cast::<Work>();
        // SAFETY: `p` is aligned and the region holds a `Work`; the plan
        // is made valid in place and the arrays take any bytes.
        unsafe {
            core::ptr::write_bytes(p.cast::<u8>(), 0, core::mem::size_of::<Work>());
            Plan::init_at(core::ptr::addr_of_mut!((*p).plan));
        }
        state().work = p;
    }

    const NO_MEMORY: &str =
        "card conversions need the RAM region, which the RAM disk or WiFi holds on this board";

    /// Progress of the run for the status (WEB-145): renames done and
    /// total.
    #[allow(dead_code, reason = "read by the web interface's conversion endpoints")]
    pub fn progress() -> Option<(u16, u16)> {
        state()
            .runner
            .filter(|r| !r.finished())
            .map(|r| (r.done, r.total))
    }

    /// The outcome of the last run, for the web interface.
    static OUTCOME: crate::web::CsCell<heapless::String<160>> =
        crate::web::CsCell::new(heapless::String::new());

    #[allow(dead_code, reason = "read by the web interface's conversion endpoints")]
    pub fn outcome(out: &mut heapless::String<160>) {
        OUTCOME.with(|o| out.clone_from(o));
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

    /// Computes the plan of converting the card (SCF-81) and keeps it;
    /// nothing on the card changes. Runs between commands.
    pub fn plan(
        shared: &'static SharedCard,
        req: &Request<'_>,
    ) -> Result<&'static Plan, &'static str> {
        if state().runner.is_some_and(|r| !r.finished()) {
            return Err("a conversion is running");
        }
        let w = work().ok_or(NO_MEMORY)?;
        if !matches!(&*shared.borrow(), CardState::Ready(_)) {
            return Err("no SD card");
        }
        if crate::bcf::raw_active() {
            return Err("a RAW mapping of the card is presented (CFG-111)");
        }
        let mut handle = SdHandle(shared);
        let vol = embassy_futures::block_on(Volume::mount(&mut handle))
            .map_err(|_| "the SD card has no file system")?;
        if super::journal_on_card(vol, handle) {
            return Err("a conversion journal is on the card");
        }
        let (len, toml) = read_config(vol, handle, &mut w.text, &mut w.doc, req.target)?;
        // SAFETY: no disk runs a command and no bus phase runs while the
        // plan is computed; the idle region is its stack.
        let stack = unsafe { SharedBuffer::scratch() };
        crate::stack::fill(stack);
        crate::stack::on_stack(stack, || {
            w.doc[..len].copy_from_slice(&w.text[..len]);
            let doc = Document::parse(&mut w.doc[..len], |_| {});
            let settings = Settings::from_toml_with(
                &doc,
                crate::BOARD,
                crate::bcf::board(),
                crate::HW,
                |_| {},
            );
            let board = crate::bcf::board();
            let passthrough = board.passthrough(crate::HW);
            let input = mode_convert::Input {
                target: req.target,
                board: crate::BOARD,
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
            mode_convert::plan_into(
                &mut w.plan,
                &mut fs,
                &w.text[..len],
                &settings,
                &input,
                &mut w.config,
                &mut w.scratch,
            );
        });
        crate::textlog::log_debug!(
            "Conversion plan: {} of {} stack bytes never used",
            crate::stack::untouched(stack),
            stack.len()
        );
        let st = state();
        st.shown = w.plan.fingerprint(&w.config);
        st.vol = Some(vol);
        st.planned = true;
        // The CRC of the configuration the conversion replaces (SCF-85).
        let old = toml.then(|| spork_config::board_flash::crc32(&w.text[..len]));
        let mut j = Bytes {
            buf: &mut w.journal,
            len: 0,
        };
        w.journal_len = match mode_convert::write_journal(
            &mut j,
            w.plan.target,
            old,
            spork_config::board_flash::crc32(&w.config[..w.plan.len]),
            &w.plan.renames,
        ) {
            Ok(()) => j.len,
            Err(_) => 0,
        };
        Ok(&w.plan)
    }

    /// A text writer into a byte buffer.
    struct Bytes<'b> {
        buf: &'b mut [u8],
        len: usize,
    }

    impl core::fmt::Write for Bytes<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let end = self.len + s.len();
            if end > self.buf.len() {
                return Err(core::fmt::Error);
            }
            self.buf[self.len..end].copy_from_slice(s.as_bytes());
            self.len = end;
            Ok(())
        }
    }

    /// Reads `spork.toml` into `text`; with only `bluescsi.ini`, converts
    /// it (SCF-30) for a conversion to native mode (SCF-80). The length,
    /// and whether `spork.toml` is on the card.
    fn read_config(
        vol: Volume,
        handle: SdHandle,
        text: &mut [u8],
        ini_buf: &mut [u8],
        target: CardMode,
    ) -> Result<(usize, bool), &'static str> {
        let mut fs = CardFs::new(handle, vol);
        match fs.read(mode_convert::CONFIG, text) {
            Ok(Some(n)) => return Ok((n, true)),
            Ok(None) => {}
            Err(_) => return Err("reading spork.toml failed"),
        }
        if target != CardMode::Native {
            return Err("the card has no spork.toml");
        }
        let n = match fs.read(b"/bluescsi.ini", &mut ini_buf[..4096]) {
            Ok(Some(n)) => n,
            Ok(None) => 0,
            Err(_) => return Err("reading bluescsi.ini failed"),
        };
        let ini = Ini::new(&ini_buf[..n]);
        spork_config::convert::convert(&ini, text, true, |_| {})
            .map(|n| (n, false))
            .map_err(|_| "bluescsi.ini takes more than 16 KiB converted")
    }

    /// The plan last computed and its new configuration.
    #[allow(dead_code, reason = "read by the web interface's conversion endpoints")]
    pub fn last() -> Option<(&'static Plan, &'static [u8])> {
        let w = work()?;
        state().planned.then(|| (&w.plan, &w.config[..w.plan.len]))
    }

    /// Starts the run of the plan shown, after computing it again: the
    /// run stops before any change when the plan differs (SCF-81).
    pub fn start(
        shared: &'static SharedCard,
        req: &Request<'_>,
        console: bool,
    ) -> Result<(), &'static str> {
        let shown = state().shown;
        let planned = state().planned;
        let plan = plan(shared, req)?;
        if plan.blocked() {
            return Err("conflicts block the conversion");
        }
        let st = state();
        if !planned || st.shown != shown {
            return Err("the card changed: the plan differs from the one shown");
        }
        if work().is_none_or(|w| w.journal_len == 0) {
            return Err("the journal does not fit");
        }
        st.console = console;
        st.runner = Some(Runner::new(plan.renames.len()));
        OUTCOME.with(|o| o.clear());
        log_info!(
            "Converting the card to {} mode: {} renames",
            plan.target.toml_name(),
            plan.renames.len()
        );
        Ok(())
    }

    /// One step of a running conversion while the bus is free (SCF-85):
    /// `Some(true)` when it ended with the configuration to apply,
    /// `Some(false)` for another step, `None` without a run.
    pub fn step(shared: &'static SharedCard) -> Option<bool> {
        let st = state();
        let runner = st.runner.as_mut().filter(|r| !r.finished())?;
        let vol = st.vol?;
        let w = work()?;
        let plan = &w.plan;
        let mut fs = CardFs::new(SdHandle(shared), vol);
        let config = &w.config[..plan.len];
        let progress = runner.step(&mut fs, &w.journal[..w.journal_len], config);
        let target = plan.target.toml_name();
        match progress {
            Progress::Working | Progress::Undid(_) => Some(false),
            Progress::Renamed(i) => {
                if let Some(r) = plan.renames.get(usize::from(i)) {
                    log_info!("Renamed {} to {}", Text(&r.old), Text(&r.new));
                    if st.console {
                        crate::bcf::cmd::say(format_args!(
                            "{} -> {}\r\n",
                            mode_convert::Shown(&r.old),
                            mode_convert::Shown(&r.new)
                        ));
                    }
                    crate::web::service::renamed(&r.old, &r.new);
                }
                Some(false)
            }
            Progress::Failed(i, why) => {
                let r = plan.renames.get(usize::from(i));
                log_warn!(
                    "Card conversion: renaming {} failed: {}; undoing the renames done",
                    Text(r.map_or(&b"spork.new"[..], |r| &r.old)),
                    why
                );
                Some(false)
            }
            Progress::Done => {
                let n = plan.renames.len();
                st.planned = false;
                set_outcome(format_args!(
                    "Converted to {target} mode: {n} files renamed"
                ));
                Some(true)
            }
            Progress::Undone => {
                let (i, why) = runner.failure.unwrap_or((0, mode_convert::Failure::Io));
                let r = plan.renames.get(usize::from(i));
                st.planned = false;
                set_outcome(format_args!(
                    "Not converted: renaming {} failed: {}; the renames were undone",
                    mode_convert::Shown(r.map_or(&b"spork.new"[..], |r| &r.old)),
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
        // SAFETY: between commands, as `plan`.
        let region = unsafe { SharedBuffer::scratch() };
        Ok(!super::complete_at_load(vol, handle, region))
    }
}

/// No conversion runs on the RP2040.
#[cfg(feature = "rp2040")]
pub fn running() -> bool {
    false
}

/// On the RP2040 the plan and the run need more RAM than the board has
/// free (OQ-CFG-13); the console and the web interface say so.
#[cfg(feature = "rp2040")]
pub const UNAVAILABLE: &str = "card conversions need more RAM than the RP2040 has free (OQ-CFG-13); the RP2350 builds run them";
