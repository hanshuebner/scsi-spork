//! The Tandberg TDC 3820 personality
//! (docs/requirements/tape-printer-network.md section 1.10).

mod common;

use common::*;
use scsi_target::Target;
use spork_tape::{Extension, TDC3820_DENSITY, TDC3820_IDENTITY};

const DISK_ID: u8 = 1;

fn tdc(tape: &[u8]) -> (Target<TestTape>, Folder) {
    let mut c = config().tdc3820(TDC3820_DENSITY, *b"120126");
    c.identity = TDC3820_IDENTITY;
    let f = Folder::single(tape);
    (target_with(c, f.clone(), Extension::Other), f)
}

fn mode_select(t: &mut Target<TestTape>, list: &[u8]) -> Vec<u8> {
    run_out(t, &[0x15, 0x10, 0, 0, list.len() as u8, 0], list).status()
}

fn descriptor(density: u8, block: u32) -> Vec<u8> {
    let b = block.to_be_bytes();
    vec![0, 0, 0, 8, density, 0, 0, 0, 0, b[1], b[2], b[3]]
}

fn density(t: &mut Target<TestTape>) -> u8 {
    good(t, &[0x1A, 0, 0x00, 0, 255, 0])[4]
}

fn segment(byte0: u8, byte1: u8, stream: u16, blocks: u32, lba: u32) -> Vec<u8> {
    let mut d = vec![byte0, byte1];
    d.extend(stream.to_be_bytes());
    d.extend(blocks.to_be_bytes());
    d.extend(lba.to_be_bytes());
    d
}

fn copy(t: &mut Target<TestTape>, header: [u8; 4], segments: &[Vec<u8>]) -> Vec<u8> {
    let mut l = header.to_vec();
    for s in segments {
        l.extend(s);
    }
    run_out(t, &[0x18, 0, 0, 0, l.len() as u8, 0], &l).status()
}

const BACKUP: [u8; 4] = [0x00, 0, 0, 0];
const RESTORE: [u8; 4] = [0x08, 0, 0, 0];
const FROM_DISK: u8 = DISK_ID << 5;
const TO_TAPE: u8 = TAPE_ID << 5;
const FROM_TAPE: u8 = TAPE_ID << 5;
const TO_DISK: u8 = DISK_ID << 5;
const CAT: u8 = 0x08;

#[test]
fn tap_101_inquiry() {
    let (mut t, _) = tdc(&[]);
    let d = good(&mut t, &[0x12, 0, 0, 0, 255, 0]);
    assert_eq!(d.len(), 51);
    // Linked; Sync only for an ID that offers synchronous transfer, and
    // the test target is asynchronous (TGT-97).
    assert_eq!(&d[..8], &[0x01, 0x80, 0x02, 0x02, 0x2E, 0, 0, 0x08]);
    assert_eq!(&d[8..16], b"TANDBERG");
    assert_eq!(&d[16..32], b" TDC 3820       ");
    assert_eq!(&d[32..51], b"=00:00CREATED120126");
    // LUN 1 reports no device.
    let ini = scsi_target::mock::select(
        &mut t,
        scsi_target::mock::Initiator::default()
            .send(
                scsi_target::Phase::MessageOut,
                &[scsi_core::message::identify(1, false)],
            )
            .command(&[0x12, 0, 0, 0, 255, 0]),
    );
    assert_eq!(ini.data_in()[0], 0x7F);
}

#[test]
fn tap_100_tap_102_density() {
    let (mut t, f) = tdc(&[]);
    assert_eq!(density(&mut t), 0x11);
    assert_eq!(mode_select(&mut t, &descriptor(0x10, 512)), [0x00]);
    assert_eq!(density(&mut t), 0x10);
    // 00h keeps the current density.
    assert_eq!(mode_select(&mut t, &descriptor(0x00, 512)), [0x00]);
    assert_eq!(density(&mut t), 0x10);
    assert_eq!(mode_select(&mut t, &descriptor(0x13, 512)), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc), (0x05, 0x26));
    // Kept over a bus reset, reset when the tape is reloaded.
    t.bus_reset();
    assert_eq!(density(&mut t), 0x10);
    let folder = embassy_futures::block_on(t.unit_mut().remove()).unwrap();
    let _ = f;
    assert!(embassy_futures::block_on(t.unit_mut().insert(folder, Extension::Other)).is_ok());
    assert_eq!(density(&mut t), 0x11);
}

