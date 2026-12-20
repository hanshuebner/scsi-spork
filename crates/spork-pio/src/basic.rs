//! scsi-spork Basic board, rev A (`hardware/scsi-spork-basic`): RP2350B,
//! all signals on its GPIOs (HWB-1).
//!
//! Pin functions as wired in the schematic (`gen/design.py`, sheets
//! `scsi_ctrl` and `scsi_data`). Every bus GPIO lies in GPIO 0–31, so one
//! PIO block with the default GPIO base reaches all of them (HW-11,
//! HWB-3, HWB-5).
//!
//! Polarities:
//!
//! - Bus lines read and drive at bus level through non-inverting parts:
//!   an asserted line is low at its GPIO, as on the v2 Desktop
//!   (`scsi_core::bus`).
//! - IO, CD, MSG and REQ pass one half of a 74LVTH16245, ACK and ATN the
//!   other (HWB-3). [`TGT_DIR`] and [`INI_DIR`] are the directions of the
//!   halves: high drives the bus from the GPIOs, low (4.7 kΩ pull-down,
//!   the default) receives. A line the board does not drive in its role is
//!   received, so the GPIOs of the other half read the bus; with both low
//!   the board sees every line. The transceiver drives both levels (active
//!   negation): before a direction goes high, the GPIOs of its half hold
//!   the levels they are to put on the bus. 330 Ω between each GPIO and the
//!   transceiver limit the current while a direction changes.
//! - BSY, SEL and RST each have an open-drain driver (74LVTH125) with its
//!   own GPIO, `x_OUT`, low asserts (4.7 kΩ pull-up), and an always enabled
//!   receiver with its own GPIO, `x_IN` (HW-12).
//! - DB0–DB7 and DBP pass a 74LVTH16245 whose direction is [`DB_DIR`]: high
//!   drives, low (4.7 kΩ pull-down) receives (HW-14).
//! - The arbitration ID driver (HW-15): a 74LVC138 decodes [`ARB_A0`]–A2
//!   while [`ARB_EN`] is high (4.7 kΩ pull-down) and enables one of eight
//!   open-drain drivers, which asserts DB0–DB7 of that number. It never
//!   drives DBP. The address GPIOs lie outside the PIO window: the CPU sets
//!   them before an arbitration ([`arb_address`]), the PIO program asserts
//!   `ARB_EN`.
//!
//! Termination is switched by jumper J3 alone and TERMPWR is not measured
//! (HWB-10, HWB-11): the board has no termination or TERMPWR GPIOs.
//!
//! The core supply is the external 1.117 V of a TLV758, with the on-chip
//! regulator disabled; the firmware cannot raise it ([`MAX_SYS_HZ`]).

/// Target-role direction: high drives IO, CD, MSG and REQ (HWB-3).
pub const TGT_DIR: u8 = 0;
/// IO, CD, MSG and REQ: inputs while [`TGT_DIR`] is low, the levels the
/// board drives while it is high.
pub const IO: u8 = 1;
pub const CD: u8 = 2;
pub const MSG: u8 = 3;
pub const REQ: u8 = 4;
/// ACK and ATN: inputs while [`INI_DIR`] is low, the levels the board
/// drives while it is high.
pub const ACK: u8 = 5;
pub const ATN: u8 = 6;
/// Initiator-role direction: high drives ACK and ATN (HWB-3).
pub const INI_DIR: u8 = 7;
/// Receivers of RST, SEL and BSY, always enabled (HW-12).
pub const RST_IN: u8 = 8;
pub const SEL_IN: u8 = 9;
pub const BSY_IN: u8 = 10;
/// Open-drain drivers of RST, SEL and BSY: low asserts (HW-12).
pub const RST_OUT: u8 = 11;
pub const SEL_OUT: u8 = 12;
pub const BSY_OUT: u8 = 13;
/// Arbitration ID driver enable: high asserts the data line [`ARB_A0`]–A2
/// select (HW-15).
pub const ARB_EN: u8 = 14;
/// Data transceiver direction: high drives the bus (HW-14).
pub const DB_DIR: u8 = 15;
/// DB0–DB7 on GPIO 16–23, DBP on GPIO 24.
pub const DATA_BASE: u8 = 16;
pub const DATA_COUNT: u8 = 9;
/// DB0–DB7 and DBP in a GPIO bank 0 word.
pub const DATA_MASK: u32 = WORD_MASK << DATA_BASE;

