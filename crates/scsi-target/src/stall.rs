//! Reports of transfers that made no progress (TGT-30a).

use core::fmt;

use crate::phy::Phase;

/// A phase that made no progress for the PHY's timeout, with the bus as
/// the board read it then; shown as the log line of TGT-30a.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stall {
    pub id: u8,
    pub phase: Phase,
    /// Bytes of the transfer handshaken before it stopped; `None` when the
    /// PHY does not count them for this transfer.
    pub done: Option<usize>,
    pub length: usize,
    pub req: bool,
    pub ack: bool,
    pub atn: bool,
    /// DB0-DB7 (bit n asserted = DBn) in a phase where the initiator
    /// drives the data bus.
    pub data: Option<u8>,
}

impl fmt::Display for Stall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "No progress for 5 s at ID {}: {:?}, ",
            self.id, self.phase
        )?;
        match self.done {
            Some(done) => write!(f, "after {done} of {} bytes", self.length)?,
            None => write!(f, "{}-byte transfer", self.length)?,
        }
        let level = |on| if on { "asserted" } else { "released" };
        write!(
            f,
            "; REQ {}, ACK {}, ATN {}",
            level(self.req),
            level(self.ack),
            level(self.atn)
        )?;
        if let Some(d) = self.data {
            write!(f, ", data bus {d:02X}h")?;
        }
        Ok(())
    }
}
