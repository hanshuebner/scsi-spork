//! One command from selection to bus free (INI-017), its messages
//! (INI-011, INI-021) and the sense after a CHECK CONDITION (INI-020).

use scsi_core::message::code;

use crate::bus::{BusError, InitiatorBus, Next, Phase};
use crate::log::Log;
use crate::sense::{self, Sense, SenseKey};

/// What the initiator brings to every command.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// Its own ID (INI-002).
    pub initiator_id: u8,
    /// Select with ATN and send IDENTIFY first (INI-011,
    /// `InitiatorIdentify`).
    pub identify: bool,
}

/// The data of a command.
pub enum Data<'a> {
    None,
    In(&'a mut [u8]),
    Out(&'a [u8]),
}

impl Data<'_> {
    /// The same buffer for another attempt.
    pub fn reborrow(&mut self) -> Data<'_> {
        match self {
            Data::None => Data::None,
            Data::In(b) => Data::In(b),
            Data::Out(b) => Data::Out(b),
        }
    }
}

/// A command that went through: its status and the data bytes moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub status: u8,
    /// Bytes from the start of the buffer the data pointer reached.
    pub transferred: usize,
    /// A parity error in DATA IN or STATUS (INI-021): the command counts
    /// as failed whatever its status.
    pub parity_error: bool,
}

/// Why a command did not give its result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No answer to the selection (INI-017: −1).
    NoResponse,
    /// The bus failed: a reset, a time-out, a parity error where no
    /// message can report it.
    Bus(BusError),
    /// A data phase with no buffer, or past its end (INI-017: −3).
    Overrun,
    /// GOOD status with fewer bytes than the command defines (INI-017:
    /// −2).
    Short { transferred: usize },
    /// A parity error in the data or the status (INI-015, INI-021).
    Parity,
    /// A status other than GOOD or CHECK CONDITION.
    Status(u8),
    /// CHECK CONDITION with this sense, after `transferred` bytes.
    Sense { sense: Sense, transferred: usize },
    /// CHECK CONDITION, and REQUEST SENSE failed as well.
    NoSense,
    /// The target ended the command without a status.
    Protocol,
}

impl From<BusError> for Failure {
    fn from(e: BusError) -> Self {
        Failure::Bus(e)
    }
}

impl Failure {
    /// The sense key of a CHECK CONDITION.
    pub fn key(&self) -> Option<SenseKey> {
        match self {
            Failure::Sense { sense, .. } => sense.key(),
            _ => None,
        }
    }
}

/// A message of up to 8 bytes the initiator sends.
#[derive(Clone, Copy)]
struct Msg {
    bytes: [u8; 8],
    len: usize,
}

impl Msg {
    fn one(b: u8) -> Msg {
        let mut bytes = [0; 8];
        bytes[0] = b;
        Msg { bytes, len: 1 }
    }
}

