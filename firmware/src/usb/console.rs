//! The USB serial console (CDC ACM, PLT-075, PLT-102).
//!
//! While a terminal holds DTR, the console prints the text log from the
//! oldest line the ring buffer holds, then every new line, and the USB and
//! network events of `say!`. Single keys act as PLT-102 describes; a board
//! adds its own keys through [`Keys`]. `:` starts a line command for the
//! board configuration (BCF-80 to BCF-83): the line is edited here and
//! run by core 0 ([`LINES`]), which answers through [`REPLY`].
//!
//! Event lines wait in a pipe for the console task. While no terminal is
//! attached they wait until the pipe is full; later ones are dropped, so
//! the first events after power-up are kept. The text log is read from the
//! ring buffer itself (`textlog::console_read`); a console that falls
//! behind the ring skips ahead to a line start (PLT-075).

use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, Ordering};

use embassy_futures::select::{Either, Either3, select, select3};
use embassy_rp::Peri;
use embassy_rp::peripherals::WATCHDOG;
use embassy_rp::watchdog::Watchdog;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::pipe::Pipe;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use embassy_usb::class::cdc_acm::CdcAcmClass;
use embassy_usb::driver::EndpointError;
use heapless::String;

use super::{UsbDriver, now_ms};
use crate::textlog;

static PIPE: Pipe<CriticalSectionRawMutex, 768> = Pipe::new();

/// Longest line command, `:` not counted.
pub const LINE_MAX: usize = 96;
pub type Line = String<LINE_MAX>;

/// Line commands for core 0.
pub static LINES: Channel<CriticalSectionRawMutex, Line, 1> = Channel::new();

/// Core 0's answers to line commands.
pub static REPLY: Pipe<CriticalSectionRawMutex, 256> = Pipe::new();

/// A terminal holds DTR and reads [`REPLY`]; while none does, core 0
/// drops its answers at once.
pub static TERMINAL: AtomicBool = AtomicBool::new(false);

/// Writes one event line to the console and to defmt.
pub fn log_line(args: core::fmt::Arguments) {
    let mut line = String::<160>::new();
    let ms = now_ms();
    let _ = write!(line, "[{:>6}.{:03}] ", ms / 1000, ms % 1000);
    let _ = line.write_fmt(args);
    defmt::info!("{=str}", line.as_str());
    let _ = line.push_str("\r\n");
    if PIPE.free_capacity() >= line.len() {
        let _ = PIPE.try_write(line.as_bytes());
    }
}

/// An event line for the USB console and defmt.
#[macro_export]
macro_rules! say {
    ($($arg:tt)*) => {
        $crate::usb::console::log_line(format_args!($($arg)*))
    };
}

/// An event line for the USB console and defmt while debug logging is
/// on (PLT-074), for events that come with every request.
#[macro_export]
macro_rules! say_debug {
    ($($arg:tt)*) => {
        if spork_log::debug_on() {
            $crate::usb::console::log_line(format_args!($($arg)*))
        }
    };
}

pub type Acm = CdcAcmClass<'static, UsbDriver>;

/// Keys a board adds to those of PLT-102.
pub trait Keys {
    type Text: AsRef<[u8]>;
    /// Lines of the help text (`h`) for the added keys, CRLF-terminated.
    const HELP: &'static str;
    /// The answer to key `c` (lower case), `None` for a key not added.
    fn key(&self, c: u8) -> Option<Self::Text>;
    /// Printed when a terminal attaches.
    fn greeting(&self) -> Option<Self::Text>;
}

const HELP: &str = "\r\nkeys:\r\n\
    \x20 h  this list\r\n\
    \x20 d  debug logging on/off\r\n\
    \x20 r  reboot (y confirms)\r\n\
    \x20 m  reboot into USB mass storage (y confirms)\r\n\
    \x20 b  reboot into the UF2 bootloader (y confirms)\r\n\
    \x20 c  write spork.toml converted from bluescsi.ini\r\n\
    \x20 :  line command for the board configuration (:help lists them)\r\n";

