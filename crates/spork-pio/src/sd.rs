//! The SD bus in 4-bit SDIO mode (PLT-050) on one PIO block.
//!
//! A PWM slice drives CLK; three state machines follow its rising edges:
//! [`cmd`] sends command frames and receives responses on CMD, [`data_rx`]
//! receives data blocks and the CRC status token, [`data_tx`] sends data
//! blocks. Together they take all 32 instructions.
//!
//! CLK is high for 2 state machine cycles and low for the rest of its
//! period. A `wait 1 gpio CLK` completes in the cycle after the rising edge
//! (two cycles at the system clock, through the input synchronizer); the
//! instruction after it lands in the low half of the clock, and the loops
//! are long enough not to see the same high half twice.
//!
//! - High speed: the state machines run at the system clock and CLK takes
//!   6 cycles (25 MHz at 150 MHz). A line the host drives changes 3 cycles
//!   after the rising edge and has 3 cycles of setup before the next one;
//!   the receive loops sample 4 cycles after the edge, inside the card's
//!   output window (valid from 14 ns after the edge).
//! - Default speed: the state machines run at the system clock divided by
//!   `d` >= 3 and CLK takes 5 of their cycles. Their dividers start half a
//!   cycle after CLK's rising edge (`firmware/src/sdio.rs`): at 400 kHz the
//!   receive loops sample 250 to 350 ns after the falling edge, past the
//!   card's output delay of at most 50 ns in identification mode.
//!
//! CMD and DAT bypass the input synchronizer so a sample is the level at
//! that cycle.

#[cfg(feature = "basic")]
use crate::basic as pins;
#[cfg(not(feature = "basic"))]
use crate::v2_desktop as pins;
use crate::{Shift, SmProgram};

/// CLK, driven by a PWM slice (slice 5, channel A on the v2 Desktop;
/// slice 4, channel B on the Basic board).
pub const CLK: u8 = pins::SD_CLK;
pub const CMD: u8 = pins::SD_CMD;
/// DAT0; DAT1–3 follow.
pub const DAT0: u8 = pins::SD_D0;

/// State machine cycles per SD clock in default speed.
pub const CYCLES_PER_CLOCK: u32 = 5;
/// System clock cycles per SD clock in high speed, at least.
pub const HIGH_SPEED_CYCLES: u32 = 6;
/// Of those, CLK is high for this many.
pub const CYCLES_HIGH: u32 = 2;

/// Idle bits [`cmd`] drives before a command's start bit.
pub const CMD_LEAD_BITS: u32 = 32;

/// The three words [`cmd`] takes for a command: bit count, response
/// length, [`CMD_LEAD_BITS`] idle bits and the 48-bit frame, sent MSB
/// first. `response_bits` counts the response with its start bit, 0 when
/// the command has none.
///
/// The idle bits go first because the state machine takes CMD over at any
/// point of the clock: its first wait for CLK may complete late in a high
/// phase, and the first bit then changes a cycle late, too close to the
/// next rising edge for the card above 25 MHz (OQ-PLT-25). A late idle bit
/// changes nothing on the line; the start bit follows in step.
pub fn cmd_words(frame: &[u8; 6], response_bits: usize) -> [u32; 3] {
    let rest = if response_bits == 0 {
        0
    } else {
        response_bits as u32 - 2
    };
    debug_assert!(rest < 256 && (response_bits == 0 || response_bits >= 3));
    let bits = CMD_LEAD_BITS + 48 - 1;
    [
        (bits << 24) | (rest << 16) | 0xFFFF,
        0xFFFF_0000 | u32::from(frame[0]) << 8 | u32::from(frame[1]),
        u32::from_be_bytes([frame[2], frame[3], frame[4], frame[5]]),
    ]
}

