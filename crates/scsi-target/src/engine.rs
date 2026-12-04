//! Selection handling, messages and generic command dispatch.

use scsi_core::cdb::standard_length;
use scsi_core::inquiry::UNSUPPORTED_LUN;
use scsi_core::message::{self, Length, Message, code};
use scsi_core::sense::asc;
use scsi_core::{Asc, Cdb, Sense, SenseKey, Status, opcode};

use crate::diag::{self, TRANSLATE_LEN};
use crate::mode::{self, ModeParameters, SelectRequest, SenseRequest};
use crate::phy::{BusDelays, BusError, Phase, Selection, TargetPhy};
use crate::unit::{CommandError, Context, DataPhase, LogicalUnit, SENSE_DATA_MAX};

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

/// How a MESSAGE OUT phase ended.
enum Flow {
    Continue,
    BusFree,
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
    period: u8,
    offset: u8,
    width: u8,
    /// The last MESSAGE IN was an SDTR reply not yet accepted (TGT-40).
    sdtr_reply_pending: bool,
    /// The initiator slot whose SDTR or WDTR set the transfer mode
    /// (OQ-WEB-10); `None` before any negotiation.
    agreed_by: Option<u8>,
    /// The initiator slot of the current connection.
    connection: u8,
    activity: Activity,
    mode: HostMode,
    /// VMS quirk (`Quirks = 8`): INQUIRY allocation length 255 is served
    /// as 254 (TGT-99, TGT-123).
    vms: bool,
    /// AS/400 quirk: queue tag messages are accepted and the tag discarded
    /// (TGT-55).
    as400: bool,
}

impl<L: LogicalUnit> Target<L> {
    pub fn new(config: TargetConfig, unit: L) -> Self {
        Self {
            config,
            unit,
            sense: [None; SLOTS],
            unit_attention: [Some(asc::POWER_ON_OCCURRED); SLOTS],
            reservation: None,
            diagnostic: [None; SLOTS],
            period: 0,
            offset: 0,
            width: 0,
            sdtr_reply_pending: false,
            agreed_by: None,
            connection: UNIDENTIFIED as u8,
            activity: Activity::default(),
            mode: HostMode::Scsi1,
            vms: false,
            as400: false,
        }
    }

    /// Turns the VMS quirk on or off (TGT-99, TGT-123).
    pub fn set_vms_quirk(&mut self, on: bool) {
        self.vms = on;
    }

