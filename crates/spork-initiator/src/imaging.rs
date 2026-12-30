//! The imaging loop over the IDs (INI-030, INI-040 to INI-053).

use crate::bus::InitiatorBus;
use crate::command::Config;
use crate::image::{self, Buffers, CopyEnd, CopyOptions, Existing, Files, ImageFile};
use crate::log::{JobEnd, Log, Seen};
use crate::probe::{self, Kind, Look, Options, Probe, Target};
use crate::sense::SenseKey;
use crate::tape::{self, TapeOptions};
use crate::vhd;

/// What the configuration gives the imaging.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// IDs on the bus (8 on narrow boards).
    pub ids: u8,
    pub cmd: Config,
    /// `InitiatorVHD` (INI-075).
    pub vhd: bool,
    /// `InitiatorImageHandling`: `Err(v)` for a value out of range
    /// (INI-042).
    pub handling: Result<Existing, u8>,
    /// `InitiatorMaxRetry` (INI-051).
    pub max_retry: u32,
    /// `InitiatorUseRead10` (INI-037).
    pub use_read10: Option<bool>,
    /// `[SCSI] Density` for tapes (INI-090).
    pub density: u8,
    /// `[SCSIn] InitiatorStartSector` (INI-055).
    /// 0 starts at LBA 0, as without the key.
    pub start_sector: [u64; 8],
}

/// What the loop keeps between passes.
#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    /// IDs imaged or skipped for good.
    pub imaged: u16,
    /// Media imaged per ID since boot (INI-041).
    pub media: [u32; 8],
    invalid_logged: bool,
    complete_logged: bool,
}

impl State {
    pub fn is_imaged(&self, id: u8) -> bool {
        self.imaged & (1 << id) != 0
    }

    fn mark(&mut self, id: u8) {
        self.imaged |= 1 << id;
    }

    /// Every ID other than the initiator's is imaged or skipped (INI-053).
    pub fn complete(&self, s: &Settings) -> bool {
        (0..s.ids).all(|id| id == s.cmd.initiator_id || self.is_imaged(id))
    }
}

/// One pass over the IDs (INI-030); returns whether imaging is complete
/// (INI-053).
pub async fn pass<B: InitiatorBus, F: Files, L: Log>(
    bus: &mut B,
    files: &mut F,
    log: &mut L,
    s: &Settings,
    state: &mut State,
    bufs: &mut Buffers<'_>,
) -> bool {
    for id in 0..s.ids {
        if id == s.cmd.initiator_id || state.is_imaged(id) {
            continue;
        }
        bus.idle_ms(1000).await;
        log.info(format_args!("Scanning SCSI ID {id}"));
        match probe_id(bus, log, s, bufs, id).await {
            Probe::NoResponse | Probe::NotReady | Probe::Failed(_) => {}
            Probe::NoDevice | Probe::Unsupported(_) => state.mark(id),
            Probe::Ready(t) => image_target(bus, files, log, s, state, bufs, &t, None).await,
        }
    }
    let done = state.complete(s);
    if done && !state.complete_logged {
        state.complete_logged = true;
        log.info(format_args!(
            "Initiator: all SCSI IDs imaged - imaging complete"
        ));
    }
    done
}

/// Probes `id` (INI-031) and reports what it found (WEB-176).
async fn probe_id<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    s: &Settings,
    bufs: &mut Buffers<'_>,
    id: u8,
) -> Probe {
    let opts = Options {
        use_read10: s.use_read10,
        buffer: bufs.half(),
    };
    let p = probe::probe(bus, log, &s.cmd, &opts, id, bufs.main).await;
    if let Probe::Unsupported(t) = &p {
        log.info(format_args!(
            "SCSI Peripheral device type id {t} unsupported. Skipping this device"
        ));
    }
    log.seen(id, seen(&p));
    p
}

fn seen(p: &Probe) -> Seen<'_> {
    match p {
        Probe::NoResponse => Seen::NoResponse,
        Probe::NotReady => Seen::NotReady,
        Probe::NoDevice => Seen::NoDevice,
        Probe::Failed(_) => Seen::Failed,
        Probe::Unsupported(t) => Seen::Unsupported(*t),
        Probe::Ready(t) => Seen::Found(t),
    }
}

/// Looks at `id` while nothing is imaged (INI-005) and reports what is
/// there to [`Log::seen`].
pub async fn look<B: InitiatorBus, L: Log>(bus: &mut B, log: &mut L, s: &Settings, id: u8) {
    let look = probe::look(bus, &s.cmd, id).await;
    log.seen(
        id,
        match &look {
            Look::Ready(t) => Seen::Found(t),
            Look::Waiting(i, kind, why, cap) => Seen::Waiting(i, *kind, *why, *cap),
            Look::Other(p) => seen(p),
        },
    );
}