/// The response bits [`cmd`] pushed, as bytes from the start bit on.
/// `words` are the RX FIFO words: full ones first, then the remainder in
/// the low bits of the last.
pub fn cmd_response(words: &[u32], response_bits: usize, out: &mut [u8]) {
    // The start bit is 0 and not pushed: bit i of the response is bit i - 1
    // of the pushed stream.
    let pushed = response_bits - 1;
    let full = pushed / 32;
    let tail = pushed % 32;
    let bit = |i: usize| -> u8 {
        if i == 0 {
            return 0;
        }
        let k = i - 1;
        let (w, pos) = if k / 32 < full {
            (words[k / 32], 31 - k % 32)
        } else {
            (words[full], tail - 1 - (k - 32 * full))
        };
        ((w >> pos) & 1) as u8
    };
    for (n, b) in out.iter_mut().enumerate().take(response_bits.div_ceil(8)) {
        *b = (0..8).fold(0, |acc, j| {
            let i = n * 8 + j;
            (acc << 1) | if i < response_bits { bit(i) } else { 0 }
        });
    }
}

/// Command and response on CMD. Takes [`cmd_words`] from the TX FIFO
/// (autopull, MSB first), drives the idle bits and the 48 bits of the
/// frame, releases CMD and, for a
/// response, waits for its start bit and pushes the bits after it (autopush
/// at 32, the remainder with an explicit push).
pub fn cmd() -> SmProgram {
    on_clk(SmProgram {
        program: pio::pio_asm!(
            ".wrap_target",
            "start:",
            "    out x, 8",
            "    out y, 8",
            "    set pindirs, 1",
            "txbit:",
            "    wait 1 gpio 10",
            "    out pins, 1",
            "    jmp x-- txbit",
            "    wait 1 gpio 10",
            "    set pindirs, 0",
            "    jmp !y start",
            "start_bit:",
            "    wait 1 gpio 10 [1]",
            "    jmp pin start_bit",
            "rxbit:",
            "    wait 1 gpio 10 [1]",
            "    in pins, 1",
            "    jmp y-- rxbit",
            "    push",
            ".wrap",
        )
        .program,
        out_pins: Some((CMD, 1)),
        in_base: CMD,
        side_set_base: None,
        jmp_pin: Some(CMD),
        shift_in: Shift {
            threshold: 32,
            right: false,
            auto: true,
        },
        shift_out: Shift {
            threshold: 32,
            right: false,
            auto: true,
        },
        join_tx: false,
        set_pins: Some((CMD, 1)),
    })
}

/// The `wait 1 gpio CLK [delay]` instructions of `p`: their indices in
/// the program and their code, at most three. With delay 1 these are the
/// waits before a sample in [`cmd`] and [`data_rx`], with delay 0 the
/// waits before a line changes in [`cmd`] and [`data_tx`]; [`with_delay`]
/// sets another delay on them, which moves the samples or the changes by
/// as many cycles.
pub fn clk_waits(p: &SmProgram, delay: u8) -> [Option<(u8, u16)>; 3] {
    let wait_clk = 0x2080 | u16::from(CLK);
    let mut out = [None; 3];
    let waits = p
        .program
        .code
        .iter()
        .enumerate()
        .filter(|(_, c)| **c & 0xE0FF == wait_clk && (**c >> 8) & 0x1F == u16::from(delay));
    for (slot, (i, c)) in out.iter_mut().zip(waits) {
        *slot = Some((i as u8, *c));
    }
    out
}

/// The waits before a sample: [`clk_waits`] with delay 1.
pub fn sample_waits(p: &SmProgram) -> [Option<(u8, u16)>; 3] {
    clk_waits(p, 1)
}

/// Instruction `code` with delay `delay` (no side-set: five delay bits).
pub const fn with_delay(code: u16, delay: u8) -> u16 {
    code & !0x1F00 | (delay as u16 & 0x1F) << 8
}

/// `wait` instruction `code` waiting for level `high` (its polarity bit).
pub const fn with_polarity(code: u16, high: bool) -> u16 {
    if high { code | 0x80 } else { code & !0x80 }
}

/// Entry of [`data_rx`] for the CRC status token after a written block:
/// waits for IRQ 0 from [`data_tx`] first. Wrap to it in that mode.
pub const RX_STATUS_ENTRY: u8 = 0;
/// Entry of [`data_rx`] for data blocks.
pub const RX_DATA_ENTRY: u8 = 1;

