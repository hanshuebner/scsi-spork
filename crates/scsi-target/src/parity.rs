//! Reports of parity errors in bytes received from the initiator
//! (TGT-147a).

use core::fmt;

use scsi_core::Cdb;

use crate::phy::{BusDelays, BusError, Phase, TargetPhy};

/// A parity error with its place, shown as the log line of TGT-147a.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParityError {
    pub id: u8,
    /// `None` for a selection without an initiator ID.
    pub initiator: Option<u8>,
    pub phase: Phase,
    /// Operation code and block address of the command; `None` before a
    /// whole CDB was received.
    pub command: Option<(u8, Option<u64>)>,
    /// Position of the first bad byte in the transfer, from 0.
    pub offset: usize,
    pub length: usize,
}

impl fmt::Display for ParityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Parity error at ID {} from ", self.id)?;
        match self.initiator {
            Some(i) => write!(f, "initiator {i}")?,
            None => f.write_str("an unknown initiator")?,
        }
        write!(f, ": {:?}, ", self.phase)?;
        if let Some((opcode, block)) = self.command {
            write!(f, "command {opcode:02X}h ")?;
            if let Some(b) = block {
                write!(f, "block {b}, ")?;
            }
        }
        write!(f, "byte {} of {}", self.offset, self.length)
    }
}

impl ParityError {
    /// Writes the line to the logs.
    #[cold]
    #[inline(never)]
    pub(crate) fn log(&self) {
        #[cfg(feature = "defmt")]
        defmt::warn!("{}", defmt::Display2Format(self));
        #[cfg(feature = "text-log")]
        spork_log::hook::emit(spork_log::Level::Warn, format_args!("{self}"));
        #[cfg(feature = "mock")]
        crate::mock::record_parity_error(*self);
    }
}

/// The PHY during one command: logs the parity errors of its DATA OUT
/// phase with the command they hit.
pub(crate) struct CommandPhy<'a, P> {
    pub phy: &'a mut P,
    pub id: u8,
    pub initiator: Option<u8>,
    pub cdb: Cdb<'a>,
    /// DATA OUT bytes received so far.
    pub received: usize,
    /// DATA OUT bytes the command announced.
    pub expected: usize,
}

impl<P: TargetPhy> TargetPhy for CommandPhy<'_, P> {
    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<(), BusError> {
        let r = self.phy.receive(phase, buf).await;
        if phase == Phase::DataOut {
            if r == Err(BusError::Parity) {
                let end = self.received.saturating_add(buf.len());
                ParityError {
                    id: self.id,
                    initiator: self.initiator,
                    phase,
                    command: Some((self.cdb.opcode(), self.cdb.block_address())),
                    offset: self.received.saturating_add(self.phy.parity_error_at()),
                    length: self.expected.max(end),
                }
                .log();
            }
            self.received = self.received.saturating_add(buf.len());
        }
        r
    }

    fn parity_error_at(&self) -> usize {
        self.phy.parity_error_at()
    }

    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<(), BusError> {
        self.phy.send(phase, data).await
    }

    fn atn(&self) -> bool {
        self.phy.atn()
    }

    fn set_transfer_mode(&mut self, period: u8, offset: u8, width_exponent: u8) {
        self.phy.set_transfer_mode(period, offset, width_exponent);
    }

    fn set_delays(&mut self, delays: BusDelays) {
        self.phy.set_delays(delays);
    }

    fn expect_data_out(&mut self, bytes: usize) {
        self.expected = self.received.saturating_add(bytes);
        self.phy.expect_data_out(bytes);
    }

    async fn release(&mut self) {
        self.phy.release().await;
    }
}
