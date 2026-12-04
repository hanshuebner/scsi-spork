//! In-memory tape images, folders and disks, and helpers that drive a tape
//! target through the engine with the scripted initiator.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use scsi_core::message;
use scsi_target::mock::{Initiator, check_mode_page_lengths, mode_round_trip, select};
use scsi_target::{BusDelays, Phase, Target, TargetConfig};
use spork_config::identity::Identity;
use spork_config::settings::Quirks;
use spork_disk::{Delay, ImageStore, StoreError};
use spork_tape::{
    CopyDisk, CopyPeers, Extension, FolderError, NAME_MAX, Personality, Tape, TapeConfig,
    TapeFolder, TapeImage,
};

/// An image file in memory; clones share the data.
#[derive(Clone, Default)]
pub struct Mem {
    pub data: Rc<RefCell<Vec<u8>>>,
    pub read_only: bool,
    /// Accesses touching this byte offset fail.
    pub fail_at: Option<(u64, StoreError)>,
    pub flushes: Rc<RefCell<u32>>,
}

impl Mem {
    pub fn new(bytes: &[u8]) -> Self {
        Mem {
            data: Rc::new(RefCell::new(bytes.to_vec())),
            ..Mem::default()
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.data.borrow().clone()
    }

    fn check(&self, offset: u64, len: usize) -> Result<(), StoreError> {
        match self.fail_at {
            Some((at, e)) if (offset..offset + len as u64).contains(&at) => Err(e),
            _ => Ok(()),
        }
    }
}

impl ImageStore for Mem {
    fn size(&self) -> u64 {
        self.data.borrow().len() as u64
    }

    fn read_only(&self) -> bool {
        self.read_only
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        self.check(offset, buf.len())?;
        let d = self.data.borrow();
        let o = offset as usize;
        buf.copy_from_slice(&d[o..o + buf.len()]);
        Ok(())
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        self.check(offset, data.len())?;
        let mut d = self.data.borrow_mut();
        let o = offset as usize;
        if d.len() < o + data.len() {
            d.resize(o + data.len(), 0);
        }
        d[o..o + data.len()].copy_from_slice(data);
        Ok(())
    }
    async fn flush(&mut self) -> Result<(), StoreError> {
        *self.flushes.borrow_mut() += 1;
        Ok(())
    }
}

impl TapeImage for Mem {
    async fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        self.data.borrow_mut().truncate(len as usize);
        Ok(())
    }
}

/// Named tape files, shared between a [`Folder`] and the test.
pub type Files = Rc<RefCell<Vec<(Vec<u8>, Mem)>>>;

/// The files of a tape in memory: a folder tape, or a single image file.
#[derive(Clone)]
pub struct Folder {
    pub files: Files,
    pub folder: bool,
    /// Opening the tape file with this index fails.
    pub fail_open: Rc<RefCell<Option<usize>>>,
}

impl Folder {
    pub fn tape(files: &[(&str, &[u8])]) -> Self {
        Folder {
            files: Rc::new(RefCell::new(
                files
                    .iter()
                    .map(|(n, d)| (n.as_bytes().to_vec(), Mem::new(d)))
                    .collect(),
            )),
            folder: true,
            fail_open: Rc::default(),
        }
    }

    pub fn single(data: &[u8]) -> Self {
        let mut f = Folder::tape(&[("TP2.img", data)]);
        f.folder = false;
        f
    }

    pub fn file(&self, i: usize) -> Vec<u8> {
        self.files.borrow()[i].1.bytes()
    }

    pub fn names(&self) -> Vec<String> {
        self.files
            .borrow()
            .iter()
            .map(|(n, _)| String::from_utf8(n.clone()).unwrap())
            .collect()
    }

    pub fn set_read_only(&self) {
        for (_, m) in self.files.borrow_mut().iter_mut() {
            m.read_only = true;
        }
    }
}

impl TapeFolder for Folder {
    type File = Mem;

    fn is_folder(&self) -> bool {
        self.folder
    }

    fn count(&self) -> usize {
        self.files.borrow().len()
    }

    fn size(&self, index: usize) -> u64 {
        self.files.borrow()[index].1.size()
    }

    fn last_name(&self, out: &mut [u8; NAME_MAX]) -> usize {
        let files = self.files.borrow();
        let n = &files[files.len() - 1].0;
        out[..n.len()].copy_from_slice(n);
        n.len()
    }

    async fn open(&mut self, index: usize) -> Result<Mem, FolderError> {
        if *self.fail_open.borrow() == Some(index) {
            return Err(FolderError::Open);
        }
        self.files
            .borrow()
            .get(index)
            .map(|(_, m)| m.clone())
            .ok_or(FolderError::Open)
    }

    async fn close(&mut self, _index: usize, _file: Mem) {}

