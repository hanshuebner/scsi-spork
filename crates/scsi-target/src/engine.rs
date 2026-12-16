//! Selection handling, messages and generic command dispatch.

use scsi_core::cdb::standard_length;
use scsi_core::inquiry::{UNSUPPORTED_LUN, device_type};
use scsi_core::message::{self, Length, Message, code};
use scsi_core::sense::{OMTI_TAPE_LEN, asc};
use scsi_core::{Asc, Cdb, Sense, SenseKey, Status, opcode};

use crate::diag::{self, TRANSLATE_LEN};
use crate::mode::{self, ModeParameters, SelectRequest, SenseRequest};
use crate::parity::{CommandPhy, ParityError};
use crate::phy::{BusDelays, BusError, Phase, Selection, TargetPhy};
use crate::unit::{CommandError, CommandSet, Context, DataPhase, LogicalUnit, SENSE_DATA_MAX};

/// Initiator slots: IDs 0–15 plus one for selections without an initiator ID.
const SLOTS: usize = 17;
const UNIDENTIFIED: usize = 16;

/// Host protocol level, decided per selection (TGT-20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum HostMode {
    Scsi1,
    Scsi2,
}

/// Fastest synchronous transfer the PHY honors (TGT-37, TGT-38, TGT-43).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct SyncLimits {
    /// Smallest transfer period factor (×4 ns).
    pub min_period: u8,
    pub max_offset: u8,
    /// 0 = 8 bit, 1 = 16 bit.
    pub max_width_exponent: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct TargetConfig {
    pub id: u8,
    /// `None` keeps every transfer asynchronous (TGT-36).
    pub sync: Option<SyncLimits>,
    /// SCSI-2 features enabled (`EnableSCSI2`).
    pub scsi2: bool,
    /// Report pending unit attentions (`EnableUnitAttention`, TGT-87).
    pub report_unit_attention: bool,
    /// Configured bus delays; 0 selects the automatic value.
    pub delays: BusDelays,
}

/// Quirks of the target core (`quirks.md`); each one off is the standard
/// behaviour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CoreQuirks {
    /// QRK-302: reset unit attentions carry `29/01`, `29/02`, `29/03`.
    pub reset_ascq: bool,
    /// QRK-203: SCSI-1 mode INQUIRY reports SCSI-2 version and features.
    pub inquiry_scsi2_features: bool,
    /// QRK-401: MODE SELECT accepts and ignores what it cannot change.
    pub lenient_mode_select: bool,
    /// QRK-402: MODE SENSE PC = 2 and 3 return the current values.
    pub mode_saved_current: bool,
    /// QRK-801: a first CDB byte 1Fh is the ICD prefix.
    pub icd_prefix: bool,
    /// QRK-103 `xebec-sense`: REQUEST SENSE in the Xebec S1420 layout
    /// (TGT-84).
    pub xebec_sense: bool,
    /// QRK-102 `omti-sense`: REQUEST SENSE in the OMTI 5000 layout
    /// (TGT-85).
    pub omti_sense: bool,
    /// QRK-102 `omti-status-id`: the LUN in status byte bits 6-5
    /// (TGT-117).
    pub omti_status_id: bool,
    /// QRK-102 `omti-link`: a linked command that ends GOOD returns to
    /// COMMAND without status and message (TGT-118).
    pub omti_link: bool,
    /// QRK-103 `xebec-status`: the Xebec completion status byte, no linked
    /// commands (TGT-121).
    pub xebec_status: bool,
    /// QRK-103 `xebec-no-atn`: ATN is ignored, at selection and during
    /// the connection (TGT-122a).
    pub xebec_no_atn: bool,
    /// QRK-105 `x68000-tur`: TEST UNIT READY with CDB byte 1 = 28h or 03h
    /// (TGT-124).
    pub x68000_tur: bool,
    /// QRK-106 `ewsd-status-delay`: 1 ms before the status byte (TGT-125).
    pub ewsd_status_delay: bool,
    /// QRK-106 `ewsd-unit-attention`: one unit attention per power cycle,
    /// reported under `no-unit-attention` too (TGT-126).
    pub ewsd_unit_attention: bool,
    /// QRK-106 `sense-22`: REQUEST SENSE returns 22 bytes (TGT-127).
    pub sense_22: bool,
    /// QRK-204 `wdtr-keeps-sync`: a WDTR that keeps the width at 8 bits
    /// after an SDTR in the same connection keeps the synchronous
    /// agreement (TGT-44). The configuration turns it on by default
    /// (QRK-1b).
    pub wdtr_keeps_sync: bool,
}

/// OMTI Define Flexible Disk Format, whose control byte `omti-link` reads
/// as 0 (TGT-118).
const OMTI_DEFINE_FLEXIBLE_DISK_FORMAT: u8 = 0xC0;

/// Delay before the status byte under `ewsd-status-delay` (TGT-125).
const EWSD_STATUS_DELAY_US: u32 = 1000;

/// Delay between the Xebec status byte and COMMAND COMPLETE (TGT-121).
const XEBEC_COMPLETE_DELAY_US: u32 = 10;

/// Sense data length under `sense-22` (TGT-82, TGT-127).
const SENSE_22_LEN: usize = 22;

/// How a MESSAGE OUT phase ended.
enum Flow {
    Continue,
    BusFree,
}

/// A message the target sent in MESSAGE IN, kept so that MESSAGE PARITY
/// ERROR can have it sent again (TGT-51).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sent {
    /// An SDTR reply with the agreement it stands for (TGT-40).
    Sdtr(u8, u8),
    /// A WDTR reply with the width it stands for (TGT-44a).
    Wdtr(u8),
    /// Any other single-byte message.
    Byte(u8),
}

impl Sent {
    fn bytes(self, out: &mut [u8; 5]) -> &[u8] {
        match self {
            Sent::Sdtr(p, o) => {
                *out = message::sdtr(p, o);
                &out[..5]
            }
            Sent::Wdtr(w) => {
                out[..4].copy_from_slice(&message::wdtr(w));
                &out[..4]
            }
            Sent::Byte(b) => {
                out[0] = b;
                &out[..1]
            }
        }
    }
}

/// Retransmissions of an SDTR or WDTR reply after MESSAGE PARITY ERROR
/// (TGT-40, TGT-44a).
const NEGOTIATION_RETRIES: u8 = 2;

/// Synchronous and wide agreement with one initiator (TGT-42).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Agreement {
    period: u8,
    offset: u8,
    width: u8,
}

/// Initiator slots of [`Agreements`]: IDs 0 to 15 and a selection
/// without an initiator ID.
pub const AGREEMENT_SLOTS: usize = SLOTS;

/// A target's transfer agreements, to carry over a firmware restart
/// (TGT-42a): period, offset and width exponent per initiator slot, and
/// the slot that negotiated last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Agreements {
    pub modes: [[u8; 3]; AGREEMENT_SLOTS],
    pub agreed_by: Option<u8>,
}

impl Default for Agreements {
    fn default() -> Self {
        Self {
            modes: [[0; 3]; AGREEMENT_SLOTS],
            agreed_by: None,
        }
    }
}

/// A reservation of the target (TGT-92).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reservation {
    /// The initiator slot the target is reserved for.
    holder: usize,
    /// The initiator slot that made the reservation.
    requester: usize,
    third_party: bool,
}

/// What a target has done since it was set up, for the status view
/// (WEB-80, WEB-84). Each command updates it once; data bytes are counted
/// as the logical unit moves them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    pub commands: u32,
    /// Commands that ended with CHECK CONDITION.
    pub checks: u32,
    /// Those of them whose sense key reports a fault: medium or hardware
    /// error, aborted command, copy aborted, volume overflow, miscompare
    /// (WEB-84).
    pub faults: u32,
    /// Operation code of the last command.
    pub last_opcode: u8,
    /// Bytes sent to the initiators in DATA IN.
    pub bytes_in: u64,
    /// Bytes received from the initiators in DATA OUT.
    pub bytes_out: u64,
    /// One bit per initiator ID that selected the target.
    pub initiators: u16,
}

