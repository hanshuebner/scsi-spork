//! The board configuration in flash (BCF-1 to BCF-7, BCF-90, PLT-120,
//! PLT-151), its console commands (`cmd`, BCF-80 to BCF-83) and its files
//! on the card (`files`, BCF-60 to BCF-71): the last two 4 KiB sectors of the flash chip hold its
//! copies (`spork_config::board_flash`). Core 0 reads it at start-up,
//! before the card, and keeps the effective configuration in RAM
//! ([`board`]). Changes are saved after the bus has been free for 1 s,
//! changes within that second in one save (BCF-6, OQ-BCF-1).
//!
//! Erasing and programming run through embassy-rp's blocking flash
//! driver: core 1 is paused and interrupts are off while XIP is off
//! (PLT-151). Each save logs the time the erase and the programming
//! took; [`SPORK_BCF_STATS`] keeps the counts and times for the debug
//! probe.

use core::sync::atomic::Ordering;

use embassy_rp::flash::{Blocking, Flash};
use embassy_rp::peripherals::FLASH;
use embassy_time::{Duration, Instant};
use portable_atomic::AtomicU32;
use spork_config::board::{self, BoardConfig, CardLines, CardWifi, Key, Toml, Val};
use spork_config::board_flash::{self, BoardFlash, Found, MAX_PAYLOAD, SECTOR, Stored};
use spork_config::toml::Document;
use spork_config::toml_edit;

pub mod cmd;
pub mod files;

use crate::storage::{SharedBuffer, SharedCard};
use crate::textlog::{log_info, log_warn};

/// The largest flash the driver addresses; the region's place comes from
/// the chip's size (PLT-120).
const FLASH_MAX: usize = 16 * 1024 * 1024;

pub type FlashDev = Flash<'static, FLASH, Blocking, FLASH_MAX>;

/// Flash size when the JEDEC ID does not give one (PLT-120).
#[cfg(feature = "rp2040")]
pub const DEFAULT_FLASH_BYTES: u32 = 2 * 1024 * 1024;

/// The flash driver and the flash size (PLT-120). On the RP2040 the size
/// comes from the JEDEC ID, 2 MiB when it gives none, and the chip's
/// unique ID in hex becomes the USB serial number; both are read before
/// core 1 starts, while nothing else runs from the flash. RP2350 builds
/// are for the 4 MiB flash of the Pico 2 (OQ-BCF-4).
#[inline(never)]
pub fn flash_init(
    flash: embassy_rp::Peri<'static, embassy_rp::peripherals::FLASH>,
) -> (FlashDev, u32, heapless::String<16>) {
    #[allow(unused_mut, reason = "written on the RP2040")]
    let mut flash = FlashDev::new_blocking(flash);
    #[allow(unused_mut, reason = "written on the RP2040")]
    let mut serial = heapless::String::new();
    #[cfg(feature = "rp2040")]
    let (bytes, unique) = {
        use core::fmt::Write as _;
        let mut id = [0u8; 8];
        let _ = flash.blocking_unique_id(&mut id);
        let _ = write!(serial, "{:016X}", u64::from_be_bytes(id));
        let bytes = match flash.blocking_jedec_id().map(|j| j & 0xFF) {
            Ok(n @ 0x13..=0x18) => 1u32 << n,
            _ => DEFAULT_FLASH_BYTES,
        };
        (bytes, u64::from_be_bytes(id))
    };
    #[cfg(feature = "rp2350")]
    let (bytes, unique) = (4 * 1024 * 1024, embassy_rp::otp::get_chipid().unwrap_or(0));
    UNIQUE_ID.store(unique, Ordering::Relaxed);
    {
        use core::fmt::Write as _;
        let name = unique_name_mut();
        name.clear();
        let _ = write!(name, "spork-{:04x}", unique & 0xffff);
    }
    (flash, bytes, serial)
}

/// The chip's unique ID (RP2350) or the flash's (RP2040), read by
/// [`flash_init`].
pub static UNIQUE_ID: portable_atomic::AtomicU64 = portable_atomic::AtomicU64::new(0);

static mut UNIQUE_NAME: heapless::String<12> = heapless::String::new();