/// Nibbles after the start bit of a block of `bytes` data bytes: the data
/// and the 16 CRC nibbles. [`data_rx`] and [`data_tx`] take this minus one.
pub const fn block_nibbles(bytes: usize) -> u32 {
    (bytes * 2 + 16) as u32
}

/// Receives on DAT0–3: takes a nibble count minus one (autopull), waits
/// for a start bit on DAT0, then pushes that many nibbles, first in the
/// high bits (autopush at 32). A data block of 512 bytes with its CRC is
/// 130 words. For the CRC status token, the count is 7 and the bits are
/// DAT0 of each nibble: 3 status bits, the end bit and the busy level.
pub fn data_rx() -> SmProgram {
    on_clk(SmProgram {
        program: pio::pio_asm!(
            "    wait 1 irq 0",
            ".wrap_target",
            "    out x, 32",
            "start_bit:",
            "    wait 1 gpio 10 [1]",
            "    jmp pin start_bit",
            "nibble:",
            "    wait 1 gpio 10 [1]",
            "    in pins, 4",
            "    jmp x-- nibble",
            ".wrap",
        )
        .program,
        out_pins: None,
        in_base: DAT0,
        side_set_base: None,
        jmp_pin: Some(DAT0),
        shift_in: Shift {
            threshold: 32,
            right: false,
            auto: true,
        },
        shift_out: Shift {
            threshold: 32,
            right: false,
            auto: true,
        },
        join_tx: false,
        set_pins: None,
    })
}

/// The word before a block's data for [`data_tx`]: seven nibbles of idle
/// level, then the start bit.
pub const TX_LEAD: u32 = 0xFFFF_FFF0;

/// Nibble count minus one [`data_tx`] takes for a block of `bytes` data
/// bytes: [`TX_LEAD`], the data and the 16 CRC nibbles.
pub const fn tx_count(bytes: usize) -> u32 {
    8 + block_nibbles(bytes) - 1
}

/// Sends on DAT0–3: takes a nibble count minus one, drives the lines and
/// sends that many nibbles (autopull, first in the high bits), then the end
/// bit, raises IRQ 0 for [`data_rx`] to read the CRC status, and releases
/// the lines one clock later.
///
/// CLK runs on its own, so a block's nibbles must reach the FIFO in time:
/// with the FIFO empty, `out` stalls while the card goes on sampling the
/// last nibble, and the card refuses the block or sends no CRC status. The
/// FIFO is joined to eight words, 64 clocks of data (about 2.6 µs at
/// 25 MHz), and its DMA has priority (`firmware/src/sdio.rs`).
pub fn data_tx() -> SmProgram {
    on_clk(SmProgram {
        program: pio::pio_asm!(
            ".wrap_target",
            "    out x, 32",
            "    set pindirs, 15",
            "nibble:",
            "    wait 1 gpio 10",
            "    out pins, 4",
            "    jmp x-- nibble",
            "    wait 1 gpio 10",
            "    set pins, 15",
            "    irq set 0",
            "    wait 1 gpio 10",
            "    set pindirs, 0",
            ".wrap",
        )
        .program,
        out_pins: Some((DAT0, 4)),
        in_base: DAT0,
        side_set_base: None,
        jmp_pin: None,
        shift_in: Shift::DEFAULT,
        shift_out: Shift {
            threshold: 32,
            right: false,
            auto: true,
        },
        join_tx: true,
        set_pins: Some((DAT0, 4)),
    })
}

/// The programs are written for CLK on GPIO 10; `wait gpio` takes the
/// board's CLK instead.
fn on_clk(mut p: SmProgram) -> SmProgram {
    for i in p.program.code.iter_mut() {
        // WAIT: 001, delay/side-set, polarity, source 00 (GPIO), index.
        if *i >> 13 == 0b001 && (*i >> 5) & 0b11 == 0 && *i & 0x1F == 10 {
            *i = *i & !0x1F | u16::from(CLK);
        }
    }
    p
}
