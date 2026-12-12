//! The console's line commands for the board configuration (BCF-80 to
//! BCF-83, PLT-102), run by core 0 from the main loop. A line waits for
//! a free bus at most [`BUS_WAIT`], so every command answers within a
//! second also while SEL or RST stay asserted (a board without a SCSI bus,
//! or a bus without terminator power). Core 1 edits the line and sends it through
//! `usb::console::LINES`; the answer goes back through
//! `usb::console::REPLY`. A line can also come over the debug probe
//! ([`SPORK_CONSOLE_IN`]), for the hardware-in-the-loop rig, which does
//! not connect the USB port.

use core::fmt::{self, Write as _};
use core::sync::atomic::Ordering;

use embassy_time::{Duration, Instant};
use portable_atomic::AtomicU32;
use spork_config::board::{Command, Key, Toml};

use super::{board, board_mut, card, changed, files, saves};
use crate::boot::on_idle_stack;
use crate::usb::console::{LINE_MAX, LINES, Line, REPLY, TERMINAL};

/// A line command written over the debug probe (the symbol keeps its
/// name): word 0 is its length in bytes, set last; words 1 to 24 hold
/// the text after `:`. The firmware runs it like a console line and sets
/// word 0 back to zero.
#[unsafe(no_mangle)]
pub static SPORK_CONSOLE_IN: [AtomicU32; 25] = [const { AtomicU32::new(0) }; 25];

/// Longest a line command waits for a free bus.
const BUS_WAIT: Duration = Duration::from_millis(200);

/// The line taken from the console or the probe, with the time core 0
/// first saw it.
static mut HELD: Option<(Line, Instant)> = None;

fn held() -> &'static mut Option<(Line, Instant)> {
    let p = &raw mut HELD;
    // SAFETY: the main task alone uses it, and keeps no reference across
    // a call that takes another.
    unsafe { &mut *p }
}

/// Runs the next line command, from the console or the debug probe,
/// when the bus is free or the line has waited [`BUS_WAIT`]: `Some(true)`
/// when the targets are to be set up again, `None` without a line to run
/// now. Records the time from the line's arrival to its answer in
/// `SPORK_BCF_STATS[5]`.
#[inline(never)]
pub fn serve_line(bus_wanted: bool) -> Option<bool> {
    if held().is_none() {
        *held() = take_line().map(|l| (l, Instant::now()));
    }
    let since = held().as_ref()?.1;
    if bus_wanted && since.elapsed() < BUS_WAIT {
        return None;
    }
    let (line, since) = held().take()?;
    let reload = run(line.as_bytes());
    super::SPORK_BCF_STATS[5].store(since.elapsed().as_micros() as u32, Ordering::Relaxed);
    Some(reload)
}

/// When a held line runs regardless of the bus; `Instant::MAX` without
/// one.
pub fn line_deadline() -> Instant {
    held().as_ref().map_or(Instant::MAX, |h| h.1 + BUS_WAIT)
}

/// The next line command, from the console or the debug probe.
fn take_line() -> Option<Line> {
    if let Ok(line) = LINES.try_receive() {
        return Some(line);
    }
    let n = SPORK_CONSOLE_IN[0].load(Ordering::Acquire) as usize;
    if n == 0 {
        return None;
    }
    let mut line = Line::new();
    for i in 0..n.min(LINE_MAX) {
        let w = SPORK_CONSOLE_IN[1 + i / 4].load(Ordering::Relaxed);
        let b = (w >> (8 * (i % 4))) as u8;
        let _ = line.push(char::from(b));
    }
    SPORK_CONSOLE_IN[0].store(0, Ordering::Release);
    Some(line)
}

/// Resolves when a line arrives from the console.
pub async fn wait_line() {
    LINES.ready_to_receive().await
}

/// Writes the answer of a line command to the console. Core 1 passes it
/// on while a terminal is attached; without one the answer is dropped at
/// once, and a terminal that stops reading loses it after 100 ms without
/// progress.
struct Reply {
    gone: bool,
}

impl Reply {
    fn new() -> Self {
        Self {
            gone: !TERMINAL.load(Ordering::Relaxed),
        }
    }
}

impl fmt::Write for Reply {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut data = s.as_bytes();
        let mut since = Instant::now();
        while !data.is_empty() && !self.gone {
            match REPLY.try_write(data) {
                Ok(n) => {
                    data = &data[n..];
                    since = Instant::now();
                }
                Err(_) if since.elapsed() > Duration::from_millis(100) => self.gone = true,
                Err(_) => {}
            }
        }
        Ok(())
    }
}

