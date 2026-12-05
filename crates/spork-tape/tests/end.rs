//! Tape end and multi-volume sets through the engine
//! (docs/requirements/tape-printer-network.md section 1.9):
//! early warning on raw, folder and record images, VOLUME OVERFLOW at the
//! end of partition, REW on reads, and the volume after an unload.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::*;
use scsi_target::{LogicalUnit, Target};
use spork_config::discovery::{EntryInfo, Fs, Name, NotFound, Path, Slot, Source, following_image};
use spork_config::image_name::{CreateCommand, DeviceType};
use spork_tape::{Extension, NextVolume, TapeConfig, next_volume};

const MIB: usize = 1 << 20;
/// Early warning with a 64 KiB zone in front of 1 MiB.
const EW: usize = MIB - 64 * 1024;

fn ew_config() -> TapeConfig {
    let mut c = config();
    c.capacity_mb = 1;
    c.early_warning_kb = 64;
    c
}

fn blocks(n: usize, tag: u8) -> Vec<u8> {
    block(tag, n * 512)
}

/// CHECK CONDITION with `NO SENSE` / `00 02`, EOM and VALID set.
fn assert_warning(t: &mut Target<TestTape>, info: i32) {
    let s = sense(t);
    assert_eq!(
        (s.byte0, s.byte2, s.asc, s.ascq, s.info),
        (0xF0, EOM, 0, 2, info)
    );
}

fn assert_overflow(t: &mut Target<TestTape>, info: i32) {
    let s = sense(t);
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (0x0D | EOM, 0, 2, info));
}

fn eop_flag(t: &mut Target<TestTape>) -> bool {
    position(t).0 & 0x40 != 0
}

/// MODE SELECT(6) with page 10h and REW as given (TAP-96).
fn select_rew(t: &mut Target<TestTape>, rew: bool) {
    let mut list = vec![0, 0, 0, 0];
    list.extend_from_slice(&[
        0x10,
        0x0E,
        0,
        0,
        0,
        0,
        0,
        0x01,
        0x40 | u8::from(rew),
        0,
        0x18,
        0,
        0,
        0,
        0,
        0,
    ]);
    let ini = run_out(t, &[0x15, 0x10, 0, 0, list.len() as u8, 0], &list);
    assert_eq!(ini.status(), [0x00]);
}

#[test]
fn tap_96_tap_51_raw_single_file_early_warning_and_overflow() {
    let f = Folder::single(&blocks((EW - 32 * 1024) / 512, 1));
    let mut t = target_with(ew_config(), f.clone(), Extension::Other);
    // To the end of the tape file, in front of its filemark.
    good(&mut t, &space(0, ((EW - 32 * 1024) / 512) as i32));
    // Ends before early warning.
    let ini = run_out(&mut t, &write6(true, 32), &blocks(32, 2));
    assert_eq!(ini.status(), [0x00]);
    assert!(!eop_flag(&mut t));
    // Crosses early warning: everything is written, EOM reported.
    let ini = run_out(&mut t, &write6(true, 34), &blocks(34, 3));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    assert_eq!(f.file(0).len(), EW + 1024);
    assert!(eop_flag(&mut t));
    // Starts between early warning and the end: written, EOM again.
    let ini = run_out(&mut t, &write6(false, 512), &blocks(1, 4));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    // What does not fit before the end is refused, nothing written.
    let left = (MIB - (EW + 1536)) / 512;
    let ini = run(&mut t, &write6(true, left as u32 + 1));
    assert_eq!(ini.status(), [0x02]);
    assert_overflow(&mut t, left as i32 + 1);
    assert_eq!(f.file(0).len(), EW + 1536);
    // The data up to the end fits.
    let ini = run_out(&mut t, &write6(true, left as u32), &blocks(left, 5));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    assert_eq!(f.file(0).len(), MIB);
    let ini = run(&mut t, &write6(false, 512));
    assert_eq!(ini.status(), [0x02]);
    assert_overflow(&mut t, 512);
    // Everything written survives.
    good(&mut t, &REWIND);
    good(&mut t, &space(0, (EW / 512) as i32 - 2));
    let ini = run(&mut t, &read6(true, false, 4));
    assert_eq!(
        ini.data_in(),
        [blocks(2, 3), blocks(1, 3), blocks(1, 3)].concat()
    );
    assert_eq!(f.file(0)[MIB - 512..], blocks(1, 5)[..]);
}

