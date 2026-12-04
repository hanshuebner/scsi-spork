//! In-memory CD data files and helpers that drive a CD-ROM target through
//! the engine with the scripted initiator.

#![allow(dead_code)]

use std::cell::RefCell;
use std::rc::Rc;

use scsi_core::message;
use scsi_target::mock::{Initiator, select};
use scsi_target::{BusDelays, LogicalUnit, Phase, Target, TargetConfig};
use spork_cdrom::{CdConfig, CdFiles, CdRom, CueSheet, Disc, SingleImage, cue};
use spork_config::identity::Identity;
use spork_config::settings::Quirks;
use spork_disk::{Delay, ImageStore, StoreError};

/// Content byte at `offset` of data file `file`: differs between
/// neighboring sectors and files.
pub fn pattern(file: usize, offset: u64) -> u8 {
    ((offset * 7 + file as u64 * 31 + offset / 2352) % 251) as u8
}

/// A data file in memory; clones share the data.
#[derive(Clone, Default)]
pub struct Mem {
    pub data: Rc<Vec<u8>>,
    /// Reads touching this byte offset fail.
    pub fail_at: Option<u64>,
}

impl Mem {
    pub fn new(file: usize, len: usize) -> Self {
        Mem {
            data: Rc::new((0..len as u64).map(|o| pattern(file, o)).collect()),
            fail_at: None,
        }
    }
}

impl ImageStore for Mem {
    fn size(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        if self
            .fail_at
            .is_some_and(|at| (offset..offset + buf.len() as u64).contains(&at))
        {
            return Err(StoreError::Read);
        }
        let o = offset as usize;
        buf.copy_from_slice(&self.data[o..o + buf.len()]);
        Ok(())
    }

    async fn write(&mut self, _offset: u64, _data: &[u8]) -> Result<(), StoreError> {
        Err(StoreError::Write)
    }
}

/// The named data files of a disc, with a log of the files opened.
#[derive(Clone, Default)]
pub struct Files {
    pub files: Vec<(String, Mem)>,
    pub opened: Rc<RefCell<Vec<usize>>>,
    /// Files open at this moment.
    pub open_now: Rc<RefCell<usize>>,
}

impl Files {
    pub fn new(files: &[(&str, usize)]) -> Self {
        Files {
            files: files
                .iter()
                .enumerate()
                .map(|(i, (n, len))| (n.to_string(), Mem::new(i, *len)))
                .collect(),
            ..Files::default()
        }
    }

    /// Parses `cue` against these files, in `FILE` order.
    pub fn sheet(&self, cue: &str) -> CueSheet {
        let mut order = Vec::new();
        let sheet = cue::parse(cue.as_bytes(), |name, _| {
            let name = std::str::from_utf8(name).unwrap();
            let i = self.files.iter().position(|(n, _)| n == name)?;
            order.push(i);
            Some(self.files[i].1.size())
        })
        .expect("cue sheet");
        assert_eq!(order, (0..order.len()).collect::<Vec<_>>(), "FILE order");
        sheet
    }

    /// Expected bytes of file `file` from `offset`.
    pub fn bytes(&self, file: usize, offset: u64, len: usize) -> Vec<u8> {
        self.files[file].1.data[offset as usize..offset as usize + len].to_vec()
    }
}

impl CdFiles for Files {
    type File = Mem;

    fn size(&self, index: usize) -> u64 {
        self.files[index].1.size()
    }

    async fn open(&mut self, index: usize) -> Result<Mem, StoreError> {
        let mut open = self.open_now.borrow_mut();
        assert_eq!(*open, 0, "one file open at a time");
        *open += 1;
        self.opened.borrow_mut().push(index);
        self.files
            .get(index)
            .map(|(_, m)| m.clone())
            .ok_or(StoreError::Read)
    }

    async fn close(&mut self, _index: usize, _file: Mem) {
        *self.open_now.borrow_mut() -= 1;
    }
}

/// Records every delay.
#[derive(Clone, Default)]
pub struct Delays(pub Rc<RefCell<Vec<u32>>>);

impl Delay for Delays {
    async fn delay_us(&mut self, us: u32) {
        self.0.borrow_mut().push(us);
    }
}

