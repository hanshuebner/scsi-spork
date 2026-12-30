//! What answers on an ID: INQUIRY, readying, capacity and the READ
//! command to use (INI-031 to INI-037).

use scsi_core::opcode;

use crate::bus::InitiatorBus;
use crate::command::{self, Config, Data, Failure};
use crate::log::Log;
use crate::sense::{SenseKey, key_name};

/// INQUIRY data as far as the target sent it (INI-031, INI-033).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Identity {
    pub device_type: u8,
    pub removable: bool,
    /// ANSI version (byte 2, bits 0–2).
    pub version: u8,
    pub vendor: [u8; 8],
    pub product: [u8; 16],
    pub revision: [u8; 4],
    /// A target that refused INQUIRY, taken as a SCSI-1 disk.
    pub scsi1_guess: bool,
}

impl Identity {
    fn parse(data: &[u8]) -> Identity {
        let mut id = Identity {
            device_type: data.first().map_or(0, |b| b & 0x1F),
            removable: data.get(1).is_some_and(|b| b & 0x80 != 0),
            version: data.get(2).map_or(0, |b| b & 0x07),
            ..Identity::default()
        };
        copy_field(&mut id.vendor, data, 8);
        copy_field(&mut id.product, data, 16);
        copy_field(&mut id.revision, data, 32);
        id
    }
}

fn copy_field(dst: &mut [u8], src: &[u8], at: usize) {
    for (i, d) in dst.iter_mut().enumerate() {
        *d = src.get(at + i).copied().unwrap_or(b' ');
    }
}

/// How a target is imaged (INI-035).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Disk,
    Removable,
    Optical,
    Mo,
    Tape,
}

impl Kind {
    /// The kind for a peripheral device type; `None` for types the
    /// initiator skips (INI-035).
    pub fn of(device_type: u8, removable: bool) -> Option<Kind> {
        match device_type {
            0x00 | 0x04 | 0x08 | 0x0C if removable => Some(Kind::Removable),
            0x00 | 0x04 | 0x08 | 0x0C => Some(Kind::Disk),
            0x05 => Some(Kind::Optical),
            0x07 => Some(Kind::Mo),
            0x01 => Some(Kind::Tape),
            _ => None,
        }
    }
}

/// The READ command (INI-037).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    Read6,
    Read10,
}

/// READ BLOCK LIMITS of a tape (INI-090).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BlockLimits {
    /// 0: not specified.
    pub max: u32,
    pub min: u16,
}

impl BlockLimits {
    /// Equal non-zero limits: the drive writes fixed blocks of that
    /// length only (SCSI-2 10.2.5).
    pub fn fixed_only(&self) -> Option<u32> {
        (self.max != 0 && self.max == u32::from(self.min)).then_some(self.max)
    }
}

/// A target ready to be imaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: u8,
    pub identity: Identity,
    pub kind: Kind,
    /// The device type's command set has START STOP UNIT at 1Bh
    /// (INI-031 step 2).
    pub start_stop: bool,
    pub sector_size: u32,
    pub sectors: u64,
    pub read: Read,
    /// Sectors per READ (INI-037, INI-032).
    pub max_sectors: u32,
    pub limits: BlockLimits,
}

/// What a probe found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    /// No answer to the selection.
    NoResponse,
    /// Peripheral qualifier 3 or type 1Fh: nothing on LUN 0.
    NoDevice,
    /// A device type the initiator does not image (INI-035).
    Unsupported(u8),
    /// Not ready (no medium, not spinning); probed again next pass.
    NotReady,
    /// Ready.
    Ready(Target),
    /// A command failed in a way the probe cannot go on from.
    Failed(Failure),
}

/// The device type's name for the log (INI-033).
pub fn type_name(t: u8) -> &'static str {
    match t {
        0x00 => "Direct Access",
        0x01 => "Sequential Access",
        0x02 => "Printer",
        0x03 => "Processor",
        0x04 => "Write Once",
        0x05 => "CD-ROM",
        0x06 => "Scanner",
        0x07 => "Optical Memory",
        0x08 => "Media Changer",
        0x09 => "Communications",
        0x0C => "Storage Array",
        0x0D => "Enclosure Services",
        _ => "Unknown",
    }
}

/// Options of a probe from the configuration.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// `InitiatorUseRead10`: `None` tests READ(10) (INI-037).
    pub use_read10: Option<bool>,
    /// Bytes per READ at most (INI-037: 64 KiB; the imaging buffer's
    /// half).
    pub buffer: usize,
}

fn text(b: &[u8]) -> &str {
    let s = core::str::from_utf8(b).unwrap_or("?");
    s.trim_end()
}