/// Runs one command: selection, the phases the target asks for, and the
/// wait for bus free (INI-017, INI-019). The status is whatever the
/// target sent; [`run`] adds the sense handling.
pub async fn execute<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    target: u8,
    cdb: &[u8],
    mut data: Data<'_>,
) -> Result<Outcome, Failure> {
    let has_atn = bus.has_atn();
    let atn = cfg.identify && has_atn;
    if !bus.select(target, cfg.initiator_id, atn).await? {
        return Err(Failure::NoResponse);
    }
    let mut identify = atn;
    let mut pending: Option<Msg> = None;
    let mut last_msg: Option<Msg> = None;
    let mut last_phase: Option<Phase> = None;
    let mut status = None;
    let mut ptr = 0usize;
    let mut saved = 0usize;
    let mut parity = false;
    let mut overrun = false;
    let mut complete = false;
    let mut scratch = [0u8; 64];

    while !complete {
        let phase = match bus.next().await? {
            Next::BusFree => break,
            Next::Phase(p) => p,
        };
        match phase {
            Phase::MessageOut => {
                // INI-021: the target asks again for the message just
                // sent when it stays in MESSAGE OUT.
                let msg = match (last_phase, last_msg) {
                    (Some(Phase::MessageOut), Some(m)) => m,
                    _ if identify => {
                        identify = false;
                        Msg::one(code::IDENTIFY)
                    }
                    _ => pending.take().unwrap_or(Msg::one(code::NO_OPERATION)),
                };
                // ATN stays asserted up to the last byte (INI-011).
                if msg.len > 1 {
                    bus.set_atn(true);
                    bus.send(Phase::MessageOut, &msg.bytes[..msg.len - 1])
                        .await?;
                }
                bus.set_atn(false);
                bus.send(Phase::MessageOut, &msg.bytes[msg.len - 1..msg.len])
                    .await?;
                last_msg = Some(msg);
            }
            Phase::Command => {
                if identify {
                    // The target went straight to COMMAND (INI-011).
                    identify = false;
                    bus.set_atn(false);
                }
                bus.send(Phase::Command, cdb).await?;
            }
            Phase::DataIn => match &mut data {
                Data::In(buf) if ptr < buf.len() => {
                    match bus.receive(Phase::DataIn, &mut buf[ptr..]).await {
                        Ok(n) => ptr += n,
                        Err(BusError::Parity) => {
                            parity = true;
                            if has_atn {
                                pending = Some(Msg::one(code::INITIATOR_DETECTED_ERROR));
                                bus.set_atn(true);
                            }
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                _ => {
                    // Read on into nothing so the command can end.
                    overrun = true;
                    let _ = bus.receive(Phase::DataIn, &mut scratch).await?;
                }
            },
            Phase::DataOut => match &data {
                Data::Out(d) if ptr < d.len() => ptr += bus.send(Phase::DataOut, &d[ptr..]).await?,
                _ => {
                    overrun = true;
                    let _ = bus.send(Phase::DataOut, &[0u8; 64]).await?;
                }
            },
            Phase::Status => {
                let mut b = [0u8];
                match bus.receive(Phase::Status, &mut b).await {
                    Ok(1) => status = Some(b[0]),
                    Ok(_) => {}
                    Err(BusError::Parity) => {
                        parity = true;
                        if has_atn {
                            pending = Some(Msg::one(code::INITIATOR_DETECTED_ERROR));
                            bus.set_atn(true);
                        }
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            Phase::MessageIn => {
                let mut reject = |b: u8| has_atn && rejected_at_once(b);
                match bus.message_in(&mut reject).await {
                    Err(BusError::Parity) => {
                        // The bus asserted ATN before releasing ACK.
                        if has_atn {
                            pending = Some(Msg::one(code::MESSAGE_PARITY_ERROR));
                        } else {
                            parity = true;
                        }
                    }
                    Err(e) => return Err(e.into()),
                    Ok(code::COMMAND_COMPLETE) => complete = true,
                    Ok(code::SAVE_DATA_POINTER) => saved = ptr,
                    Ok(code::RESTORE_POINTERS) => ptr = saved,
                    Ok(code::MESSAGE_REJECT) => {
                        if let Some(m) = last_msg {
                            log.debug(format_args!(
                                "Target {target} rejected message {:02X}",
                                m.bytes[0]
                            ));
                        }
                    }
                    Ok(code::EXTENDED) => {
                        // Read it whole, then reject it (INI-021).
                        let len = bus.message_in(&mut |_| false).await? as usize;
                        for i in 0..len.max(1) {
                            let last = i + 1 == len.max(1);
                            bus.message_in(&mut |_| last && has_atn).await?;
                        }
                        if has_atn {
                            pending = Some(Msg::one(code::MESSAGE_REJECT));
                        }
                    }
                    Ok(code::IGNORE_WIDE_RESIDUE) => {
                        let n = bus.message_in(&mut |_| false).await? as usize;
                        ptr = ptr.saturating_sub(n);
                    }
                    Ok(b) if (0x20..=0x2F).contains(&b) => {
                        // Two-byte messages: the second byte, then reject.
                        bus.message_in(&mut |_| has_atn).await?;
                        if has_atn {
                            pending = Some(Msg::one(code::MESSAGE_REJECT));
                        }
                    }
                    Ok(b) => {
                        log.debug(format_args!("Target {target} sent message {b:02X}"));
                        if has_atn {
                            pending = Some(Msg::one(code::MESSAGE_REJECT));
                        }
                    }
                }
            }
        }
        last_phase = Some(phase);
    }

    bus.set_atn(false);
    match bus.wait_bus_free().await {
        Ok(0) => {}
        Ok(n) => log.debug(format_args!(
            "---- Target requested {n} extra bytes after command complete"
        )),
        Err(BusError::Timeout) => {
            log.info(format_args!(
                "Target is holding BSY for unexpectedly long, running reset."
            ));
            bus.reset().await;
        }
        Err(e) => return Err(e.into()),
    }
    if overrun {
        return Err(Failure::Overrun);
    }
    let status = status.ok_or(Failure::Protocol)?;
    Ok(Outcome {
        status,
        transferred: ptr,
        parity_error: parity,
    })
}

/// Single-byte messages the initiator rejects (INI-021); the ones it
/// handles, and the first byte of longer ones, are read on first.
fn rejected_at_once(b: u8) -> bool {
    !matches!(
        b,
        code::COMMAND_COMPLETE
            | code::SAVE_DATA_POINTER
            | code::RESTORE_POINTERS
            | code::MESSAGE_REJECT
            | code::EXTENDED
    ) && !(0x20..=0x2F).contains(&b)
}

/// Unit attentions in a row repeated before the command fails (INI-020).
pub const UNIT_ATTENTION_REPEATS: usize = 4;

/// Runs a command with the sense handling of INI-020: after CHECK
/// CONDITION, REQUEST SENSE; a unit attention repeats the command (up to
/// [`UNIT_ATTENTION_REPEATS`] times) when `repeat_unit_attention`;
/// RECOVERED ERROR counts as success.
pub async fn run<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    target: u8,
    cdb: &[u8],
    mut data: Data<'_>,
    repeat_unit_attention: bool,
) -> Result<Outcome, Failure> {
    let mut attentions = 0;
    loop {
        let out = execute(bus, log, cfg, target, cdb, data.reborrow()).await?;
        match out.status {
            0x00 if out.parity_error => return Err(Failure::Parity),
            0x00 => return Ok(out),
            0x02 => {
                let sense = request_sense(bus, log, cfg, target).await?;
                match sense.key() {
                    Some(SenseKey::UnitAttention)
                        if repeat_unit_attention && attentions < UNIT_ATTENTION_REPEATS =>
                    {
                        attentions += 1;
                        log.debug(format_args!(
                            "Unit attention on target {target}, repeating the command"
                        ));
                    }
                    Some(SenseKey::RecoveredError) if !out.parity_error => return Ok(out),
                    _ => {
                        return Err(Failure::Sense {
                            sense,
                            transferred: out.transferred,
                        });
                    }
                }
            }
            s => return Err(Failure::Status(s)),
        }
    }
}

/// [`run`] for a command that defines the exact length of its data:
/// fewer bytes with GOOD status is [`Failure::Short`] (INI-017).
pub async fn run_exact<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    target: u8,
    cdb: &[u8],
    data: Data<'_>,
    repeat_unit_attention: bool,
) -> Result<Outcome, Failure> {
    let expected = match &data {
        Data::None => 0,
        Data::In(b) => b.len(),
        Data::Out(b) => b.len(),
    };
    let out = run(bus, log, cfg, target, cdb, data, repeat_unit_attention).await?;
    if out.transferred < expected {
        return Err(Failure::Short {
            transferred: out.transferred,
        });
    }
    Ok(out)
}

/// REQUEST SENSE with allocation length 18 (INI-020).
pub async fn request_sense<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    target: u8,
) -> Result<Sense, Failure> {
    let mut raw = [0u8; sense::LEN];
    let cdb = [
        scsi_core::opcode::REQUEST_SENSE,
        0,
        0,
        0,
        sense::LEN as u8,
        0,
    ];
    match execute(bus, log, cfg, target, &cdb, Data::In(&mut raw)).await {
        Ok(Outcome {
            status: 0,
            transferred,
            parity_error: false,
        }) => Ok(Sense::new(raw, transferred)),
        Err(Failure::NoResponse) => Err(Failure::NoResponse),
        _ => Err(Failure::NoSense),
    }
}
