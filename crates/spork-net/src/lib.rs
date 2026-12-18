//! Network devices (`docs/requirements/tape-printer-network.md` section
//! 3): the DaynaPORT SCSI/Link command set ([`dayna`]), the receive and
//! transmit queues between the WiFi link and the SCSI bus ([`ring`]), the
//! split of received frames between the board's own network stack and
//! the host ([`split`], NET-51) and the list of scanned networks
//! ([`scan`], NET-34).

#![no_std]
#![allow(async_fn_in_trait)]

pub mod crc;
pub mod dayna;
pub mod ring;
pub mod scan;
pub mod split;

pub use dayna::{DaynaPort, Events, Link, NoEvents};
pub use ring::{Push, Ring};
pub use scan::{Entry, ScanList};
pub use split::{Board, Dest};
