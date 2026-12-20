//! The v2 Desktop initiator-mode receive program in the PIO simulator,
//! against a simulated target (docs/requirements/initiator.md, INI-014 to
//! INI-016).
//!
//! Pad levels are active low like the bus: an asserted line reads 0.

mod common;

use spork_pio::v2_desktop::{OACK_IACK, OCD_ISEL, OREQ_IREQ, initiator};

const REQ: u32 = 1 << OREQ_IREQ;
const ACK: u32 = 1 << OACK_IACK;
const CD: u32 = 1 << OCD_ISEL;
const SHIFT: u32 = spork_pio::v2_desktop::DATA_BASE as u32;

include!("common/initiator_body.rs");

#[test]
fn ini_016_receive_uses_the_board_pins() {
    // The program text names GPIO 19 for REQ.
    assert_eq!(OREQ_IREQ, 19);
    let (r, p) = (initiator::receive(), initiator::parity());
    assert_eq!(r.side_set_base, Some(OACK_IACK));
    assert_eq!((r.jmp_pin, p.jmp_pin), (Some(OCD_ISEL), Some(OCD_ISEL)));
    assert_eq!(p.in_base, 8, "DBP");
    assert_eq!((r.program.code.len(), p.program.code.len()), (7, 7));
}