#[test]
fn tap_96_raw_folder_early_warning() {
    let f = Folder::tape(&[("tape.000", &blocks((EW - 32 * 1024) / 512, 1))]);
    let mut t = target_with(ew_config(), f.clone(), Extension::Other);
    good(&mut t, &space(3, 0));
    // Behind the last filemark a new tape file takes the data.
    let ini = run_out(&mut t, &write6(true, 32), &blocks(32, 2));
    assert_eq!(ini.status(), [0x00]);
    let ini = run_out(&mut t, &write6(true, 34), &blocks(34, 3));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    assert_eq!(f.names(), ["tape.000", "tape.001"]);
    assert_eq!(f.file(1).len(), 66 * 512);
    // Filemarks in the zone: written, EOM.
    let ini = run(&mut t, &write_filemarks(2));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    assert_eq!(f.names(), ["tape.000", "tape.001", "tape.002"]);
    // The capacity counts the data of all tape files.
    let left = (MIB - (EW + 1024)) / 512;
    let ini = run(&mut t, &write6(true, left as u32 + 1));
    assert_eq!(ini.status(), [0x02]);
    assert_overflow(&mut t, left as i32 + 1);
    assert!(f.file(2).is_empty());
}

#[test]
fn tap_96_tap_47_record_image_early_warning_and_overflow() {
    // A record whose footprint ends 64 KiB in front of early warning.
    let filler = tap_record(&vec![0u8; EW - 64 * 1024 - 8], 0, true);
    let f = Folder::single(&filler);
    let mut t = target_with(ew_config(), f.clone(), Extension::Tap);
    good(&mut t, &space(3, 0));
    // 16 KiB records take 16392 bytes; the fourth crosses early warning.
    for tag in 1..=3 {
        let ini = run_out(&mut t, &write6(false, 16384), &block(tag, 16384));
        assert_eq!(ini.status(), [0x00]);
    }
    assert!(!eop_flag(&mut t));
    let ini = run_out(&mut t, &write6(false, 16384), &block(4, 16384));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    assert!(eop_flag(&mut t));
    // End-of-volume labels and filemarks fit into the zone.
    for label in [b"EOV1", b"EOV2"] {
        let mut rec = label.to_vec();
        rec.resize(80, b' ');
        let ini = run_out(&mut t, &write6(false, 80), &rec);
        assert_eq!(ini.status(), [0x02]);
        assert_warning(&mut t, 0);
    }
    let ini = run(&mut t, &write_filemarks(2));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    let used = filler.len() + 4 * 16392 + 2 * 88 + 8;
    assert_eq!(f.file(0).len(), used);
    // A record that ends exactly at the end fits; then nothing does.
    let last = (MIB - used - 8) as u32;
    let ini = run_out(&mut t, &write6(false, last), &block(5, last as usize));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    assert_eq!(f.file(0).len(), MIB);
    let ini = run(&mut t, &write6(false, 1));
    assert_eq!(ini.status(), [0x02]);
    assert_overflow(&mut t, 1);
    let ini = run(&mut t, &write_filemarks(3));
    assert_eq!(ini.status(), [0x02]);
    assert_overflow(&mut t, 3);
    assert_eq!(f.file(0).len(), MIB);
    // Fixed mode: the information field counts blocks.
    let ini = run_out(
        &mut t,
        &[0x15, 0x10, 0, 0, 12, 0],
        &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x02, 0x00],
    );
    assert_eq!(ini.status(), [0x00]);
    let ini = run(&mut t, &write6(true, 2));
    assert_eq!(ini.status(), [0x02]);
    assert_overflow(&mut t, 2);
}