fn unique_name_mut() -> &'static mut heapless::String<12> {
    let p = &raw mut UNIQUE_NAME;
    // SAFETY: written once at start-up, before anything reads it.
    unsafe { &mut *p }
}

/// The board's unique name `spork-XXXX` (WEB-41), for the export heading.
pub fn unique_name() -> &'static str {
    let p = &raw const UNIQUE_NAME;
    // SAFETY: as `unique_name_mut`.
    unsafe { (*p).as_str() }
}

static mut CARD_HANDLE: Option<&'static SharedCard> = None;
static mut RAW_ACTIVE: bool = false;

/// The card slot, for the board configuration's files.
pub fn set_card_handle(card: &'static SharedCard) {
    let p = &raw mut CARD_HANDLE;
    // SAFETY: the main task alone uses it.
    unsafe { *p = Some(card) };
}

fn card_handle() -> Option<&'static SharedCard> {
    let p = &raw const CARD_HANDLE;
    // SAFETY: as `set_card_handle`.
    unsafe { *p }
}

/// A RAW mapping of the card is presented: no files are written to the
/// card (CFG-111).
pub fn set_raw(raw: bool) {
    let p = &raw mut RAW_ACTIVE;
    // SAFETY: the main task alone uses it.
    unsafe { *p = raw };
}

pub fn raw_active() -> bool {
    let p = &raw const RAW_ACTIVE;
    // SAFETY: as `set_raw`.
    unsafe { *p }
}

/// Changes are combined and the bus must have been free this long before
/// a save (BCF-6, OQ-BCF-1).
const SAVE_DELAY: Duration = Duration::from_secs(1);

/// For the debug probe (the symbol keeps its name): saves done, saves
/// failed, the erase time and the programming time of the last save in
/// microseconds, the sequence number of the copy in use, and the time
/// from the arrival of the last console line command to its answer in
/// microseconds.
#[unsafe(no_mangle)]
pub static SPORK_BCF_STATS: [AtomicU32; 6] = [const { AtomicU32::new(0) }; 6];

/// A save waits for a free bus at most this long after the change; then
/// it runs at the next moment the bus is free.
const SAVE_MAX_DELAY: Duration = Duration::from_secs(5);

/// A save this old runs even while SEL or RST stay asserted: a bus that
/// is never free (no bus connected, no terminator power) has no
/// selection to delay.
const SAVE_FORCED: Duration = Duration::from_secs(10);

/// The flash and the copy in use.
struct Store {
    flash: FlashDev,
    /// Offset of the region's first sector from the start of the flash.
    base: u32,
    current: Option<Stored>,
}

/// A save waits for the bus (BCF-6).
#[derive(Clone, Copy)]
struct Pending {
    /// The last change.
    at: Instant,
    /// The whole text is written anew (import, reset), comments and
    /// unknown keys of the stored text are dropped.
    replace: bool,
}

static mut STORE: Option<Store> = None;
static mut PENDING: Option<Pending> = None;
static mut BOARD: BoardConfig = BoardConfig::new();

fn store() -> Option<&'static mut Store> {
    let p = &raw mut STORE;
    // SAFETY: the main task (core 0) alone uses it, and no caller keeps
    // the reference across a call that takes another.
    unsafe { (*p).as_mut() }
}

fn pending() -> &'static mut Option<Pending> {
    let p = &raw mut PENDING;
    // SAFETY: as `store`.
    unsafe { &mut *p }
}

/// The effective board configuration, with changes not yet saved.
pub fn board() -> &'static BoardConfig {
    let p = &raw const BOARD;
    // SAFETY: the main task alone writes it, through `board_mut`, and
    // keeps no shared reference across that.
    unsafe { &*p }
}

/// The key `new` must not take over the board configuration because
/// the RAM disk and WiFi share one buffer, on a module with WiFi (BCF-48,
/// BCF-49).
pub fn shared_buffer_conflict(new: &BoardConfig) -> Option<Key> {
    if !crate::wifi::MODULE.load(Ordering::Relaxed) {
        return None;
    }
    new.shared_buffer_conflict(board())
}