async fn write_all(acm: &mut Acm, mut data: &[u8]) -> Result<(), EndpointError> {
    let max = acm.max_packet_size() as usize;
    while !data.is_empty() {
        let n = data.len().min(max);
        write_packet(acm, &data[..n]).await?;
        if n == max && data.len() == max {
            write_packet(acm, &[]).await?;
        }
        data = &data[n..];
    }
    Ok(())
}

/// How long the host may leave console output untaken before the session
/// ends (PLT-102a).
const WRITE_STALL: Duration = Duration::from_millis(1000);

/// One packet out; a host that takes nothing for `WRITE_STALL` ends the
/// session as a disabled endpoint does.
async fn write_packet(acm: &mut Acm, data: &[u8]) -> Result<(), EndpointError> {
    with_timeout(WRITE_STALL, acm.write_packet(data))
        .await
        .unwrap_or(Err(EndpointError::Disabled))
}

/// A reboot armed by its key, done when `y` confirms (PLT-102).
#[derive(Clone, PartialEq, Eq)]
enum Reboot {
    Normal,
    Bootloader,
    /// Card-reader mode after the restart (PLT-102, PLT-103).
    MassStorage,
    /// `:reset-board` (BCF-70), run by core 0.
    ResetBoard,
    /// A line command that `y` confirms: `:convert` and `:rom` (SCF-90);
    /// the line core 0 then runs.
    Confirm(Line),
}

struct Session {
    armed: Option<Reboot>,
    watchdog: Watchdog,
    /// The line command being typed.
    line: Option<Line>,
    /// When the log output held back for the line was last shown.
    held_since: Instant,
}

/// Log output waits while a line command is typed, at most this long;
/// then it is shown and the line drawn again below it.
const HOLD_MAX: Duration = Duration::from_secs(10);

/// Where the value of a `set <key> <value>` line for a secret key
/// starts; its characters are echoed as `*` (BCF-80, BCF-62).
fn secret_from(line: &str) -> Option<usize> {
    let rest = line.strip_prefix("set ")?;
    let key_start = line.len() - rest.trim_start().len();
    let rest = &line[key_start..];
    let key_end = key_start + rest.find(' ')?;
    let key = spork_config::board::Key::named(&line.as_bytes()[key_start..key_end])?;
    key.def().secret.then_some(key_end + 1)
}

impl Session {
    /// Acts on the received bytes (PLT-102): case-insensitive, LF ignored.
    async fn input<K: Keys>(
        &mut self,
        acm: &mut Acm,
        keys: &K,
        bytes: &[u8],
    ) -> Result<(), EndpointError> {
        for &c in bytes {
            if self.line.is_some() {
                self.line_input(acm, c).await?;
                continue;
            }
            let c = c.to_ascii_lowercase();
            match c {
                b'\n' => {}
                b'h' => {
                    write_all(acm, HELP.as_bytes()).await?;
                    write_all(acm, K::HELP.as_bytes()).await?;
                }
                b'd' => {
                    let on = spork_log::toggle_debug();
                    crate::say!("Debug logging {}", if on { "on" } else { "off" });
                }
                b'r' => {
                    self.armed = Some(Reboot::Normal);
                    crate::say!("Press y to reboot");
                }
                b'b' => {
                    self.armed = Some(Reboot::Bootloader);
                    crate::say!("Press y to reboot into the UF2 bootloader");
                }
                b'm' => {
                    self.armed = Some(Reboot::MassStorage);
                    crate::say!("Press y to reboot into USB mass storage");
                }
                b'c' => {
                    self.armed = None;
                    let mut line = Line::new();
                    let _ = line.push_str("convert-ini");
                    if LINES.try_send(line).is_err() {
                        crate::say!("The previous line command is still running");
                    }
                }
                b'y' if self.armed.is_some() => {
                    self.reboot(acm).await;
                }
                b':' => {
                    self.armed = None;
                    self.line = Some(Line::new());
                    self.held_since = Instant::now();
                    write_all(acm, b":").await?;
                }
                _ => match keys.key(c) {
                    Some(text) => write_all(acm, text.as_ref()).await?,
                    None => match self.armed.take() {
                        Some(Reboot::Confirm(_)) => crate::say!("Cancelled"),
                        Some(_) => crate::say!("Cleared reboot setting"),
                        None => {}
                    },
                },
            }
        }
        Ok(())
    }

