//! BlueSCSI v2 Desktop 50-pin board, October 2023 design
//! (`hardware/bluescsi-v2-desktop-50`), with a Pico-footprint module.
//!
//! Pin functions as wired in the KiCad netlist. Control lines go through
//! 74LVT125 buffers. A GPIO marked "driver input" feeds a buffer whose output
//! drives the bus line; a receiver output feeds a GPIO through 1 kΩ, so the
//! GPIO reads the receiver while it is an input and overrides it while it is
//! an output.
//!
//! `OBSY` is the role switch: low asserts BSY and enables the IO, REQ, CD and
//! MSG drivers and the ATN receiver; high enables the IO, REQ, CD and MSG
//! receivers and the ACK driver. See `docs/hardware/mixed-initiator-target.md`.
//!
//! Jumpers: the boards in use are set up for target mode, J10 connecting the
//! SEL receiver to GPIO 18 and J11 open (ACK driver disconnected). Initiator
//! mode needs J10 on the C/D receiver and J11 closed.

/// DB0–DB7 on GPIO 0–7, DBP on GPIO 8, through 1 kΩ to the data transceivers.
pub const DATA_BASE: u8 = 0;
pub const DATA_COUNT: u8 = 9;
/// DB0–DB7 and DBP in a GPIO bank 0 word.
pub const DATA_MASK: u32 = 0x1FF << DATA_BASE;

/// The levels of DB0–DB7 and DBP (bits 0–8, `scsi_core::bus`) in a GPIO
/// bank 0 word.
pub const fn levels(gpio_in: u32) -> u16 {
    ((gpio_in & DATA_MASK) >> DATA_BASE) as u16
}

/// Data transceiver direction: high drives the bus.
pub const DATA_DIR: u8 = 9;

/// SD card: SDIO clock, command and data 0–3 (D3 is chip select in SPI mode).
pub const SD_CLK: u8 = 10;
pub const SD_CMD: u8 = 11;
pub const SD_D0: u8 = 12;

/// I²C to the expansion connector, with 4.7 kΩ pull-ups.
pub const I2C_SDA: u8 = 16;
pub const I2C_SCL: u8 = 17;

/// CD driver input; also the receiver selected by jumper J10: C/D receiver
/// (pins 1–2) or SEL receiver (pins 2–3).
pub const OCD_ISEL: u8 = 18;
/// REQ driver input and REQ receiver.
pub const OREQ_IREQ: u8 = 19;
/// MSG driver input and BSY receiver.
pub const OMSG_IBSY: u8 = 20;
/// SEL driver, asserted by driving low (input and enable of the buffer), and
/// RST receiver, enabled by RST itself. Pulled up by 4.7 kΩ.
pub const OSEL_IRST: u8 = 21;
/// IO driver input and IO receiver.
pub const OIO_IIO: u8 = 22;
/// ACK driver input (reaches the bus through jumper J11) and ACK receiver.
pub const OACK_IACK: u8 = 26;
/// BSY driver and role switch, asserted low. Pulled up by 4.7 kΩ.
pub const OBSY: u8 = 27;
/// ATN receiver (enabled while BSY is asserted) and MSG receiver (enabled
/// while BSY is released).
pub const IATN_IMSG: u8 = 28;

/// Target-mode programs, for the board jumpered with J10 on SEL.
///
/// Delays count PIO cycles at [`crate::PIO_MAX_HZ`] or slower, so 16 cycles
/// are at least 102.5 ns.
///
/// Side-set is optional, so that instructions the CPU forces into a state
/// machine (the jump to the program start when it is configured, `set pins`
/// and `set pindirs`) leave REQ as it is; a forced instruction with a
/// mandatory side-set would drive REQ to its side-set field, 0, and the
/// initiator would take that as a request.
pub mod target {
    use super::*;
    use crate::{Shift, SmProgram};