#[test]
fn tap_96_tpc_record_image_early_warning() {
    let filler = tpc_record(&vec![0u8; 65_534], true);
    let mut image = Vec::new();
    while image.len() + filler.len() < EW - 1000 {
        image.extend_from_slice(&filler);
    }
    let f = Folder::single(&image);
    let mut t = target_with(ew_config(), f.clone(), Extension::Tpc);
    good(&mut t, &space(3, 0));
    let to_ew = (EW - image.len() - 2) as u32;
    let ini = run_out(
        &mut t,
        &write6(false, to_ew - 2),
        &block(1, to_ew as usize - 2),
    );
    assert_eq!(ini.status(), [0x00]);
    // A filemark (2 bytes) reaches early warning exactly.
    let ini = run(&mut t, &write_filemarks(1));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    assert_eq!(f.file(0).len(), EW);
}

#[test]
fn tap_96_record_reads_and_space_report_early_warning_with_rew() {
    let first = tap_record(&vec![1u8; 950_000 - 8], 0, true);
    let mut image = first.clone();
    for tag in 2..=5 {
        image.extend(tap_record(&block(tag, 16384), 0, true));
    }
    image.extend_from_slice(&TAP_FM);
    let f = Folder::single(&image);
    let mut t = target_with(ew_config(), f, Extension::Tap);
    // REW = 0 (default): no early warning on reads.
    assert_eq!(good(&mut t, &[0x1A, 0, 0x10, 0, 255, 0])[20], 0x40);
    good(&mut t, &read6(false, false, 950_000 - 8));
    for tag in 2..=5 {
        assert_eq!(good(&mut t, &read6(false, false, 16384)), block(tag, 16384));
    }
    // REW = 1: the record that reaches early warning and every one behind
    // it end CHECK CONDITION with EOM.
    select_rew(&mut t, true);
    assert_eq!(good(&mut t, &[0x1A, 0, 0x10, 0, 255, 0])[20], 0x41);
    good(&mut t, &REWIND);
    good(&mut t, &read6(false, false, 950_000 - 8));
    good(&mut t, &read6(false, false, 16384));
    good(&mut t, &read6(false, false, 16384));
    let ini = run(&mut t, &read6(false, false, 16384));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(ini.data_in(), block(4, 16384));
    assert_warning(&mut t, 0);
    // With a length mismatch: EOM and ILI, requested minus record length.
    let ini = run(&mut t, &read6(false, false, 20000));
    assert_eq!(ini.data_in(), block(5, 16384));
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.ascq, s.info), (EOM | ILI, 2, 20000 - 16384));
    let s = check(&mut t, &read6(false, false, 100));
    assert_eq!(s.byte2, FILEMARK);
    // End of data behind early warning sets EOM.
    let s = check(&mut t, &read6(false, false, 100));
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (0x08 | EOM, 0, 5, 100));
    // SPACE stops behind the record that reaches early warning.
    good(&mut t, &REWIND);
    let s = check(&mut t, &space(0, 10));
    assert_eq!((s.byte2, s.ascq, s.info), (EOM, 2, 6));
    assert_eq!(position(&mut t).1, 4);
    let s = check(&mut t, &space(1, 1));
    assert_eq!((s.byte2, s.ascq, s.info), (EOM, 2, 1));
    assert_eq!(position(&mut t).1, 5);
    // Reverse motion reports no early warning.
    good(&mut t, &space(0, -1));
    // A bus reset returns REW to 0.
    t.bus_reset();
    good(&mut t, &space(0, 1));
    assert_eq!(position(&mut t).1, 5);
}

#[test]
fn tap_96_raw_fixed_read_stops_at_early_warning_with_rew() {
    let image: Vec<u8> = (0..2000u32).flat_map(|b| block(b as u8, 512)).collect();
    let f = Folder::single(&image);
    let mut t = target_with(ew_config(), f, Extension::Other);
    let ew_block = (EW / 512) as u32;
    good(&mut t, &locate(ew_block - 20));
    assert_eq!(good(&mut t, &read6(true, false, 50)).len(), 50 * 512);
    select_rew(&mut t, true);
    good(&mut t, &locate(ew_block - 20));
    let ini = run(&mut t, &read6(true, false, 50));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(ini.data_in().len(), 20 * 512);
    assert_warning(&mut t, 30);
    assert_eq!(position(&mut t).1, ew_block);
    // Behind early warning every read returns one block.
    let ini = run(&mut t, &read6(true, false, 5));
    assert_eq!(ini.data_in(), block(ew_block as u8, 512));
    assert_warning(&mut t, 4);
    // Variable read: requested minus block length.
    let ini = run(&mut t, &read6(false, true, 512));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    good(&mut t, &REWIND);
    let s = check(&mut t, &space(0, 3000));
    assert_eq!((s.byte2, s.ascq, s.info), (EOM, 2, 3000 - ew_block as i32));
    // Without REW, the same read is GOOD.
    select_rew(&mut t, false);
    good(&mut t, &locate(ew_block - 20));
    assert_eq!(good(&mut t, &read6(true, false, 50)).len(), 50 * 512);
}