pub type Cd = CdRom<Files, Delays>;
pub type PlainCd = CdRom<SingleImage<Mem>, Delays>;

pub fn config() -> CdConfig {
    CdConfig {
        block_size: 2048,
        type_modifier: 0,
        identity: Identity {
            vendor: *b"SPORK   ",
            product: *b"CDROM           ",
            version: *b"2.3A",
            serial: None,
        },
        firmware_id: b"scsi-spork Picov2026.12.01",
        scsi2: true,
        quirks: Quirks::None,
        eject_overrides_lock: false,
        stopped_unit_serves_media: false,
        original_mode_pages: false,
        reinsert_after_eject: true,
        reinsert_on_inquiry: true,
        start_ejected: false,
        audio: true,
        cda_volume: 0x3F,
        vendor_extensions: 0,
    }
}

pub fn target<F: CdFiles>(config: CdConfig, disc: Option<Disc<F>>) -> Target<CdRom<F, Delays>> {
    target_ua(config, disc, false)
}

pub fn target_ua<F: CdFiles>(
    config: CdConfig,
    disc: Option<Disc<F>>,
    unit_attention: bool,
) -> Target<CdRom<F, Delays>> {
    let mut t = Target::new(
        TargetConfig {
            id: 3,
            sync: None,
            scsi2: config.scsi2,
            report_unit_attention: unit_attention,
            delays: BusDelays::default(),
        },
        CdRom::new(config, disc, Delays::default()),
    );
    if unit_attention {
        // Clear the power-on unit attention.
        select(&mut t, cmd(&TUR));
    }
    t
}

/// A CD on `files` laid out by `cue`.
pub fn cue_cd(config: CdConfig, files: &Files, cue: &str) -> Target<Cd> {
    let sheet = files.sheet(cue);
    target(config, Some(Disc::cue(files.clone(), sheet)))
}

/// An ISO image of `sectors` 2048-byte sectors.
pub fn iso(config: CdConfig, sectors: usize) -> Target<PlainCd> {
    target(
        config,
        Some(Disc::plain(SingleImage::new(Mem::new(0, sectors * 2048)))),
    )
}

/// A SCSI-2 host: selection with ATN and IDENTIFY.
pub fn scsi2() -> Initiator {
    Initiator::default().send(Phase::MessageOut, &[message::identify(0, false)])
}

pub fn cmd(cdb: &[u8]) -> Initiator {
    scsi2().command(cdb)
}

/// Runs `cdb` and returns the status byte and the DATA IN bytes.
pub fn run<L: LogicalUnit>(t: &mut Target<L>, cdb: &[u8]) -> (u8, Vec<u8>) {
    let ini = select(t, cmd(cdb));
    (ini.status()[0], ini.data_in())
}

/// Runs `cdb`, which must end GOOD, and returns its DATA IN bytes.
pub fn good<L: LogicalUnit>(t: &mut Target<L>, cdb: &[u8]) -> Vec<u8> {
    let (status, data) = run(t, cdb);
    assert_eq!(status, 0x00, "CDB {cdb:02X?}: sense {:02X?}", sense_of(t));
    data
}

/// Runs `cdb`, which must end CHECK CONDITION without data, and returns
/// sense key, ASC and ASCQ.
pub fn check<L: LogicalUnit>(t: &mut Target<L>, cdb: &[u8]) -> (u8, u8, u8) {
    let (status, data) = run(t, cdb);
    assert_eq!(status, 0x02, "CDB {cdb:02X?}");
    assert!(data.is_empty(), "no data before CHECK CONDITION");
    let (k, a, q, _) = sense_of(t);
    (k, a, q)
}

pub fn sense_of<L: LogicalUnit>(t: &mut Target<L>) -> (u8, u8, u8, Option<u32>) {
    let ini = select(t, cmd(&[0x03, 0, 0, 0, 18, 0]));
    let s = ini.data_in();
    let info = (s[0] & 0x80 != 0).then(|| u32::from_be_bytes([s[3], s[4], s[5], s[6]]));
    (s[2] & 0x0F, s[12], s[13], info)
}

