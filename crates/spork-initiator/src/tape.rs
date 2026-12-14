//! Tape imaging into a SIMH TAP image (INI-090).

use scsi_core::opcode;

use crate::bus::InitiatorBus;
use crate::command::{self, Config, Data, Failure};
use crate::image::{FileError, ImageFile, log_failure};
use crate::log::Log;
use crate::probe::Target;
use crate::sense::{SenseKey, key_name};

const REWIND: u8 = 0x01;
const FILEMARK: u32 = 0;
const END_OF_MEDIUM: u32 = 0xFFFF_FFFF;
/// Class 8: a record recorded with error (TAP-42).
const BAD: u32 = 0x8000_0000;

/// Appends SIMH TAP objects to a file.
pub struct TapWriter<'f, F: ImageFile> {
    file: &'f mut F,
    pub offset: u64,
    pub records: u64,
    pub filemarks: u64,
}

impl<'f, F: ImageFile> TapWriter<'f, F> {
    pub fn new(file: &'f mut F) -> Self {
        TapWriter {
            file,
            offset: 0,
            records: 0,
            filemarks: 0,
        }
    }

    async fn marker(&mut self, m: u32) -> Result<(), FileError> {
        self.file.write(self.offset, &m.to_le_bytes()).await?;
        self.offset += 4;
        Ok(())
    }

    /// One record: marker, data, a pad byte for odd lengths, marker.
    pub async fn record(&mut self, data: &[u8], bad: bool) -> Result<(), FileError> {
        let m = data.len() as u32 | if bad { BAD } else { 0 };
        self.marker(m).await?;
        if !data.is_empty() {
            self.file.write(self.offset, data).await?;
            self.offset += data.len() as u64;
        }
        if data.len() % 2 == 1 {
            self.file.write(self.offset, &[0]).await?;
            self.offset += 1;
        }
        self.marker(m).await?;
        self.records += 1;
        Ok(())
    }

    pub async fn filemark(&mut self) -> Result<(), FileError> {
        self.filemarks += 1;
        self.marker(FILEMARK).await
    }

    /// The end-of-medium marker after the end of data, and the file's
    /// length set to it.
    pub async fn finish(&mut self) -> Result<(), FileError> {
        self.marker(END_OF_MEDIUM).await?;
        self.file.set_len(self.offset).await?;
        self.file.flush().await
    }
}

/// How a tape image ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TapeEnd {
    pub records: u64,
    pub filemarks: u64,
    pub bytes: u64,
    /// The image reached the end of data or of the medium; `false` when
    /// imaging stopped on an error.
    pub complete: bool,
    /// Stopped on request (INI-006).
    pub stopped: bool,
}

/// Options of a tape image.
#[derive(Clone, Copy, Debug)]
pub struct TapeOptions {
    /// `[SCSI] Density` for MODE SELECT (INI-090).
    pub density: u8,
    /// `InitiatorMaxRetry`: unrecovered blocks in a row before imaging
    /// ends.
    pub max_retry: u32,
}

