//! Synchronous DATA IN and DATA OUT with the Basic board's target programs
//! in the PIO simulator (TGT-27, TGT-28, TGT-37, TGT-38; HWB-5): the v2
//! Desktop rig on the Basic pins. One cycle is 6.67 ns (150 MHz).

mod common;

use spork_pio::basic::{ACK as ACK_PIN, REQ as REQ_PIN, target};

const REQ: u32 = 1 << REQ_PIN;
const ACK: u32 = 1 << ACK_PIN;
const SHIFT: u32 = spork_pio::basic::DATA_BASE as u32;

include!("common/sync_body.rs");