/// One emulated target with its logical unit and per-initiator state.
pub struct Target<L> {
    config: TargetConfig,
    unit: L,
    sense: [Option<Sense>; SLOTS],
    unit_attention: [Option<Asc>; SLOTS],
    reservation: Option<Reservation>,
    /// Page sent by each initiator's last SEND DIAGNOSTIC with SelfTest
    /// clear: page code and up to the translate page's length (TGT-106).
    diagnostic: [Option<[u8; TRANSLATE_LEN]>; SLOTS],
    /// Transfer agreement per initiator slot (TGT-42).
    agreements: [Agreement; SLOTS],
    /// The message the target sent last in the current MESSAGE IN, until
    /// the initiator accepts it (TGT-51).
    last_in: Option<Sent>,
    /// Retransmissions of the pending SDTR or WDTR reply (TGT-40).
    retries: u8,
    /// INITIATOR DETECTED ERROR arrived for the current command (TGT-51a).
    initiator_error: bool,
    /// The initiator slot whose SDTR or WDTR set the transfer mode
    /// (OQ-WEB-10); `None` before any negotiation.
    agreed_by: Option<u8>,
    /// The initiator slot of the current connection.
    connection: u8,
    /// An SDTR exchange took place in the current connection
    /// (`wdtr-keeps-sync`, QRK-204).
    sdtr_in_connection: bool,
    activity: Activity,
    mode: HostMode,
    /// VMS quirk (`Quirks = 8`): INQUIRY allocation length 255 is served
    /// as 254 (TGT-99, TGT-123).
    vms: bool,
    /// AS/400 quirk: queue tag messages are accepted and the tag discarded
    /// (TGT-55), and reset unit attentions are `29/01` (TGT-155).
    as400: bool,
    /// SASI target mode (SAS-1): SCSI-1 host mode and non-extended sense.
    sasi: bool,
    /// The one unit attention of the power cycle has been reported
    /// (`ewsd-unit-attention`, TGT-126).
    ewsd_reported: bool,
    /// Per initiator slot, the failing command of the current sense data
    /// for the 4-byte sense layouts (TGT-84a), packed by [`failure`].
    failure: [u32; SLOTS],
    quirks: CoreQuirks,
    /// `MapLunsToIDs` (TGT-68): one bit per configured target ID that a
    /// non-zero LUN redirects to; 0 when off.
    lun_map: u16,
    /// LUNs 1 to 7 of this ID that targets of their own serve (TGT-2), as
    /// bits.
    luns: u8,
    /// The LUN this target serves: 0, or 1 to 7 for a LUN of its own
    /// (TGT-2).
    lun: u8,
    /// A command this connection hands to the target of its LUN (TGT-2a,
    /// TGT-68).
    handoff: Option<Handoff>,
}

/// A command one target received for a LUN that another target serves:
/// a LUN of the same ID (TGT-2a), or the ID that `MapLunsToIDs` maps it to
/// (TGT-68). The caller runs it there with [`Target::run_handoff`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handoff {
    /// The target ID that executes the command.
    pub id: u8,
    /// The LUN of that ID: 0 for `MapLunsToIDs`.
    pub lun: u8,
    cdb: [u8; 16],
    len: u8,
}

impl<L: LogicalUnit> Target<L> {
    pub fn new(config: TargetConfig, unit: L) -> Self {
        Self {
            config,
            unit,
            sense: [None; SLOTS],
            unit_attention: [Some(asc::POWER_ON_RESET_OR_BUS_DEVICE_RESET); SLOTS],
            reservation: None,
            diagnostic: [None; SLOTS],
            agreements: [Agreement::default(); SLOTS],
            last_in: None,
            retries: 0,
            initiator_error: false,
            agreed_by: None,
            connection: UNIDENTIFIED as u8,
            sdtr_in_connection: false,
            activity: Activity::default(),
            mode: HostMode::Scsi1,
            vms: false,
            as400: false,
            sasi: false,
            ewsd_reported: false,
            failure: [0; SLOTS],
            quirks: CoreQuirks::default(),
            lun_map: 0,
            luns: 0,
            lun: 0,
            handoff: None,
        }
    }

    /// The LUNs 1 to 7 of this ID that targets of their own serve (TGT-2),
    /// as bits; a command for one of them is handed on (TGT-2a), and
    /// REPORT LUNS lists them (TGT-112). The LUN targets get the same
    /// bits: a command handed to them is not handed on again.
    pub fn set_luns(&mut self, luns: u8) {
        self.luns = luns & 0xFE;
    }

    /// Makes this target LUN `lun` of its ID (TGT-2); its commands come
    /// from the ID's LUN 0 target (TGT-2a).
    pub fn set_lun(&mut self, lun: u8) {
        self.lun = lun;
    }

    /// The LUN this target serves.
    pub fn lun(&self) -> u8 {
        self.lun
    }

    /// `MapLunsToIDs` (TGT-68): a command for LUN n ≠ 0 runs on target ID
    /// n with LUN 0 when bit n of `ids` is set; `ids` holds the configured
    /// target IDs, 0 turns the mapping off.
    pub fn set_lun_map(&mut self, ids: u16) {
        self.lun_map = ids;
    }

    /// The command the last [`Target::run`] handed on (TGT-68). The
    /// connection is still open: the caller runs it on the target of
    /// [`Handoff::id`] with [`Target::run_handoff`].
    pub fn take_handoff(&mut self) -> Option<Handoff> {
        self.handoff.take()
    }

    /// Sets the core quirks (`quirks.md`). Called after [`Target::new`],
    /// before the first selection: the power-on unit attention follows
    /// `reset_ascq`.
    pub fn set_quirks(&mut self, quirks: CoreQuirks) {
        self.quirks = quirks;
        let power_on = self.reset_asc(asc::POWER_ON_OCCURRED);
        for ua in self.unit_attention.iter_mut().flatten() {
            if ua.asc == 0x29 {
                *ua = power_on;
            }
        }
    }

    /// The core quirks in effect.
    pub fn quirks(&self) -> CoreQuirks {
        self.quirks
    }

    /// The unit attention for a reset whose SPC-2 code is `spc2`: `29/00`
    /// (TGT-86), the SPC-2 code with `reset-ascq` (QRK-302), `29/01` on
    /// the AS/400 (TGT-155), `29/00` on an EWSD optical memory device
    /// (TGT-126).
    fn reset_asc(&self, spc2: Asc) -> Asc {
        let ewsd_mo = self.quirks.ewsd_unit_attention
            && self.unit.inquiry().device_type == device_type::OPTICAL_MEMORY;
        if self.as400 {
            asc::POWER_ON_OCCURRED
        } else if self.quirks.reset_ascq && !ewsd_mo {
            spc2
        } else {
            asc::POWER_ON_RESET_OR_BUS_DEVICE_RESET
        }
    }

    /// Turns the VMS quirk on or off (TGT-99, TGT-123).
    pub fn set_vms_quirk(&mut self, on: bool) {
        self.vms = on;
    }

    /// Turns SASI target mode on or off (SAS-1, SAS-1a); configuration
    /// alone selects it.
    pub fn set_sasi(&mut self, on: bool) {
        self.sasi = on;
    }

    /// Turns the AS/400 quirk on or off (TGT-55, TGT-155).
    pub fn set_as400_quirk(&mut self, on: bool) {
        self.as400 = on;
        self.set_quirks(self.quirks);
    }