// ---- The volume after an unload (TAP-11, TAP-75, TAP-98) ----

/// Directory entries of a card in memory: (directory, name, is_dir).
#[derive(Clone, Default)]
struct Card(Rc<RefCell<Vec<(String, String, bool)>>>);

impl Card {
    fn with(entries: &[(&str, &str)]) -> Self {
        let c = Card::default();
        for (dir, name) in entries {
            c.add(dir, name);
        }
        c
    }

    fn add(&self, dir: &str, name: &str) {
        self.0
            .borrow_mut()
            .push((dir.to_string(), name.to_string(), false));
    }
}

impl Fs for Card {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        let entries = self.0.borrow();
        let Some((_, n, is_dir)) = entries
            .iter()
            .filter(|(d, _, _)| d.as_bytes() == dir)
            .nth(index)
        else {
            return Ok(None);
        };
        name.clear();
        name.extend_from_slice(n.as_bytes()).unwrap();
        Ok(Some(EntryInfo {
            is_dir: *is_dir,
            hidden: false,
            size: 0,
        }))
    }

    fn create_image(&mut self, _dir: &[u8], _command: &[u8], _cmd: &CreateCommand<'_>) -> bool {
        false
    }

    fn clear_rom(&mut self, _path: &[u8]) {}
}

fn path(p: &str) -> Path {
    Path::from_slice(p.as_bytes()).unwrap()
}

fn slot(p: &str, source: Source) -> Slot {
    Slot {
        path: path(p),
        device_type: DeviceType::Tape,
        block_size: 512,
        source,
        rom: false,
    }
}

fn dir_slot(p: &str) -> Slot {
    slot(p, Source::Directory(path("/TP2")))
}

#[test]
fn tap_11_tap_98_next_volume() {
    let mut card = Card::with(&[("/TP2", "vol1.tap"), ("/TP2", "vol2.tap")]);
    // The next image of the directory comes first, full or not.
    for create in [false, true] {
        assert_eq!(
            next_volume(&mut card, &dir_slot("/TP2/vol1.tap"), false, create, false),
            NextVolume::Load(path("/TP2/vol2.tap"))
        );
    }
    // After the last one: a new volume for a full tape, else the first.
    assert_eq!(
        next_volume(&mut card, &dir_slot("/TP2/vol2.tap"), false, true, false),
        NextVolume::Create(path("/TP2/vol3.tap"))
    );
    assert_eq!(
        next_volume(&mut card, &dir_slot("/TP2/vol2.tap"), false, false, false),
        NextVolume::Load(path("/TP2/vol1.tap"))
    );
    // TAP-36 naming.
    let mut card = Card::with(&[("/TP2", "backup.tap")]);
    assert_eq!(
        next_volume(&mut card, &dir_slot("/TP2/backup.tap"), false, true, false),
        NextVolume::Create(path("/TP2/backup_001.tap"))
    );
    // A scanned image keeps its ID prefix.
    let mut card = Card::with(&[("/", "TP2.tap"), ("/", "HD4.hda")]);
    assert_eq!(
        next_volume(
            &mut card,
            &slot("/TP2.tap", Source::Scan),
            false,
            true,
            false
        ),
        NextVolume::Create(path("/TP2_001.tap"))
    );
    card.add("/", "TP2_001.tap");
    assert_eq!(
        next_volume(
            &mut card,
            &slot("/TP2.tap", Source::Scan),
            false,
            true,
            false
        ),
        NextVolume::Load(path("/TP2_001.tap"))
    );
    assert_eq!(
        next_volume(
            &mut card,
            &slot("/TP2_001.tap", Source::Scan),
            false,
            true,
            false
        ),
        NextVolume::Create(path("/TP2_002.tap"))
    );
    assert_eq!(
        next_volume(
            &mut card,
            &slot("/TP2_001.tap", Source::Scan),
            false,
            false,
            false
        ),
        NextVolume::Load(path("/TP2.tap"))
    );
    let mut card = Card::with(&[("/", "TP25.tap")]);
    assert_eq!(
        next_volume(
            &mut card,
            &slot("/TP25.tap", Source::Scan),
            false,
            true,
            false
        ),
        NextVolume::Create(path("/TP25_001.tap"))
    );
    // Image lists keep their image.
    assert_eq!(
        next_volume(
            &mut card,
            &slot("/a.tap", Source::List(0)),
            false,
            true,
            false
        ),
        NextVolume::Keep
    );
    assert_eq!(
        following_image(&mut card, &slot("/a.tap", Source::List(0)), false, true),
        None
    );
}