    /// Sends one byte per TX FIFO word: bits 0–8 are the levels of DB0–DB7
    /// and DBP (`scsi_core::bus::to_levels`). Data is set up 16 cycles before
    /// REQ is asserted (TGT-25); REQ is released when ACK is seen asserted,
    /// and the next byte waits for ACK to be released. The state machine
    /// stalls on the empty FIFO after the last ACK is released.
    pub fn send() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".side_set 1 opt",
                ".wrap_target",
                "    out pins, 9     side 1 [7]",
                "    nop                    [7]",
                "    wait 0 gpio 26  side 0",
                "    wait 1 gpio 26  side 1",
                ".wrap",
            )
            .program,
            out_pins: Some((DATA_BASE, DATA_COUNT)),
            in_base: DATA_BASE,
            side_set_base: Some(OREQ_IREQ),
            jmp_pin: None,
            shift_in: Shift::DEFAULT,
            shift_out: Shift {
                threshold: 9,
                right: true,
                auto: true,
            },
            join_tx: false,
            set_pins: None,
        }
    }

    /// Receives bytes: a TX FIFO word gives the byte count minus one, then
    /// each byte asserts REQ, copies DB0–DB7 and DBP (with the rest of the
    /// inputs) into the ISR every other cycle until ACK (the jump pin)
    /// reads asserted, and pushes the copy taken just before, releases
    /// REQ and waits for ACK to be released (TGT-26). Each RX FIFO word
    /// holds the levels of one byte in bits 0–8. An initiator sets the
    /// data up before it asserts ACK and holds it until REQ is released,
    /// so the copy is the byte; one that sends with synchronous ACK pulses
    /// although the target is asynchronous (a target restarted without
    /// its agreements, OQ-TGT-8) may change the data soon after ACK, and
    /// the copy from before the edge is its byte all the same.
    pub fn receive() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".side_set 1 opt",
                ".wrap_target",
                "    out x, 32       side 1",
                "byte:",
                "    mov isr, pins   side 0",
                "    jmp pin byte",
                "    push block",
                "    wait 1 gpio 26  side 1",
                "    jmp x-- byte",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE,
            side_set_base: Some(OREQ_IREQ),
            jmp_pin: Some(OACK_IACK),
            shift_in: Shift {
                threshold: 9,
                right: false,
                auto: true,
            },
            shift_out: Shift {
                threshold: 32,
                right: true,
                auto: true,
            },
            join_tx: false,
            set_pins: None,
        }
    }

    /// Watches for selection (TGT-10, TGT-12): SEL (GPIO 18) asserted while
    /// BSY (GPIO 20, the jump pin) is released. DB0–DB7 are sampled 16
    /// cycles later and pushed as one RX FIFO word (levels in bits 0–7),
    /// once per assertion of SEL.
    pub fn select() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".wrap_target",
                "idle:",
                "    wait 0 gpio 18",
                "    jmp pin latch",
                "    jmp idle",
                "latch:",
                "    nop [15]",
                "    in pins, 8",
                "    wait 1 gpio 18",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE,
            side_set_base: None,
            jmp_pin: Some(OMSG_IBSY),
            shift_in: Shift {
                threshold: 8,
                right: false,
                auto: true,
            },
            shift_out: Shift::DEFAULT,
            join_tx: false,
            set_pins: None,
        }
    }

    /// Forced instructions that drive DB0–DB7 and DBP at released (high)
    /// levels, for a state machine whose OUT pins they are: the OSR is
    /// reloaded before each `out`, so autopull never makes a forced `out`
    /// wait for the FIFO.
    pub const DATA_DRIVE: [u16; 4] = [
        0xA0EB, // mov osr, ~null
        0x6009, // out pins, 9
        0xA0EB, // mov osr, ~null
        0x6089, // out pindirs, 9
    ];

    /// Forced instructions that make DB0–DB7 and DBP inputs.
    pub const DATA_RELEASE: [u16; 2] = [
        0xA0E3, // mov osr, null
        0x6089, // out pindirs, 9
    ];

    /// Index of the instruction whose delay sets the REQ negation of
    /// [`sync_req`]; the next one sets the assertion.
    pub const SYNC_REQ_NEGATE: usize = 0;
    pub const SYNC_REQ_ASSERT: usize = 1;
    /// Side-set bits of [`sync_req`], including the enable bit.
    pub const SYNC_REQ_SIDE_SET_BITS: u8 = 2;

    /// Synchronous REQ pulses (TGT-27, TGT-28): one per TX FIFO word, which
    /// also carries the DATA IN byte (bits 0–8, as for [`send`]; ignored in
    /// DATA OUT, where the data pins are inputs). REQ is negated while the
    /// byte goes out and for the rest of the negation period, then asserted
    /// for the assertion period. The two delays are set per agreement with
    /// [`crate::sync::sync_timing`]. The state machine stalls with REQ
    /// negated when the FIFO is empty, which is how the DMA keeps the REQs
    /// within the offset.
    pub fn sync_req() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".side_set 1 opt",
                ".wrap_target",
                "    out pins, 9     side 1 [7]",
                "    nop             side 0 [7]",
                ".wrap",
            )
            .program,
            out_pins: Some((DATA_BASE, DATA_COUNT)),
            in_base: DATA_BASE,
            side_set_base: Some(OREQ_IREQ),
            jmp_pin: None,
            shift_in: Shift::DEFAULT,
            shift_out: Shift {
                threshold: 9,
                right: true,
                auto: true,
            },
            join_tx: true,
            set_pins: None,
        }
    }

    /// Synchronous ACK counting and sampling (TGT-27, TGT-28): copies
    /// DB0–DB7, DBP (and the rest of the inputs) into the ISR every other
    /// cycle until ACK (the jump pin) reads asserted, then pushes the copy
    /// taken just before, so a byte is sampled within one cycle of the ACK
    /// edge, inside the hold time. One RX word per ACK pulse, also in DATA
    /// IN where the words only count the ACKs. Runs with the input
    /// synchronizers of the data pins bypassed, on the RP2350 also that of
    /// ACK; on the RP2040 ACK is seen two cycles late and the pushed copy
    /// is taken up to three cycles after the ACK edge.
    pub fn sync_ack() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".wrap_target",
                "sample:",
                "    mov isr, pins",
                "    jmp pin sample",
                "    push block",
                "    wait 1 gpio 26",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE,
            side_set_base: None,
            jmp_pin: Some(OACK_IACK),
            shift_in: Shift::DEFAULT,
            shift_out: Shift::DEFAULT,
            join_tx: false,
            set_pins: None,
        }
    }
}