    pub fn id(&self) -> u8 {
        self.config.id
    }

    /// The configuration the target was set up with.
    pub fn config(&self) -> &TargetConfig {
        &self.config
    }

    pub fn unit(&self) -> &L {
        &self.unit
    }

    pub fn unit_mut(&mut self) -> &mut L {
        &mut self.unit
    }

    /// Synchronous period, offset and width exponent agreed with the
    /// initiator that negotiated last ([`Target::agreed_by`]).
    pub fn transfer_mode(&self) -> (u8, u8, u8) {
        let a = self
            .agreed_by
            .map_or(Agreement::default(), |s| self.agreements[usize::from(s)]);
        (a.period, a.offset, a.width)
    }

    /// The agreement with initiator `initiator` (`None`: unidentified).
    pub fn transfer_mode_with(&self, initiator: Option<u8>) -> (u8, u8, u8) {
        let a = self.agreements[slot_of(initiator)];
        (a.period, a.offset, a.width)
    }

    /// The initiator that negotiated the transfer mode: its ID, or 16 for
    /// a selection without an initiator ID; `None` while the target runs
    /// asynchronous without negotiation (WEB-83, OQ-WEB-10).
    pub fn agreed_by(&self) -> Option<u8> {
        self.agreed_by
    }

    /// The transfer agreements of every initiator (TGT-42a).
    pub fn agreements(&self) -> Agreements {
        Agreements {
            modes: self.agreements.map(|a| [a.period, a.offset, a.width]),
            agreed_by: self.agreed_by,
        }
    }

    /// Takes over agreements the initiators still hold from before a
    /// firmware restart (TGT-42a).
    pub fn restore_agreements(&mut self, saved: &Agreements) {
        for (a, &[period, offset, width]) in self.agreements.iter_mut().zip(&saved.modes) {
            *a = Agreement {
                period,
                offset,
                width,
            };
        }
        self.agreed_by = saved.agreed_by.filter(|&s| usize::from(s) < SLOTS);
    }

    /// The command counters and the initiators seen (WEB-80, WEB-84).
    pub fn activity(&self) -> &Activity {
        &self.activity
    }

    /// RST was asserted on the bus (TGT-32, TGT-86).
    pub fn bus_reset(&mut self) {
        self.hard_reset(self.reset_asc(asc::SCSI_BUS_RESET_OCCURRED));
    }

    /// Queues a unit attention for every initiator, e.g. a medium change.
    pub fn post_unit_attention(&mut self, a: Asc) {
        self.unit_attention = [Some(a); SLOTS];
    }

    fn hard_reset(&mut self, reason: Asc) {
        for ua in &mut self.unit_attention {
            if *ua != Some(asc::POWER_ON_OCCURRED) {
                *ua = Some(reason);
            }
        }
        self.sense = [None; SLOTS];
        self.reservation = None;
        self.agreements = [Agreement::default(); SLOTS];
        self.last_in = None;
        self.agreed_by = None;
        self.unit.reset();
        self.unit.device_reset();
    }

    /// Runs one selection from the end of the selection phase to bus free.
    /// Returns the bus error that ended the connection early; on
    /// [`BusError::Reset`] this target has already been reset and the caller
    /// resets the other targets (TGT-32).
    pub async fn run<P: TargetPhy>(&mut self, phy: &mut P, sel: Selection) -> Result<(), BusError> {
        let sel = self.seen(sel);
        let a = self.agreements[slot_of(sel.initiator)];
        phy.set_transfer_mode(a.period, a.offset, a.width);
        self.last_in = None;
        self.sdtr_in_connection = false;
        self.handoff = None;
        let result = self.connected(phy, sel).await;
        match result {
            Err(BusError::Reset) => self.bus_reset(),
            // TGT-68: the connection continues on the handoff's target.
            Ok(()) if self.handoff.is_some() => {}
            Ok(()) | Err(_) => phy.release().await,
        }
        result
    }