/// The message of BCF-49 for a rejected key.
pub fn shared_buffer_message(k: Key) -> &'static str {
    macro_rules! messages {
        ($share:literal) => {
            match k {
                Key::RamdiskId => concat!(
                    "ramdisk.id: the RAM disk and WiFi share ",
                    $share,
                    "; unset wifi.ssid first"
                ),
                _ => concat!(
                    "wifi.ssid: WiFi and the RAM disk share ",
                    $share,
                    "; unset ramdisk.id first"
                ),
            }
        };
    }
    #[cfg(feature = "rp2040")]
    let m = messages!("64 KiB of RAM on the RP2040");
    #[cfg(feature = "rp2350")]
    let m = messages!("128 KiB of RAM on the RP2350");
    m
}

/// The board configuration to change; [`changed`] schedules the save.
pub fn board_mut() -> &'static mut BoardConfig {
    let p = &raw mut BOARD;
    // SAFETY: as `board`.
    unsafe { &mut *p }
}

/// What the card configuration says about board keys, from its last
/// load: its file, the lines of the board-default and WiFi keys, and
/// its WiFi keys (BCF-32, BCF-34).
pub struct CardInfo {
    pub file: &'static str,
    pub lines: CardLines,
    pub wifi: CardWifi,
}

static mut CARD: Option<CardInfo> = None;

/// Records the card configuration's board keys; `None` without a card.
pub fn set_card(info: Option<CardInfo>) {
    let p = &raw mut CARD;
    // SAFETY: the main task alone uses it, as `store`.
    unsafe { *p = info };
}

/// The card configuration's board keys, from its last load.
pub fn card() -> Option<&'static CardInfo> {
    let p = &raw const CARD;
    // SAFETY: as `set_card`.
    unsafe { (*p).as_ref() }
}

/// How the board configuration was loaded at start-up (BCF-5, BCF-90).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadState {
    /// A valid copy, with this many problems (unknown keys, bad values).
    Loaded { messages: u32 },
    /// Factory defaults: the region was empty.
    Empty,
    /// Factory defaults: no copy checked out, for this reason.
    Invalid(board_flash::Invalid),
}

static mut LOAD_STATE: LoadState = LoadState::Empty;

fn set_load_state(l: LoadState) {
    let p = &raw mut LOAD_STATE;
    // SAFETY: the main task alone uses it.
    unsafe { *p = l };
}

/// The board configuration's state for the status page (BCF-91, WEB-86):
/// how it was loaded, the save count, whether a change waits to be saved,
/// and the RAM disk and passthrough in effect.
#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub load: LoadState,
    /// Sequence number of the copy in use, 0 before the first save.
    pub saves: u32,
    pub pending: bool,
    pub ramdisk: Option<board::RamDisk>,
    pub passthrough: board::Passthrough,
}

/// The board configuration's state (BCF-91). Core 0 only.
pub fn status() -> Status {
    let p = &raw const LOAD_STATE;
    Status {
        // SAFETY: as `set_load_state`.
        load: unsafe { *p },
        saves: saves(),
        pending: pending().is_some(),
        ramdisk: board().ramdisk(crate::HW),
        passthrough: board().passthrough(crate::HW),
    }
}

/// The save count: the sequence number of the copy in use (BCF-6).
pub fn saves() -> u32 {
    store().and_then(|s| s.current).map_or(0, |c| c.sequence)
}

/// The board configuration was changed: it is saved once the bus has
/// been free for 1 s and no further change came within that second. A
/// change of the RAM region's use is logged (BCF-48).
/// With `replace` the saved text is written anew from the configuration.
pub fn changed(replace: bool) {
    crate::region::board_changed(board(), crate::HW);
    crate::clock::configure(board());
    advance();
    let p = pending();
    let replace = replace || p.is_some_and(|p| p.replace);
    *p = Some(Pending {
        at: Instant::now(),
        replace,
    });
}

static REVISION: AtomicU32 = AtomicU32::new(1);

/// The board configuration's revision (WEB-116): it advances on every
/// change and every save.
pub fn revision() -> u32 {
    REVISION.load(Ordering::Relaxed)
}

fn advance() {
    REVISION.fetch_add(1, Ordering::Relaxed);
}