/// Writes a line to the console from work that runs after its command
/// answered: the renames of a conversion (SCF-90).
pub(crate) fn say(args: fmt::Arguments<'_>) {
    let _ = Reply::new().write_fmt(args);
}

/// How a changed key takes effect (WEB-131).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Apply {
    /// The targets are set up again now.
    Reload,
    /// After a restart.
    Restart,
}

pub(crate) fn apply_class(k: Key) -> Apply {
    match (k.def().table, k) {
        ("ramdisk" | "passthrough", _) => Apply::Reload,
        (
            "system",
            Key::InvertStatusLed
            | Key::DisableStatusLed
            | Key::ScaModelLedEnable
            | Key::Debug
            | Key::DisableI2c,
        ) => Apply::Reload,
        _ => Apply::Restart,
    }
}

/// Runs one line command (the text after `:`) on the idle stack; `true`
/// when a changed RAM disk, passthrough or other key read when the
/// targets are set up is to apply at once, by reloading them (BCF-81).
fn run(line: &[u8]) -> bool {
    // A conversion's plan switches to the idle region as its stack
    // itself (SCF-90).
    if line.trim_ascii().starts_with(b"convert") {
        return convert_line(line);
    }
    other_command(line)
}

/// Any command but `:convert`, in a frame of its own: the future of every
/// console command is several KiB, which would otherwise sit in the frame
/// of the conversion's path as well (on the RP2040 `on_idle_stack` runs
/// it on the main stack).
#[inline(never)]
fn other_command(line: &[u8]) -> bool {
    on_idle_stack(Some("Console command"), || {
        embassy_futures::block_on(command(line))
    })
}

/// `:convert` on the main stack, in a frame of its own: the main stack
/// holds the conversion's frames and no other command's.
#[inline(never)]
fn convert_line(line: &[u8]) -> bool {
    match board::parse_command(line) {
        Ok(Command::Convert { target, confirmed }) => {
            crate::textlog::log_info!("Console: :{}", spork_log::Text(line));
            convert(&mut Reply::new(), target, confirmed);
            false
        }
        _ => other_command(line),
    }
}

