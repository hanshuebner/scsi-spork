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

impl Selection {
    /// Decodes the selection data (bit n asserted = DBn) for the target IDs
    /// in `ids`, in configuration slot order. The first slot whose ID bit is
    /// set is selected (TGT-4); the other set bit is the initiator
    /// (TGT-16). `None` when no ID of ours is selected or more than two ID
    /// bits are set (TGT-16a).
    pub fn decode(data: u16, atn: bool, ids: &[u8]) -> Option<Selection> {
        if data.count_ones() > 2 {
            return None;
        }
        let target = *ids.iter().find(|&&id| id < 16 && data & (1 << id) != 0)?;
        let others = data & !(1 << target);
        let initiator = (others != 0).then(|| 15 - others.leading_zeros() as u8);
        Some(Selection {
            target,
            initiator,
            atn,
        })
    }
}

/// Host-dependent bus delays, in microseconds. As configuration values
/// (`BusFreeDelay`, `PhaseChangeDelay`, `DataPhaseDelay`) 0 selects the
/// automatic value.
///
/// The PHY measures each delay from the end of the previous phase, so
/// processing between phases counts towards it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct BusDelays {
    /// Before releasing the bus at the end of a connection (TGT-8).
    pub bus_free: u32,
    /// Before the first REQ of every new phase (TGT-23).
    pub phase_change: u32,
    /// Additionally before the first REQ of DATA IN and DATA OUT (TGT-24).
    pub data_phase: u32,
    /// Additionally before the REQ of the status byte: 1 ms under the
    /// quirk `ewsd-status-delay` (TGT-125).
    pub status: u32,
    /// Additionally before the REQ of a MESSAGE IN that follows the status
    /// byte: 10 µs under the quirk `xebec-status` (TGT-121).
    pub complete: u32,
}

impl BusDelays {
    /// The delays for a connection with a host in `mode`: configured
    /// values where non-zero, otherwise the SCSI-1 defaults in SCSI-1 mode
    /// and none in SCSI-2 mode.
    pub fn for_host(configured: BusDelays, mode: crate::HostMode) -> BusDelays {
        let scsi1 = mode == crate::HostMode::Scsi1;
        let pick = |value: u32, scsi1_default: u32| match value {
            0 if scsi1 => scsi1_default,
            v => v,
        };
        BusDelays {
            bus_free: pick(configured.bus_free, 2),
            phase_change: pick(configured.phase_change, 100),
            data_phase: pick(configured.data_phase, 400),
            status: configured.status,
            complete: configured.complete,
        }
    }
}

/// Whether a selection of `target` is still valid on the bus as sampled
/// just before BSY (TGT-12, TGT-16a): SEL asserted, the target's ID bit
/// asserted, at most two ID bits, and with `check_parity` odd parity.
/// `levels` holds the line levels of DB0–DB7 in bits 0–7 and DBP in bit 8,
/// 1 meaning negated (`scsi_core::bus`).
pub fn selection_valid(sel: bool, levels: u16, target: u8, check_parity: bool) -> bool {
    let data = scsi_core::bus::byte_of(levels);
    sel && target < 8
        && data & (1 << target) != 0
        && data.count_ones() <= 2
        && (!check_parity || scsi_core::bus::parity_ok(levels))
}

/// `SelectionDelay` value that selects the automatic delay (TGT-13).
pub const SELECTION_DELAY_AUTO: u8 = 255;

/// Selection delay under the quirk `xebec-selection` (TGT-120).
pub const XEBEC_SELECTION_DELAY_US: u32 = 1000;

/// How long after BSY the target waits for SEL to be released before it
/// proceeds anyway under the quirk `xebec-selection` (TGT-14, TGT-120),
/// in milliseconds.
pub const XEBEC_SEL_HOLD_MS: u32 = 10;

/// Time from detecting a selection to asserting BSY (TGT-13), in
/// microseconds. `last_mode` is the host mode of the previous selection,
/// `None` after power-on and bus reset. The automatic value is 0, or with
/// `scsi1_delay` (quirk `scsi1-selection-delay`, QRK-202) 1 ms unless the
/// last host was a SCSI-2 one. `xebec` (quirk `xebec-selection`,
/// TGT-120) makes it 1 ms whatever the setting.
pub fn selection_delay_us(
    setting: u8,
    last_mode: Option<crate::HostMode>,
    scsi1_delay: bool,
    xebec: bool,
) -> u32 {
    if xebec {
        return XEBEC_SELECTION_DELAY_US;
    }
    match (setting, last_mode) {
        (SELECTION_DELAY_AUTO, Some(crate::HostMode::Scsi2)) => 0,
        (SELECTION_DELAY_AUTO, _) if scsi1_delay => 1000,
        (SELECTION_DELAY_AUTO, _) => 0,
        (ms, _) => u32::from(ms) * 1000,
    }
}

/// Bus operations of a target. Each call performs a whole phase:
/// handshakes, parity and synchronous timing are the PHY's business.
pub trait TargetPhy {
    /// Receives `buf.len()` bytes in an initiator-to-target phase
    /// (COMMAND, DATA OUT, MESSAGE OUT).
    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<(), BusError>;

    /// The position in its buffer of the first byte with bad parity, after
    /// a [`TargetPhy::receive`] that ended with [`BusError::Parity`].
    fn parity_error_at(&self) -> usize {
        0
    }

    /// Sends `data` in a target-to-initiator phase (DATA IN, STATUS,
    /// MESSAGE IN).
    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<(), BusError>;

    /// Current state of ATN.
    fn atn(&self) -> bool;

    /// Applies a synchronous agreement for DATA phases; offset 0 is
    /// asynchronous. `width_exponent` 1 selects 16-bit transfers.
    fn set_transfer_mode(&mut self, period: u8, offset: u8, width_exponent: u8);

    /// Sets the host-dependent delays for the current connection.
    fn set_delays(&mut self, delays: BusDelays);

    /// The DATA OUT phase about to start carries `bytes` in all, received
    /// with one or more [`TargetPhy::receive`] calls; a PHY may receive
    /// ahead of the calls.
    fn expect_data_out(&mut self, _bytes: usize) {}

    /// Waits the bus free delay, releases all signals and goes to BUS FREE.
    async fn release(&mut self);
}