/// When the pending save is due, given the end of the last bus activity;
/// `Instant::MAX` while none waits.
pub fn save_deadline(bus_idle_since: Instant) -> Instant {
    match *pending() {
        Some(p) => (p.at + SAVE_DELAY)
            .max(bus_idle_since + SAVE_DELAY)
            .min(p.at + SAVE_MAX_DELAY),
        None => Instant::MAX,
    }
}

/// A pending save has waited so long that it runs whatever the bus
/// lines show.
pub fn save_overdue() -> bool {
    pending().is_some_and(|p| p.at.elapsed() >= SAVE_FORCED)
}

/// The two sectors on the chip's flash.
struct Region<'f> {
    flash: &'f mut FlashDev,
    base: u32,
    erase_us: u64,
    program_us: u64,
}

impl Region<'_> {
    fn offset(&self, sector: usize, offset: usize) -> u32 {
        self.base + (sector * SECTOR + offset) as u32
    }
}

/// After the flash was written: the RP2350's ROM flushes the whole XIP
/// cache, pinned lines included, so the pinned fast RAM is set up again.
pub(crate) fn after_write() {
    #[cfg(feature = "rp2350")]
    crate::fast_ram_init();
}

/// Runs `f` with the flash driver, for the ROM drive (PLT-122); `None`
/// before [`init`].
pub fn with_flash<R>(f: impl FnOnce(&mut FlashDev) -> R) -> Option<R> {
    store().map(|s| f(&mut s.flash))
}

impl BoardFlash for Region<'_> {
    type Error = embassy_rp::flash::Error;

    fn read(&mut self, sector: usize, offset: usize, buf: &mut [u8]) -> Result<(), Self::Error> {
        let at = self.offset(sector, offset);
        self.flash.blocking_read(at, buf)
    }

    fn erase(&mut self, sector: usize) -> Result<(), Self::Error> {
        let at = self.offset(sector, 0);
        let t = Instant::now();
        let r = self.flash.blocking_erase(at, at + SECTOR as u32);
        after_write();
        self.erase_us += t.elapsed().as_micros();
        r
    }

    fn program(&mut self, sector: usize, offset: usize, data: &[u8]) -> Result<(), Self::Error> {
        let at = self.offset(sector, offset);
        let t = Instant::now();
        let r = self.flash.blocking_write(at, data);
        after_write();
        self.program_us += t.elapsed().as_micros();
        r
    }
}

/// Formats into a byte buffer; output beyond it is an error.
pub struct SliceWriter<'b> {
    pub buf: &'b mut [u8],
    pub len: usize,
}

impl core::fmt::Write for SliceWriter<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len + s.len();
        let Some(dst) = self.buf.get_mut(self.len..end) else {
            // A piece that does not fit fills the buffer, so the pieces
            // after it fail too and the caller sees the overflow.
            self.len = self.buf.len();
            return Err(core::fmt::Error);
        };
        dst.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// The two text buffers of loading and saving, in the disks' transfer
/// buffer, which is idle while the bus is free.
///
/// # Safety
///
/// No disk runs a command while the buffers are in use.
pub unsafe fn buffers() -> (&'static mut [u8], &'static mut [u8]) {
    // SAFETY: as the caller guarantees.
    let all = unsafe { SharedBuffer::transfer_scratch() };
    let (a, rest) = all.split_at_mut(SECTOR);
    (&mut a[..MAX_PAYLOAD], &mut rest[..MAX_PAYLOAD])
}