/// Images `id` into `name` on request (INI-005, WEB-177): probes it again
/// and copies it as the loop would, replacing an existing file of that
/// name; `vhd` asks for VHD output (INI-075). `false` when the device is
/// not ready to be imaged.
#[allow(clippy::too_many_arguments)]
pub async fn image_one<B: InitiatorBus, F: Files, L: Log>(
    bus: &mut B,
    files: &mut F,
    log: &mut L,
    s: &Settings,
    state: &mut State,
    bufs: &mut Buffers<'_>,
    id: u8,
    name: &str,
    vhd: bool,
) -> bool {
    match probe_id(bus, log, s, bufs, id).await {
        Probe::Ready(t) => {
            let s = Settings { vhd, ..*s };
            image_target(bus, files, log, &s, state, bufs, &t, Some(name)).await;
            true
        }
        _ => false,
    }
}

/// Images `t` (INI-040 to INI-055); into `explicit` when given, else
/// into the name of INI-040 and INI-042.
#[allow(clippy::too_many_arguments)]
async fn image_target<B: InitiatorBus, F: Files, L: Log>(
    bus: &mut B,
    files: &mut F,
    log: &mut L,
    s: &Settings,
    state: &mut State,
    bufs: &mut Buffers<'_>,
    t: &Target,
    explicit: Option<&str>,
) {
    let id = t.id;
    let manual = explicit.is_some();
    let handling = match s.handling {
        Ok(h) => h,
        Err(v) => {
            if !state.invalid_logged {
                state.invalid_logged = true;
                log.info(format_args!(
                    "InitiatorImageHandling is set to, {v}, which is invalid"
                ));
            }
            return;
        }
    };

    if t.kind == Kind::Tape {
        let name = match explicit {
            Some(n) => Some(image::Name::given(n)),
            None => image::choose_name(files, log, Kind::Tape, false, id, None, handling).await,
        };
        let Some(name) = name else {
            state.mark(id);
            return;
        };
        let Ok(mut file) = files.create(name.as_str(), 0, false).await else {
            log.info(format_args!(
                "Failed to open file for writing: {}",
                name.as_str()
            ));
            return;
        };
        log.info(format_args!(
            "Starting to copy drive data to {}",
            name.as_str()
        ));
        let opts = TapeOptions {
            density: s.density,
            max_retry: s.max_retry,
        };
        log.job(id, name.as_str(), 0, 1);
        let end = tape::image(bus, log, &s.cmd, t, &mut file, bufs.main, &opts).await;
        let _ = files.close(file).await;
        let deleted = end.stopped && discard(files, log, name.as_str()).await;
        log.job_done(
            id,
            if end.stopped {
                JobEnd::Stopped { deleted }
            } else if end.complete {
                JobEnd::Done { bad: 0 }
            } else {
                JobEnd::Failed
            },
        );
        log.info(format_args!(
            "Tape on SCSI ID {id}: {} records, {} filemarks, {} bytes{}",
            end.records,
            end.filemarks,
            end.bytes,
            if end.complete {
                ""
            } else {
                "; the image is incomplete"
            }
        ));
        log.info(format_args!("Finished imaging drive with id {id}"));
        state.mark(id);
        return;
    }

    let mut vhd_out = s.vhd && t.kind == Kind::Disk;
    if vhd_out && t.sector_size != 512 {
        log.info(format_args!(
            "WARNING: VHD requested but drive uses {} -byte sectors (VHD requires 512). Writing raw .hda instead.",
            t.sector_size
        ));
        vhd_out = false;
    }
    let start = s.start_sector.get(id as usize).copied().unwrap_or(0);
    let size = t.sectors.saturating_sub(start) * u64::from(t.sector_size);
    if size > 0xFFFF_FFFF && !files.exfat() {
        log.info(format_args!(
            "SCSI ID {id} is too large for this card's file system ({} MiB, FAT32 files end at 4 GiB); format the card as exFAT to image it",
            size / (1024 * 1024)
        ));
        state.mark(id);
        return;
    }
    let need = size + if vhd_out { vhd::FOOTER_LEN as u64 } else { 0 };
    if files.free() < need {
        log.info(format_args!(
            "SD Card only has {} MiB - not enough free space to image SCSI ID {id}",
            files.free() / (1024 * 1024)
        ));
        state.mark(id);
        return;
    }
    let removable = t.kind == Kind::Removable;
    let medium = removable.then(|| state.media[id as usize] + 1);
    let name = match explicit {
        Some(n) => Some(image::Name::given(n)),
        None => image::choose_name(files, log, t.kind, vhd_out, id, medium, handling).await,
    };
    let Some(name) = name else {
        state.mark(id);
        return;
    };
    let exfat = files.exfat();
    let Ok(mut file) = files.create(name.as_str(), need, exfat).await else {
        log.info(format_args!(
            "Failed to open file for writing: {}",
            name.as_str()
        ));
        return;
    };
    log.info(format_args!(
        "Starting to copy drive data to {}",
        name.as_str()
    ));
    if vhd_out {
        log.info(format_args!("VHD output enabled for SCSI ID {id}"));
    }
    if start != 0 {
        log.info(format_args!(
            "Using Alternate Start Sector {start} For SCSI ID {id}"
        ));
    }
    let opts = CopyOptions {
        max_retry: s.max_retry,
        start,
    };
    log.job(id, name.as_str(), t.sectors - start, t.sector_size);
    let end = image::copy(bus, log, &s.cmd, t, &mut file, bufs, &opts).await;
    let bad = match end {
        CopyEnd::Done { bad } => bad,
        CopyEnd::Stopped { done, .. } => {
            let _ = file.flush().await;
            let _ = files.close(file).await;
            log.info(format_args!(
                "Imaging of SCSI ID {id} stopped after {done} of {} sectors",
                t.sectors - start
            ));
            let deleted = discard(files, log, name.as_str()).await;
            spin_down(bus, log, &s.cmd, t, false).await;
            // INI-006: the loop does not image it again.
            if !manual {
                state.mark(id);
            }
            log.job_done(id, JobEnd::Stopped { deleted });
            return;
        }
        CopyEnd::MediumChanged | CopyEnd::Aborted => {
            let _ = files.close(file).await;
            if end == CopyEnd::Aborted {
                log.info(format_args!(
                    "Imaging of SCSI ID {id} stopped; the image is incomplete"
                ));
            }
            log.job_done(id, JobEnd::Failed);
            return;
        }
    };
    spin_down(bus, log, &s.cmd, t, removable).await;
    log.info(format_args!("Finished imaging drive with id {id}"));
    if bad > 0 {
        log.info(format_args!(
            "NOTE: There were {bad} bad sectors that could not be read off this drive."
        ));
    }
    if removable {
        state.media[id as usize] += 1;
    } else {
        log.info(format_args!(
            "SCSI ID {id} marked as imaged, it will not be asked again"
        ));
        state.mark(id);
    }
    if vhd_out {
        let footer = vhd::footer(size, id);
        match file.write(size, &footer).await {
            Ok(()) => log.info(format_args!("VHD footer written successfully")),
            Err(_) => log.info(format_args!("WARNING: Failed to write VHD footer")),
        }
    }
    let _ = file.flush().await;
    let _ = files.close(file).await;
    log.job_done(id, JobEnd::Done { bad });
}