async fn command(line: &[u8]) -> bool {
    let mut out = Reply::new();
    let cmd = match board::parse_command(line) {
        Ok(c) => c,
        Err(e) => {
            crate::textlog::log_info!("Console: :{}", spork_log::Text(line));
            let _ = write!(out, "{e}\r\n");
            return false;
        }
    };
    // The log never holds a secret value (BCF-62).
    match cmd {
        Command::Set { key, .. } if key.def().secret => {
            crate::textlog::log_info!("Console: :set {} ****", key.def().name)
        }
        _ => crate::textlog::log_info!("Console: :{}", spork_log::Text(line)),
    }
    let mut reload = false;
    match cmd {
        Command::Help => {
            let _ = out.write_str(board::HELP);
        }
        Command::Board => {
            let c = card();
            let _ = board::write_effective(
                &mut out,
                board(),
                crate::HW,
                c.map(|c| (c.file, &c.lines)),
                c.map(|c| &c.wifi),
            );
            let _ = write!(out, "# save {}\r\n", saves());
        }
        Command::Set { key, value } => {
            let mut scratch = [0u8; LINE_MAX + 8];
            let r = board::check_text(key, value, &mut scratch, crate::HW)
                .map_err(|diagnostic| {
                    let e = board::SetError {
                        key,
                        // A secret value is not repeated (BCF-62).
                        value: if key.def().secret { b"****" } else { value },
                        diagnostic,
                        hw: crate::HW,
                    };
                    let _ = write!(out, "{e}\r\n");
                })
                .and_then(|v| {
                    let mut new = board().clone();
                    new.set(key, v).map_err(|_| {
                        let _ = write!(out, "{}: value too long\r\n", key.def().name);
                    })?;
                    if let Some(k) = super::shared_buffer_conflict(&new) {
                        let _ = write!(out, "{}\r\n", super::shared_buffer_message(k));
                        return Err(());
                    }
                    *board_mut() = new;
                    Ok(())
                });
            if r.is_ok() {
                changed(false);
                reload = answer_change(&mut out, key);
            }
        }
        Command::Unset(key) => {
            board_mut().unset(key);
            changed(false);
            reload = answer_change(&mut out, key);
        }
        Command::Export { secrets } => match files::export(secrets, false).await {
            Ok(()) => {
                let _ = out.write_str("spork-board.toml written\r\n");
            }
            Err(e) => {
                let _ = write!(out, "not exported: {e}\r\n");
            }
        },
        Command::Import => match files::import(true).await {
            Ok(true) => {
                let _ = write!(
                    out,
                    "imported, {} keys set; saved when the bus has been free for 1 s\r\n",
                    board().count()
                );
                reload = true;
            }
            Ok(false) => {
                let _ =
                    out.write_str("no spork-board-import.toml or spork-board.toml on the card\r\n");
            }
            Err(e) => {
                let _ = write!(out, "not imported: {e}\r\n");
            }
        },
        Command::ResetBoard => {
            let _ = out.write_str("resetting the board configuration and restarting\r\n");
            files::reset("console").await;
        }
        Command::Mode => {
            let _ = write!(
                out,
                "card mode: {}; configuration: {}\r\n",
                crate::convert::mode().toml_name(),
                match crate::convert::source() {
                    crate::convert::Source::Toml => "spork.toml",
                    crate::convert::Source::Ini => "bluescsi.ini, converted in RAM",
                    crate::convert::Source::Defaults => "built-in defaults",
                }
            );
            if crate::convert::journal_stuck() {
                let _ = out.write_str(
                    "a conversion journal stays on the card; :convert completes it first\r\n",
                );
            }
        }
        Command::Convert { target, confirmed } => convert(&mut out, target, confirmed),
        Command::ConvertIni => match files::volume().await {
            _ if super::raw_active() => {
                let _ = out
                    .write_str("a RAW mapping of the card is active, the card is not written\r\n");
            }
            None => {
                let _ = out.write_str("no SD card with a file system\r\n");
            }
            Some((vol, mut dev)) => match crate::web::form::write_converted(&vol, &mut dev).await {
                Ok((len, _)) => {
                    // One piece, so no log line lands inside the answer.
                    let mut s = heapless::String::<64>::new();
                    let _ = write!(s, "spork.toml written from bluescsi.ini, {len} bytes\r\n");
                    let _ = out.write_str(&s);
                    crate::textlog::log_info!("Console: bluescsi.ini converted to spork.toml");
                }
                Err(e) => {
                    let _ = write!(out, "not converted: {e}\r\n");
                }
            },
        },
        Command::Rom { path, confirmed } => rom(&mut out, path, confirmed).await,
        Command::WifiFromCard => {
            let mut new = board().clone();
            let stored = card().is_some_and(|c| new.wifi_from_card(&c.wifi));
            let conflict = super::shared_buffer_conflict(&new);
            if let Some(k) = conflict.filter(|_| stored) {
                let _ = write!(out, "{}\r\n", super::shared_buffer_message(k));
            } else if stored {
                *board_mut() = new;
                changed(false);
                let _ = out.write_str(
                    "WiFi settings of the card stored on the board; they take effect after a restart (r, then y)\r\n",
                );
            } else {
                let _ = out.write_str("the card configuration has no WiFi network\r\n");
            }
        }
    }
    reload
}

/// `:convert`: the plan, and with `confirmed` the run (SCF-90).
fn convert(out: &mut Reply, target: spork_config::settings::CardMode, confirmed: bool) {
    let Some(shared) = super::card_handle() else {
        let _ = out.write_str("no SD card\r\n");
        return;
    };
    if crate::convert::journal_stuck() {
        // On the idle region's stack, as from the web page (PLT-154).
        let r = crate::boot::on_idle_stack(None, || crate::convert::try_again(shared));
        let _ = match r {
            Ok(true) => out.write_str("conversion journal completed\r\n"),
            Ok(false) => out.write_str("the conversion journal still fails, see the log\r\n"),
            Err(e) => write!(out, "{e}\r\n"),
        };
        return;
    }
    let req = crate::convert::Request {
        target,
        keep_protocol: false,
        keep_names: &[],
    };
    if confirmed {
        match crate::convert::start(shared, &req, None, true) {
            Ok(_) => {
                let _ = out.write_str("converting...\r\n");
            }
            Err(e) => {
                let _ = write!(out, "not converted: {e}\r\n");
            }
        }
        return;
    }
    let shown = crate::convert::plan(shared, &req, |plan, _| {
        let _ = spork_config::mode_convert::write_plan(&mut *out, plan);
        plan.blocked()
    });
    let _ = match shown {
        Ok(true) => out.write_str("conflicts block the conversion; any key continues\r\n"),
        Ok(false) => out.write_str("press y to convert, any other key cancels\r\n"),
        Err(e) => write!(out, "{e}\r\n"),
    };
}