    async fn create(&mut self, name: &[u8]) -> Result<(), FolderError> {
        if !self.folder {
            return Err(FolderError::Create);
        }
        self.files.borrow_mut().push((name.to_vec(), Mem::new(&[])));
        Ok(())
    }

    async fn remove_after(&mut self, index: usize) -> Result<(), FolderError> {
        self.files.borrow_mut().truncate(index + 1);
        Ok(())
    }
}

/// Disks of the same device for COPY.
#[derive(Clone, Default)]
pub struct Disks {
    pub disks: Rc<RefCell<HashMap<u8, (Mem, u32)>>>,
    pub finished: Rc<RefCell<u32>>,
}

impl Disks {
    pub fn add(&self, id: u8, block_size: u32, data: &[u8]) -> Mem {
        let m = Mem::new(data);
        self.disks.borrow_mut().insert(id, (m.clone(), block_size));
        m
    }
}

impl CopyPeers for Disks {
    fn disk(&mut self, id: u8) -> Option<CopyDisk> {
        self.disks.borrow().get(&id).map(|(m, bs)| CopyDisk {
            block_size: *bs,
            blocks: m.size() / u64::from(*bs),
            read_only: m.read_only,
        })
    }

    async fn read(&mut self, id: u8, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        let mut m = self.disks.borrow().get(&id).unwrap().0.clone();
        m.read(offset, buf).await
    }

    async fn write(&mut self, id: u8, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        let mut m = self.disks.borrow().get(&id).unwrap().0.clone();
        m.write(offset, data).await
    }