    /// Runs a command another target of the selection handed on (TGT-68)
    /// as LUN 0 of this target, with this target's sense, unit attention
    /// and reservation state, to bus free. The transfer agreement stays
    /// the selected target's.
    pub async fn run_handoff<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        sel: Selection,
        h: Handoff,
    ) -> Result<(), BusError> {
        let sel = self.seen(sel);
        self.last_in = None;
        self.sdtr_in_connection = false;
        self.handoff = None;
        let slot = self.begin(phy, sel);
        let result = self
            .commands(phy, slot, sel.initiator, Some(0), Some(h))
            .await;
        match result {
            Err(BusError::Reset) => self.bus_reset(),
            Ok(()) | Err(_) => phy.release().await,
        }
        result
    }

    /// The selection as this target takes it: under `xebec-no-atn`
    /// without ATN (TGT-122a).
    fn seen(&self, sel: Selection) -> Selection {
        Selection {
            atn: sel.atn && !self.quirks.xebec_no_atn,
            ..sel
        }
    }

    /// ATN as this target takes it (TGT-122a).
    fn atn<P: TargetPhy>(&self, phy: &P) -> bool {
        !self.quirks.xebec_no_atn && phy.atn()
    }

    async fn connected<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        sel: Selection,
    ) -> Result<(), BusError> {
        let slot = self.begin(phy, sel);
        let mut lun = None;
        if sel.atn {
            if let Flow::BusFree = self.message_out(phy, &mut lun).await? {
                return Ok(());
            }
        }
        self.commands(phy, slot, sel.initiator, lun, None).await
    }

    /// The connection state of a selection: initiator slot, host mode and
    /// bus delays (TGT-17 to TGT-24).
    fn begin<P: TargetPhy>(&mut self, phy: &mut P, sel: Selection) -> usize {
        let slot = slot_of(sel.initiator);
        self.connection = slot as u8;
        if slot != UNIDENTIFIED {
            self.activity.initiators |= 1 << slot;
        }
        self.mode = if sel.atn && self.config.scsi2 && !self.sasi {
            HostMode::Scsi2
        } else {
            HostMode::Scsi1
        };
        let mut delays = BusDelays::for_host(self.config.delays, self.mode);
        if self.quirks.ewsd_status_delay {
            delays.status = EWSD_STATUS_DELAY_US;
        }
        if self.quirks.xebec_status {
            delays.complete = XEBEC_COMPLETE_DELAY_US;
        }
        phy.set_delays(delays);
        // TGT-18: under `no-unit-attention` a selection without ATN drops
        // the pending unit attention; EWSD keeps it for its one report
        // (TGT-126).
        if !sel.atn && !self.config.report_unit_attention && !self.quirks.ewsd_unit_attention {
            self.unit_attention[slot] = None;
        }
        slot
    }

    /// Commands of a connection to bus free; `first` is a command another
    /// target received (TGT-68).
    async fn commands<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        slot: usize,
        initiator: Option<u8>,
        mut lun: Option<u8>,
        mut first: Option<Handoff>,
    ) -> Result<(), BusError> {
        loop {
            let mut buf = [0u8; 16];
            self.initiator_error = false;
            let handed = first.take();
            let mut garbled = false;
            let len = if let Some(h) = handed {
                buf = h.cdb;
                usize::from(h.len)
            } else {
                let len = match self.receive_cdb(phy, &mut buf).await {
                    Err(BusError::Parity) => {
                        // TGT-66: the LUN bits are all that is used of it.
                        garbled = true;
                        buf = [0, buf[1] & 0xE0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                        6
                    }
                    r => r?,
                };
                if self.atn(phy) {
                    if let Flow::BusFree = self.message_out(phy, &mut lun).await? {
                        return Ok(());
                    }
                }
                len
            };
            match initiator {
                _ if garbled => {}
                Some(from) => trace!(
                    "ID {} from {}: CDB {=[u8]:02x}",
                    self.config.id,
                    from,
                    &buf[..len]
                ),
                None => trace!(
                    "ID {} from an unknown initiator: CDB {=[u8]:02x}",
                    self.config.id,
                    &buf[..len]
                ),
            }
            let mut l = if handed.is_some() {
                0
            } else {
                lun.unwrap_or_else(|| Cdb::new(&buf[..len]).expect("length checked").cdb_lun())
            };
            // TGT-2a: a served LUN of this ID runs on its own target.
            if !garbled && l != 0 && l < 8 && self.luns & 1 << l != 0 {
                self.handoff = Some(Handoff {
                    id: self.config.id,
                    lun: l,
                    cdb: buf,
                    len: len as u8,
                });
                return Ok(());
            }
            // TGT-68: LUN n runs on target ID n as LUN 0.
            if !garbled && l != 0 && self.lun_map & 1 << l != 0 {
                if l == self.config.id {
                    l = 0;
                } else {
                    self.handoff = Some(Handoff {
                        id: l,
                        lun: 0,
                        cdb: buf,
                        len: len as u8,
                    });
                    return Ok(());
                }
            }
            let lun = l;
            let cdb = Cdb::new(&buf[..len]).expect("length checked");
            // TGT-118, TGT-121: control bytes that carry vendor options
            // read as 0.
            let plain = self.quirks.xebec_status
                || self.quirks.omti_link && buf[0] == OMTI_DEFINE_FLEXIBLE_DISK_FORMAT;
            let (link, flag) = if plain {
                (false, false)
            } else {
                (cdb.link(), cdb.flag())
            };
            let result = if garbled {
                Err(Sense::new(SenseKey::AbortedCommand, asc::SCSI_PARITY_ERROR).into())
            } else {
                let mut phy = CommandPhy {
                    phy: &mut *phy,
                    id: self.config.id,
                    initiator,
                    cdb,
                    received: 0,
                    expected: 0,
                };
                self.dispatch(&mut phy, slot, lun, &cdb, flag && !link)
                    .await
            };

            // TGT-51a: INITIATOR DETECTED ERROR during the command.
            if let Flow::BusFree = self.message_out_if_atn(phy, &mut Some(lun)).await? {
                return Ok(());
            }
            let result = match result {
                Ok(()) if self.initiator_error => Err(CommandError::Check(Sense::new(
                    SenseKey::AbortedCommand,
                    asc::INITIATOR_DETECTED_ERROR_MESSAGE_RECEIVED,
                ))),
                r => r,
            };
            let linked = link && result.is_ok();
            // TGT-118: a successful OMTI link skips STATUS and MESSAGE IN.
            if linked && self.quirks.omti_link {
                let a = &mut self.activity;
                a.commands = a.commands.wrapping_add(1);
                a.last_opcode = buf[0];
                self.last_in = None;
                continue;
            }
            let status = match result {
                Ok(()) if linked => Status::Intermediate,
                Ok(()) => Status::Good,
                Err(CommandError::Check(s)) => self.check(slot, s, &cdb),
                // `dispatch` resolves Unsupported; kept total for the type.
                Err(CommandError::Unsupported) => self.check(
                    slot,
                    Sense::new(
                        SenseKey::IllegalRequest,
                        asc::INVALID_COMMAND_OPERATION_CODE,
                    ),
                    &cdb,
                ),
                Err(CommandError::Status(s)) => s,
                // TGT-147: a DATA OUT parity error ends the command.
                Err(CommandError::Bus(BusError::Parity)) => self.check(
                    slot,
                    Sense::new(SenseKey::AbortedCommand, asc::SCSI_PARITY_ERROR),
                    &cdb,
                ),
                Err(CommandError::Bus(e)) => {
                    warning!(
                        "ID {}: CDB {=[u8]:02x} ended with bus error {}",
                        self.config.id,
                        &buf[..len],
                        e
                    );
                    return Err(e);
                }
            };
            let a = &mut self.activity;
            a.commands = a.commands.wrapping_add(1);
            if !garbled {
                a.last_opcode = buf[0];
            }
            if status == Status::CheckCondition {
                a.checks = a.checks.wrapping_add(1);
                if self.sense[slot].as_ref().is_some_and(|s| s.key.is_fault()) {
                    a.faults = a.faults.wrapping_add(1);
                }
                if let Some(s) = &self.sense[slot] {
                    trace!(
                        "ID {}: CHECK CONDITION, sense key {=u8:02x} ASC {=u8:02x} ASCQ {=u8:02x}, filemark {} EOM {} ILI {}, information {=u32}",
                        self.config.id,
                        s.key as u8,
                        s.asc.asc,
                        s.asc.ascq,
                        s.filemark,
                        s.eom,
                        s.ili,
                        s.information.unwrap_or(0)
                    );
                }
            }
            phy.send(Phase::Status, &[self.status_byte(status, lun, &cdb)])
                .await?;

            let complete = match (linked, flag) {
                (false, _) => code::COMMAND_COMPLETE,
                (true, false) => code::LINKED_COMMAND_COMPLETE,
                (true, true) => code::LINKED_COMMAND_COMPLETE_WITH_FLAG,
            };
            if let Flow::BusFree = self.message_out_if_atn(phy, &mut Some(lun)).await? {
                return Ok(());
            }
            self.send_message(phy, Sent::Byte(complete)).await?;
            // TGT-59: ATN at the ACK of COMMAND COMPLETE asks for MESSAGE
            // OUT before bus free; MESSAGE PARITY ERROR there sends it again.
            if let Flow::BusFree = self.message_out_if_atn(phy, &mut Some(lun)).await? {
                return Ok(());
            }
            self.last_in = None;
            if !linked {
                return Ok(());
            }
        }
    }

    /// Receives a CDB into `buf` and returns its length. A parity error
    /// ends the reception, in the first 6 bytes before any byte after them
    /// is requested (TGT-66).
    async fn receive_cdb<P: TargetPhy>(
        &self,
        phy: &mut P,
        buf: &mut [u8; 16],
    ) -> Result<usize, BusError> {
        self.receive_command(phy, buf, 0, 1, 6).await?;
        // TGT-63: the ICD prefix is discarded and the CDB follows.
        if buf[0] == ICD_PREFIX && self.quirks.icd_prefix {
            self.receive_command(phy, buf, 0, 1, 6).await?;
        }
        let len = standard_length(buf[0])
            .or_else(|| self.unit.vendor_cdb_length(buf[0]))
            .unwrap_or(6)
            .clamp(6, 16);
        self.receive_command(phy, buf, 1, 6, len).await?;
        if len > 6 {
            self.receive_command(phy, buf, 6, len, len).await?;
        }
        Ok(len)
    }

    /// Receives bytes `from` to `to` of a CDB of `len` bytes.
    async fn receive_command<P: TargetPhy>(
        &self,
        phy: &mut P,
        buf: &mut [u8; 16],
        from: usize,
        to: usize,
        len: usize,
    ) -> Result<(), BusError> {
        let r = phy.receive(Phase::Command, &mut buf[from..to]).await;
        if r == Err(BusError::Parity) {
            self.log_parity_error(Phase::Command, from + phy.parity_error_at(), len);
        }
        r
    }

    /// Logs a parity error outside a command's data phase (TGT-147a).
    fn log_parity_error(&self, phase: Phase, offset: usize, length: usize) {
        let slot = usize::from(self.connection);
        ParityError {
            id: self.config.id,
            initiator: (slot != UNIDENTIFIED).then_some(slot as u8),
            phase,
            command: None,
            offset,
            length,
        }
        .log();
    }

    /// The status byte for `status`: the standard code, with the LUN in
    /// bits 6-5 under `omti-status-id` (TGT-117), or the Xebec completion
    /// status under `xebec-status` (TGT-121).
    fn status_byte(&self, status: Status, lun: u8, cdb: &Cdb<'_>) -> u8 {
        if self.quirks.xebec_status {
            let error = if status == Status::Good { 0 } else { 0x02 };
            cdb.field(1, 1) as u8 & 0x60 | error
        } else if self.quirks.omti_status_id {
            status.code() | (lun & 0x03) << 5
        } else {
            status.code()
        }
    }

    /// Keeps `sense` and the failing command's LUN bits and address
    /// (TGT-84a) for the next REQUEST SENSE of `slot`.
    fn check(&mut self, slot: usize, sense: Sense, cdb: &Cdb<'_>) -> Status {
        self.sense[slot] = Some(sense);
        let address = if self.unit.inquiry().device_type == device_type::SEQUENTIAL_ACCESS {
            None
        } else {
            sense
                .information
                .or_else(|| cdb.block_address().map(|a| a as u32))
        };
        self.failure[slot] = failure(cdb.field(1, 1) as u8, address);
        Status::CheckCondition
    }

    /// Sends a message in MESSAGE IN and keeps it for a retransmission
    /// (TGT-51).
    async fn send_message<P: TargetPhy>(&mut self, phy: &mut P, m: Sent) -> Result<(), BusError> {
        let mut b = [0u8; 5];
        phy.send(Phase::MessageIn, m.bytes(&mut b)).await?;
        self.last_in = Some(m);
        Ok(())
    }

    async fn message_out_if_atn<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        lun: &mut Option<u8>,
    ) -> Result<Flow, BusError> {
        if self.atn(phy) {
            self.message_out(phy, lun).await
        } else {
            Ok(Flow::Continue)
        }
    }

    /// Receives messages while ATN stays asserted (TGT-49 to TGT-57).
    async fn message_out<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        lun: &mut Option<u8>,
    ) -> Result<Flow, BusError> {
        loop {
            let mut m = [0u8; 258];
            let mut have = 0;
            let len = loop {
                match message::length(&m[..have]) {
                    Length::Complete(n) if n <= have => break n,
                    Length::Complete(n) | Length::NeedAtLeast(n) => {
                        let r = phy.receive(Phase::MessageOut, &mut m[have..n]).await;
                        if r == Err(BusError::Parity) {
                            let at = have + phy.parity_error_at();
                            self.log_parity_error(Phase::MessageOut, at, n);
                        }
                        r?;
                        have = n;
                    }
                }
            };
            let bytes = &m[..len];
            // The message the target sent just before this one, if any.
            let previous = self.last_in.take();

            match Message::parse(bytes) {
                Message::Simple(code::MESSAGE_PARITY_ERROR) => match previous {
                    // TGT-40, TGT-44a: a garbled SDTR or WDTR reply drops
                    // the agreement until a retransmission is accepted.
                    Some(Sent::Sdtr(p, o)) => {
                        self.set_sync(0, 0, phy);
                        if self.retries < NEGOTIATION_RETRIES {
                            self.retries += 1;
                            self.send_message(phy, Sent::Sdtr(p, o)).await?;
                            self.set_sync(p, o, phy);
                        } else {
                            self.retries = 0;
                        }
                    }
                    Some(Sent::Wdtr(w)) => {
                        self.set_width(0, phy);
                        if self.retries < NEGOTIATION_RETRIES {
                            self.retries += 1;
                            self.send_message(phy, Sent::Wdtr(w)).await?;
                            self.set_width(w, phy);
                        } else {
                            self.retries = 0;
                        }
                    }
                    Some(m) => self.send_message(phy, m).await?,
                    // SCSI-2 6.6.13: out of context, a catastrophic error.
                    None => return Ok(Flow::BusFree),
                },
                Message::Identify {
                    target_routine,
                    lun: l,
                    ..
                } => {
                    *lun = Some(l);
                    if target_routine || bytes[0] & 0x18 != 0 {
                        self.reject(phy).await?;
                    }
                }
                Message::Simple(code::ABORT) => {
                    self.unit.reset();
                    return Ok(Flow::BusFree);
                }
                Message::Simple(code::BUS_DEVICE_RESET) => {
                    let reason = self.reset_asc(asc::BUS_DEVICE_RESET_FUNCTION_OCCURRED);
                    self.hard_reset(reason);
                    return Ok(Flow::BusFree);
                }
                Message::Simple(code::RELEASE_RECOVERY) => return Ok(Flow::BusFree),
                Message::Simple(code::INITIATOR_DETECTED_ERROR) => {
                    self.initiator_error = true;
                }
                Message::Simple(code::NO_OPERATION | code::INITIATE_RECOVERY) => {}
                Message::Simple(code::MESSAGE_REJECT) => {
                    self.retries = 0;
                    match previous {
                        Some(Sent::Sdtr(..)) => {
                            self.set_sync(0, 0, phy);
                            self.agreed_by = Some(self.connection);
                        }
                        Some(Sent::Wdtr(_)) => {
                            self.set_width(0, phy);
                            self.agreed_by = Some(self.connection);
                        }
                        _ => {}
                    }
                }
                Message::SynchronousDataTransferRequest { period, offset } => {
                    let (p, o) = self.negotiate_sync(period, offset);
                    trace!(
                        "ID {}: SDTR period {} offset {}, answered period {} offset {}",
                        self.config.id, period, offset, p, o
                    );
                    self.set_sync(p, o, phy);
                    self.agreed_by = Some(self.connection);
                    self.sdtr_in_connection = true;
                    self.retries = 0;
                    self.send_message(phy, Sent::Sdtr(p, o)).await?;
                }
                Message::WideDataTransferRequest { width_exponent } => {
                    let max = self.config.sync.map_or(0, |s| s.max_width_exponent);
                    let w = width_exponent.min(max);
                    // TGT-44, QRK-204: a WDTR that leaves the width at
                    // 8 bits after an SDTR of this connection keeps the
                    // agreement of that SDTR.
                    let narrow = w == 0 && self.agreements[usize::from(self.connection)].width == 0;
                    let keep = self.quirks.wdtr_keeps_sync && self.sdtr_in_connection && narrow;
                    trace!(
                        "ID {}: WDTR width {}, answered width {}; synchronous agreement {}",
                        self.config.id,
                        width_exponent,
                        w,
                        if keep {
                            "kept (wdtr-keeps-sync)"
                        } else {
                            "reset"
                        }
                    );
                    if !keep {
                        self.set_sync(0, 0, phy);
                    }
                    self.set_width(w, phy);
                    self.agreed_by = Some(self.connection);
                    self.retries = 0;
                    self.send_message(phy, Sent::Wdtr(w)).await?;
                }
                Message::QueueTag { .. } if self.as400 => {}
                _ => self.reject(phy).await?,
            }

            if !phy.atn() {
                // ATN released: the initiator accepted the last message.
                self.last_in = None;
                return Ok(Flow::Continue);
            }
        }
    }

    async fn reject<P: TargetPhy>(&mut self, phy: &mut P) -> Result<(), BusError> {
        self.send_message(phy, Sent::Byte(code::MESSAGE_REJECT))
            .await
    }

    /// SDTR reply values (TGT-36, TGT-37).
    fn negotiate_sync(&self, period: u8, offset: u8) -> (u8, u8) {
        match self.config.sync {
            Some(limits) if period != 0 && offset != 0 && period <= 80 => {
                (period.max(limits.min_period), offset.min(limits.max_offset))
            }
            _ => (period, 0),
        }
    }

    fn set_sync<P: TargetPhy>(&mut self, period: u8, offset: u8, phy: &mut P) {
        let a = &mut self.agreements[usize::from(self.connection)];
        a.period = period;
        a.offset = offset;
        phy.set_transfer_mode(a.period, a.offset, a.width);
    }

    fn set_width<P: TargetPhy>(&mut self, width: u8, phy: &mut P) {
        let a = &mut self.agreements[usize::from(self.connection)];
        a.width = width;
        phy.set_transfer_mode(a.period, a.offset, a.width);
    }

    /// Dispatch order of TGT-73 for the rules implemented so far.
    /// `flag_without_link` is the condition of TGT-69 as the control byte
    /// reads under the quirks.
    async fn dispatch<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        slot: usize,
        lun: u8,
        cdb: &Cdb<'_>,
        flag_without_link: bool,
    ) -> Result<(), CommandError> {
        let op = cdb.opcode();
        if let Some(a) = self.unit.take_unit_attention() {
            self.post_unit_attention(a);
        }
        if op != opcode::REQUEST_SENSE {
            self.sense[slot] = None;
        }
        // TGT-73 rule 2, TGT-124.
        if op == opcode::TEST_UNIT_READY && self.quirks.x68000_tur {
            match cdb.field(1, 1) {
                0x28 => return Err(Sense::NO_SENSE.into()),
                0x03 => return Ok(()),
                _ => {}
            }
        }
        // SAS-2: a personality's command set comes first.
        let set = match op {
            opcode::REQUEST_SENSE => CommandSet::Standard,
            _ => self.unit.command_set(op),
        };
        if set == CommandSet::Invalid {
            return Err(illegal(asc::INVALID_COMMAND_OPERATION_CODE));
        }
        if flag_without_link {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        match op {
            opcode::INQUIRY if set == CommandSet::Standard => {
                return self.inquiry(phy, lun, cdb).await;
            }
            opcode::REQUEST_SENSE => return self.request_sense(phy, slot, lun, cdb).await,
            opcode::REPORT_LUNS if set == CommandSet::Standard => {
                return report_luns(phy, cdb, self.luns).await;
            }
            _ => {}
        }
        // TGT-73 step 8: an unsupported LUN, before the unit attention of
        // LUN 0.
        if lun != 0 {
            return Err(illegal(asc::LOGICAL_UNIT_NOT_SUPPORTED));
        }
        if self.quirks.ewsd_unit_attention {
            // TGT-126: the first unit attention of the power cycle, to
            // whichever initiator meets it first; none after it.
            if !self.ewsd_reported {
                if let Some(a) = self.unit_attention[slot].take() {
                    self.ewsd_reported = true;
                    self.unit_attention = [None; SLOTS];
                    return Err(Sense::new(SenseKey::UnitAttention, a).into());
                }
            }
        } else if self.config.report_unit_attention {
            if let Some(a) = self.unit_attention[slot].take() {
                return Err(Sense::new(SenseKey::UnitAttention, a).into());
            }
        }
        // TGT-73 steps 10 and 11.
        match op {
            opcode::RESERVE_6 => return self.reserve(slot, cdb),
            opcode::RELEASE_6 => return self.release(slot, cdb),
            _ => {}
        }
        let allow_removal =
            op == opcode::PREVENT_ALLOW_MEDIUM_REMOVAL && cdb.field(4, 1) & 0x01 == 0;
        if self.reservation.is_some_and(|r| r.holder != slot) && !allow_removal {
            return Err(CommandError::Status(Status::ReservationConflict));
        }
        let ctx = Context {
            initiator: (slot != UNIDENTIFIED).then_some(slot as u8),
            mode: self.mode,
        };
        let mut data = PhyData {
            phy,
            activity: &mut self.activity,
        };
        match self.unit.execute(&ctx, cdb, &mut data).await {
            Err(CommandError::Unsupported) => {}
            done => return done,
        }
        // TGT-73 step 14.
        match op {
            opcode::SEND_DIAGNOSTIC => return self.send_diagnostic(phy, slot, cdb).await,
            opcode::RECEIVE_DIAGNOSTIC_RESULTS => {
                return self.receive_diagnostic(phy, slot, cdb).await;
            }
            opcode::READ_BUFFER | opcode::WRITE_BUFFER => {
                if let Some(buf) = self.unit.data_buffer() {
                    return if op == opcode::READ_BUFFER {
                        read_buffer(phy, buf, cdb).await
                    } else {
                        write_buffer(phy, buf, cdb).await
                    };
                }
            }
            _ => {}
        }
        // TGT-73 step 15.
        if let Some(params) = self.unit.mode_parameters() {
            match op {
                opcode::MODE_SENSE_6 | opcode::MODE_SENSE_10 => {
                    return self.mode_sense(phy, &ctx, &params, cdb).await;
                }
                opcode::MODE_SELECT_6 | opcode::MODE_SELECT_10 => {
                    return self.mode_select(phy, &ctx, &params, cdb).await;
                }
                _ => {}
            }
        }
        // TGT-73 steps 18 and 19, TGT-75.
        self.unit.ready()?;
        if op == opcode::TEST_UNIT_READY {
            Ok(())
        } else {
            Err(illegal(asc::INVALID_COMMAND_OPERATION_CODE))
        }
    }

    /// RESERVE(6) (TGT-90 to TGT-92).
    fn reserve(&mut self, slot: usize, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        let (third_party, id) = reservation_fields(cdb)?;
        if self
            .reservation
            .is_some_and(|r| !may_release(r, slot, third_party, id))
        {
            return Err(CommandError::Status(Status::ReservationConflict));
        }
        self.reservation = Some(Reservation {
            holder: if third_party { id } else { slot },
            requester: slot,
            third_party,
        });
        Ok(())
    }

    /// RELEASE(6) (TGT-93): always GOOD; it clears only a reservation
    /// the requester may release.
    fn release(&mut self, slot: usize, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        let (third_party, id) = reservation_fields(cdb)?;
        if self
            .reservation
            .is_some_and(|r| may_release(r, slot, third_party, id))
        {
            self.reservation = None;
        }
        Ok(())
    }

    /// SEND DIAGNOSTIC (TGT-105, TGT-106).
    async fn send_diagnostic<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        slot: usize,
        cdb: &Cdb<'_>,
    ) -> Result<(), CommandError> {
        if cdb.field(1, 1) & 0x04 != 0 {
            return Ok(());
        }
        let mut len = cdb.field(3, 2) as usize;
        let mut page = [0u8; TRANSLATE_LEN];
        let head = len.min(TRANSLATE_LEN);
        if head > 0 {
            phy.receive(Phase::DataOut, &mut page[..head]).await?;
        }
        len -= head;
        let mut rest = [0u8; 64];
        while len > 0 {
            let n = len.min(rest.len());
            phy.receive(Phase::DataOut, &mut rest[..n]).await?;
            len -= n;
        }
        if head == 0 {
            return Ok(());
        }
        // TGT-105: the page is validated here; RECEIVE DIAGNOSTIC RESULTS
        // reports a valid one.
        match page[0] {
            0x00 => {}
            diag::TRANSLATE_ADDRESS => {
                let params = self
                    .unit
                    .mode_parameters()
                    .ok_or_else(|| illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST))?;
                diag::translate(&page, &params)?;
            }
            _ => return Err(illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST)),
        }
        self.diagnostic[slot] = Some(page);
        Ok(())
    }

    /// RECEIVE DIAGNOSTIC RESULTS (TGT-106, DSK-78).
    async fn receive_diagnostic<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        slot: usize,
        cdb: &Cdb<'_>,
    ) -> Result<(), CommandError> {
        let mut out = [0u8; TRANSLATE_LEN];
        let len = match self.diagnostic[slot] {
            None => {
                out[..6].copy_from_slice(&diag::SUPPORTED_PAGES);
                6
            }
            Some(page) if page[0] == 0x00 => {
                out[..6].copy_from_slice(&diag::SUPPORTED_PAGES);
                6
            }
            Some(page) => {
                let params = self
                    .unit
                    .mode_parameters()
                    .ok_or_else(|| illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST))?;
                out = diag::translate(&page, &params)?;
                TRANSLATE_LEN
            }
        };
        let n = len.min(cdb.field(3, 2) as usize);
        if n > 0 {
            phy.send(Phase::DataIn, &out[..n]).await?;
        }
        Ok(())
    }

    /// INQUIRY (TGT-95 to TGT-101).
    async fn inquiry<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        lun: u8,
        cdb: &Cdb<'_>,
    ) -> Result<(), CommandError> {
        let evpd = cdb.field(1, 1) & 0x01 != 0;
        let page = cdb.field(2, 1);
        if evpd || page != 0 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        // Allocation length 0 transfers nothing in every host mode
        // (X3.131-1986 7.1.3, SCSI-2 7.2.6).
        let alloc = match cdb.field(4, 1) as usize {
            255 if self.vms => 254,
            n => n,
        };
        let mut buf = [0u8; 255];
        let n = self.unit.inquiry_for(self.mode).encode(&mut buf[..alloc]);
        if n > 7 {
            // TGT-97: Sync only for an ID that offers synchronous
            // transfer; SCSI-1 mode reports version 1 and no features.
            if self.config.sync.is_none() {
                buf[7] &= !SYNC_BIT;
            }
            if self.mode == HostMode::Scsi1 && !self.quirks.inquiry_scsi2_features {
                buf[7] = 0;
            }
        }
        if n > 2 && self.mode == HostMode::Scsi1 && !self.quirks.inquiry_scsi2_features {
            buf[2] = buf[2].min(1);
        }
        if n > 0 {
            if lun != 0 {
                buf[0] = UNSUPPORTED_LUN;
            }
            phy.send(Phase::DataIn, &buf[..n]).await?;
        }
        self.unit.after_inquiry();
        Ok(())
    }

    /// MODE SENSE(6)/(10) (TGT-131 to TGT-138).
    async fn mode_sense<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        ctx: &Context,
        params: &ModeParameters,
        cdb: &Cdb<'_>,
    ) -> Result<(), CommandError> {
        let mut req = SenseRequest::parse(cdb)?;
        // TGT-135: no saved pages; default values are the power-on ones.
        // `mode-saved-current` (QRK-402) reports the current values.
        if req.pc >= 2 && self.quirks.mode_saved_current {
            req.pc = 0;
        }
        if req.pc == 3 {
            return Err(illegal(asc::SAVING_PARAMETERS_NOT_SUPPORTED));
        }
        let defaults;
        let params = if req.pc == 2 {
            defaults = self.unit.default_mode_parameters().unwrap_or(*params);
            &defaults
        } else {
            params
        };
        let mut buf = [0u8; mode::SENSE_BUFFER];
        let unit = &self.unit;
        let n = mode::mode_sense(
            &req,
            params,
            self.mode,
            self.config.report_unit_attention,
            &mut buf,
            |code, out| unit.mode_page_for(ctx, code, req.pc, out),
        )?;
        let n = n.min(req.allocation);
        if n > 0 {
            phy.send(Phase::DataIn, &buf[..n]).await?;
        }
        Ok(())
    }

    /// MODE SELECT(6)/(10) (TGT-139 to TGT-144).
    async fn mode_select<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        ctx: &Context,
        params: &ModeParameters,
        cdb: &Cdb<'_>,
    ) -> Result<(), CommandError> {
        let req = SelectRequest::parse(cdb);
        let lenient = self.quirks.lenient_mode_select;
        // TGT-140: no saved pages.
        if cdb.field(1, 1) & 0x01 != 0 && !lenient {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        if req.length == 0 {
            return Ok(());
        }
        if req.length > mode::SELECT_BUFFER {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let mut buf = [0u8; mode::SELECT_BUFFER];
        let list = &mut buf[..req.length];
        phy.receive(Phase::DataOut, list).await?;
        trace!(
            "ID {}: MODE SELECT data {=[u8]:02x}",
            self.config.id,
            &list[..]
        );
        let unit = &self.unit;
        let select = mode::mode_select(req.ten, req.pf, list, params.variable_blocks, |page| {
            unit.check_mode_page(page)
        })?;
        let (mode, ua) = (self.mode, self.config.report_unit_attention);
        let report = |code: u8, pc: u8, out: &mut [u8]| {
            mode::page(code, pc, params, mode, ua, out, |c, o| {
                unit.mode_page_for(ctx, c, pc, o)
            })
        };
        // TGT-143: every page against what MODE SENSE reports.
        if !lenient {
            for page in select.pages() {
                mode::check_page_against(page, |pc, out| report(page[0] & 0x3F, pc, out))?;
            }
        }
        self.unit.check_mode_select(&select)?;
        // TGT-87a: changed shared parameters are news for the other
        // initiators.
        let changed = select.block_size.is_some_and(|b| b != params.block_size)
            || select.density.is_some_and(|d| d != params.density)
            || params.variable_blocks
                && (select.device_specific ^ params.device_specific) & 0x70 != 0
            || select
                .pages()
                .any(|page| mode::page_changes(page, |out| report(page[0] & 0x3F, 0, out)));
        self.unit.apply_mode_select(&select);
        if changed {
            let me = usize::from(self.connection);
            for (slot, ua) in self.unit_attention.iter_mut().enumerate() {
                if slot != me && ua.is_none() {
                    *ua = Some(asc::MODE_PARAMETERS_CHANGED);
                }
            }
        }
        Ok(())
    }

    /// REQUEST SENSE (TGT-77 to TGT-80).
    async fn request_sense<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        slot: usize,
        lun: u8,
        cdb: &Cdb<'_>,
    ) -> Result<(), CommandError> {
        // TGT-79: an unsupported LUN leaves LUN 0's sense data alone.
        let sense = if lun != 0 {
            Sense::new(SenseKey::IllegalRequest, asc::LOGICAL_UNIT_NOT_SUPPORTED)
        } else {
            self.sense[slot].take().unwrap_or(Sense::NO_SENSE)
        };
        // Allocation length 0: 4 bytes in SCSI-1 mode (X3.131-1986 7.1.2),
        // nothing in SCSI-2 mode (TGT-78).
        let alloc = match (cdb.field(4, 1) as usize, self.mode) {
            (0, HostMode::Scsi1) => 4,
            (n, _) => n,
        };
        let mut data = [0u8; SENSE_DATA_MAX];
        let ctx = Context {
            initiator: (slot != UNIDENTIFIED).then_some(slot as u8),
            mode: self.mode,
        };
        let len = match self.unit.sense_data(&ctx, &sense, &mut data) {
            Some(len) => len.min(SENSE_DATA_MAX),
            None => {
                data[..Sense::FIXED_LEN].copy_from_slice(&sense.to_fixed());
                Sense::FIXED_LEN
            }
        };
        // The 4-byte layouts describe the command that failed last
        // (TGT-84a); NO SENSE describes none.
        let (cdb1, address) = if lun != 0 {
            (cdb.field(1, 1) as u8, None)
        } else if sense == Sense::NO_SENSE {
            (0, None)
        } else {
            unpack_failure(self.failure[slot])
        };
        let n = if self.quirks.xebec_sense {
            // TGT-84: exactly 4 bytes.
            data[..4].copy_from_slice(&sense.to_xebec(cdb1, address));
            4
        } else if self.quirks.omti_sense {
            // TGT-85: 4 to 12 bytes on a tape, 4 on other devices.
            let tape = self.unit.inquiry().device_type == device_type::SEQUENTIAL_ACCESS;
            data[..OMTI_TAPE_LEN].copy_from_slice(&sense.to_omti(cdb1, address, tape));
            if tape {
                alloc.clamp(4, OMTI_TAPE_LEN)
            } else {
                4
            }
        } else if self.quirks.sense_22 {
            // TGT-82, TGT-127: 22 bytes, additional length 0Eh, whatever
            // the allocation length.
            data[len.min(SENSE_22_LEN)..SENSE_22_LEN].fill(0);
            data[7] = (SENSE_22_LEN - 8) as u8;
            SENSE_22_LEN
        } else if self.sasi {
            // SAS-1: the 4-byte non-extended sense.
            data[..4].copy_from_slice(&sense.to_sasi(cdb1, address));
            4
        } else {
            alloc.min(len)
        };
        if n > 0 {
            phy.send(Phase::DataIn, &data[..n]).await?;
        }
        Ok(())
    }
}