    /// Draws `:` and the line typed so far, secret values as `*`.
    async fn redraw(&self, acm: &mut Acm) -> Result<(), EndpointError> {
        let Some(line) = self.line.as_ref() else {
            return Ok(());
        };
        let mut shown = Line::new();
        let from = secret_from(line).unwrap_or(usize::MAX);
        for (i, ch) in line.chars().enumerate() {
            let _ = shown.push(if i >= from { '*' } else { ch });
        }
        write_all(acm, b":").await?;
        write_all(acm, shown.as_bytes()).await
    }

    /// A byte of a line command: Enter sends it, Backspace and Delete
    /// edit it, Esc cancels it (BCF-80).
    async fn line_input(&mut self, acm: &mut Acm, c: u8) -> Result<(), EndpointError> {
        let Some(line) = self.line.as_mut() else {
            return Ok(());
        };
        match c {
            b'\r' | b'\n' => {
                let line = self.line.take().unwrap_or_default();
                write_all(acm, b"\r\n").await?;
                if line.trim() == "reset-board" {
                    self.armed = Some(Reboot::ResetBoard);
                    crate::say!(
                        "Press y to reset the board configuration to factory defaults and restart"
                    );
                } else if !line.trim().is_empty() {
                    let word = line.trim().split(' ').next().unwrap_or("");
                    // `:convert` restarts the board, so its `y` is typed
                    // as `:convert <mode> y` after the plan (SCF-90).
                    let confirm = (word == "rom").then(|| {
                        let mut c = Line::new();
                        let _ = c.push_str(line.trim());
                        let _ = c.push_str(" y");
                        c
                    });
                    if LINES.try_send(line).is_err() {
                        crate::say!("The previous line command is still running");
                    } else if let Some(c) = confirm {
                        self.armed = Some(Reboot::Confirm(c));
                    }
                }
            }
            0x08 | 0x7F => {
                if line.pop().is_some() {
                    write_all(acm, b"\x08 \x08").await?;
                }
            }
            0x1B => {
                self.line = None;
                write_all(acm, b" (cancelled)\r\n").await?;
            }
            0x20..=0x7E if line.push(char::from(c)).is_ok() => {
                let secret = secret_from(line).is_some_and(|from| line.len() > from);
                write_all(
                    acm,
                    if secret {
                        b"*"
                    } else {
                        core::slice::from_ref(&c)
                    },
                )
                .await?;
            }
            _ => {}
        }
        Ok(())
    }

    async fn reboot(&mut self, acm: &mut Acm) {
        match self.armed.take() {
            Some(Reboot::Normal) => {
                // Core 0 saves a pending change and restarts (BCF-7a); the
                // watchdog resets the chip after 5 s, whatever runs then.
                let _ = write_all(acm, b"Rebooting\r\n").await;
                self.watchdog.pause_on_debug(false);
                self.watchdog.start(Duration::from_secs(5));
                Timer::after_millis(100).await;
                crate::bcf::request_restart(crate::bcf::Restart::Normal);
            }
            Some(Reboot::MassStorage) => {
                // PLT-102: the magic, 200 ms of USB, then the restart,
                // which keeps the scratch register.
                let _ = write_all(acm, b"Rebooting into USB mass storage\r\n").await;
                crate::cardreader::request();
                Timer::after_millis(200).await;
                self.watchdog.pause_on_debug(false);
                self.watchdog.start(Duration::from_secs(5));
                crate::bcf::request_restart(crate::bcf::Restart::Normal);
            }
            Some(Reboot::Bootloader) => {
                let _ = write_all(acm, b"Rebooting into the UF2 bootloader\r\n").await;
                // The packet leaves first; core 0 saves a pending change
                // and enters the bootloader (BCF-7a), else this core does
                // after 5 s.
                Timer::after_millis(100).await;
                crate::bcf::request_restart(crate::bcf::Restart::Bootloader);
                Timer::after_secs(5).await;
                embassy_rp::rom_data::reset_to_usb_boot(0, 0);
            }
            Some(Reboot::Confirm(line)) => {
                if LINES.try_send(line).is_err() {
                    crate::say!("The previous line command is still running");
                }
            }
            Some(Reboot::ResetBoard) => {
                let mut line = Line::new();
                let _ = line.push_str("reset-board");
                if LINES.try_send(line).is_err() {
                    crate::say!("The previous line command is still running");
                }
            }
            None => {}
        }
    }
}