/// Reads the board configuration (BCF-3, BCF-5, BCF-90) from the region
/// at the end of a flash of `flash_bytes`. Runs at start-up, before the
/// card and the bus.
#[inline(never)]
pub fn init(flash: FlashDev, flash_bytes: u32) {
    let base = flash_bytes - 2 * SECTOR as u32;
    let mut store = Store {
        flash,
        base,
        current: None,
    };
    log_info!(
        "Flash {} KiB, board configuration at offset 0x{:x}",
        flash_bytes / 1024,
        base
    );
    let mut region = Region {
        flash: &mut store.flash,
        base,
        erase_us: 0,
        program_us: 0,
    };
    match board_flash::find(&mut region) {
        Found::Valid(copy) => {
            // SAFETY: start-up, no disk exists yet.
            let (text, _) = unsafe { buffers() };
            match board_flash::read_payload(&mut region, &copy, text) {
                Ok(t) => {
                    let n = t.len();
                    if copy.version > board_flash::VERSION {
                        log_info!(
                            "Board configuration format version {}, read as version {}",
                            copy.version,
                            board_flash::VERSION
                        );
                    }
                    let messages = crate::boot::on_idle_stack(Some("Board configuration"), || {
                        load_text(&mut text[..n])
                    });
                    set_load_state(LoadState::Loaded { messages });
                    store.current = Some(copy);
                    log_info!(
                        "Board configuration: {} keys, save {}",
                        board().count(),
                        copy.sequence
                    );
                    log_values(board());
                }
                Err(e) => log_warn!(
                    "Board configuration invalid (read error {:?}), using defaults",
                    e
                ),
            }
        }
        Found::Empty => {
            set_load_state(LoadState::Empty);
            log_info!("Board configuration empty, using defaults")
        }
        Found::Invalid(why) => {
            set_load_state(LoadState::Invalid(why));
            log_warn!("Board configuration invalid ({}), using defaults", why)
        }
    }
    SPORK_BCF_STATS[4].store(store.current.map_or(0, |c| c.sequence), Ordering::Relaxed);
    let p = &raw mut STORE;
    // SAFETY: start-up, the one writer.
    unsafe { *p = Some(store) };
}

/// Parses the stored text into the effective configuration, its messages
/// logged (BCF-12).
#[inline(never)]
fn load_text(text: &mut [u8]) -> u32 {
    let mut messages = 0;
    let doc = Document::parse(text, |e| {
        messages += 1;
        log_warn!("Board configuration: line {}", e)
    });
    let c = BoardConfig::from_toml(&doc, crate::HW, |d| {
        messages += u32::from(d.is_problem());
        log_warn!("Board configuration: {}", d)
    });
    *board_mut() = c;
    crate::clock::configure(board());
    messages
}

/// Logs each board value that differs from its default, secrets as
/// `[set]` (BCF-90).
pub fn log_values(c: &BoardConfig) {
    for k in Key::ALL {
        let Some(v) = c.get(k) else { continue };
        if board::default_value(k, crate::HW) == Some(v) {
            continue;
        }
        let d = k.def();
        if d.secret && matches!(v, Val::Str(s) if !s.is_empty()) {
            log_info!("-- {} = (set) (board)", d.name);
        } else {
            log_info!("-- {} = {} (board)", d.name, Toml(k, v));
        }
    }
}

/// Saves the pending change when it is due and the bus has been free
/// since `bus_idle_since` for 1 s, or 5 s after the change at the next
/// moment the bus is free (BCF-4, BCF-6, BCF-7). Called from the main
/// loop while the bus is free, or once [`save_overdue`]; `true` when it saved. With
/// `[board] export-on-change`, the saved configuration then waits for
/// [`export_if_due`].
#[inline(never)]
pub fn save_if_due(bus_idle_since: Instant) -> bool {
    if Instant::now() < save_deadline(bus_idle_since) || pending().is_none() {
        return false;
    }
    crate::boot::on_idle_stack(Some("Board configuration save"), || {
        if save_now() && board().export_on_change(crate::HW) {
            EXPORT_DUE.store(EXPORT_WRITE, Ordering::Relaxed);
        }
    });
    true
}

/// A save left the configuration to export (`[board] export-on-change`).
/// The next export step: none, writing the new file, renaming it.
static EXPORT_DUE: portable_atomic::AtomicU8 = portable_atomic::AtomicU8::new(0);
const EXPORT_WRITE: u8 = 1;
const EXPORT_RENAME: u8 = 2;