/// VMS BACKUP header labels and a save set record stream.
fn label(name: &[u8]) -> Vec<u8> {
    let mut l = name.to_vec();
    l.resize(80, b' ');
    l
}

fn write_record(t: &mut Target<TestTape>, data: &[u8]) -> u8 {
    run_out(t, &write6(false, data.len() as u32), data).status()[0]
}

/// The firmware's part of an unload: the next volume, created if needed,
/// loaded into the tape; after the last image a tape the host unloaded
/// keeps its image and stays unloaded (TAP-99).
fn change_volume(t: &mut Target<TestTape>, card: &mut Card, slot: &mut Slot, files: &Files) {
    let unit = t.unit_mut();
    let events = unit.take_events();
    assert!(events.ejected);
    let create =
        unit.config().create_volumes && unit.is_full() && unit.is_written() && !unit.is_folder();
    let next = match next_volume(card, slot, false, create, events.unloaded) {
        NextVolume::Stay => return,
        NextVolume::Create(p) => {
            let name = String::from_utf8(p.rsplit(|&b| b == b'/').next().unwrap().to_vec());
            card.add("/TP2", &name.unwrap());
            p
        }
        NextVolume::Load(p) => p,
        NextVolume::Keep => slot.path.clone(),
    };
    embassy_futures::block_on(unit.remove());
    let name = next.rsplit(|&b| b == b'/').next().unwrap().to_vec();
    let mem = {
        let mut f = files.borrow_mut();
        match f.iter().find(|(n, _)| *n == name) {
            Some((_, m)) => m.clone(),
            None => {
                let m = Mem::new(&[]);
                f.push((name.clone(), m.clone()));
                m
            }
        }
    };
    let single = Folder {
        files: Rc::new(RefCell::new(vec![(name.clone(), mem)])),
        folder: false,
        fail_open: Rc::default(),
    };
    assert!(embassy_futures::block_on(unit.insert(single, Extension::of(&name))).is_ok());
    slot.path = next;
}