/// DB0–DB7 and DBP in a bus word (`scsi_core::bus::WORD_MASK`).
const WORD_MASK: u32 = 0x1FF;

/// SD card: clock, command, DAT0–DAT3 on 25–30 (DAT3 is chip select in
/// SPI mode); card detect low with a card, write protect low while
/// writing is allowed.
pub const SD_CLK: u8 = 25;
pub const SD_CMD: u8 = 26;
pub const SD_D0: u8 = 27;
pub const SD_CD_N: u8 = 31;
pub const SD_WP: u8 = 33;
/// UART TX, as on Luxus.
pub const UART_TX: u8 = 32;
/// Arbitration ID address, bit 0 on GPIO 34 (HWB-1).
pub const ARB_A0: u8 = 34;
pub const ARB_A_COUNT: u8 = 3;
/// Status and activity LEDs, low lights.
pub const LED_STATUS_N: u8 = 37;
pub const LED_ACT_N: u8 = 44;
/// I²C to the Qwiic footprint (not fitted).
pub const I2C_SDA: u8 = 38;
pub const I2C_SCL: u8 = 39;
/// Radio (not fitted): the CYW43439 bus on 40–42 as on Luxus, enable on 43.
pub const WL_ON: u8 = 43;
/// ADC input of the direct mode jumper and the ACSI adapter (HW-43,
/// HWB-50): 3.3 V with a SCSI cable, 2.3 V with the direct mode jumper
/// closed, 0 V with the ACSI adapter.
pub const ACSI_ID_N: u8 = 46;
/// PSRAM chip select (not fitted, HWB-2).
pub const PSRAM_CS: u8 = 47;

/// The bus GPIOs, the PIO window they share (HW-11).
pub const BUS_PINS: u32 = (1 << 25) - 1;

/// GPIO bank 0 levels and directions that leave the bus alone: every
/// direction low (receive), `ARB_EN` low, the BSY, SEL and RST drivers
/// released. The firmware sets these before it gives a pin to the PIO or
/// SIO, so no line glitches at start (the pull resistors hold the same
/// levels until then).
pub const SAFE_HIGH: u32 = 1 << RST_OUT | 1 << SEL_OUT | 1 << BSY_OUT;
pub const SAFE_OUTPUTS: u32 = 1 << TGT_DIR
    | 1 << INI_DIR
    | 1 << RST_OUT
    | 1 << SEL_OUT
    | 1 << BSY_OUT
    | 1 << ARB_EN
    | 1 << DB_DIR;

/// The levels of DB0–DB7 and DBP (bits 0–8, `scsi_core::bus`) in a GPIO
/// bank 0 word.
pub const fn levels(gpio_in: u32) -> u16 {
    ((gpio_in & DATA_MASK) >> DATA_BASE) as u16
}

/// GPIO bank 1 bits (GPIO 32 is bit 0) that set the arbitration ID
/// address to `id`, and the mask of the three address bits.
pub const fn arb_address(id: u8) -> (u32, u32) {
    let shift = ARB_A0 - 32;
    ((id as u32 & 7) << shift, 7 << shift)
}

/// Highest system clock at the board's 1.117 V core supply. The RP2350
/// datasheet rates 150 MHz at its default 1.10 V; the faster speed grades
/// need 1.15 V or more, which the board's external supply does not give
/// and the firmware cannot set (HW-3).
pub const MAX_SYS_HZ: u32 = 150_000_000;

/// Core supply in millivolts.
pub const CORE_MV: u32 = 1117;

/// Whether the board runs at `sys_hz`.
pub const fn clock_allowed(sys_hz: u32) -> bool {
    sys_hz <= MAX_SYS_HZ
}

/// Target-mode programs: those of the v2 Desktop
/// (`crate::v2_desktop::target`) on the Basic pins. While they run,
/// [`TGT_DIR`] is high and IO, CD and MSG are SIO outputs; REQ and the data
/// pins belong to the PIO block.
///
/// Delays count PIO cycles at [`crate::PIO_MAX_HZ`] or slower, so 16 cycles
/// are at least 102.5 ns.
pub mod target {
    use super::*;
    use crate::{Shift, SmProgram};

