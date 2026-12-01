//! The bus PHY seen from the target engine.

/// Information transfer phases (SCSI-2 6.1.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Phase {
    DataOut,
    DataIn,
    Command,
    Status,
    MessageOut,
    MessageIn,
}

/// Why a phase did not complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum BusError {
    /// RST was asserted; the engine abandons the selection.
    Reset,
    /// A byte received from the initiator failed the parity check.
    Parity,
    /// The initiator stopped responding within the PHY's timeout.
    Timeout,
}

/// A selection of one of our target IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Selection {
    pub target: u8,
    /// Initiator ID from the selection data; `None` for a SCSI-1 selection
    /// that carries only the target ID.
    pub initiator: Option<u8>,
    /// ATN was asserted with the selection.
    pub atn: bool,
}

/// Bus operations of a target. Each call performs a whole phase:
/// handshakes, parity and synchronous timing are the PHY's business.
pub trait TargetPhy {
    /// Receives `buf.len()` bytes in an initiator-to-target phase
    /// (COMMAND, DATA OUT, MESSAGE OUT).
    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<(), BusError>;

    /// Sends `data` in a target-to-initiator phase (DATA IN, STATUS,
    /// MESSAGE IN).
    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<(), BusError>;

    /// Current state of ATN.
    fn atn(&self) -> bool;

    /// Applies a synchronous agreement for DATA phases; offset 0 is
    /// asynchronous. `width_exponent` 1 selects 16-bit transfers.
    fn set_transfer_mode(&mut self, period: u8, offset: u8, width_exponent: u8);

    /// Releases all signals and goes to BUS FREE.
    async fn release(&mut self);
}
