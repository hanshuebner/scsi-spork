//! The imaging loop over the IDs (INI-030, INI-040 to INI-053).

use crate::bus::InitiatorBus;
use crate::command::Config;
use crate::image::{self, CopyEnd, CopyOptions, Existing, Files, ImageFile};
use crate::log::Log;
use crate::probe::{self, Kind, Options, Probe, Target};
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
    pub start_sector: [Option<u64>; 8],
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
    buf: &mut [u8],
) -> bool {
    for id in 0..s.ids {
        if id == s.cmd.initiator_id || state.is_imaged(id) {
            continue;
        }
        bus.delay_ms(1000).await;
        log.info(format_args!("Scanning SCSI ID {id}"));
        let opts = Options {
            use_read10: s.use_read10,
            buffer: buf.len() / 2,
        };
        match probe::probe(bus, log, &s.cmd, &opts, id, buf).await {
            Probe::NoResponse | Probe::NotReady | Probe::Failed(_) => {}
            Probe::NoDevice => state.mark(id),
            Probe::Unsupported(t) => {
                log.info(format_args!(
                    "SCSI Peripheral device type id {t} unsupported. Skipping this device"
                ));
                state.mark(id);
            }
            Probe::Ready(t) => image_target(bus, files, log, s, state, buf, &t).await,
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

async fn image_target<B: InitiatorBus, F: Files, L: Log>(
    bus: &mut B,
    files: &mut F,
    log: &mut L,
    s: &Settings,
    state: &mut State,
    buf: &mut [u8],
    t: &Target,
) {
    let id = t.id;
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
        let Some(name) =
            image::choose_name(files, log, Kind::Tape, false, id, None, handling).await
        else {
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
        let end = tape::image(bus, log, &s.cmd, t, &mut file, buf, &opts).await;
        let _ = files.close(file).await;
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
    let start = s
        .start_sector
        .get(id as usize)
        .copied()
        .flatten()
        .unwrap_or(0);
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
    let Some(name) = image::choose_name(files, log, t.kind, vhd_out, id, medium, handling).await
    else {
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
    let end = image::copy(bus, log, &s.cmd, t, &mut file, buf, &opts).await;
    let bad = match end {
        CopyEnd::Done { bad } => bad,
        CopyEnd::MediumChanged | CopyEnd::Aborted => {
            let _ = files.close(file).await;
            if end == CopyEnd::Aborted {
                log.info(format_args!(
                    "Imaging of SCSI ID {id} stopped; the image is incomplete"
                ));
            }
            return;
        }
    };
    // INI-052.
    if t.start_stop {
        if removable {
            log.info(format_args!("Ejecting media on SCSI ID: {id}"));
        }
        match probe::start_stop_unit(bus, log, &s.cmd, id, false, true, removable).await {
            Ok(()) => {}
            Err(f) if f.key() == Some(SenseKey::IllegalRequest) => {
                log.debug(format_args!(
                    "SCSI ID {id} does not implement START STOP UNIT"
                ));
            }
            Err(f) => image::log_failure(log, "START STOP UNIT", id, &f),
        }
    }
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
}