    async fn finish_write(&mut self, _id: u8) -> Result<(), StoreError> {
        *self.finished.borrow_mut() += 1;
        Ok(())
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

pub type TestTape = Tape<Folder, Disks, Delays>;

pub const TAPE_ID: u8 = 2;

pub fn config() -> TapeConfig {
    TapeConfig {
        id: TAPE_ID,
        personality: Personality::Generic,
        block_size: 512,
        density: 0x13,
        capacity_mb: 0,
        early_warning_kb: 0,
        create_volumes: true,
        type_modifier: 0,
        identity: Identity {
            vendor: *b"SPORK   ",
            product: *b"TAPE            ",
            version: *b"2026",
            serial: None,
        },
        firmware_id: b"Spork Pico v2026.12.01",
        build_date: *b"120126",
        scsi2: true,
        quirks: Quirks::None,
        raw_filemarks: false,
    }
}

pub fn target_with(config: TapeConfig, folder: Folder, ext: Extension) -> Target<TestTape> {
    let mut tape = Tape::new(config, Disks::default(), Delays::default());
    assert!(embassy_futures::block_on(tape.insert(folder, ext)).is_ok());
    Target::new(
        TargetConfig {
            id: TAPE_ID,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        tape,
    )
}

/// A raw single-file tape with 512-byte blocks.
pub fn raw(data: &[u8]) -> (Target<TestTape>, Folder) {
    let f = Folder::single(data);
    (target_with(config(), f.clone(), Extension::Other), f)
}

/// A folder tape.
pub fn folder(files: &[(&str, &[u8])]) -> (Target<TestTape>, Folder) {
    let f = Folder::tape(files);
    (target_with(config(), f.clone(), Extension::Other), f)
}

/// A record image named with `ext`.
pub fn record(data: &[u8], ext: Extension) -> (Target<TestTape>, Folder) {
    let f = Folder::single(data);
    (target_with(config(), f.clone(), ext), f)
}

/// A SCSI-2 host: selection with ATN and IDENTIFY.
pub fn scsi2() -> Initiator {
    Initiator::default().send(Phase::MessageOut, &[message::identify(0, false)])
}

/// A SCSI-2 command: selection with ATN and IDENTIFY.
pub fn cmd(cdb: &[u8]) -> Initiator {
    scsi2().command(cdb)
}

/// Every page MODE SENSE returns, for SCSI-2 and SCSI-1 hosts, matches its
/// page length (TGT-171), and the current values of pages 01h, 10h and
/// 3Fh go back through MODE SELECT unchanged (TGT-172).
pub fn check_mode_pages(t: &mut Target<TestTape>) {
    for host in [scsi2 as fn() -> Initiator, Initiator::default] {
        assert!(check_mode_page_lengths(t, host) > 0);
        for ten in [false, true] {
            for dbd in [false, true] {
                for page in [0x01, 0x10, 0x3F] {
                    let before = good(t, &[0x1A, 0, 0x3F, 0, 255, 0]);
                    assert_eq!(
                        mode_round_trip(t, host, ten, dbd, page),
                        (0x00, 0, 0),
                        "page {page:02X}h ten {ten} dbd {dbd}"
                    );
                    assert_eq!(good(t, &[0x1A, 0, 0x3F, 0, 255, 0]), before);
                }
            }
        }
    }
}

pub fn run(t: &mut Target<TestTape>, cdb: &[u8]) -> Initiator {
    select(t, cmd(cdb))
}

pub fn run_out(t: &mut Target<TestTape>, cdb: &[u8], out: &[u8]) -> Initiator {
    select(t, cmd(cdb).data(out))
}

/// Status of a command, asserting GOOD.
pub fn good(t: &mut Target<TestTape>, cdb: &[u8]) -> Vec<u8> {
    let ini = run(t, cdb);
    assert_eq!(ini.status(), [0x00], "command {cdb:02x?}");
    ini.data_in()
}

/// Sense data after a CHECK CONDITION.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sense {
    pub byte0: u8,
    /// Sense key with FILEMARK, EOM and ILI.
    pub byte2: u8,
    pub info: i32,
    pub asc: u8,
    pub ascq: u8,
}

pub fn sense_bytes(t: &mut Target<TestTape>) -> Vec<u8> {
    run(t, &[0x03, 0, 0, 0, 255, 0]).data_in()
}

pub fn sense(t: &mut Target<TestTape>) -> Sense {
    let s = sense_bytes(t);
    Sense {
        byte0: s[0],
        byte2: s[2],
        info: i32::from_be_bytes([s[3], s[4], s[5], s[6]]),
        asc: s[12],
        ascq: s[13],
    }
}

/// Runs a command expecting CHECK CONDITION and returns the sense.
pub fn check(t: &mut Target<TestTape>, cdb: &[u8]) -> Sense {
    let ini = run(t, cdb);
    assert_eq!(ini.status(), [0x02], "command {cdb:02x?}");
    sense(t)
}

pub const FILEMARK: u8 = 0x80;
pub const EOM: u8 = 0x40;
pub const ILI: u8 = 0x20;

pub fn read6(fixed: bool, sili: bool, len: u32) -> [u8; 6] {
    let l = len.to_be_bytes();
    [
        0x08,
        u8::from(fixed) | u8::from(sili) << 1,
        l[1],
        l[2],
        l[3],
        0,
    ]
}

pub fn write6(fixed: bool, len: u32) -> [u8; 6] {
    let l = len.to_be_bytes();
    [0x0A, u8::from(fixed), l[1], l[2], l[3], 0]
}

pub fn verify6(fixed: bool, len: u32) -> [u8; 6] {
    let l = len.to_be_bytes();
    [0x13, u8::from(fixed), l[1], l[2], l[3], 0]
}

pub fn write_filemarks(n: u32) -> [u8; 6] {
    let l = n.to_be_bytes();
    [0x10, 0, l[1], l[2], l[3], 0]
}

pub fn space(code: u8, count: i32) -> [u8; 6] {
    let c = count.to_be_bytes();
    [0x11, code, c[1], c[2], c[3], 0]
}

pub fn locate(pos: u32) -> [u8; 10] {
    let p = pos.to_be_bytes();
    [0x2B, 0, 0, p[0], p[1], p[2], p[3], 0, 0, 0]
}

pub const READ_POSITION: [u8; 10] = [0x34, 0, 0, 0, 0, 0, 0, 0, 0, 0];
pub const READ_BLOCK_LIMITS: [u8; 6] = [0x05, 0, 0, 0, 0, 0];
pub const REWIND: [u8; 6] = [0x01, 0, 0, 0, 0, 0];
/// ERASE with LONG set: the rest of the tape.
pub const ERASE: [u8; 6] = [0x19, 0x01, 0, 0, 0, 0];
/// ERASE with LONG clear: an erase gap.
pub const ERASE_GAP: [u8; 6] = [0x19, 0, 0, 0, 0, 0];

/// Block number from READ POSITION and the BOP/EOP byte.
pub fn position(t: &mut Target<TestTape>) -> (u8, u32) {
    let d = good(t, &READ_POSITION);
    assert_eq!(d.len(), 20);
    assert_eq!(&d[4..8], &d[8..12]);
    (d[0], u32::from_be_bytes([d[4], d[5], d[6], d[7]]))
}

/// A block of `len` bytes filled with `tag`.
pub fn block(tag: u8, len: usize) -> Vec<u8> {
    vec![tag; len]
}

/// SIMH TAP record with class bits `class` (padded variant).
pub fn tap_record(data: &[u8], class: u32, padded: bool) -> Vec<u8> {
    let marker = (class << 28 | data.len() as u32).to_le_bytes();
    let mut v = marker.to_vec();
    v.extend_from_slice(data);
    if padded && data.len() % 2 == 1 {
        v.push(0);
    }
    v.extend_from_slice(&marker);
    v
}

pub const TAP_FM: [u8; 4] = [0; 4];

pub fn tpc_record(data: &[u8], padded: bool) -> Vec<u8> {
    let mut v = (data.len() as u16).to_le_bytes().to_vec();
    v.extend_from_slice(data);
    if padded && data.len() % 2 == 1 {
        v.push(0);
    }
    v
}

pub const TPC_FM: [u8; 2] = [0; 2];