/// Serves the console on `acm` for as long as the device runs.
pub async fn run<K: Keys>(mut acm: Acm, keys: K, watchdog: Peri<'static, WATCHDOG>) -> ! {
    let mut session = Session {
        armed: None,
        watchdog: Watchdog::new(watchdog),
        line: None,
        held_since: Instant::now(),
    };
    loop {
        acm.wait_connection().await;
        while !acm.dtr() {
            Timer::after_millis(50).await;
        }
        REPLY.clear();
        TERMINAL.store(true, Ordering::Relaxed);
        let ended = serve(&mut acm, &keys, &mut session).await;
        TERMINAL.store(false, Ordering::Relaxed);
        // A host that stopped reading with DTR still set: the next session
        // starts on DTR set again or on input (PLT-102a).
        if ended.is_err() {
            let mut inp = [0u8; 64];
            while acm.dtr() {
                if let Either::First(Ok(_)) =
                    select(acm.read_packet(&mut inp), Timer::after_millis(50)).await
                {
                    break;
                }
            }
        }
    }
}

/// One terminal session: from DTR set until it drops or the host stops
/// reading.
async fn serve<K: Keys>(
    acm: &mut Acm,
    keys: &K,
    session: &mut Session,
) -> Result<(), EndpointError> {
    if let Some(text) = keys.greeting() {
        write_all(acm, text.as_ref()).await?;
    }
    write_all(acm, b"keys: h = help\r\n").await?;
    let mut pos = 0u64;
    let mut out = [0u8; 64];
    let mut reply = [0u8; 64];
    let mut inp = [0u8; 64];
    while acm.dtr() {
        // While a line command is typed, the log waits, so it does not
        // break into the line; after HOLD_MAX it is shown and the line
        // drawn again.
        let typing = session.line.is_some();
        if typing && session.held_since.elapsed() >= HOLD_MAX {
            write_all(acm, b"\r\n").await?;
            loop {
                let (at, n) = textlog::console_read(pos, &mut out);
                pos = at + n as u64;
                if n == 0 {
                    break;
                }
                write_all(acm, &out[..n]).await?;
            }
            while let Ok(n) = PIPE.try_read(&mut out) {
                write_all(acm, &out[..n]).await?;
            }
            session.redraw(acm).await?;
            session.held_since = Instant::now();
        }
        if !typing {
            let (at, n) = textlog::console_read(pos, &mut out);
            if n > 0 {
                pos = at + n as u64;
                write_all(acm, &out[..n]).await?;
                continue;
            }
            pos = at;
        }
        let events = async {
            if typing {
                core::future::pending::<usize>().await
            } else {
                PIPE.read(&mut out).await
            }
        };
        match select3(
            events,
            REPLY.read(&mut reply),
            select(acm.read_packet(&mut inp), Timer::after_millis(20)),
        )
        .await
        {
            Either3::First(n) => write_all(acm, &out[..n]).await?,
            Either3::Second(n) => write_all(acm, &reply[..n]).await?,
            Either3::Third(Either::First(n)) => session.input(acm, keys, &inp[..n?]).await?,
            Either3::Third(Either::Second(())) => {}
        }
    }
    Ok(())
}