fn illegal(a: Asc) -> CommandError {
    Sense::new(SenseKey::IllegalRequest, a).into()
}

/// Packs the LUN bits (`cdb1`, CDB byte 1) and the address of a failing
/// command (TGT-84a): bits 0-20 the address, bit 23 address valid, bits
/// 24-31 `cdb1`.
fn failure(cdb1: u8, address: Option<u32>) -> u32 {
    u32::from(cdb1) << 24 | address.map_or(0, |a| a & 0x1F_FFFF | 1 << 23)
}

/// The LUN bits and the address of a [`failure`].
fn unpack_failure(f: u32) -> (u8, Option<u32>) {
    ((f >> 24) as u8, (f & 1 << 23 != 0).then_some(f & 0x1F_FFFF))
}

/// READ BUFFER (TGT-107, TGT-108, TGT-110) on the unit's data buffer.
async fn read_buffer<P: TargetPhy>(
    phy: &mut P,
    buf: &[u8],
    cdb: &Cdb<'_>,
) -> Result<(), CommandError> {
    let mode = cdb.field(1, 1) as u8 & 0x07;
    let id = cdb.field(2, 1);
    let offset = cdb.field(3, 3) as usize;
    let alloc = cdb.field(6, 3) as usize;
    let size = buf.len();
    let capacity = (size as u32).to_be_bytes();
    let header = [0, capacity[1], capacity[2], capacity[3]];
    match mode {
        0b000 => {
            let n = alloc.min(4);
            if n > 0 {
                phy.send(Phase::DataIn, &header[..n]).await?;
            }
            let data = alloc.saturating_sub(4).min(size);
            if data > 0 {
                phy.send(Phase::DataIn, &buf[..data]).await?;
            }
        }
        0b010 if id == 0 && offset <= size => {
            let n = alloc.min(size - offset);
            if n > 0 {
                phy.send(Phase::DataIn, &buf[offset..offset + n]).await?;
            }
        }
        0b011 => {
            // Buffer ID 0 is the one buffer, offset boundary 0 (any byte);
            // other IDs have none and report zeros (SCSI-2 8.2.12.4).
            let descriptor = if id == 0 { header } else { [0; 4] };
            let n = alloc.min(4);
            if n > 0 {
                phy.send(Phase::DataIn, &descriptor[..n]).await?;
            }
        }
        _ => return Err(illegal(asc::INVALID_FIELD_IN_CDB)),
    }
    Ok(())
}