    /// Turns the AS/400 quirk on or off (TGT-55).
    pub fn set_as400_quirk(&mut self, on: bool) {
        self.as400 = on;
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

    /// Agreed synchronous period, offset and width exponent.
    pub fn transfer_mode(&self) -> (u8, u8, u8) {
        (self.period, self.offset, self.width)
    }

    /// The initiator that negotiated the transfer mode: its ID, or 16 for
    /// a selection without an initiator ID; `None` while the target runs
    /// asynchronous without negotiation (WEB-83, OQ-WEB-10).
    pub fn agreed_by(&self) -> Option<u8> {
        self.agreed_by
    }

    /// The command counters and the initiators seen (WEB-80, WEB-84).
    pub fn activity(&self) -> &Activity {
        &self.activity
    }

    /// RST was asserted on the bus (TGT-32, TGT-86).
    pub fn bus_reset(&mut self) {
        self.hard_reset(asc::SCSI_BUS_RESET_OCCURRED);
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
        self.period = 0;
        self.offset = 0;
        self.width = 0;
        self.sdtr_reply_pending = false;
        self.agreed_by = None;
        self.unit.reset();
        self.unit.device_reset();
    }

    /// Runs one selection from the end of the selection phase to bus free.
    /// Returns the bus error that ended the connection early; on
    /// [`BusError::Reset`] this target has already been reset and the caller
    /// resets the other targets (TGT-32).
    pub async fn run<P: TargetPhy>(&mut self, phy: &mut P, sel: Selection) -> Result<(), BusError> {
        phy.set_transfer_mode(self.period, self.offset, self.width);
        let result = self.connected(phy, sel).await;
        match result {
            Err(BusError::Reset) => self.bus_reset(),
            Ok(()) | Err(_) => phy.release().await,
        }
        result
    }

    async fn connected<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        sel: Selection,
    ) -> Result<(), BusError> {
        let slot = sel
            .initiator
            .map_or(UNIDENTIFIED, |i| usize::from(i & 0x0F));
        self.connection = slot as u8;
        if slot != UNIDENTIFIED {
            self.activity.initiators |= 1 << slot;
        }
        self.mode = if sel.atn && self.config.scsi2 {
            HostMode::Scsi2
        } else {
            HostMode::Scsi1
        };
        phy.set_delays(BusDelays::for_host(self.config.delays, self.mode));
        let mut lun = None;
        if sel.atn {
            if let Flow::BusFree = self.message_out(phy, &mut lun).await? {
                return Ok(());
            }
        }

        loop {
            let mut buf = [0u8; 16];
            phy.receive(Phase::Command, &mut buf[..1]).await?;
            let len = standard_length(buf[0])
                .or_else(|| self.unit.vendor_cdb_length(buf[0]))
                .unwrap_or(6)
                .clamp(6, 16);
            phy.receive(Phase::Command, &mut buf[1..len]).await?;
            if phy.atn() {
                if let Flow::BusFree = self.message_out(phy, &mut lun).await? {
                    return Ok(());
                }
            }
            trace!(
                "ID {} from {}: CDB {=[u8]:02x}",
                self.config.id,
                sel.initiator,
                &buf[..len]
            );
            let cdb = Cdb::new(&buf[..len]).expect("length checked");
            let lun = lun.unwrap_or_else(|| cdb.cdb_lun());
            let result = self.dispatch(phy, slot, lun, &cdb).await;

            let linked = cdb.link() && result.is_ok();
            let status = match result {
                Ok(()) if linked => Status::Intermediate,
                Ok(()) => Status::Good,
                Err(CommandError::Check(s)) => {
                    self.sense[slot] = Some(s);
                    Status::CheckCondition
                }
                // `dispatch` resolves Unsupported; kept total for the type.
                Err(CommandError::Unsupported) => {
                    self.sense[slot] = Some(Sense::new(
                        SenseKey::IllegalRequest,
                        asc::INVALID_COMMAND_OPERATION_CODE,
                    ));
                    Status::CheckCondition
                }
                Err(CommandError::Status(s)) => s,
                // TGT-147: a DATA OUT parity error ends the command.
                Err(CommandError::Bus(BusError::Parity)) => {
                    self.sense[slot] =
                        Some(Sense::new(SenseKey::AbortedCommand, asc::SCSI_PARITY_ERROR));
                    Status::CheckCondition
                }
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
            a.last_opcode = buf[0];
            if status == Status::CheckCondition {
                a.checks = a.checks.wrapping_add(1);
                trace!(
                    "ID {}: CHECK CONDITION, sense {}",
                    self.config.id, self.sense[slot]
                );
            }
            if let Flow::BusFree = self.message_out_if_atn(phy, &mut Some(lun)).await? {
                return Ok(());
            }
            phy.send(Phase::Status, &[status.code()]).await?;

            let complete = match (linked, cdb.flag()) {
                (false, _) => code::COMMAND_COMPLETE,
                (true, false) => code::LINKED_COMMAND_COMPLETE,
                (true, true) => code::LINKED_COMMAND_COMPLETE_WITH_FLAG,
            };
            if let Flow::BusFree = self.message_out_if_atn(phy, &mut Some(lun)).await? {
                return Ok(());
            }
            phy.send(Phase::MessageIn, &[complete]).await?;
            if !linked {
                return Ok(());
            }
        }
    }

    async fn message_out_if_atn<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        lun: &mut Option<u8>,
    ) -> Result<Flow, BusError> {
        if phy.atn() {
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
                        phy.receive(Phase::MessageOut, &mut m[have..n]).await?;
                        have = n;
                    }
                }
            };
            let bytes = &m[..len];
            let sdtr_reply_was_pending = core::mem::take(&mut self.sdtr_reply_pending);

            match Message::parse(bytes) {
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
                    self.hard_reset(asc::BUS_DEVICE_RESET_FUNCTION_OCCURRED);
                    return Ok(Flow::BusFree);
                }
                Message::Simple(code::COMMAND_COMPLETE | code::RELEASE_RECOVERY) => {
                    return Ok(Flow::BusFree);
                }
                Message::Simple(
                    code::NO_OPERATION | code::INITIATOR_DETECTED_ERROR | code::INITIATE_RECOVERY,
                ) => {}
                Message::Simple(code::MESSAGE_REJECT) => {
                    if sdtr_reply_was_pending {
                        self.set_sync(0, 0, phy);
                        self.agreed_by = Some(self.connection);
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
                    phy.send(Phase::MessageIn, &message::sdtr(p, o)).await?;
                    self.sdtr_reply_pending = true;
                }
                Message::WideDataTransferRequest { width_exponent } => {
                    let max = self.config.sync.map_or(0, |s| s.max_width_exponent);
                    self.width = width_exponent.min(max);
                    self.set_sync(0, 0, phy);
                    self.agreed_by = Some(self.connection);
                    phy.send(Phase::MessageIn, &message::wdtr(self.width))
                        .await?;
                }
                Message::IgnoreWideResidue(_) => {}
                Message::QueueTag { .. } if self.as400 => {}
                _ => self.reject(phy).await?,
            }

            if !phy.atn() {
                return Ok(Flow::Continue);
            }
        }
    }

    async fn reject<P: TargetPhy>(&mut self, phy: &mut P) -> Result<(), BusError> {
        phy.send(Phase::MessageIn, &[code::MESSAGE_REJECT]).await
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
        self.period = period;
        self.offset = offset;
        phy.set_transfer_mode(period, offset, self.width);
    }

    /// Dispatch order of TGT-73 for the rules implemented so far.
    async fn dispatch<P: TargetPhy>(
        &mut self,
        phy: &mut P,
        slot: usize,
        lun: u8,
        cdb: &Cdb<'_>,
    ) -> Result<(), CommandError> {
        let op = cdb.opcode();
        if let Some(a) = self.unit.take_unit_attention() {
            self.post_unit_attention(a);
        }
        if op != opcode::REQUEST_SENSE {
            self.sense[slot] = None;
        }
        if cdb.flag() && !cdb.link() {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        match op {
            opcode::INQUIRY => return self.inquiry(phy, lun, cdb).await,
            opcode::REQUEST_SENSE => return self.request_sense(phy, slot, lun, cdb).await,
            opcode::REPORT_LUNS => return report_luns(phy, cdb).await,
            _ => {}
        }
        if self.config.report_unit_attention {
            if let Some(a) = self.unit_attention[slot].take() {
                return Err(Sense::new(SenseKey::UnitAttention, a).into());
            }
        }
        if lun != 0 && op < 0xD0 {
            return Err(illegal(asc::LOGICAL_UNIT_NOT_SUPPORTED));
        }
        // TGT-73 steps 10 and 11.
        match op {
            opcode::RESERVE_6 => return self.reserve(slot, cdb),
            opcode::RELEASE_6 => return self.release(slot, cdb),
            _ => {}
        }
        if self.reservation.is_some_and(|r| r.holder != slot) {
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
            _ => {}
        }
        // TGT-73 step 15.
        if let Some(params) = self.unit.mode_parameters() {
            match op {
                opcode::MODE_SENSE_6 | opcode::MODE_SENSE_10 => {
                    return self.mode_sense(phy, &ctx, &params, cdb).await;
                }
                opcode::MODE_SELECT_6 | opcode::MODE_SELECT_10 => {
                    return self.mode_select(phy, &params, cdb).await;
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

    /// RELEASE(6) (TGT-93).
    fn release(&mut self, slot: usize, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        let (third_party, id) = reservation_fields(cdb)?;
        match self.reservation {
            Some(r) if !may_release(r, slot, third_party, id) => {
                Err(CommandError::Status(Status::ReservationConflict))
            }
            _ => {
                self.reservation = None;
                Ok(())
            }
        }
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
        self.diagnostic[slot] = (head > 0).then_some(page);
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
            Some(page) if page[0] == diag::TRANSLATE_ADDRESS => {
                let params = self
                    .unit
                    .mode_parameters()
                    .ok_or_else(|| illegal(asc::INVALID_FIELD_IN_CDB))?;
                out = diag::translate(&page, &params)?;
                TRANSLATE_LEN
            }
            Some(_) => return Err(illegal(asc::INVALID_FIELD_IN_CDB)),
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
        let req = SenseRequest::parse(cdb)?;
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
        params: &ModeParameters,
        cdb: &Cdb<'_>,
    ) -> Result<(), CommandError> {
        let req = SelectRequest::parse(cdb);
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
        self.unit.check_mode_select(&select)?;
        self.unit.apply_mode_select(&select);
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
        let sense = match self.sense[slot].take() {
            Some(s) => s,
            None if lun != 0 => {
                Sense::new(SenseKey::IllegalRequest, asc::LOGICAL_UNIT_NOT_SUPPORTED)
            }
            None => Sense::NO_SENSE,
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
        let n = alloc.min(len);
        if n > 0 {
            phy.send(Phase::DataIn, &data[..n]).await?;
        }
        Ok(())
    }
}

fn illegal(a: Asc) -> CommandError {
    Sense::new(SenseKey::IllegalRequest, a).into()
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
async fn report_luns<P: TargetPhy>(phy: &mut P, cdb: &Cdb<'_>) -> Result<(), CommandError> {
    if cdb.field(2, 1) != 0 || cdb.field(6, 4) < 16 {
        return Err(illegal(asc::INVALID_FIELD_IN_CDB));
    }
    let mut list = [0u8; 16];
    list[3] = 0x08;
    phy.send(Phase::DataIn, &list).await?;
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