/// Deletes the image of a stopped copy when that was asked for
/// (INI-006); whether it is gone.
async fn discard<F: Files, L: Log>(files: &mut F, log: &mut L, name: &str) -> bool {
    if !log.discard_requested() {
        return false;
    }
    let gone = files.delete(name).await.is_ok();
    if gone {
        log.info(format_args!("Deleted {name}"));
    } else {
        log.info(format_args!("Could not delete {name}"));
    }
    gone
}

/// Starts or stops the unit of `id` on request (WEB-177a), without
/// waiting for the end of the motor's start.
pub async fn unit<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    s: &Settings,
    id: u8,
    start: bool,
) {
    let what = if start { "Starting" } else { "Stopping" };
    log.info(format_args!("{what} the unit on SCSI ID {id}"));
    match probe::start_stop_unit(bus, log, &s.cmd, id, start, true, false).await {
        Ok(()) => {}
        Err(f) if f.key() == Some(SenseKey::IllegalRequest) => log.info(format_args!(
            "SCSI ID {id} does not implement START STOP UNIT"
        )),
        Err(f) => image::log_failure(log, "START STOP UNIT", id, &f),
    }
}

/// Stops the drive after its copy ended (INI-006, INI-052), and with
/// `eject` ejects the medium.
async fn spin_down<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cmd: &Config,
    t: &Target,
    eject: bool,
) {
    if !t.start_stop {
        return;
    }
    let id = t.id;
    if eject {
        log.info(format_args!("Ejecting media on SCSI ID: {id}"));
    } else {
        log.info(format_args!("Stopping the drive on SCSI ID {id}"));
    }
    match probe::start_stop_unit(bus, log, cmd, id, false, true, eject).await {
        Ok(()) => {}
        Err(f) if f.key() == Some(SenseKey::IllegalRequest) => {
            log.debug(format_args!(
                "SCSI ID {id} does not implement START STOP UNIT"
            ));
        }
        Err(f) => image::log_failure(log, "START STOP UNIT", id, &f),
    }
}
