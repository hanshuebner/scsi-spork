//! Output files and the copy loop (INI-040 to INI-055, INI-070,
//! INI-071).

use core::fmt::Write as _;

use crate::bus::InitiatorBus;
use crate::command::{self, Config, Data, Failure};
use crate::log::Log;
use crate::probe::{self, Kind, Target};
use crate::sense::{SenseKey, key_name};

/// Longest output file name: the names of INI-040 (`RM00_imaged(999)-999.img`)
/// and the names given in the web interface (WEB-177).
pub const NAME_MAX: usize = 64;

/// A file name built in place.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Name {
    buf: [u8; NAME_MAX],
    len: usize,
}

impl Name {
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }

    fn new() -> Name {
        Name {
            buf: [0; NAME_MAX],
            len: 0,
        }
    }

    /// A given name, cut at [`NAME_MAX`] bytes on a character boundary.
    pub fn given(s: &str) -> Name {
        let mut end = s.len().min(NAME_MAX);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        let mut n = Name::new();
        n.buf[..end].copy_from_slice(&s.as_bytes()[..end]);
        n.len = end;
        n
    }
}

impl core::fmt::Write for Name {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let b = s.as_bytes();
        if self.len + b.len() > NAME_MAX {
            return Err(core::fmt::Error);
        }
        self.buf[self.len..self.len + b.len()].copy_from_slice(b);
        self.len += b.len();
        Ok(())
    }
}

impl core::fmt::Debug for Name {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Prefix and extension of the output file (INI-040, INI-075, INI-090).
pub fn prefix_ext(kind: Kind, vhd: bool) -> (&'static str, &'static str) {
    match kind {
        Kind::Disk if vhd => ("HD", ".vhd"),
        Kind::Disk => ("HD", ".hda"),
        Kind::Optical => ("CD", ".iso"),
        Kind::Mo => ("MO", ".img"),
        Kind::Removable => ("RM", ".img"),
        Kind::Tape => ("TP", ".tap"),
    }
}

/// The output name (INI-040, INI-041, INI-042): `<PP><i>0_imaged`, the
/// medium count `(k)` of a removable medium, and the copy number `-NNN`
/// from 2 on.
pub fn name(kind: Kind, vhd: bool, id: u8, medium: Option<u32>, copy: u32) -> Name {
    let (pp, ext) = prefix_ext(kind, vhd);
    let mut n = Name::new();
    let _ = write!(n, "{pp}{}0_imaged", id_char(id));
    if let Some(k) = medium {
        let _ = write!(n, "({k})");
    }
    if copy >= 2 {
        let _ = write!(n, "-{copy:03}");
    }
    let _ = n.write_str(ext);
    n
}

fn id_char(id: u8) -> char {
    char::from_digit(u32::from(id), 16)
        .unwrap_or('?')
        .to_ascii_uppercase()
}

/// A file the image goes into.
pub trait ImageFile {
    /// Writes `data` at byte `offset`.
    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), FileError>;
    /// Makes what was written durable (INI-050).
    async fn flush(&mut self) -> Result<(), FileError>;
    /// Sets the file's length (the tape image's end, INI-090).
    async fn set_len(&mut self, len: u64) -> Result<(), FileError>;
}

/// The card the images go to.
pub trait Files {
    type File: ImageFile;
    async fn exists(&mut self, name: &str) -> bool;
    async fn delete(&mut self, name: &str) -> Result<(), FileError>;
    /// Creates `name`, truncating it if it exists, preallocated to
    /// `size` bytes when `preallocate` (INI-044).
    async fn create(
        &mut self,
        name: &str,
        size: u64,
        preallocate: bool,
    ) -> Result<Self::File, FileError>;
    /// Closes a file.
    async fn close(&mut self, file: Self::File) -> Result<(), FileError>;
    /// Free bytes on the card.
    fn free(&self) -> u64;
    /// The file system is exFAT (files of 4 GiB and more, INI-036, and
    /// preallocation, INI-044).
    fn exfat(&self) -> bool;
}

/// A file operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileError;