    pub use crate::v2_desktop::target::{
        DATA_DRIVE, DATA_RELEASE, SYNC_REQ_ASSERT, SYNC_REQ_NEGATE, SYNC_REQ_SIDE_SET_BITS,
    };

    /// Sends one byte per TX FIFO word (bits 0–8 are the levels of DB0–DB7
    /// and DBP): data is set up 16 cycles before REQ is asserted (TGT-25);
    /// REQ is released when ACK is seen asserted, and the next byte waits
    /// for ACK to be released.
    pub fn send() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".side_set 1 opt",
                ".wrap_target",
                "    out pins, 9     side 1 [7]",
                "    nop                    [7]",
                "    wait 0 gpio 5   side 0",
                "    wait 1 gpio 5   side 1",
                ".wrap",
            )
            .program,
            out_pins: Some((DATA_BASE, DATA_COUNT)),
            in_base: DATA_BASE,
            side_set_base: Some(REQ),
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

    /// Receives bytes (TGT-26): a TX FIFO word gives the byte count minus
    /// one; each byte asserts REQ, copies the inputs from DB0 on into the
    /// ISR every other cycle until ACK (the jump pin) reads asserted,
    /// pushes the copy taken just before, releases REQ and waits for ACK
    /// to be released. Bits 0–8 of each RX FIFO word are the levels of the
    /// byte; the bits above are the GPIOs above DBP.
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
                "    wait 1 gpio 5   side 1",
                "    jmp x-- byte",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE,
            side_set_base: Some(REQ),
            jmp_pin: Some(ACK),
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

    /// Watches for selection (TGT-10, TGT-12): SEL (GPIO 9) asserted while
    /// BSY (GPIO 10, the jump pin) is released. DB0–DB7 are sampled 16
    /// cycles later and pushed as one RX FIFO word (levels in bits 0–7),
    /// once per assertion of SEL.
    pub fn select() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".wrap_target",
                "idle:",
                "    wait 0 gpio 9",
                "    jmp pin latch",
                "    jmp idle",
                "latch:",
                "    nop [15]",
                "    in pins, 8",
                "    wait 1 gpio 9",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE,
            side_set_base: None,
            jmp_pin: Some(BSY_IN),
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

    /// Synchronous REQ pulses (TGT-27, TGT-28), as
    /// `crate::v2_desktop::target::sync_req`.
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
            side_set_base: Some(REQ),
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

    /// Synchronous ACK counting and sampling (TGT-27, TGT-28), as
    /// `crate::v2_desktop::target::sync_ack`; on the RP2350 the input
    /// synchronizers of the data pins and ACK are bypassed.
    pub fn sync_ack() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".wrap_target",
                "sample:",
                "    mov isr, pins",
                "    jmp pin sample",
                "    push block",
                "    wait 1 gpio 5",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE,
            side_set_base: None,
            jmp_pin: Some(ACK),
            shift_in: Shift::DEFAULT,
            shift_out: Shift::DEFAULT,
            join_tx: false,
            set_pins: None,
        }
    }
}

/// Initiator-mode programs: those of the v2 Desktop
/// (`crate::v2_desktop::initiator`) on the Basic pins. While they run,
/// [`INI_DIR`] is high, ATN is an SIO output and ACK belongs to the PIO
/// block; [`TGT_DIR`] is low, so IO, CD, MSG and REQ are received.
pub mod initiator {
    use super::*;
    use crate::{Shift, SmProgram};

    /// Index of the instruction [`receive`] and [`parity`] loop on after a
    /// phase change.
    pub const STOP: u8 = 3;

    /// DATA IN with the hardware handshake (INI-016): a TX FIFO word gives
    /// the byte count minus one; for each byte the state machine waits for
    /// REQ, checks that C/D (the jump pin) still reads released, samples
    /// DB0–DB7 four cycles later and asserts ACK (side-set) until REQ is
    /// released. Four bytes go into one RX FIFO word, the first in bits
    /// 0–7. On C/D asserted with REQ it stops at [`STOP`] without an ACK.
    pub fn receive() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".side_set 1 opt",
                ".wrap_target",
                "    out x, 32       side 1",
                "byte:",
                "    wait 0 gpio 4",
                "    jmp pin data           [3]",
                "stop:",
                "    jmp stop",
                "data:",
                "    in pins, 8",
                "    wait 1 gpio 4   side 0",
                "    jmp x-- byte    side 1",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE,
            side_set_base: Some(ACK),
            jmp_pin: Some(CD),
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