/// `:rom <path>`: the file, its size and the ROM drive's content and
/// capacity; with `confirmed` the programming starts (SCF-90, PLT-122).
async fn rom(out: &mut Reply, path: &[u8], confirmed: bool) {
    let Some(shared) = super::card_handle() else {
        let _ = out.write_str("no SD card\r\n");
        return;
    };
    let mut p: heapless::Vec<u8, { spork_config::discovery::PATH_MAX }> = heapless::Vec::new();
    if path.first() != Some(&b'/') {
        let _ = p.push(b'/');
    }
    let _ = p.extend_from_slice(path);
    let mut dev = crate::storage::SdHandle(shared);
    let Ok(vol) = spork_fs::Volume::mount(&mut dev).await else {
        let _ = out.write_str("the SD card has no file system\r\n");
        return;
    };
    if !confirmed {
        let size = match vol.lookup(&mut dev, &p).await {
            Ok(Some(e)) if !e.attributes.is_dir() => e.size,
            _ => {
                let _ = write!(
                    out,
                    "{}: no such file on the SD card\r\n",
                    spork_log::Text(&p)
                );
                return;
            }
        };
        let _ = write!(out, "{}: {} bytes; ROM drive: ", spork_log::Text(&p), size);
        let _ = crate::romdrive::describe(out);
        let _ = out.write_str("\r\npress y to program, any other key cancels\r\n");
        return;
    }
    let rename = !crate::convert::mode().is_native();
    match crate::romdrive::start(vol, dev, &p, crate::romdrive::header_for, rename).await {
        Ok(h) => {
            let _ = write!(
                out,
                "programming {} into the ROM drive: {}; the log shows the progress\r\n",
                spork_log::Text(&p),
                h
            );
            ROM_ANSWER.store(true, Ordering::Relaxed);
        }
        Err(e) => {
            let _ = write!(out, "not programmed: {e}\r\n");
        }
    }
}

/// A console `:rom` waits for the end of its programming.
static ROM_ANSWER: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

/// After a programming ended: answers the console `:rom` that started
/// it with the ROM drive's content (SCF-90).
pub fn rom_ended() {
    if !ROM_ANSWER.swap(false, Ordering::Relaxed) {
        return;
    }
    let mut out = Reply::new();
    let _ = out.write_str("ROM drive programming ended; ROM drive: ");
    let _ = crate::romdrive::describe(&mut out);
    let _ = out.write_str("\r\n");
}

/// A console change waits for its save, which answers "saved".
static SAVE_ANSWER: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

/// Answers a changed key: its new value (secrets only as set or not
/// set), where it comes from now, and when it takes effect; the save
/// follows with "saved" ([`saved`]). `true` when the targets are to be
/// set up again.
fn answer_change(out: &mut Reply, key: Key) -> bool {
    let d = key.def();
    let set = board().is_set(key);
    let _ = out.write_str(d.name);
    match board().value(key, crate::HW) {
        Some(board::Val::Str(s)) if d.secret => {
            let _ = out.write_str(if s.is_empty() { ": not set" } else { ": set" });
        }
        Some(v) => {
            let _ = write!(out, " = {}", Toml(key, v));
        }
        None => {
            let _ = out.write_str(": not set");
        }
    }
    let _ = out.write_str(if set {
        " (board)"
    } else {
        " (back to its default)"
    });
    let reload = apply_class(key) == Apply::Reload;
    let _ = out.write_str(if reload {
        "; applied now; saving...\r\n"
    } else {
        "; takes effect after a restart (r, then y); saving...\r\n"
    });
    SAVE_ANSWER.store(true, Ordering::Relaxed);
    reload
}

/// After a save: answers the console change waiting for it.
pub fn saved(ok: bool, save: u32) {
    if !SAVE_ANSWER.swap(false, Ordering::Relaxed) {
        return;
    }
    let mut out = Reply::new();
    let _ = if ok {
        write!(out, "board configuration saved (save {save})\r\n")
    } else {
        out.write_str("board configuration NOT saved, see the log\r\n")
    };
}