/// `InitiatorImageHandling` (INI-042).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Existing {
    Skip,
    Number,
    Overwrite,
}

/// The name to write to, after the rules for an existing file (INI-042).
/// `None`: skip the ID (logged).
pub async fn choose_name<F: Files, L: Log>(
    files: &mut F,
    log: &mut L,
    kind: Kind,
    vhd: bool,
    id: u8,
    medium: Option<u32>,
    handling: Existing,
) -> Option<Name> {
    let first = name(kind, vhd, id, medium, 1);
    if !files.exists(first.as_str()).await {
        return Some(first);
    }
    match handling {
        Existing::Skip => {
            log.info(format_args!(
                "File {} already exists, skipping SCSI ID {id}",
                first.as_str()
            ));
            None
        }
        Existing::Overwrite => {
            log.info(format_args!("Deleting existing image {}", first.as_str()));
            files.delete(first.as_str()).await.ok()?;
            Some(first)
        }
        Existing::Number => {
            for copy in 2..=999 {
                let n = name(kind, vhd, id, medium, copy);
                if !files.exists(n.as_str()).await {
                    return Some(n);
                }
            }
            log.info(format_args!(
                "Max images created from SCSI ID {id}, skipping image creation"
            ));
            None
        }
    }
}

/// How a copy ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyEnd {
    /// Every sector read or skipped; `bad` were skipped.
    Done { bad: u64 },
    /// A removable medium changed (INI-051): the image is incomplete.
    MediumChanged,
    /// The target stopped answering, or the card failed.
    Aborted,
    /// Stopped on request after `done` sectors (INI-006).
    Stopped { done: u64, bad: u64 },
}

/// Options of the copy loop.
#[derive(Clone, Copy, Debug)]
pub struct CopyOptions {
    /// `InitiatorMaxRetry` (INI-051).
    pub max_retry: u32,
    /// LBA to start at (INI-055).
    pub start: u64,
}

/// Sectors per batch: the most up to `max` that keep SD writes whole
/// multiples of lcm(sector size, 512) (INI-050).
pub fn batch_sectors(sector_size: u32, max: u32) -> u32 {
    let g = gcd(sector_size, 512);
    let step = 512 / g; // sectors per lcm
    if max >= step {
        max / step * step
    } else {
        max.max(1)
    }
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// One READ of `count` sectors at `lba` into `buf` (INI-071).
async fn read<B: InitiatorBus, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    t: &Target,
    lba: u64,
    count: u32,
    buf: &mut [u8],
) -> Result<(), Failure> {
    let cdb = probe::read_cdb(t.read, lba, count);
    let len = probe::read_cdb_len(&cdb);
    let bytes = count as usize * t.sector_size as usize;
    // A removable medium's unit attention is looked at here (INI-051).
    let repeat = t.kind != Kind::Removable;
    let mut attentions = 0;
    loop {
        match command::run_exact(
            bus,
            log,
            cfg,
            t.id,
            &cdb[..len],
            Data::In(&mut buf[..bytes]),
            repeat,
        )
        .await
        {
            Err(Failure::Sense { sense, .. })
                if sense.key() == Some(SenseKey::UnitAttention)
                    && !matches!(sense.asc(), Some((0x28 | 0x29, _)))
                    && attentions < command::UNIT_ATTENTION_REPEATS =>
            {
                attentions += 1;
            }
            r => return r.map(|_| ()),
        }
    }
}

fn medium_changed(f: &Failure) -> bool {
    matches!(f, Failure::Sense { sense, .. }
        if sense.key() == Some(SenseKey::UnitAttention) && matches!(sense.asc(), Some((0x28 | 0x29, _))))
}

