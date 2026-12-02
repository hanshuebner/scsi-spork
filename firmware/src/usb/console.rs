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

use embassy_futures::select::{Either, Either3, select, select3};
use embassy_rp::Peri;
use embassy_rp::peripherals::WATCHDOG;
use embassy_rp::watchdog::Watchdog;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::pipe::Pipe;
use embassy_time::{Duration, Timer};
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

/// No keys beyond those of PLT-102.
#[cfg(feature = "rp2040")]
pub struct NoKeys;

#[cfg(feature = "rp2040")]
impl Keys for NoKeys {
    type Text = &'static [u8];
    const HELP: &'static str = "";
    fn key(&self, _: u8) -> Option<&'static [u8]> {
        None
    }
    fn greeting(&self) -> Option<&'static [u8]> {
        None
    }
}

const HELP: &str = "\r\nkeys:\r\n\
    \x20 h  this list\r\n\
    \x20 d  debug logging on/off\r\n\
    \x20 r  reboot (y confirms)\r\n\
    \x20 m  reboot into USB mass storage (y confirms)\r\n\
    \x20 b  reboot into the UF2 bootloader (y confirms)\r\n\
    \x20 :  line command for the board configuration (:help lists them)\r\n";

async fn write_all(acm: &mut Acm, mut data: &[u8]) -> Result<(), EndpointError> {
    let max = acm.max_packet_size() as usize;
    while !data.is_empty() {
        let n = data.len().min(max);
        acm.write_packet(&data[..n]).await?;
        if n == max && data.len() == max {
            acm.write_packet(&[]).await?;
        }
        data = &data[n..];
    }
    Ok(())
}

/// A reboot armed by its key, done when `y` confirms (PLT-102).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reboot {
    Normal,
    Bootloader,
    /// `:reset-board` (BCF-70), run by core 0.
    ResetBoard,
}

struct Session {
    armed: Option<Reboot>,
    watchdog: Watchdog,
    /// The line command being typed.
    line: Option<Line>,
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
                    self.armed = None;
                    crate::say!("USB mass storage mode is not available in this firmware");
                }
                b'y' if self.armed.is_some() => {
                    self.reboot(acm).await;
                }
                b':' => {
                    self.armed = None;
                    self.line = Some(Line::new());
                    write_all(acm, b":").await?;
                }
                _ => match keys.key(c) {
                    Some(text) => write_all(acm, text.as_ref()).await?,
                    None => {
                        if self.armed.take().is_some() {
                            crate::say!("Cleared reboot setting");
                        }
                    }
                },
            }
        }
        Ok(())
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
                } else if !line.trim().is_empty() && LINES.try_send(line).is_err() {
                    crate::say!("The previous line command is still running");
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
                write_all(acm, &[c]).await?;
            }
            _ => {}
        }
        Ok(())
    }

    async fn reboot(&mut self, acm: &mut Acm) {
        match self.armed.take() {
            Some(Reboot::Normal) => {
                // The watchdog resets the chip after 2 s, whatever runs then.
                let _ = write_all(acm, b"Rebooting in 2 s\r\n").await;
                self.watchdog.pause_on_debug(false);
                self.watchdog.start(Duration::from_secs(2));
            }
            Some(Reboot::Bootloader) => {
                let _ = write_all(acm, b"Rebooting into the UF2 bootloader\r\n").await;
                // The packet leaves while the timer counts, without interrupts.
                embassy_time::block_for(Duration::from_millis(100));
                embassy_rp::rom_data::reset_to_usb_boot(0, 0);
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
    };
    loop {
        acm.wait_connection().await;
        while !acm.dtr() {
            Timer::after_millis(50).await;
        }
        let _ = serve(&mut acm, &keys, &mut session).await;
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
        let (at, n) = textlog::console_read(pos, &mut out);
        if n > 0 {
            pos = at + n as u64;
            write_all(acm, &out[..n]).await?;
            continue;
        }
        pos = at;
        match select3(
            PIPE.read(&mut out),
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