/// Writes the saved configuration to `spork-board.toml` on the card,
/// without secrets (BCF-61), when a save left it due: a step of the main
/// loop of its own, while the bus is free. `true` when it ran.
#[inline(never)]
pub fn export_if_due() -> bool {
    let step = match EXPORT_DUE.swap(0, Ordering::Relaxed) {
        EXPORT_WRITE => files::ExportStep::Write,
        EXPORT_RENAME => files::ExportStep::Rename,
        _ => return false,
    };
    crate::boot::on_idle_stack(Some("Board configuration export"), || {
        // PLT-161: writing and renaming are steps of their own; a save in
        // between starts the export again with writing.
        if embassy_futures::block_on(files::export_step(step)) == Ok(true) {
            let _ =
                EXPORT_DUE.compare_exchange(0, EXPORT_RENAME, Ordering::Relaxed, Ordering::Relaxed);
        }
    });
    true
}

/// Saves a pending change now, while the bus is free; `true` when one
/// was pending and saved. Runs on the idle stack.
pub fn save_now() -> bool {
    let Some(p) = pending().take() else {
        return false;
    };
    let ok = save(p.replace);
    cmd::saved(ok, saves());
    ok
}

/// A restart asked for on core 1 and done by core 0 (BCF-7a).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    Normal,
    /// Into the ROM's USB (UF2) bootloader.
    Bootloader,
    /// Through the installation of the checked firmware image (PLT-115).
    Install,
}

static RESTART: embassy_sync::signal::Signal<
    embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex,
    Restart,
> = embassy_sync::signal::Signal::new();

/// Asks core 0 to save a pending change and restart (BCF-7a).
pub fn request_restart(r: Restart) {
    RESTART.signal(r);
}

/// A restart asked for with [`request_restart`], if one waits; for a
/// loop that polls (initiator mode, INI-007).
pub fn restart_asked() -> Option<Restart> {
    RESTART.try_take()
}

/// A restart asked for with [`request_restart`].
pub async fn wait_restart() -> Restart {
    RESTART.wait().await
}

/// Saves a pending change, writes the log to the card and restarts
/// (BCF-7a). On core 0, between commands.
pub fn restart(r: Restart) -> ! {
    crate::boot::on_idle_stack(Some("Board configuration save"), || {
        save_now();
    });
    crate::textlog::flush();
    crate::wifi::leave_before_restart();
    if r == Restart::Install {
        // Returns only when the installation cannot start; the board then
        // restarts with the firmware it has.
        crate::update::install_now();
    }
    let watchdog = embassy_rp::pac::WATCHDOG;
    if r == Restart::Bootloader {
        // The console's fallback timer stops; the ROM takes over.
        watchdog.ctrl().modify(|w| w.set_enable(false));
        embassy_rp::rom_data::reset_to_usb_boot(0, 0);
    }
    // A watchdog reset restarts the whole chip, the watchdog's own timer
    // included, which a system reset leaves running. Everything resets
    // except the oscillators: ROSC and XOSC are bits 0 and 1 of the
    // RP2040's PSM, bits 2 and 3 of the RP2350's, whose processors are
    // bits 23 and 24. The RP2040's mask on the RP2350 reset the clocks
    // under running cores and left USB unanswered until a power cycle.
    #[cfg(feature = "rp2040")]
    const WDSEL: u32 = 0x0001_fffc;
    #[cfg(feature = "rp2350")]
    const WDSEL: u32 = 0x01ff_fff3;
    embassy_rp::pac::PSM
        .wdsel()
        .write_value(embassy_rp::pac::psm::regs::Wdsel(WDSEL));
    watchdog.ctrl().write(|w| w.set_trigger(true));
    loop {
        cortex_m::asm::nop();
    }
}

/// Writes the effective configuration as the next copy; `true` when it
/// was saved.
#[inline(never)]
fn save(replace: bool) -> bool {
    let Some(store) = store() else {
        return false;
    };
    // SAFETY: the bus is free and no disk runs a command.
    let (a, b) = unsafe { buffers() };
    let mut region = Region {
        flash: &mut store.flash,
        base: store.base,
        erase_us: 0,
        program_us: 0,
    };
    let len = match text_to_save(&mut region, store.current, replace, a, b) {
        Ok(n) => n,
        Err(why) => {
            SPORK_BCF_STATS[1].fetch_add(1, Ordering::Relaxed);
            log_warn!("Board configuration not saved: {}", why);
            return false;
        }
    };
    write_copy(&a[..len])
}