/// Logs a failed command (INI-051).
pub fn log_failure<L: Log>(log: &mut L, what: &str, id: u8, f: &Failure) {
    match f {
        Failure::Sense { sense, .. } => {
            let mut line = [0u8; 3 * 18];
            let mut n = 0;
            for b in &sense.raw[..sense.len] {
                for c in [hex_digit(b >> 4), hex_digit(b & 15), b' '] {
                    line[n] = c;
                    n += 1;
                }
            }
            log.info(format_args!(
                "-- Sense data: {}",
                core::str::from_utf8(&line[..n]).unwrap_or("").trim_end()
            ));
            let (asc, ascq) = sense.asc().unwrap_or((0, 0));
            log.info(format_args!(
                "-- {what} on target {id} failed with status 2 and sense_key {} ({}), ASC {asc:02X}h ASCQ {ascq:02X}h",
                sense.raw[2] & 0x0F,
                key_name(sense.key())
            ));
        }
        Failure::Status(s) => log.info(format_args!(
            "-- {what} on target {id} failed with status {s}"
        )),
        other => log.info(format_args!("-- {what} on target {id} failed: {other:?}")),
    }
}

fn hex_digit(v: u8) -> u8 {
    b"0123456789ABCDEF"[v as usize & 15]
}

/// The initiator's working memory (INI-050). `main` serves the probe and
/// tape records; the copy loop reads the bus into one half while the
/// other goes to the card. Without a `second` buffer the halves are the
/// two halves of `main`; with one, `main` and `second` are the halves,
/// each cut to the shorter length.
pub struct Buffers<'a> {
    pub main: &'a mut [u8],
    pub second: &'a mut [u8],
}

impl<'a> Buffers<'a> {
    /// `main` alone, split in halves for the copy.
    pub fn one(main: &'a mut [u8]) -> Self {
        Self {
            main,
            second: &mut [],
        }
    }

    /// Bytes in each half of the copy loop.
    pub fn half(&self) -> usize {
        if self.second.is_empty() {
            self.main.len() / 2
        } else {
            self.main.len().min(self.second.len())
        }
    }

    fn halves(&mut self) -> (&mut [u8], &mut [u8]) {
        let half = self.half();
        if self.second.is_empty() {
            self.main.split_at_mut(half)
        } else {
            (&mut self.main[..half], &mut self.second[..half])
        }
    }
}

/// Copies the target's sectors from `opts.start` to the end into `file`
/// (INI-050, INI-051): batches of [`batch_sectors`], each flushed, with
/// at most one progress line per percent; while one half of `buf` is written to the card the next batch
/// is read into the other. Failed reads are retried, from the second
/// retry on sector by sector, and a sector that keeps failing is
/// skipped.
pub async fn copy<B: InitiatorBus, F: ImageFile, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    t: &Target,
    file: &mut F,
    bufs: &mut Buffers<'_>,
    opts: &CopyOptions,
) -> CopyEnd {
    let size = t.sector_size as usize;
    let half = bufs.half();
    let per = batch_sectors(
        t.sector_size,
        t.max_sectors.min((half / size).max(1) as u32),
    );
    let total = t.sectors.saturating_sub(opts.start);
    let (mut a, mut b) = bufs.halves();
    let started = bus.now_ms();
    let mut lba = opts.start;
    let mut bad = 0u64;
    // The batch in `b` waiting to be written: its LBA and sector count.
    let mut pending: Option<(u64, u32)> = None;
    // INI-050: the percentage last logged; at most one line per percent.
    let mut logged_pct = u64::MAX;

    while lba < t.sectors || pending.is_some() {
        let count = (t.sectors - lba).min(u64::from(per)) as u32;
        let reading = lba < t.sectors;
        // Read the next batch into `a` while `b` goes to the card.
        let (r, w) = {
            let rd = async {
                if reading {
                    Some(read(bus, log, cfg, t, lba, count, a).await)
                } else {
                    None
                }
            };
            let wr = async {
                match pending {
                    Some((plba, pcount)) => {
                        let off = (plba - opts.start) * size as u64;
                        let len = pcount as usize * size;
                        Some(match file.write(off, &b[..len]).await {
                            Ok(()) => file.flush().await,
                            Err(e) => Err(e),
                        })
                    }
                    None => None,
                }
            };
            embassy_futures::join::join(rd, wr).await
        };
        if let Some(Err(_)) = w {
            log.info(format_args!("Failed to write image data to the card"));
            return CopyEnd::Aborted;
        }
        if let Some((plba, pcount)) = pending.take() {
            let done = plba + u64::from(pcount) - opts.start;
            let pct = done * 100 / total.max(1);
            if pct != logged_pct {
                logged_pct = pct;
                let ms = (bus.now_ms() - started).max(1);
                log.info(format_args!(
                    "SCSI read succeeded, sectors done: {done} / {total} speed {} kB/s - {pct}%",
                    done * size as u64 / ms,
                ));
            }
            log.progress(done, total);
            // INI-006: the batch just written is the last one.
            if log.stop_requested() {
                return CopyEnd::Stopped { done, bad };
            }
        }
        let Some(r) = r else { break };
        match r {
            Ok(()) => {}
            Err(f) if medium_changed(&f) => {
                log.info(format_args!(
                    "Medium changed during imaging of SCSI ID {}",
                    t.id
                ));
                return CopyEnd::MediumChanged;
            }
            Err(Failure::NoResponse) => return CopyEnd::Aborted,
            Err(f) => {
                log.info(format_args!(
                    "Failed to transfer {count} sectors starting at {lba}"
                ));
                log_failure(log, "READ", t.id, &f);
                match retry(bus, log, cfg, t, file, a, lba, count, opts).await {
                    Retried::Ok(n) => {
                        bad += n;
                        lba += u64::from(count);
                        continue;
                    }
                    Retried::MediumChanged => return CopyEnd::MediumChanged,
                    Retried::Aborted => return CopyEnd::Aborted,
                }
            }
        }
        pending = Some((lba, count));
        lba += u64::from(count);
        core::mem::swap(&mut a, &mut b);
    }
    CopyEnd::Done { bad }
}