/// Probes `id` (INI-031): INQUIRY, TEST UNIT READY, START STOP UNIT
/// when needed, READ CAPACITY or READ BLOCK LIMITS, and the READ
/// command test.
///
/// `buf` takes the test read; it holds a sector of any size the probe
/// accepts (the imaging buffer).
pub async fn probe<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    opts: &Options,
    id: u8,
    buf: &mut [u8],
) -> Probe {
    log.probing(true);
    let p = probe_inner(bus, log, cfg, opts, id, buf).await;
    log.probing(false);
    p
}

async fn probe_inner<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    opts: &Options,
    id: u8,
    buf: &mut [u8],
) -> Probe {
    // 1. INQUIRY, which a target answers even with a unit attention.
    let mut inq = [0u8; 36];
    let cdb = [opcode::INQUIRY, 0, 0, 0, 36, 0];
    let identity = match command::run(bus, log, cfg, id, &cdb, Data::In(&mut inq), true).await {
        Ok(out) => {
            let n = out.transferred;
            if n >= 1 && (inq[0] == 0x7F || inq[0] >> 5 == 3) {
                return Probe::NoDevice;
            }
            Identity::parse(&inq[..n])
        }
        Err(Failure::NoResponse) => return Probe::NoResponse,
        Err(Failure::Sense { .. }) => {
            log.info(format_args!(
                "SCSI ID {id} does not implement INQUIRY; treating it as a SCSI-1 direct access device"
            ));
            Identity {
                scsi1_guess: true,
                ..Identity::default()
            }
        }
        Err(e) => return Probe::Failed(e),
    };
    log.info(format_args!("SCSI Version {}", identity.version));
    log.info(format_args!(
        "[SCSI{id}] Vendor = \"{}\" Product = \"{}\" Version = \"{}\"",
        text(&identity.vendor),
        text(&identity.product),
        text(&identity.revision)
    ));
    log.info(format_args!(
        "SCSI Device Type = {}",
        type_name(identity.device_type)
    ));
    let Some(kind) = Kind::of(identity.device_type, identity.removable) else {
        return Probe::Unsupported(identity.device_type);
    };
    if matches!(identity.device_type, 0x04 | 0x08 | 0x0C) {
        log.info(format_args!(
            "No specific handler for the device type, treating as Direct Access Device."
        ));
    }
    let start_stop =
        identity.scsi1_guess || matches!(identity.device_type, 0x00 | 0x04 | 0x05 | 0x07);

    // 2./3. TEST UNIT READY, and START STOP UNIT for the types that have it.
    if !ready(bus, log, cfg, id, start_stop).await {
        return Probe::NotReady;
    }

    // 5. READ CAPACITY, or READ BLOCK LIMITS for a tape.
    let mut target = Target {
        id,
        identity,
        kind,
        start_stop,
        sector_size: 512,
        sectors: 0,
        read: Read::Read10,
        max_sectors: 0,
        limits: BlockLimits::default(),
    };
    if kind == Kind::Tape {
        let mut rbl = [0u8; 6];
        let cdb = [opcode::READ_BLOCK_LIMITS, 0, 0, 0, 0, 0];
        match command::run(bus, log, cfg, id, &cdb, Data::In(&mut rbl), true).await {
            Ok(_) => {
                target.limits = BlockLimits {
                    max: u32::from_be_bytes([0, rbl[1], rbl[2], rbl[3]]),
                    min: u16::from_be_bytes([rbl[4], rbl[5]]),
                };
                log.info(format_args!(
                    "SCSI ID {id} block limits: max {} min {}",
                    target.limits.max, target.limits.min
                ));
            }
            Err(e) => {
                log.debug(format_args!(
                    "READ BLOCK LIMITS on SCSI ID {id} failed: {e:?}"
                ));
            }
        }
        return Probe::Ready(target);
    }
    let mut cap = [0u8; 8];
    let cdb = [opcode::READ_CAPACITY_10, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut scsi1 = false;
    match command::run_exact(bus, log, cfg, id, &cdb, Data::In(&mut cap), true).await {
        Ok(_) => {
            let last = u32::from_be_bytes([cap[0], cap[1], cap[2], cap[3]]);
            let size = u32::from_be_bytes([cap[4], cap[5], cap[6], cap[7]]);
            target.sectors = u64::from(last) + 1;
            target.sector_size = if size == 0 { 512 } else { size };
        }
        Err(Failure::NoResponse) => return Probe::NoResponse,
        Err(_) => {
            // INI-032.
            log.info(format_args!(
                "Possibly SCSI-1 drive? Attempting to read up to 1 GB."
            ));
            target.sectors = 2_097_152;
            target.sector_size = 512;
            scsi1 = true;
        }
    }
    log.info(format_args!(
        "SCSI ID {id} capacity {} sectors x {} bytes",
        target.sectors, target.sector_size
    ));
    log.info(format_args!(
        "Drive total size is {} MiB",
        target.sectors * u64::from(target.sector_size) / (1024 * 1024)
    ));

    // INI-037: the READ command and its batch size.
    target.read = match opts.use_read10 {
        Some(true) => Read::Read10,
        Some(false) => Read::Read6,
        None => {
            let n = target.sector_size as usize;
            let cdb = read_cdb(Read::Read10, 0, 1);
            if n > buf.len() {
                Read::Read10
            } else {
                match command::run_exact(
                    bus,
                    log,
                    cfg,
                    id,
                    &cdb[..10],
                    Data::In(&mut buf[..n]),
                    true,
                )
                .await
                {
                    Ok(_) => Read::Read10,
                    Err(_) => Read::Read6,
                }
            }
        }
    };
    let by_cmd = match target.read {
        Read::Read6 => 256,
        Read::Read10 => 512,
    };
    let by_buffer = (opts.buffer.min(65536) / target.sector_size as usize).max(1) as u32;
    target.max_sectors = by_cmd.min(by_buffer);
    if scsi1 {
        target.max_sectors = target.max_sectors.min(128);
    }
    Probe::Ready(target)
}

/// What [`look`] saw on an ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The end of a probe other than [`Probe::Ready`].
    Other(Probe),
    /// Ready; [`Target::sectors`] is 0 where the capacity is not known.
    Ready(Target),
    /// It answers and is not ready, with its capacity as in [`capacity`].
    Waiting(Identity, Kind, NotReady, (u64, u32)),
}