#[test]
fn tap_98_vms_backup_continues_on_a_new_volume() {
    let card = Card::with(&[("/TP2", "SAVE1.TAP")]);
    let mut card_fs = card.clone();
    let mut slot = dir_slot("/TP2/SAVE1.TAP");
    let files: Files = Rc::new(RefCell::new(vec![(b"SAVE1.TAP".to_vec(), Mem::new(&[]))]));
    let mut c = config();
    c.capacity_mb = 1;
    c.early_warning_kb = 128;
    let volume1 = Folder {
        files: Rc::new(RefCell::new(vec![files.borrow()[0].clone()])),
        folder: false,
        fail_open: Rc::default(),
    };
    let mut t = target_with(c, volume1, Extension::Tap);

    // MOUNT: variable block mode; INITIALIZE/BACKUP writes the labels.
    let ini = run_out(
        &mut t,
        &[0x15, 0x10, 0, 0, 12, 0],
        &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(ini.status(), [0x00]);
    for l in [&b"VOL1SAVE1"[..], b"HDR1SAVE.BCK", b"HDR2F32256"] {
        assert_eq!(write_record(&mut t, &label(l)), 0x00);
    }
    good(&mut t, &write_filemarks(1));
    // Save set records until the drive reports early warning.
    let mut records = 0u32;
    loop {
        let rec = block((records % 251) as u8, 32256);
        let status = write_record(&mut t, &rec);
        records += 1;
        if status == 0x02 {
            assert_warning(&mut t, 0);
            break;
        }
        assert_eq!(status, 0x00);
    }
    assert!(records > 20);
    // End-of-volume labels and two filemarks, each with EOM.
    good(&mut t, &[0x10, 0, 0, 0, 0, 0]);
    let ini = run(&mut t, &write_filemarks(1));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    for l in [&b"EOV1SAVE.BCK"[..], b"EOV2F32256"] {
        assert_eq!(write_record(&mut t, &label(l)), 0x02);
        assert_warning(&mut t, 0);
    }
    let ini = run(&mut t, &write_filemarks(2));
    assert_eq!(ini.status(), [0x02]);
    assert_warning(&mut t, 0);
    // Unload: LOAD UNLOAD with LOAD clear.
    good(&mut t, &[0x1B, 0, 0, 0, 0, 0]);
    assert!(t.unit().is_full());
    change_volume(&mut t, &mut card_fs, &mut slot, &files);
    assert_eq!(&slot.path[..], b"/TP2/SAVE2.TAP");
    // The new volume replaced the old one: NOT READY TO READY CHANGE.
    assert_eq!(
        t.unit_mut().take_unit_attention().map(|a| (a.asc, a.ascq)),
        Some((0x28, 0))
    );
    assert!(t.unit().is_blank());
    good(&mut t, &[0x00, 0, 0, 0, 0, 0]);
    // VMS reads the fresh volume: blank.
    let s = check(&mut t, &read6(false, false, 80));
    assert_eq!((s.byte2, s.ascq), (0x08, 5));
    // The save set continues on volume 2.
    for l in [&b"VOL1SAVE2"[..], b"HDR1SAVE.BCK", b"HDR2F32256"] {
        assert_eq!(write_record(&mut t, &label(l)), 0x00);
    }
    good(&mut t, &write_filemarks(1));
    assert_eq!(write_record(&mut t, &block(7, 32256)), 0x00);
    good(&mut t, &write_filemarks(2));

    // Volume 1 holds labels, all records, EOV labels and filemarks.
    let v1 = files.borrow()[0].1.bytes();
    assert!(v1.len() <= MIB);
    let mut t1 = target_with(config(), Folder::single(&v1), Extension::Tap);
    assert_eq!(good(&mut t1, &read6(false, false, 80)), label(b"VOL1SAVE1"));
    good(&mut t1, &space(1, 1));
    let s = check(&mut t1, &space(0, 100_000));
    assert_eq!((s.byte2, s.info), (FILEMARK, 100_000 - records as i32));
    assert_eq!(
        good(&mut t1, &read6(false, false, 80)),
        label(b"EOV1SAVE.BCK")
    );
    // Volume 2 starts with its labels.
    let v2 = files.borrow()[1].1.bytes();
    let mut t2 = target_with(config(), Folder::single(&v2), Extension::Tap);
    assert_eq!(good(&mut t2, &read6(false, false, 80)), label(b"VOL1SAVE2"));

    // The host unloads the partly filled last volume: the tape stays
    // unloaded with it (TAP-99). The eject button loads it again, and a
    // second press wraps to the first volume.
    good(&mut t, &[0x1B, 0, 0, 0, 0, 0]);
    assert!(!t.unit().is_full());
    change_volume(&mut t, &mut card_fs, &mut slot, &files);
    assert_eq!(&slot.path[..], b"/TP2/SAVE2.TAP");
    let s = check(&mut t, &[0x00, 0, 0, 0, 0, 0]);
    assert_eq!((s.byte2, s.asc), (0x02, 0x3A));
    t.unit_mut().load();
    t.unit_mut().eject();
    change_volume(&mut t, &mut card_fs, &mut slot, &files);
    assert_eq!(&slot.path[..], b"/TP2/SAVE1.TAP");
    assert_eq!(card.0.borrow().len(), 2);
}

#[test]
fn tap_99_host_unload_after_the_last_image_stays_unloaded() {
    // A single image: an unload by the host stays, the eject button
    // reloads it.
    let mut card = Card::with(&[("/TP2", "vol1.tpc")]);
    let one = dir_slot("/TP2/vol1.tpc");
    assert_eq!(
        next_volume(&mut card, &one, false, false, true),
        NextVolume::Stay
    );
    assert_eq!(
        next_volume(&mut card, &one, false, false, false),
        NextVolume::Load(path("/TP2/vol1.tpc"))
    );
    // A full volume the host wrote is followed by a new one (TAP-98).
    assert_eq!(
        next_volume(&mut card, &one, false, true, true),
        NextVolume::Create(path("/TP2/vol2.tpc"))
    );
    // Two images: the second follows the first; the host's unload of the
    // second stays, the eject button wraps.
    card.add("/TP2", "vol2.tpc");
    assert_eq!(
        next_volume(&mut card, &one, false, false, true),
        NextVolume::Load(path("/TP2/vol2.tpc"))
    );
    let two = dir_slot("/TP2/vol2.tpc");
    assert_eq!(
        next_volume(&mut card, &two, false, false, true),
        NextVolume::Stay
    );
    assert_eq!(
        next_volume(&mut card, &two, false, false, false),
        NextVolume::Load(path("/TP2/vol1.tpc"))
    );
    // An image found by its prefix, and an image list.
    let mut card = Card::with(&[("/", "TP2.tpc"), ("/", "HD4.hda")]);
    assert_eq!(
        next_volume(
            &mut card,
            &slot("/TP2.tpc", Source::Scan),
            false,
            false,
            true
        ),
        NextVolume::Stay
    );
    assert_eq!(
        next_volume(
            &mut card,
            &slot("/a.tap", Source::List(0)),
            false,
            true,
            true
        ),
        NextVolume::Stay
    );
}

/// VMS BACKUP volume 1 of a set as a TPC image: labels, save set records,
/// end-of-volume labels.
fn tpc_volume1(records: u8) -> Vec<u8> {
    let mut image = Vec::new();
    for l in [&b"VOL1SAVE1"[..], b"HDR1SAVE.BCK", b"HDR2F08192"] {
        image.extend(tpc_record(&label(l), true));
    }
    image.extend(TPC_FM);
    for r in 0..records {
        image.extend(tpc_record(&block(r, 8192), true));
    }
    image.extend(TPC_FM);
    for l in [&b"EOV1SAVE.BCK"[..], b"EOV2F08192"] {
        image.extend(tpc_record(&label(l), true));
    }
    image.extend(TPC_FM);
    image.extend(TPC_FM);
    image
}

/// READ(6) as VMS issues it: FIXED=0, transfer length 65535; returns the
/// data and the sense of the CHECK CONDITION that a shorter record ends
/// with (TAP-94).
fn vms_read(t: &mut Target<TestTape>) -> (Vec<u8>, Sense) {
    let ini = run(t, &read6(false, false, 65535));
    assert_eq!(ini.status(), [0x02]);
    (ini.data_in(), sense(t))
}

#[test]
fn tap_99_tap_94_vms_reading_volume_1_of_2_waits_for_the_next_volume() {
    let card = Card::with(&[("/TP2", "SAVE1.TPC")]);
    let mut card_fs = card.clone();
    let mut slot = dir_slot("/TP2/SAVE1.TPC");
    let image = tpc_volume1(5);
    let files: Files = Rc::new(RefCell::new(vec![(
        b"SAVE1.TPC".to_vec(),
        Mem::new(&image),
    )]));
    // A capacity the volume fills: reading it creates no volume (TAP-98).
    let mut c = config();
    c.capacity_mb = 1;
    c.early_warning_kb = 1000;
    let volume1 = Folder {
        files: Rc::new(RefCell::new(vec![files.borrow()[0].clone()])),
        folder: false,
        fail_open: Rc::default(),
    };
    let mut t = target_with(c, volume1, Extension::Tpc);
    assert!(t.unit().is_full());

    // Every record is shorter than 65535: ILI and the residue (TAP-94).
    let (d, s) = vms_read(&mut t);
    assert_eq!(&d[..9], b"VOL1SAVE1");
    assert_eq!((s.byte0, s.byte2, s.info), (0xF0, ILI, 65535 - 80));
    vms_read(&mut t);
    vms_read(&mut t);
    let s = check(&mut t, &read6(false, false, 65535));
    assert_eq!((s.byte2, s.ascq), (FILEMARK, 1));
    for r in 0..5 {
        let (d, s) = vms_read(&mut t);
        assert_eq!(d, block(r, 8192));
        assert_eq!((s.byte0, s.byte2, s.info), (0xF0, ILI, 65535 - 8192));
    }
    let s = check(&mut t, &read6(false, false, 65535));
    assert_eq!((s.byte2, s.ascq), (FILEMARK, 1));
    let (d, _) = vms_read(&mut t);
    assert_eq!(&d[..4], b"EOV1");

    // End of volume: VMS unloads and asks for volume 2. None follows: the
    // tape stays unloaded, nothing is created, no unit attention.
    good(&mut t, &[0x01, 0, 0, 0, 0, 0]);
    good(&mut t, &[0x1B, 0, 0, 0, 0, 0]);
    assert!(!t.unit().is_written());
    change_volume(&mut t, &mut card_fs, &mut slot, &files);
    assert_eq!(&slot.path[..], b"/TP2/SAVE1.TPC");
    assert_eq!(card.0.borrow().len(), 1);
    assert_eq!(t.unit_mut().take_unit_attention(), None);
    for _ in 0..3 {
        let s = check(&mut t, &[0x00, 0, 0, 0, 0, 0]);
        assert_eq!((s.byte2, s.asc), (0x02, 0x3A));
        let s = check(&mut t, &read6(false, false, 65535));
        assert_eq!((s.byte2, s.asc), (0x02, 0x3A));
    }
    // A second unload changes nothing.
    good(&mut t, &[0x1B, 0, 0, 0, 0, 0]);
    assert!(!t.unit_mut().take_events().ejected);

    // Volume 2 copied into the directory; the eject button loads it.
    card.add("/TP2", "SAVE2.TPC");
    files.borrow_mut().push((
        b"SAVE2.TPC".to_vec(),
        Mem::new(&tpc_record(&label(b"VOL1SAVE2"), true)),
    ));
    t.unit_mut().load();
    assert_eq!(
        t.unit_mut().take_unit_attention(),
        Some(scsi_core::sense::asc::NOT_READY_TO_READY_CHANGE)
    );
    t.unit_mut().eject();
    change_volume(&mut t, &mut card_fs, &mut slot, &files);
    assert_eq!(&slot.path[..], b"/TP2/SAVE2.TPC");
    let (d, _) = vms_read(&mut t);
    assert_eq!(&d[..9], b"VOL1SAVE2");
}

#[test]
fn tap_99_tap_75_load_after_the_host_unload_reloads_the_volume() {
    let card = Card::with(&[("/TP2", "SAVE1.TPC")]);
    let mut card_fs = card.clone();
    let mut slot = dir_slot("/TP2/SAVE1.TPC");
    let image = tpc_volume1(2);
    let files: Files = Rc::new(RefCell::new(vec![(
        b"SAVE1.TPC".to_vec(),
        Mem::new(&image),
    )]));
    let volume1 = Folder {
        files: Rc::new(RefCell::new(vec![files.borrow()[0].clone()])),
        folder: false,
        fail_open: Rc::default(),
    };
    let mut t = target_with(config(), volume1, Extension::Tpc);
    good(&mut t, &space(1, 2));
    good(&mut t, &[0x1B, 0, 0, 0, 0, 0]);
    change_volume(&mut t, &mut card_fs, &mut slot, &files);
    let s = check(&mut t, &[0x00, 0, 0, 0, 0, 0]);
    assert_eq!((s.byte2, s.asc), (0x02, 0x3A));
    // LOAD: the same volume at beginning of tape, no unit attention.
    good(&mut t, &[0x1B, 0, 0, 0, 1, 0]);
    assert_eq!(t.unit_mut().take_unit_attention(), None);
    good(&mut t, &[0x00, 0, 0, 0, 0, 0]);
    assert_eq!(position(&mut t).1, 0);
    let (d, _) = vms_read(&mut t);
    assert_eq!(&d[..9], b"VOL1SAVE1");
}