/// The text the next save writes, into `a` (`b` is scratch): the stored
/// text with the changes not yet saved (WEB-101). Runs on the idle stack
/// while the bus is free; `a` and `b` are outside [`buffers`].
pub fn working_text(a: &mut [u8], b: &mut [u8]) -> Result<usize, &'static str> {
    let store = store().ok_or("no board configuration store")?;
    let replace = pending().is_some_and(|p| p.replace);
    let mut region = Region {
        flash: &mut store.flash,
        base: store.base,
        erase_us: 0,
        program_us: 0,
    };
    text_to_save(&mut region, store.current, replace, a, b)
}

/// Writes `text` as the next copy now (WEB-130): the text of the web
/// interface's working copy, whose comments, unknown keys and order the
/// save keeps. The configuration in effect must already be the one the
/// text describes. With `[board] export-on-change` it goes to the card
/// too (BCF-61). Runs on the idle stack while the bus is free.
pub fn save_text(text: &[u8]) -> bool {
    pending().take();
    let saved = write_copy(text);
    if saved && board().export_on_change(crate::HW) {
        let _ = embassy_futures::block_on(files::export(false, true));
    }
    saved
}

/// Writes `text` into the sector the copy in use is not in (BCF-4).
fn write_copy(text: &[u8]) -> bool {
    let Some(store) = store() else {
        return false;
    };
    let mut region = Region {
        flash: &mut store.flash,
        base: store.base,
        erase_us: 0,
        program_us: 0,
    };
    let len = text.len();
    let result = board_flash::save(&mut region, store.current, text);
    let (erase_us, program_us) = (region.erase_us, region.program_us);
    SPORK_BCF_STATS[2].store(erase_us as u32, Ordering::Relaxed);
    SPORK_BCF_STATS[3].store(program_us as u32, Ordering::Relaxed);
    match result {
        Ok(copy) => {
            store.current = Some(copy);
            advance();
            SPORK_BCF_STATS[0].fetch_add(1, Ordering::Relaxed);
            SPORK_BCF_STATS[4].store(copy.sequence, Ordering::Relaxed);
            log_info!(
                "Board configuration saved: save {}, {} bytes, erase {} us, program {} us",
                copy.sequence,
                len,
                erase_us,
                program_us
            );
            true
        }
        Err(e) => {
            SPORK_BCF_STATS[1].fetch_add(1, Ordering::Relaxed);
            log_warn!(
                "Board configuration save failed: {} (erase {} us, program {} us); the previous copy stays in use",
                e,
                erase_us,
                program_us
            );
            false
        }
    }
}

/// The text of the next copy in `a`: the stored text with the keys that
/// changed set or removed (SCF-41), or with `replace` (or nothing
/// stored) the configuration written anew. `b` is scratch.
fn text_to_save(
    region: &mut Region<'_>,
    current: Option<Stored>,
    replace: bool,
    a: &mut [u8],
    b: &mut [u8],
) -> Result<usize, &'static str> {
    let desired = board();
    let Some(copy) = current.filter(|_| !replace) else {
        let mut w = SliceWriter { buf: a, len: 0 };
        board::write_compact(&mut w, desired)
            .map_err(|_| "the configuration is longer than 4064 bytes")?;
        return Ok(w.len);
    };
    let mut len = board_flash::read_payload(region, &copy, a)
        .map_err(|_| "reading the stored copy failed")?
        .len();
    b[..len].copy_from_slice(&a[..len]);
    let doc = Document::parse(&mut b[..len], |_| {});
    let stored = BoardConfig::from_toml(&doc, crate::HW, |_| {});
    for k in Key::ALL {
        let want = desired.get(k);
        if want == stored.get(k) {
            continue;
        }
        let d = k.def();
        len = match want {
            Some(v) => {
                let value = board::value_text::<96>(k, v);
                toml_edit::set(a, len, d.table, d.key, value.as_bytes())
                    .map_err(|_| "the configuration is longer than 4064 bytes")?
            }
            None => toml_edit::unset(a, len, d.table, d.key),
        };
    }
    Ok(len)
}