#[test]
fn tap_103_block_lengths_and_limits() {
    let (mut t, _) = tdc(&[]);
    // 512 bytes in fixed block mode until the host selects another.
    let d = good(&mut t, &[0x1A, 0, 0x00, 0, 255, 0]);
    assert_eq!(&d[9..12], &[0, 0x02, 0x00]);
    // QIC-525: maximum FFFFFFh, minimum 1 (manual section 19.3).
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0xFF, 0xFF, 0xFF, 0x00, 0x01]
    );
    // 1024 in QIC-525, then variable block mode.
    assert_eq!(mode_select(&mut t, &descriptor(0, 1024)), [0x00]);
    let d = good(&mut t, &[0x1A, 0, 0x00, 0, 255, 0]);
    assert_eq!(&d[9..12], &[0, 0x04, 0x00]);
    assert_eq!(mode_select(&mut t, &descriptor(0, 0)), [0x00]);
    let d = good(&mut t, &[0x1A, 0, 0x00, 0, 255, 0]);
    assert_eq!(&d[9..12], &[0, 0, 0]);
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
    assert_eq!(mode_select(&mut t, &descriptor(0, 512)), [0x00]);
    // Other lengths, and 1024 in QIC-150, are rejected.
    for (density, block) in [(0, 256), (0, 2048), (0x10, 1024)] {
        assert_eq!(mode_select(&mut t, &descriptor(density, block)), [0x02]);
        let s = sense(&mut t);
        assert_eq!((s.byte2, s.asc), (0x05, 0x26));
    }
    // QIC-150: maximum 8000h, minimum 1.
    assert_eq!(mode_select(&mut t, &descriptor(0x10, 512)), [0x00]);
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0x00, 0x80, 0x00, 0x00, 0x01]
    );
    assert_eq!(mode_select(&mut t, &descriptor(0, 1024)), [0x02]);
}