/// Images the tape in `t` into `file` (INI-090); rewinds it at the end.
pub async fn image<B: InitiatorBus, F: ImageFile, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    t: &Target,
    file: &mut F,
    buf: &mut [u8],
    opts: &TapeOptions,
) -> TapeEnd {
    let id = t.id;
    let cap = buf.len().min(65536);
    let fixed = t.limits.fixed_only();
    let block = fixed.unwrap_or(0);
    // MODE SELECT(6): block mode and density.
    let b = block.to_be_bytes();
    let params = [0, 0, 0x10, 8, opts.density, 0, 0, 0, 0, b[1], b[2], b[3]];
    let cdb = [opcode::MODE_SELECT_6, 0x10, 0, 0, params.len() as u8, 0];
    if let Err(f) = command::run(bus, log, cfg, id, &cdb, Data::Out(&params), true).await {
        log_failure(log, "MODE SELECT", id, &f);
    }

    let mut w = TapWriter::new(file);
    let mut bytes = 0u64;
    let mut bad_in_row = 0u32;
    let mut complete = false;
    let mut stopped = false;
    let (len, blocks) = match fixed {
        Some(n) => {
            let blocks = (cap / n as usize).max(1) as u32;
            (blocks as usize * n as usize, blocks)
        }
        None => {
            let max = if t.limits.max == 0 {
                cap
            } else {
                (t.limits.max as usize).min(cap)
            };
            (max, 0)
        }
    };
    let failed = loop {
        log.progress(bytes, 0);
        // INI-006: stopped between reads; the image is incomplete.
        if log.stop_requested() {
            log.info(format_args!(
                "Imaging of SCSI ID {id} stopped after {bytes} bytes"
            ));
            stopped = true;
            break false;
        }
        let count = if fixed.is_some() { blocks } else { len as u32 };
        let c = count.to_be_bytes();
        let cdb = [
            opcode::READ_6,
            u8::from(fixed.is_some()),
            c[1],
            c[2],
            c[3],
            0,
        ];
        let r = command::run(bus, log, cfg, id, &cdb, Data::In(&mut buf[..len]), false).await;
        let res: Result<bool, FileError> = async {
            match r {
                Ok(out) => {
                    bad_in_row = 0;
                    append(&mut w, &buf[..out.transferred], block).await?;
                    bytes += out.transferred as u64;
                    Ok(false)
                }
                Err(Failure::Sense { sense, transferred }) => {
                    let info = sense.information().unwrap_or(0);
                    // Whole blocks before the one the sense is about.
                    let before = |requested: u32| {
                        let n = i64::from(requested) - i64::from(info);
                        (n.clamp(0, i64::from(requested)) as usize) * block as usize
                    };
                    let key = sense.key();
                    if sense.filemark() {
                        let n = if fixed.is_some() { before(blocks) } else { transferred };
                        append(&mut w, &buf[..n], block).await?;
                        bytes += n as u64;
                        w.filemark().await?;
                        bad_in_row = 0;
                        Ok(false)
                    } else if sense.eom() {
                        let n = if fixed.is_some() { before(blocks).max(transferred) } else { transferred };
                        append(&mut w, &buf[..n], block).await?;
                        bytes += n as u64;
                        log.info(format_args!("End of medium on SCSI ID {id}"));
                        complete = true;
                        Ok(true)
                    } else if key == Some(SenseKey::NoSense) && sense.ili() {
                        if fixed.is_some() {
                            let n = before(blocks);
                            append(&mut w, &buf[..n], block).await?;
                            bytes += n as u64;
                            log.info(format_args!("Incorrect length block on SCSI ID {id}"));
                            w.record(&[], true).await?;
                        } else if info > 0 || (info == 0 && transferred < len) {
                            let n = (len as i64 - i64::from(info)).clamp(0, transferred as i64) as usize;
                            w.record(&buf[..n], false).await?;
                            bytes += n as u64;
                        } else {
                            log.info(format_args!("Record longer than {len} bytes truncated"));
                            w.record(&buf[..transferred], true).await?;
                            bytes += transferred as u64;
                        }
                        bad_in_row = 0;
                        Ok(false)
                    } else if key == Some(SenseKey::MediumError) {
                        let n = if fixed.is_some() { before(blocks) } else { 0 };
                        append(&mut w, &buf[..n], block).await?;
                        bytes += n as u64;
                        w.record(&[], true).await?;
                        log_failure(log, "READ", id, &Failure::Sense { sense, transferred });
                        bad_in_row += 1;
                        if bad_in_row > opts.max_retry {
                            log.info(format_args!("End of medium on SCSI ID {id}"));
                            complete = true;
                            return Ok(true);
                        }
                        Ok(false)
                    } else if key == Some(SenseKey::BlankCheck) {
                        if w.records + w.filemarks > 0 {
                            log.info(format_args!("End of data on SCSI ID {id}"));
                            complete = true;
                        } else {
                            log.info(format_args!("Reload Tape!"));
                        }
                        Ok(true)
                    } else if key == Some(SenseKey::UnitAttention) {
                        log.info(format_args!(
                            "Unit attention on SCSI ID {id}: the tape position is lost; the image is incomplete"
                        ));
                        Ok(true)
                    } else {
                        let (asc, ascq) = sense.asc().unwrap_or((0, 0));
                        log.info(format_args!(
                            "Tape read on SCSI ID {id} failed: {} ASC {asc:02X}h ASCQ {ascq:02X}h FILEMARK {} EOM {} ILI {}",
                            key_name(key),
                            u8::from(sense.filemark()),
                            u8::from(sense.eom()),
                            u8::from(sense.ili())
                        ));
                        Ok(true)
                    }
                }
                Err(f) => {
                    log_failure(log, "READ", id, &f);
                    Ok(true)
                }
            }
        }
        .await;
        match res {
            Ok(false) => {}
            Ok(true) => break false,
            Err(_) => break true,
        }
    };
    if failed || w.finish().await.is_err() {
        log.info(format_args!("Failed to write the tape image to the card"));
        complete = false;
    }
    let end = TapeEnd {
        records: w.records,
        filemarks: w.filemarks,
        bytes,
        complete,
        stopped,
    };
    let cdb = [REWIND, 1, 0, 0, 0, 0];
    let _ = command::run(bus, log, cfg, id, &cdb, Data::None, true).await;
    end
}

/// Data read in one command: one record in variable mode (`block` 0),
/// one record per block in fixed mode.
async fn append<F: ImageFile>(
    w: &mut TapWriter<'_, F>,
    data: &[u8],
    block: u32,
) -> Result<(), FileError> {
    if block == 0 {
        if !data.is_empty() {
            w.record(data, false).await?;
        }
        return Ok(());
    }
    for b in data.chunks(block as usize) {
        w.record(b, false).await?;
    }
    Ok(())
}