    /// The parity bits of [`receive`]'s bytes, 32 per RX FIFO word, the
    /// first in bit 0; it runs beside [`receive`] in step.
    pub fn parity() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".wrap_target",
                "    out x, 32",
                "byte:",
                "    wait 0 gpio 4",
                "    jmp pin data   [3]",
                "stop:",
                "    jmp stop",
                "data:",
                "    in pins, 1",
                "    wait 1 gpio 4",
                "    jmp x-- byte",
                ".wrap",
            )
            .program,
            out_pins: None,
            in_base: DATA_BASE + 8,
            side_set_base: None,
            jmp_pin: Some(CD),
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

/// Arbitration and reselection without the CPU in the loop (HW-15a,
/// SCSI-2 6.1.2, 6.1.4.1).
///
/// [`reselect`] owns, by `set pins`, [`SEL_OUT`], [`BSY_OUT`], [`ARB_EN`]
/// and [`DB_DIR`] (GPIO 12–15, bits 0–3 of the values below), by mandatory
/// side-set [`TGT_DIR`], and by `out` the data pins. Before it starts, the
/// CPU
///
/// - sets the arbitration ID address to the target's ID ([`arb_address`]),
/// - writes the two instructions of [`patch`] for that ID,
/// - holds IO low and CD, MSG and REQ high as outputs, so that [`TGT_DIR`]
///   going high asserts I/O and nothing else,
/// - pushes the [`word`] with the target's and the initiator's ID bits.
///
/// The program then waits for BUS FREE, arbitrates and reselects. Where it
/// ends shows how it went: at [`LOST`] with everything released (another
/// device won or selected); at [`CONNECTED`] with BSY asserted, SEL
/// released, I/O asserted and the data bus driven, the initiator having
/// answered. While it waits for the initiator's BSY the CPU keeps the
/// selection time-out (250 ms) and on its expiry stops the state machine
/// and forces [`ABORT`], well within the selection abort time (200 µs).
///
/// The program takes 29 of the block's 32 instruction slots, so it does
/// not stay loaded beside the target programs: the firmware loads it into
/// the block that owns the bus pins for a reselection, and the target
/// programs back once it ends.
///
/// Timing at a PIO clock from [`MIN_HZ`] to [`crate::PIO_MAX_HZ`]:
///
/// - BUS FREE: BSY and SEL read released for at least a bus settle delay
///   (400 ns) plus the bus free delay (800 ns) without a break, sampled
///   every six cycles; then BSY and the ID bit are asserted within a few
///   cycles of the last sample, well within the bus set delay (1.8 µs).
/// - After the arbitration delay (2.4 µs) the data bus and SEL are read; a
///   higher ID or SEL asserted by another device releases BSY and the ID
///   bit within six cycles, well within the bus clear delay (800 ns).
/// - On winning: SEL is asserted, and a bus clear plus a bus settle delay
///   (1.2 µs) later I/O is asserted and the data bus driven with both IDs
///   and parity; BSY is released two deskew delays (90 ns) later.
/// - Once the initiator's BSY is seen (after the target's own release),
///   BSY is asserted, and SEL released two deskew delays later.
pub mod arbitration {
    use super::*;
    use crate::{Shift, SmProgram};

    /// Lowest PIO clock the program's maximum times hold at.
    pub const MIN_HZ: u32 = 120_000_000;

    /// `set pins` values: bit 0 SEL_OUT, bit 1 BSY_OUT (low asserts),
    /// bit 2 ARB_EN, bit 3 DB_DIR (high asserts or drives).
    pub const RELEASED: u8 = 0b0011;
    pub const ARBITRATING: u8 = 0b0101;
    pub const SELECTING: u8 = 0b0100;
    pub const DRIVING: u8 = 0b1000;
    pub const BSY_RELEASED: u8 = 0b1010;
    pub const HOLDING: u8 = 0b1001;

