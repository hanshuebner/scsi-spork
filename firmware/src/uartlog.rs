//! The log over UART0 TX on GPIO16 for v2 boards before revision 2023_09a
//! (PLT-011, PLT-075, PLT-075a): 115200 baud, 8N1.
//!
//! The UART reads the text log's ring with a position of its own, as the
//! USB console does (`textlog::console_read`), and core 0's main loop
//! fills the UART's transmit FIFO on each pass without waiting
//! ([`step`]); at 115200 baud the 32-byte FIFO drains in under 3 ms. A
//! UART that falls behind the ring continues at a line start (PLT-075).

use embassy_rp::Peri;
use embassy_rp::pac;
use embassy_rp::peripherals::{PIN_16, UART0};

/// PLT-075a.
const BAUD: u32 = 115_200;

/// The ring position of the next byte to send, [`OFF`] while the UART is
/// off. One plain word: the RP2040's main stack has no room for more.
static mut POS: u64 = OFF;
const OFF: u64 = u64::MAX;

/// The position, on core 0.
fn pos() -> &'static mut u64 {
    // Core 0's main task alone calls `start`, `set_baud` and `step`, one
    // at a time.
    let p = &raw mut POS;
    // SAFETY: as above.
    unsafe { &mut *p }
}
/// Starts the log on GPIO16. With `loopback` the UART's output goes to
/// its own receiver instead of the pin, for the rig's check, which reads
/// the receive FIFO over the debug probe (no rig board has a pre-09a
/// UART wired). The registers are set directly: the RP2040's main stack
/// has no room for the statics of embassy-rp's UART driver.
pub fn start(_uart: Peri<'static, UART0>, _pin: Peri<'static, PIN_16>, loopback: bool) {
    // UART0 out of reset.
    pac::RESETS.reset().modify(|w| w.set_uart0(true));
    pac::RESETS.reset().modify(|w| w.set_uart0(false));
    while !pac::RESETS.reset_done().read().uart0() {}
    // GPIO16 as UART0 TX (function 2).
    pac::PADS_BANK0.gpio(16).write(|w| {
        #[cfg(feature = "rp2350")]
        w.set_iso(false);
        w.set_ie(true);
        w.set_drive(pac::pads::vals::Drive::_4M_A);
    });
    pac::IO_BANK0.gpio(16).ctrl().write(|w| w.set_funcsel(2));
    *pos() = 0;
    set_baud();
    let uart = pac::UART0;
    // 8 data bits, FIFOs on, no parity, one stop bit (PLT-075a); this
    // write also latches the divisors.
    uart.uartlcr_h().write(|w| {
        w.set_wlen(3);
        w.set_fen(true);
    });
    uart.uartcr().write(|w| {
        w.set_uarten(true);
        w.set_txe(true);
        w.set_rxe(loopback);
        w.set_lbe(loopback);
    });
}

/// Sets the baud rate divisors from the UART's clock: at the start, and
/// again after a change of the system clock (PLT-075a).
pub fn set_baud() {
    if *pos() == OFF {
        return;
    }
    // clk_peri runs from clk_sys (embassy-rp's configuration).
    let (ibrd, fbrd) = divisors(embassy_rp::clocks::clk_sys_freq(), BAUD);
    let uart = pac::UART0;
    uart.uartibrd().write(|w| w.set_baud_divint(ibrd));
    uart.uartfbrd().write(|w| w.set_baud_divfrac(fbrd));
    // The divisors take effect with a write of the line control register.
    uart.uartlcr_h().modify(|_| {});
}

/// The PL011's integer and fractional baud rate divisors for `baud` from
/// the UART clock `hz` (RP2040 and RP2350 datasheets, UART baud rate).
fn divisors(hz: u32, baud: u32) -> (u16, u8) {
    let div = 8 * u64::from(hz) / u64::from(baud);
    let ibrd = (div >> 7) as u32;
    match ibrd {
        0 => (1, 0),
        65535.. => (65535, 0),
        _ => (ibrd as u16, (div & 0x7f).div_ceil(2) as u8),
    }
}

/// Moves log bytes into the transmit FIFO while it has room; returns at
/// once when the UART is off, the FIFO is full or nothing waits.
#[inline(never)]
pub fn step() {
    let pos = pos();
    if *pos == OFF {
        return;
    }
    let uart = pac::UART0;
    {
        let mut out = [0u8; 16];
        loop {
            if uart.uartfr().read().txff() {
                return;
            }
            let (at, n) = crate::textlog::console_read(*pos, &mut out);
            if n == 0 {
                *pos = at;
                return;
            }
            let mut sent = 0;
            for &b in &out[..n] {
                if uart.uartfr().read().txff() {
                    break;
                }
                uart.uartdr().write(|w| w.set_data(b));
                sent += 1;
            }
            *pos = at + sent as u64;
            if sent < n {
                return;
            }
        }
    }
}