#[test]
fn tap_104_sense_data_layout() {
    let (mut t, _) = tdc(&[0; 512]);
    run(&mut t, &[0x5F, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let s = sense_bytes(&mut t);
    assert_eq!(s.len(), 30);
    assert_eq!((s[0], s[2], s[7], s[12]), (0x70, 0x05, 0x16, 0x20));
    assert!(s[14..].iter().all(|&b| b == 0));
    run(&mut t, &read6(true, false, 2));
    let s = sense_bytes(&mut t);
    assert_eq!((s[0], s[2], s[6]), (0xF0, FILEMARK, 1));
    let short = run(&mut t, &[0x03, 0, 0, 0, 8, 0]).data_in();
    assert_eq!(short.len(), 8);
}

#[test]
fn tap_105_copy_parameter_checks() {
    let (mut t, _) = tdc(&[]);
    t.unit().peers().add(DISK_ID, 512, &[0; 2048]);
    let ok = segment(FROM_DISK, TO_TAPE, 0x200, 1, 0);
    // Header bits beside the function code are ignored (TAP-82).
    for header in [[0x01, 0, 0, 0], [0x00, 0, 1, 0]] {
        assert_eq!(copy(&mut t, header, std::slice::from_ref(&ok)), [0x00]);
    }
    // CAT in the last segment, reported with its segment number.
    let cat = segment(FROM_DISK | CAT, TO_TAPE, 0x200, 1, 0);
    assert_eq!(copy(&mut t, BACKUP, &[ok.clone(), cat]), [0x02]);
    let s = sense_bytes(&mut t);
    assert_eq!((s[1], s[2], s[12]), (1, 0x05, 0x26));
    // Stream block length other than 200h.
    let bad = segment(FROM_DISK, TO_TAPE, 0x400, 1, 0);
    assert_eq!(copy(&mut t, BACKUP, &[bad]), [0x02]);
    assert_eq!(sense_bytes(&mut t)[12], 0x26);
    // A short last segment descriptor.
    let mut l = BACKUP.to_vec();
    l.extend(&ok);
    l.extend(&ok[..5]);
    let ini = run_out(&mut t, &[0x18, 0, 0, 0, l.len() as u8, 0], &l);
    assert_eq!(ini.status(), [0x02]);
    let s = sense_bytes(&mut t);
    assert_eq!((s[1], s[2], s[12]), (1, 0x05, 0x1A));
    // Disk block size outside 256..4096.
    t.unit().peers().add(DISK_ID, 520, &[0; 2080]);
    assert_eq!(copy(&mut t, BACKUP, &[ok]), [0x02]);
    let s = sense_bytes(&mut t);
    assert_eq!((s[2], s[12], s[13]), (0x05, 0x00, 0x00));
    // Only the two copies with extra header bits wrote a block each.
    assert_eq!(position(&mut t).1, 2);
}

#[test]
fn tap_90_tap_106_catenated_segments() {
    let (mut t, f) = tdc(&[]);
    let disk: Vec<u8> = (1..=4u8).flat_map(|i| block(i, 256)).collect();
    t.unit().peers().add(DISK_ID, 256, &disk);
    // 256 + 256 bytes: one tape block across two segments.
    let segments = [
        segment(FROM_DISK | CAT, TO_TAPE, 0x200, 1, 0),
        segment(FROM_DISK, TO_TAPE, 0x200, 1, 2),
    ];
    assert_eq!(copy(&mut t, BACKUP, &segments), [0x00]);
    assert_eq!(f.file(0), [block(1, 256), block(3, 256)].concat());
    assert_eq!(position(&mut t).1, 1);
    // Inexact without CAT and PAD.
    let inexact = segment(FROM_DISK, TO_TAPE, 0x200, 1, 0);
    assert_eq!(copy(&mut t, BACKUP, &[inexact]), [0x02]);
    let s = sense_bytes(&mut t);
    assert_eq!((s[2], s[12]), (0x05, 0x26));
    assert_eq!(f.file(0).len(), 512);
    // Restore the tape block into two places with CAT.
    good(&mut t, &REWIND);
    let segments = [
        segment(FROM_TAPE | CAT, TO_DISK, 0x200, 1, 3),
        segment(FROM_TAPE, TO_DISK, 0x200, 1, 1),
    ];
    assert_eq!(copy(&mut t, RESTORE, &segments), [0x00]);
    let d = t.unit().peers().disks.borrow()[&DISK_ID].0.bytes();
    assert_eq!(&d[768..], &block(1, 256)[..]);
    assert_eq!(&d[256..512], &block(3, 256)[..]);
    assert_eq!(position(&mut t).1, 1);
}

#[test]
fn tap_106_tape_side_error_sense() {
    let (mut t, _) = tdc(&block(7, 512));
    t.unit().peers().add(DISK_ID, 512, &[0; 2048]);
    let seg = segment(FROM_TAPE, TO_DISK, 0x200, 2, 0);
    assert_eq!(copy(&mut t, RESTORE, &[seg]), [0x02]);
    let s = sense_bytes(&mut t);
    assert_eq!(s.len(), 46);
    assert_eq!(
        &s[..14],
        &[0xF0, 0, 0x0A, 0, 0, 0, 2, 0x26, 30, 0, 0, 0, 0x44, 0x00]
    );
    assert_eq!(s[30], 0x02);
    assert_eq!(
        &s[31..],
        &[
            0x70, 0, 0x80, 0, 0, 0, 0, 0x07, 0, 0, 0, 0, 0x00, 0x01, 0x00
        ]
    );
    // Reported once.
    assert_eq!(sense_bytes(&mut t).len(), 30);
}

#[test]
fn tap_106_disk_side_error_sense() {
    let (mut t, f) = tdc(&[]);
    t.unit().peers().add(DISK_ID, 512, &[0; 2048]);
    let segments = [
        segment(FROM_DISK, TO_TAPE, 0x200, 1, 0),
        segment(FROM_DISK, TO_TAPE, 0x200, 2, 3),
    ];
    assert_eq!(copy(&mut t, BACKUP, &segments), [0x02]);
    let s = sense_bytes(&mut t);
    assert_eq!(s.len(), 49);
    assert_eq!(
        &s[..14],
        &[0xF0, 1, 0x0A, 0, 0, 0, 2, 0x29, 30, 0, 0, 0, 0x00, 0x00]
    );
    assert_eq!(s[30], 0x02);
    assert_eq!((s[31], s[33], s[38], s[43]), (0x70, 0x05, 10, 0x21));
    assert_eq!(f.file(0).len(), 512);
    // Sense from another command clears the details.
    let ini = run(&mut t, &[0x5F, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_bytes(&mut t).len(), 30);
}

/// TAMOS labels the tape and writes the backup behind the label's
/// filemark (TAP-90).
fn label_and_back_up(t: &mut Target<TestTape>) -> (Vec<u8>, common::Mem) {
    let disk: Vec<u8> = (0..32u8).flat_map(|i| block(i, 512)).collect();
    let disk_mem = t.unit().peers().add(DISK_ID, 512, &disk);
    // Label: two fixed blocks and a filemark.
    run_out(
        t,
        &write6(true, 2),
        &[block(0xEE, 512), block(0xEF, 512)].concat(),
    );
    good(t, &write_filemarks(1));
    let seg = segment(FROM_DISK, TO_TAPE, 0x200, 32, 0);
    assert_eq!(copy(t, BACKUP, &[seg]), [0x00]);
    (disk, disk_mem)
}

fn restore(t: &mut Target<TestTape>, disk: &[u8], disk_mem: &common::Mem) {
    disk_mem.data.borrow_mut().fill(0);
    let seg = segment(FROM_TAPE, TO_DISK, 0x200, 32, 0);
    assert_eq!(copy(t, RESTORE, &[seg]), [0x00]);
    assert_eq!(disk_mem.bytes(), disk);
}

#[test]
fn tap_90_tap_34_labeling_and_backup_restore_on_folder_tape() {
    let mut c = config().tdc3820(TDC3820_DENSITY, *b"120126");
    c.identity = TDC3820_IDENTITY;
    let f = Folder::tape(&[]);
    let mut t = target_with(c, f.clone(), Extension::Other);
    let (disk, disk_mem) = label_and_back_up(&mut t);
    assert_eq!(f.file(1), disk);
    good(&mut t, &REWIND);
    good(&mut t, &space(1, 1));
    restore(&mut t, &disk, &disk_mem);
}

#[test]
fn tap_90_tap_34_backup_behind_the_filemark_of_a_single_file_tape() {
    let (mut t, f) = tdc(&[]);
    t.unit().peers().add(DISK_ID, 512, &[0; 512]);
    run_out(&mut t, &write6(true, 1), &block(0xEE, 512));
    good(&mut t, &write_filemarks(1));
    let seg = segment(FROM_DISK, TO_TAPE, 0x200, 1, 0);
    assert_eq!(copy(&mut t, BACKUP, &[seg]), [0x02]);
    let s = sense_bytes(&mut t);
    // The tape side reports the end of the partition (TAP-106).
    assert_eq!((s[2], s[12], s[30]), (0x0A, 0x44, 0x02));
    assert_eq!((s[33] & 0x4F, s[43], s[44]), (0x40 | 0x0D, 0, 2));
    assert_eq!(f.file(0), block(0xEE, 512));
}

#[test]
fn qrk_701_tap_90_labeling_and_backup_restore_round_trip() {
    let mut c = config().tdc3820(TDC3820_DENSITY, *b"120126");
    c.identity = TDC3820_IDENTITY;
    c.raw_filemarks = true;
    let f = Folder::single(&[]);
    let mut t = target_with(c, f.clone(), Extension::Other);
    let (disk, disk_mem) = label_and_back_up(&mut t);
    // The single-file tape takes the backup behind the label.
    assert_eq!(&f.file(0)[1024..], &disk[..]);
    good(&mut t, &REWIND);
    good(&mut t, &space(0, 2));
    restore(&mut t, &disk, &disk_mem);
}

#[test]
fn tgt_171_tgt_172_tap_103_mode_pages() {
    let (mut t, _) = tdc(&[0; 2048]);
    check_mode_pages(&mut t);
    // A record image works in fixed 512-byte blocks as well.
    let mut c = config().tdc3820(TDC3820_DENSITY, *b"120126");
    c.identity = TDC3820_IDENTITY;
    let mut t = target_with(c, Folder::single(&[]), Extension::Tap);
    assert!(t.unit().framing().is_some());
    let d = good(&mut t, &[0x1A, 0, 0x00, 0, 255, 0]);
    assert_eq!(&d[9..12], &[0, 0x02, 0x00]);
    check_mode_pages(&mut t);
}
