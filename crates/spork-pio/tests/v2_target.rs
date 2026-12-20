//! The v2 Desktop target-mode PIO programs in the PIO simulator, against a
//! simulated initiator (docs/requirements/target-core.md, sections 3 and 5).
//!
//! One simulator cycle is one PIO clock at `PIO_MAX_HZ` (6.67 ns). Pad
//! levels are active low like the bus: an asserted line reads 0.

mod common;

use spork_pio::v2_desktop::{OACK_IACK, OCD_ISEL, OMSG_IBSY, OREQ_IREQ, target};

const REQ: u32 = 1 << OREQ_IREQ;
const ACK: u32 = 1 << OACK_IACK;
const SEL: u32 = 1 << OCD_ISEL;
const BSY: u32 = 1 << OMSG_IBSY;
const SHIFT: u32 = spork_pio::v2_desktop::DATA_BASE as u32;

include!("common/target_body.rs");
