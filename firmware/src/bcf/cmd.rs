//! The console's line commands for the board configuration (BCF-80 to
//! BCF-83, PLT-102), run by core 0 from the main loop while the bus is
//! free. Core 1 edits the line and sends it through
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
use crate::usb::console::{LINE_MAX, LINES, Line, REPLY};

/// A line command written over the debug probe (the symbol keeps its
/// name): word 0 is its length in bytes, set last; words 1 to 24 hold
/// the text after `:`. The firmware runs it like a console line and sets
/// word 0 back to zero.
#[unsafe(no_mangle)]
pub static SPORK_CONSOLE_IN: [AtomicU32; 25] = [const { AtomicU32::new(0) }; 25];

/// Runs the next line command, from the console or the debug probe:
/// `Some(true)` when the targets are to be set up again, `None` without
/// a line.
#[inline(never)]
pub fn serve_line() -> Option<bool> {
    let line = take_line()?;
    Some(run(line.as_bytes()))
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
    for i in 0..n.min(LINE_MAX).min(96) {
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
/// on while a terminal is attached; without one the answer is dropped
/// after 100 ms without progress.
struct Reply {
    gone: bool,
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
    on_idle_stack(Some("Console command"), || {
        embassy_futures::block_on(command(line))
    })
}

async fn command(line: &[u8]) -> bool {
    let mut out = Reply { gone: false };
    crate::textlog::log_info!("Console: :{}", spork_log::Text(line));
    let cmd = match board::parse_command(line) {
        Ok(c) => c,
        Err(e) => {
            let _ = write!(out, "{e}\r\n");
            return false;
        }
    };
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
                .map_err(|d| {
                    let _ = write!(out, "{d}\r\n");
                })
                .and_then(|v| {
                    board_mut().set(key, v).map_err(|_| {
                        let _ = write!(out, "{}: value too long\r\n", key.def().name);
                    })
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
        Command::WifiFromCard => {
            let stored = card().is_some_and(|c| board_mut().wifi_from_card(&c.wifi));
            if stored {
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

/// Answers a changed key with its new value and when it takes effect;
/// `true` when the targets are to be set up again.
fn answer_change(out: &mut Reply, key: Key) -> bool {
    let d = key.def();
    let _ = write!(out, "{} = ", d.name);
    match board().value(key, crate::HW) {
        Some(board::Val::Str(s)) if d.secret && !s.is_empty() => {
            let _ = out.write_str("[set]");
        }
        Some(v) => {
            let _ = write!(out, "{}", Toml(key, v));
        }
        None => {
            let _ = out.write_str("(not set)");
        }
    }
    if !board().is_set(key) {
        let _ = out.write_str(" (default)");
    }
    match apply_class(key) {
        Apply::Reload => {
            let _ = out.write_str("; applied, saved when the bus has been free for 1 s\r\n");
            true
        }
        Apply::Restart => {
            let _ = out.write_str(
                "; saved when the bus has been free for 1 s, takes effect after a restart (r, then y)\r\n",
            );
            false
        }
    }
}