pub fn read10(lba: u32, blocks: u16) -> [u8; 10] {
    let l = lba.to_be_bytes();
    let n = blocks.to_be_bytes();
    [0x28, 0, l[0], l[1], l[2], l[3], 0, n[0], n[1], 0]
}

/// READ CD: expected sector type, LBA, count, main channel byte,
/// sub-channel byte.
pub fn read_cd(expected: u8, lba: u32, count: u32, main: u8, sub: u8) -> [u8; 12] {
    let l = lba.to_be_bytes();
    let n = count.to_be_bytes();
    [
        0xBE,
        expected << 2,
        l[0],
        l[1],
        l[2],
        l[3],
        n[1],
        n[2],
        n[3],
        main,
        sub,
        0,
    ]
}

/// READ TOC with MSF flag, format, track and allocation length.
pub fn read_toc(msf: bool, format: u8, track: u8, alloc: u16) -> [u8; 10] {
    let a = alloc.to_be_bytes();
    [
        0x43,
        if msf { 0x02 } else { 0 },
        format,
        0,
        0,
        0,
        track,
        a[0],
        a[1],
        0,
    ]
}

pub const TUR: [u8; 6] = [0; 6];
pub const NOT_PRESENT: (u8, u8, u8) = (0x02, 0x3A, 0x00);
pub const ILLEGAL_MODE: (u8, u8, u8) = (0x05, 0x64, 0x00);
/// BLANK CHECK, ILLEGAL MODE FOR THIS TRACK: the wrong track type for
/// the command (CDR-12, CDR-44).
pub const WRONG_TRACK: (u8, u8, u8) = (0x08, 0x64, 0x00);
pub const INVALID_FIELD: (u8, u8, u8) = (0x05, 0x24, 0x00);
pub const OUT_OF_RANGE: (u8, u8, u8) = (0x05, 0x21, 0x00);

/// A single-bin disc as written by CD rippers: a Mode 1 raw data track of
/// 100 sectors, then two audio tracks; track 2 has a stored pregap of 150
/// sectors, track 3 an unstored pregap of 10 sectors.
pub const MIXED_CUE: &str = "REM a comment\r\n\
FILE \"game.bin\" BINARY\r\n\
  TRACK 01 MODE1/2352\r\n\
    INDEX 01 00:00:00\r\n\
  TRACK 02 AUDIO\r\n\
    INDEX 00 00:01:25\r\n\
    INDEX 01 00:03:25\r\n\
  TRACK 03 AUDIO\r\n\
    PREGAP 00:00:10\r\n\
    INDEX 01 00:05:00\r\n";

/// Sectors of `game.bin`: 100 data, 150 stored pregap and 125 data of
/// track 2, 75 of track 3. On the disc track 3 starts at LBA 375 and its
/// data at 385; the lead-out is 460.
pub const MIXED_SECTORS: usize = 100 + 275 + 75;

pub fn mixed_files() -> Files {
    Files::new(&[("game.bin", MIXED_SECTORS * 2352)])
}

pub fn mixed(config: CdConfig) -> (Target<Cd>, Files) {
    let f = mixed_files();
    (cue_cd(config, &f, MIXED_CUE), f)
}

/// One file per track: a Mode 1 data track of 40 sectors, an audio track
/// of 30 sectors behind an unstored pregap of 10, an audio track of 20
/// sectors with a stored pregap of 5.
pub const MULTI_CUE: &str = "FILE \"data.iso\" BINARY
TRACK 01 MODE1/2048
INDEX 01 00:00:00
FILE \"track02.bin\" BINARY
TRACK 02 AUDIO
PREGAP 00:00:10
INDEX 01 00:00:00
FILE \"./track03.bin\" BINARY
TRACK 03 AUDIO
INDEX 00 00:00:00
INDEX 01 00:00:05
";

pub fn multi_files() -> Files {
    Files::new(&[
        ("data.iso", 40 * 2048),
        ("track02.bin", 30 * 2352),
        ("track03.bin", 25 * 2352),
    ])
}

pub fn multi(config: CdConfig) -> (Target<Cd>, Files) {
    let f = multi_files();
    (cue_cd(config, &f, MULTI_CUE), f)
}