    /// Indices of the instructions [`patch`] writes.
    pub const SKIP: u8 = 10;
    pub const HIGHER: u8 = 11;
    /// Indices of the instructions the program parks at.
    pub const LOST: u8 = 15;
    pub const CONNECTED: u8 = 28;

    /// Side-set bits of the program (one, mandatory).
    pub const SIDE_SET_BITS: u8 = 1;

    /// The program; see the module documentation.
    pub fn reselect() -> SmProgram {
        SmProgram {
            program: pio::pio_asm!(
                ".side_set 1",
                // The word: data levels and directions for the reselection.
                "    out isr, 32           side 0",
                "idle:",
                "    set x, 31             side 0",
                "free:",
                // in_base is SEL_IN: bit 0 SEL, bit 1 BSY, asserted = 1.
                "    mov osr, ~pins        side 0",
                "    out y, 2              side 0",
                "    jmp y-- idle          side 0",
                "    jmp x-- free          side 0 [2]",
                "    set pins, 0b0101      side 0",
                "    set x, 31             side 0",
                "delay:",
                "    jmp x-- delay         side 0 [11]",
                "    mov osr, ~pins        side 0",
                // SKIP: out null, 8 + ID (SEL, BSY, GPIO 11-15, DB0-DB(ID)).
                "    out null, 8           side 0",
                // HIGHER: out y, 7 - ID (DB(ID+1)-DB7), or set y, 0 for ID 7.
                "    out y, 7              side 0",
                "    jmp y-- lost          side 0",
                "    jmp pin won           side 0",
                "lost:",
                "    set pins, 0b0011      side 0",
                "park:",
                "    jmp park              side 0",
                "won:",
                "    set pins, 0b0100      side 0",
                "    set x, 15             side 0",
                "settle:",
                "    jmp x-- settle        side 0 [11]",
                "    mov osr, isr          side 0",
                "    out pins, 9           side 1",
                "    out pindirs, 9        side 1",
                "    set pins, 0b1000      side 1 [15]",
                "    set pins, 0b1010      side 1",
                "    wait 1 gpio 10        side 1",
                "    wait 0 gpio 10        side 1",
                "    set pins, 0b1000      side 1 [15]",
                "    set pins, 0b1001      side 1",
                "connected:",
                "    jmp connected         side 1",
            )
            .program,
            out_pins: Some((DATA_BASE, DATA_COUNT)),
            in_base: SEL_IN,
            side_set_base: Some(TGT_DIR),
            jmp_pin: Some(SEL_IN),
            shift_in: Shift::DEFAULT,
            shift_out: Shift {
                threshold: 32,
                right: true,
                auto: true,
            },
            join_tx: false,
            set_pins: Some((SEL_OUT, 4)),
        }
    }

    /// The TX FIFO word for a reselection of `initiator` by `target`:
    /// the levels of DB0–DB7 and DBP with both ID bits asserted and odd
    /// parity in bits 0–8, all nine pins as outputs in bits 9–17.
    pub const fn word(target: u8, initiator: u8) -> u32 {
        let byte = 1u8 << (target & 7) | 1u8 << (initiator & 7);
        // DBP is asserted when DB0-DB7 carry an even number of ones.
        let asserted = byte as u32 | ((byte.count_ones() % 2 == 0) as u32) << 8;
        (!asserted & WORD_MASK) | WORD_MASK << 9
    }

    /// The instructions at [`SKIP`] and [`HIGHER`] for arbitrating with
    /// `id`: skip SEL, BSY, GPIO 11–15 and DB0 to DB`id`, then take the
    /// higher IDs' lines into Y (none for ID 7).
    pub const fn patch(id: u8) -> [u16; 2] {
        let id = id & 7;
        // out null, n (side 0); out y, n (side 0); set y, 0 (side 0).
        let skip = 0x6060 | (8 + id as u16);
        let higher = if id == 7 {
            0xE040
        } else {
            0x6040 | (7 - id as u16)
        };
        [skip, higher]
    }

    /// Forced instructions that release everything the program drives:
    /// SEL, BSY, the ID bit, the data bus and I/O; the data pins become
    /// inputs.
    pub const ABORT: [u16; 3] = [
        0xE003, // set pins, 0b0011  side 0
        0xA0E3, // mov osr, null     side 0
        0x6089, // out pindirs, 9    side 0
    ];
}
