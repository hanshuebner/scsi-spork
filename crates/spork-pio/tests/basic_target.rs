//! The Basic board's target-mode PIO programs in the PIO simulator, against
//! a simulated initiator (docs/requirements/target-core.md, sections 3 and
//! 5; HWB-3, HWB-5): the v2 Desktop tests on the Basic pins, with DB0–DB7
//! and DBP on GPIO 16–24.

mod common;

use spork_pio::basic::{ACK as ACK_PIN, BSY_IN, REQ as REQ_PIN, SEL_IN, target};

const REQ: u32 = 1 << REQ_PIN;
const ACK: u32 = 1 << ACK_PIN;
const SEL: u32 = 1 << SEL_IN;
const BSY: u32 = 1 << BSY_IN;
const SHIFT: u32 = spork_pio::basic::DATA_BASE as u32;

include!("common/target_body.rs");

#[test]
fn hwb_5_target_programs_use_the_basic_pins() {
    use spork_pio::basic::{DATA_BASE, DATA_COUNT};
    for p in [target::send(), target::sync_req()] {
        assert_eq!(p.out_pins, Some((DATA_BASE, DATA_COUNT)));
        assert_eq!(p.side_set_base, Some(REQ_PIN));
    }
    for p in [target::receive(), target::sync_ack()] {
        assert_eq!(p.in_base, DATA_BASE);
        assert_eq!(p.jmp_pin, Some(ACK_PIN));
    }
    let s = target::select();
    assert_eq!((s.in_base, s.jmp_pin), (DATA_BASE, Some(BSY_IN)));
}

#[test]
fn hwb_5_receive_words_carry_the_byte_in_bits_0_to_8() {
    // The receive program copies 32 inputs from DB0 on; the GPIOs above DBP
    // (the SD card here) land in bits 9 and up and leave the byte alone.
    use spork_pio::basic::SD_CLK;
    let mut pio = Pio::new();
    let (l, cfg) = load(&mut pio, &target::receive());
    pio.set_pins(REQ, true);
    pio.set_pindirs(REQ, true);
    pio.start(1, cfg, l.origin);
    pio.push(1, 0);
    let mut word = None;
    let mut ack = false;
    for _ in 0..2000 {
        let pads = pio.pads(IDLE);
        if asserted(pads, REQ) {
            ack = true;
        }
        let mut ext = IDLE & !DATA & !(1 << SD_CLK) | u32::from(bus::to_levels(0xA5)) << SHIFT;
        if ack {
            ext &= !ACK;
        }
        pio.step(ext);
        word = word.or(pio.pull(1));
    }
    let w = word.expect("one word");
    assert_eq!((w & u32::from(bus::WORD_MASK)) as u16, bus::to_levels(0xA5));
    assert_eq!(bus::from_levels(w as u16), Some(0xA5));
}