/// Initiator-mode programs, for the board jumpered with J10 on C/D and
/// J11 closed (INI-101).
pub mod initiator {
    use super::*;
    use crate::{Shift, SmProgram};

    /// Index of the instruction [`receive`] and [`parity`] loop on after a
    /// phase change.
    pub const STOP: u8 = 3;

    /// DATA IN with the hardware handshake (INI-016): a TX FIFO word gives
    /// the byte count minus one, then for each byte the state machine
    /// waits for REQ, checks that C/D (the jump pin) still reads released,
    /// samples DB0–DB7 four cycles later, asserts ACK (side-set) until REQ
    /// is released, and releases it. Four bytes go into one RX FIFO word,
    /// the first in bits 0–7 (autopush at 32 bits, shifting right), as
    /// they lie in memory.
    ///
    /// When C/D reads asserted with REQ, the target left DATA IN: the
    /// state machine stops at [`STOP`] without an ACK, and the CPU takes
    /// over. It stalls on the empty TX FIFO after the last byte with ACK
    /// released. [`parity`] runs beside it in step.
    pub fn receive() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".side_set 1 opt",
                ".wrap_target",
                "    out x, 32       side 1",
                "byte:",
                "    wait 0 gpio 19",
                "    jmp pin data           [3]",
                "stop:",
                "    jmp stop",
                "data:",
                "    in pins, 8",
                "    wait 1 gpio 19  side 0",
                "    jmp x-- byte    side 1",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE,
            side_set_base: Some(OACK_IACK),
            jmp_pin: Some(OCD_ISEL),
            shift_in: Shift {
                threshold: 32,
                right: true,
                auto: true,
            },
            shift_out: Shift {
                threshold: 32,
                right: true,
                auto: true,
            },
            join_tx: false,
            set_pins: None,
        }
    }

    /// The parity bits of [`receive`]'s bytes: the same steps without ACK,
    /// sampling DBP alone, 32 bytes' bits per RX FIFO word, the first in
    /// bit 0. It follows the REQ pulses [`receive`] acknowledges, with the
    /// same count.
    pub fn parity() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".wrap_target",
                "    out x, 32",
                "byte:",
                "    wait 0 gpio 19",
                "    jmp pin data   [3]",
                "stop:",
                "    jmp stop",
                "data:",
                "    in pins, 1",
                "    wait 1 gpio 19",
                "    jmp x-- byte",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE + 8,
            side_set_base: None,
            jmp_pin: Some(OCD_ISEL),
            shift_in: Shift {
                threshold: 32,
                right: true,
                auto: true,
            },
            shift_out: Shift {
                threshold: 32,
                right: true,
                auto: true,
            },
            join_tx: false,
            set_pins: None,
        }
    }
}