/// WRITE BUFFER (TGT-107, TGT-109, TGT-110) into the unit's data buffer.
async fn write_buffer<P: TargetPhy>(
    phy: &mut P,
    buf: &mut [u8],
    cdb: &Cdb<'_>,
) -> Result<(), CommandError> {
    let mode = cdb.field(1, 1) as u8 & 0x07;
    let id = cdb.field(2, 1);
    let offset = cdb.field(3, 3) as usize;
    let len = cdb.field(6, 3) as usize;
    let size = buf.len();
    match mode {
        // The 4-byte header is received and dropped; the rest is stored
        // from offset 0 (SCSI-2 8.2.17.1).
        0b000 if len <= size + 4 => {
            let mut header = [0u8; 4];
            let h = len.min(4);
            if h > 0 {
                phy.receive(Phase::DataOut, &mut header[..h]).await?;
            }
            if len > 4 {
                phy.receive(Phase::DataOut, &mut buf[..len - 4]).await?;
            }
        }
        0b010 if id == 0 && offset.checked_add(len).is_some_and(|end| end <= size) => {
            if len > 0 {
                phy.receive(Phase::DataOut, &mut buf[offset..offset + len])
                    .await?;
            }
        }
        _ => return Err(illegal(asc::INVALID_FIELD_IN_CDB)),
    }
    Ok(())
}

