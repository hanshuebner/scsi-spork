//! Synchronous DATA IN and DATA OUT with the v2 target programs in the PIO
//! simulator (docs/requirements/target-core.md, TGT-27, TGT-28, TGT-37,
//! TGT-38).
//!
//! The rig mirrors the firmware: SM0 runs `sync_req` with its delays
//! patched for the period, SM1 runs `sync_ack` with the input synchronizers
//! of the data pins and ACK bypassed, and two DMA channels paced by SM1's
//! RX FIFO move one SM1 word out (to the buffer or nowhere) and one word
//! into SM0 (data or a token) per ACK, after `offset` words preloaded into
//! SM0. One cycle is 6.67 ns (150 MHz).

mod common;

use spork_pio::v2_desktop::{OACK_IACK, OREQ_IREQ, target};

const REQ: u32 = 1 << OREQ_IREQ;
const ACK: u32 = 1 << OACK_IACK;
const SHIFT: u32 = spork_pio::v2_desktop::DATA_BASE as u32;

include!("common/sync_body.rs");
