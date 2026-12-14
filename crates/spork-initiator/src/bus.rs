//! The bus as the initiator sees it (INI-010 to INI-019).
//!
//! A board implements [`InitiatorBus`] with its pins and timing; the
//! command layer above drives it phase by phase. The methods carry the
//! bus-level rules the requirements give for each step, so a board
//! implementation and the host simulation behave alike.

pub use scsi_target::{BusError, Phase};

/// What the bus shows when the initiator waits for the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Next {
    /// REQ asserted in this phase, confirmed by two samples (INI-012).
    Phase(Phase),
    /// BSY, REQ and the phase lines negated (INI-013).
    BusFree,
}

/// The initiator's view of the bus.
pub trait InitiatorBus {
    /// Selects `target` as `initiator` (INI-010): waits for bus free,
    /// asserts BSY, yields to any other device on the data bus, asserts
    /// SEL with ATN when `atn` (and the board has it), puts both IDs on
    /// the bus and waits up to 250 ms for BSY, with the selection
    /// time-out procedure of SCSI-2 6.1.3.1 b). `Ok(false)` means no
    /// response, or another device was on the bus.
    async fn select(&mut self, target: u8, initiator: u8, atn: bool) -> Result<bool, BusError>;

    /// Waits for the target's next request (INI-012) or bus free
    /// (INI-013).
    async fn next(&mut self) -> Result<Next, BusError>;

    /// Receives bytes in `phase` while the target requests them, at most
    /// `buf.len()` (INI-014, INI-016); ends when the phase changes or the
    /// buffer is full and returns the count. A parity error, when the
    /// check is on (INI-015), is `Err(BusError::Parity)`.
    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<usize, BusError>;

    /// Receives one MESSAGE IN byte. `atn` is asked with the byte while
    /// ACK is still asserted; when it says so, ATN is asserted before ACK
    /// is released, so the target goes to MESSAGE OUT next (INI-021).
    /// Boards without an ATN output ignore it (INI-100).
    async fn message_in(&mut self, atn: &mut dyn FnMut(u8) -> bool) -> Result<u8, BusError>;

    /// Sends bytes in `phase` while the target requests them; returns the
    /// count, fewer when the target left the phase (INI-014).
    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<usize, BusError>;

    /// Sets ATN; no effect on boards without an ATN output (INI-100).
    fn set_atn(&mut self, on: bool);

    /// The board drives ATN (INI-100: v2 boards do not).
    fn has_atn(&self) -> bool;

    /// The bus reset of INI-018. `false` on boards without an RST driver,
    /// which release the bus and wait for bus free instead.
    async fn reset(&mut self) -> bool;

    /// Releases everything and waits for bus free (INI-019): bytes the
    /// target still requests are read and dropped, for up to 10 s; the
    /// count of them is returned. `Err(BusError::Timeout)` when BSY stays
    /// asserted past 10 s.
    async fn wait_bus_free(&mut self) -> Result<u32, BusError>;

    /// Waits `ms` milliseconds, keeping the board's other duties served.
    async fn delay_ms(&mut self, ms: u32);

    /// Waits `ms` milliseconds between two probes, where nothing of the
    /// imaging is in progress: the board may serve its web interface
    /// meanwhile (INI-007).
    async fn idle_ms(&mut self, ms: u32) {
        self.delay_ms(ms).await;
    }

    /// Milliseconds since some fixed point, for rates and time-outs.
    fn now_ms(&self) -> u64;
}
