//! I2S output to a DAC that makes its clock from BCLK (HW-42, PLT-140):
//! 16-bit stereo, 32 bit clocks per frame, the left channel while WS is
//! low, each sample's MSB one bit clock after WS changes (Philips I2S).
//! The data pin comes first, BCLK and WS follow it: GPIO 34 to 36 on the
//! scsi-spork board, GPIO 16 to 18 in the loopback build of the Pico 2.

use crate::{Shift, SmProgram};

/// PIO cycles per bit clock of [`tx`].
pub const CYCLES_PER_BIT: u32 = 2;
/// Bit clocks per stereo frame.
pub const BITS_PER_FRAME: u32 = 32;
/// The sample rate of CD audio.
pub const FRAME_HZ: u32 = 44_100;
/// The PIO clock [`tx`] runs at: 2.8224 MHz.
pub const PIO_HZ: u32 = CYCLES_PER_BIT * BITS_PER_FRAME * FRAME_HZ;

/// Entry of [`tx`]: the bit time before the first left MSB, so the first
/// word's first bit is the left channel's MSB.
pub const TX_ENTRY: u8 = 1;

/// The 16.8 fixed-point clock divider for [`PIO_HZ`] from `sys_hz`.
pub fn divider(sys_hz: u32) -> (u16, u8) {
    let x256 = (u64::from(sys_hz) * 256 + u64::from(PIO_HZ) / 2) / u64::from(PIO_HZ);
    ((x256 >> 8) as u16, (x256 & 0xFF) as u8)
}

/// One stereo frame as [`tx`] takes it: left in the high half.
pub const fn frame(left: i16, right: i16) -> u32 {
    (left as u16 as u32) << 16 | right as u16 as u32
}

/// Sends one word per frame (autopull, MSB first) on `data`, with BCLK
/// on `data + 1` and WS on `data + 2` as side-set. Data changes while
/// BCLK is low and holds while it is high, where the DAC samples it.
/// Start it at [`TX_ENTRY`].
pub fn tx(data: u8) -> SmProgram {
    SmProgram {
        program: pio::pio_asm!(
            ".side_set 2",
            ".wrap_target",
            // The right LSB of the previous frame; WS goes low.
            "    out pins, 1    side 0b00",
            "    set x, 14      side 0b01",
            "left:",
            "    out pins, 1    side 0b00",
            "    jmp x-- left   side 0b01",
            // The left LSB; WS goes high.
            "    out pins, 1    side 0b10",
            "    set x, 14      side 0b11",
            "right:",
            "    out pins, 1    side 0b10",
            "    jmp x-- right  side 0b11",
            ".wrap",
        )
        .program,
        out_pins: Some((data, 1)),
        in_base: data,
        side_set_base: Some(data + 1),
        jmp_pin: None,
        shift_in: Shift::DEFAULT,
        shift_out: Shift {
            threshold: 32,
            right: false,
            auto: true,
        },
        join_tx: true,
        set_pins: None,
    }
}

/// The loopback check's receiver: started before [`tx`] with BCLK driven
/// low (an I2C pull-up holds the pin high before), it waits for BCLK low,
/// skips the first rising edge (the bit time of [`TX_ENTRY`]) and then samples
/// `data` at every rising edge, pushing one frame per word as [`tx`] took
/// it. Runs at the system clock.
pub fn capture(data: u8) -> SmProgram {
    SmProgram {
        program: pio::pio_asm!(
            "    wait 0 pin 1",
            "    wait 1 pin 1",
            ".wrap_target",
            "    wait 0 pin 1",
            "    wait 1 pin 1",
            "    in pins, 1",
            ".wrap",
        )
        .program,
        out_pins: None,
        in_base: data,
        side_set_base: None,
        jmp_pin: None,
        shift_in: Shift {
            threshold: 32,
            right: false,
            auto: true,
        },
        shift_out: Shift::DEFAULT,
        join_tx: false,
        set_pins: None,
    }
}