enum Retried {
    /// The batch is in the file, with this many sectors skipped.
    Ok(u64),
    MediumChanged,
    Aborted,
}

/// The retries of INI-051 for the batch at `lba`; writes what it reads.
#[allow(clippy::too_many_arguments)]
async fn retry<B: InitiatorBus, F: ImageFile, L: Log>(
    bus: &mut B,
    log: &mut L,
    cfg: &Config,
    t: &Target,
    file: &mut F,
    buf: &mut [u8],
    lba: u64,
    count: u32,
    opts: &CopyOptions,
) -> Retried {
    let size = t.sector_size as usize;
    let max = opts.max_retry;
    // The first retry reads the batch whole.
    if max >= 1 {
        bus.delay_ms(400).await;
        log.info(format_args!("Retrying.. 1/{max}"));
        match read(bus, log, cfg, t, lba, count, buf).await {
            Ok(()) => {
                let off = (lba - opts.start) * size as u64;
                return match file.write(off, &buf[..count as usize * size]).await {
                    Ok(()) => Retried::Ok(0),
                    Err(_) => Retried::Aborted,
                };
            }
            Err(f) if medium_changed(&f) => return Retried::MediumChanged,
            Err(f) => log_failure(log, "READ", t.id, &f),
        }
    }
    // From the second on, one sector at a time.
    if count > 1 {
        log.info(format_args!("Multiple failures, retrying sector-by-sector"));
    }
    let mut bad = 0;
    for s in 0..count {
        let at = lba + u64::from(s);
        let mut ok = false;
        for k in 2..=max.max(1) {
            if count == 1 || k > 2 {
                bus.delay_ms(400).await;
                log.info(format_args!("Retrying.. {k}/{max}"));
            }
            match read(bus, log, cfg, t, at, 1, buf).await {
                Ok(()) => {
                    ok = true;
                    break;
                }
                Err(f) if medium_changed(&f) => return Retried::MediumChanged,
                Err(Failure::NoResponse) => return Retried::Aborted,
                Err(f) => log_failure(log, "READ", t.id, &f),
            }
        }
        if ok {
            let off = (at - opts.start) * size as u64;
            if file.write(off, &buf[..size]).await.is_err() {
                return Retried::Aborted;
            }
        } else {
            log.info(format_args!("Retry limit exceeded, skipping one sector"));
            bad += 1;
        }
    }
    if file.flush().await.is_err() {
        return Retried::Aborted;
    }
    Retried::Ok(bad)
}