/// The Atari ICD extended-command prefix (TGT-63).
const ICD_PREFIX: u8 = 0x1F;

/// Sync bit of INQUIRY byte 7.
const SYNC_BIT: u8 = 0x10;

/// The slot of an initiator ID; selections without one share a slot.
fn slot_of(initiator: Option<u8>) -> usize {
    initiator.map_or(UNIDENTIFIED, |i| usize::from(i & 0x0F))
}

/// 3rdPty and the third-party device ID of RESERVE/RELEASE(6); the extent
/// bit is rejected (TGT-90, TGT-91).
fn reservation_fields(cdb: &Cdb<'_>) -> Result<(bool, usize), CommandError> {
    let b1 = cdb.field(1, 1) as u8;
    if b1 & 0x01 != 0 {
        return Err(illegal(asc::INVALID_FIELD_IN_CDB));
    }
    Ok((b1 & 0x10 != 0, usize::from((b1 >> 1) & 0x07)))
}

/// The requester may release (or replace) reservation `r` (TGT-93).
fn may_release(r: Reservation, slot: usize, third_party: bool, id: usize) -> bool {
    if third_party {
        r.third_party && r.requester == slot && r.holder == id
    } else {
        r.holder == slot
    }
}

/// REPORT LUNS (TGT-112): LUN 0 only.
async fn report_luns<P: TargetPhy>(
    phy: &mut P,
    cdb: &Cdb<'_>,
    luns: u8,
) -> Result<(), CommandError> {
    let alloc = cdb.field(6, 4);
    if cdb.field(2, 1) != 0 || alloc < 16 {
        return Err(illegal(asc::INVALID_FIELD_IN_CDB));
    }
    // TGT-112: LUN 0, then the served LUNs (TGT-2).
    let mut list = [0u8; 8 + 8 * 8];
    let mut n = 1;
    for l in 1..8u8 {
        if luns & 1 << l != 0 {
            list[8 + 8 * n + 1] = l;
            n += 1;
        }
    }
    list[3] = (8 * n) as u8;
    let len = (8 + 8 * n).min(alloc as usize);
    phy.send(Phase::DataIn, &list[..len]).await?;
    Ok(())
}

/// Data phases of the current command, passed to the logical unit.
struct PhyData<'a, P> {
    phy: &'a mut P,
    activity: &'a mut Activity,
}

impl<P: TargetPhy> DataPhase for PhyData<'_, P> {
    async fn data_in(&mut self, data: &[u8]) -> Result<(), BusError> {
        self.phy.send(Phase::DataIn, data).await?;
        self.activity.bytes_in += data.len() as u64;
        Ok(())
    }

    async fn data_out(&mut self, buf: &mut [u8]) -> Result<(), BusError> {
        self.phy.receive(Phase::DataOut, buf).await?;
        self.activity.bytes_out += buf.len() as u64;
        Ok(())
    }

    fn expect_data_out(&mut self, bytes: usize) {
        self.phy.expect_data_out(bytes);
    }
}
