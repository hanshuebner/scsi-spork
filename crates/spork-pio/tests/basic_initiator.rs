//! The Basic board's initiator-mode receive program in the PIO simulator,
//! against a simulated target (INI-014 to INI-016; HWB-3, HWB-5).
//!
//! Pad levels are active low like the bus: an asserted line reads 0.

mod common;

use spork_pio::basic::{ACK as ACK_PIN, CD as CD_PIN, REQ as REQ_PIN, initiator};

const REQ: u32 = 1 << REQ_PIN;
const ACK: u32 = 1 << ACK_PIN;
const CD: u32 = 1 << CD_PIN;
const SHIFT: u32 = spork_pio::basic::DATA_BASE as u32;

include!("common/initiator_body.rs");

#[test]
fn ini_016_hwb_5_receive_uses_the_basic_pins() {
    // The program text names GPIO 4 for REQ.
    assert_eq!(REQ_PIN, 4);
    let (r, p) = (initiator::receive(), initiator::parity());
    assert_eq!(r.side_set_base, Some(ACK_PIN));
    assert_eq!((r.jmp_pin, p.jmp_pin), (Some(CD_PIN), Some(CD_PIN)));
    assert_eq!((r.in_base, p.in_base), (16, 24), "DB0, DBP");
    assert_eq!((r.program.code.len(), p.program.code.len()), (7, 7));
}