/// Why a device is not ready, from the sense of TEST UNIT READY
/// (INI-005).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotReady {
    /// It waits for START STOP UNIT.
    Stopped,
    /// It is getting ready.
    Starting,
    NoMedium,
    Other,
}

impl NotReady {
    fn of(kind: Kind, f: &Failure) -> NotReady {
        let Failure::Sense { sense, .. } = f else {
            return NotReady::Other;
        };
        match sense.asc() {
            Some((0x3A, _)) => NotReady::NoMedium,
            Some((0x04, 0x01)) => NotReady::Starting,
            Some((0x04, 0x02)) => NotReady::Stopped,
            // A drive with a fixed medium that gives no reason.
            _ if kind == Kind::Disk && sense.key() == Some(SenseKey::NotReady) => NotReady::Stopped,
            _ => NotReady::Other,
        }
    }
}

/// The sectors of `id` and their size from READ CAPACITY; 0 sectors when
/// the device does not tell.
async fn capacity<B: InitiatorBus>(bus: &mut B, cfg: &Config, id: u8) -> (u64, u32) {
    let log = &mut crate::log::NoLog;
    let mut cap = [0u8; 8];
    let cdb = [opcode::READ_CAPACITY_10, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    if command::run_exact(bus, log, cfg, id, &cdb, Data::In(&mut cap), true)
        .await
        .is_err()
    {
        return (0, 512);
    }
    let last = u32::from_be_bytes([cap[0], cap[1], cap[2], cap[3]]);
    let size = u32::from_be_bytes([cap[4], cap[5], cap[6], cap[7]]);
    (u64::from(last) + 1, if size == 0 { 512 } else { size })
}

/// Looks at `id` with INQUIRY, TEST UNIT READY and READ CAPACITY
/// (INI-005): no motor starts and no medium is read.
pub async fn look<B: InitiatorBus>(bus: &mut B, cfg: &Config, id: u8) -> Look {
    let log = &mut crate::log::NoLog;
    let mut inq = [0u8; 36];
    let cdb = [opcode::INQUIRY, 0, 0, 0, 36, 0];
    let identity = match command::run(bus, log, cfg, id, &cdb, Data::In(&mut inq), true).await {
        Ok(out) if out.transferred >= 1 && (inq[0] == 0x7F || inq[0] >> 5 == 3) => {
            return Look::Other(Probe::NoDevice);
        }
        Ok(out) => Identity::parse(&inq[..out.transferred]),
        Err(Failure::NoResponse) => return Look::Other(Probe::NoResponse),
        Err(Failure::Sense { .. }) => Identity {
            scsi1_guess: true,
            ..Identity::default()
        },
        Err(e) => return Look::Other(Probe::Failed(e)),
    };
    let Some(kind) = Kind::of(identity.device_type, identity.removable) else {
        return Look::Other(Probe::Unsupported(identity.device_type));
    };
    let tur = [opcode::TEST_UNIT_READY, 0, 0, 0, 0, 0];
    if let Err(f) = command::run(bus, log, cfg, id, &tur, Data::None, true).await {
        let why = NotReady::of(kind, &f);
        // Many drives with a fixed medium name it with the motor off.
        let known = if kind == Kind::Disk {
            capacity(bus, cfg, id).await
        } else {
            (0, 512)
        };
        return Look::Waiting(identity, kind, why, known);
    }
    let (sectors, sector_size) = if kind == Kind::Tape {
        (0, 512)
    } else {
        capacity(bus, cfg, id).await
    };
    Look::Ready(Target {
        id,
        identity,
        kind,
        start_stop: false,
        sector_size,
        sectors,
        read: Read::Read10,
        max_sectors: 0,
        limits: BlockLimits::default(),
    })
}

/// TEST UNIT READY, and the START STOP UNIT sequence of INI-031 step 3
/// for the types that take it.
async fn ready<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    id: u8,
    start_stop: bool,
) -> bool {
    let tur = [opcode::TEST_UNIT_READY, 0, 0, 0, 0, 0];
    match command::run(bus, log, cfg, id, &tur, Data::None, true).await {
        Ok(_) => return true,
        Err(f) if f.key() == Some(SenseKey::NotReady) && start_stop => {}
        Err(f) => {
            log.debug(format_args!(
                "SCSI ID {id} not ready: {}",
                key_name(f.key())
            ));
            return false;
        }
    }
    match start_stop_unit(bus, log, cfg, id, true, false, false).await {
        Ok(()) => {}
        Err(f) if f.key() == Some(SenseKey::IllegalRequest) => {}
        Err(f) if f.key() == Some(SenseKey::NotReady) => {
            bus.delay_ms(1000).await;
            let _ = start_stop_unit(bus, log, cfg, id, false, true, false).await;
            let _ = start_stop_unit(bus, log, cfg, id, true, false, false).await;
        }
        Err(_) => {}
    }
    // A drive may answer the start before its motor is up to speed, or
    // take none while the motor still runs down.
    for half_seconds in 0..START_HALF_SECONDS {
        let Err(f) = command::run(bus, log, cfg, id, &tur, Data::None, true).await else {
            return true;
        };
        let asc = match &f {
            Failure::Sense { sense, .. } => sense.asc(),
            _ => None,
        };
        let starting = asc == Some((0x04, 0x01));
        if f.key() != Some(SenseKey::NotReady)
            || matches!(asc, Some((0x3A, _)))
            || !starting && half_seconds >= RESTART_HALF_SECONDS
        {
            log.debug(format_args!(
                "SCSI ID {id} not ready after its start: {} {asc:02X?}",
                key_name(f.key())
            ));
            return false;
        }
        bus.delay_ms(500).await;
        if !starting && half_seconds % 4 == 3 {
            let _ = start_stop_unit(bus, log, cfg, id, true, false, false).await;
        }
    }
    false
}

/// How long a drive that says it is starting may take, in half seconds.
const START_HALF_SECONDS: u32 = 60;
/// How long one that says nothing of the kind may take; it gets the start
/// again every 2 s.
const RESTART_HALF_SECONDS: u32 = 16;

/// START STOP UNIT (1Bh) with Start, Immed and LoEj.
pub async fn start_stop_unit<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    id: u8,
    start: bool,
    immed: bool,
    eject: bool,
) -> Result<(), Failure> {
    let cdb = [
        opcode::START_STOP_UNIT,
        u8::from(immed),
        0,
        0,
        u8::from(start) | u8::from(eject) << 1,
        0,
    ];
    command::run(bus, log, cfg, id, &cdb, Data::None, true)
        .await
        .map(|_| ())
}

/// A READ(6) or READ(10) CDB (INI-037); READ(6) only where its fields
/// reach.
pub fn read_cdb(read: Read, lba: u64, count: u32) -> [u8; 10] {
    let six = read == Read::Read6 && lba < 0x1F_FFFF && count <= 256;
    if six {
        [
            opcode::READ_6,
            (lba >> 16) as u8 & 0x1F,
            (lba >> 8) as u8,
            lba as u8,
            if count == 256 { 0 } else { count as u8 },
            0,
            0,
            0,
            0,
            0,
        ]
    } else {
        let l = (lba as u32).to_be_bytes();
        let c = (count as u16).to_be_bytes();
        [opcode::READ_10, 0, l[0], l[1], l[2], l[3], 0, c[0], c[1], 0]
    }
}

/// The length of a CDB from [`read_cdb`].
pub fn read_cdb_len(cdb: &[u8; 10]) -> usize {
    if cdb[0] == opcode::READ_6 { 6 } else { 10 }
}
