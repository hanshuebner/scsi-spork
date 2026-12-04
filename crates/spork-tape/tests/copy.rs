//! COPY between the tape and a disk of the same device
//! (docs/requirements/tape-printer-network.md section 1.7).

mod common;

use common::*;
use scsi_target::Target;
use spork_tape::Extension;

const DISK_ID: u8 = 1;

/// Disk content: block `i` of 512 bytes filled with `i + 1`.
fn disk_data(blocks: usize, block_size: usize) -> Vec<u8> {
    (0..blocks)
        .flat_map(|i| block(i as u8 + 1, block_size))
        .collect()
}

fn segment(src: u8, dst: u8, stream: u16, blocks: u32, lba: u32) -> Vec<u8> {
    let mut d = vec![src << 5, dst << 5];
    d.extend(stream.to_be_bytes());
    d.extend(blocks.to_be_bytes());
    d.extend(lba.to_be_bytes());
    d
}

fn list(function: u8, segments: &[Vec<u8>]) -> Vec<u8> {
    let mut l = vec![function << 3, 0, 0, 0];
    for s in segments {
        l.extend(s);
    }
    l
}

fn copy_cdb(pad: bool, len: usize) -> [u8; 6] {
    let l = (len as u32).to_be_bytes();
    [0x18, u8::from(pad), l[1], l[2], l[3], 0]
}

fn copy(t: &mut Target<TestTape>, pad: bool, list: &[u8]) -> Vec<u8> {
    run_out(t, &copy_cdb(pad, list.len()), list).status()
}

/// A raw tape on ID 2 with a disk on ID 1.
fn setup(tape: &[u8], disk_blocks: usize, disk_block_size: u32) -> (Target<TestTape>, Folder, Mem) {
    let (t, f) = raw(tape);
    let disk = t.unit().peers().add(
        DISK_ID,
        disk_block_size,
        &disk_data(disk_blocks, disk_block_size as usize),
    );
    (t, f, disk)
}

#[test]
fn tap_80_tap_85_backup_disk_to_tape() {
    let (mut t, f, _) = setup(&[], 4, 512);
    let l = list(0, &[segment(DISK_ID, TAPE_ID, 512, 2, 1)]);
    assert_eq!(copy(&mut t, false, &l), [0x00]);
    assert_eq!(f.file(0), disk_data(4, 512)[512..1536]);
    assert_eq!(position(&mut t).1, 2);
    // COPY AND VERIFY behaves as COPY; stream block length 0 is accepted.
    let l = list(0, &[segment(DISK_ID, TAPE_ID, 0, 1, 0)]);
    let ini = run_out(
        &mut t,
        &[0x3A, 0x02, 0, 0, 0, l.len() as u8, 0, 0, 0, 0],
        &l,
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(f.file(0).len(), 3 * 512);
    assert_eq!(&f.file(0)[1024..], &block(1, 512)[..]);
}

#[test]
fn tap_85_pad_bit() {
    let (mut t, f, _) = setup(&[], 4, 256);
    let l = list(0, &[segment(DISK_ID, TAPE_ID, 512, 3, 0)]);
    assert_eq!(copy(&mut t, false, &l), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.info), (0x05, 0x26, 3));
    assert!(f.file(0).is_empty());
    assert_eq!(copy(&mut t, true, &l), [0x00]);
    let mut expected = disk_data(3, 256);
    expected.extend(vec![0u8; 256]);
    assert_eq!(f.file(0), expected);
    assert_eq!(position(&mut t).1, 2);
}

#[test]
fn tap_86_restore_tape_to_disk() {
    let tape: Vec<u8> = [block(0xA, 512), block(0xB, 512), block(0xC, 512)].concat();
    let (mut t, _, disk) = setup(&tape, 4, 512);
    good(&mut t, &space(0, 1));
    let l = list(1, &[segment(TAPE_ID, DISK_ID, 512, 2, 2)]);
    assert_eq!(copy(&mut t, false, &l), [0x00]);
    assert_eq!(&disk.bytes()[1024..], &tape[512..]);
    assert_eq!(&disk.bytes()[..1024], &disk_data(2, 512)[..]);
    assert_eq!(*t.unit().peers().finished.borrow(), 1);
    assert_eq!(position(&mut t).1, 3);
    // Nothing left in the tape file: the filemark ends it.
    let l = list(1, &[segment(TAPE_ID, DISK_ID, 512, 1, 0)]);
    assert_eq!(copy(&mut t, false, &l), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (0x0A | FILEMARK, 0, 1, 1));
    // Behind the last filemark: end of data.
    good(&mut t, &space(1, 1));
    assert_eq!(copy(&mut t, false, &l), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.ascq), (0x0A, 0, 5));
}

#[test]
fn tap_86_restore_with_pad_skips_tail_of_tape_block() {
    let tape: Vec<u8> = [block(0xA, 512), block(0xB, 512)].concat();
    let (mut t, _, disk) = setup(&tape, 4, 256);
    let l = list(1, &[segment(TAPE_ID, DISK_ID, 512, 1, 0)]);
    assert_eq!(copy(&mut t, false, &l), [0x02]);
    assert_eq!(sense(&mut t).asc, 0x26);
    assert_eq!(copy(&mut t, true, &l), [0x00]);
    assert_eq!(&disk.bytes()[..256], &block(0xA, 256)[..]);
    assert_eq!(position(&mut t).1, 1);
}

#[test]
fn tap_86_restore_onto_read_only_disk() {
    let (mut t, _, _) = setup(&block(1, 512), 0, 512);
    let mut m = Mem::new(&[0; 1024]);
    m.read_only = true;
    t.unit()
        .peers()
        .disks
        .borrow_mut()
        .insert(DISK_ID, (m, 512));
    let l = list(1, &[segment(TAPE_ID, DISK_ID, 512, 1, 0)]);
    assert_eq!(copy(&mut t, false, &l), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.info), (0x0A, 0x27, 1));
}

#[test]
fn tap_81_tap_82_tap_83_parameter_checks() {
    let (mut t, _, _) = setup(&[], 4, 512);
    // Length 0: no data phase.
    good(&mut t, &copy_cdb(false, 0));
    // Longer than 256 segments: no data phase.
    let s = check(&mut t, &copy_cdb(false, 3077));
    assert_eq!((s.byte2, s.asc), (0x05, 0x1A));
    // Not 4 + 12k bytes.
    let mut l = list(0, &[segment(DISK_ID, TAPE_ID, 512, 1, 0)]);
    l.pop();
    assert_eq!(copy(&mut t, false, &l), [0x02]);
    assert_eq!(sense(&mut t).asc, 0x1A);
    let bad = [
        list(2, &[segment(DISK_ID, TAPE_ID, 512, 1, 0)]),
        list(0, &[segment(DISK_ID, 3, 512, 1, 0)]),
        list(0, &[segment(5, TAPE_ID, 512, 1, 0)]),
        list(0, &[segment(DISK_ID, TAPE_ID, 1024, 1, 0)]),
        list(1, &[segment(DISK_ID, TAPE_ID, 512, 1, 0)]),
    ];
    for l in bad {
        assert_eq!(copy(&mut t, false, &l), [0x02]);
        let s = sense(&mut t);
        assert_eq!((s.byte2, s.asc), (0x05, 0x26), "{l:02x?}");
    }
    // A segment with 0 blocks is skipped.
    let l = list(0, &[segment(DISK_ID, TAPE_ID, 512, 0, 0)]);
    assert_eq!(copy(&mut t, false, &l), [0x00]);
    assert_eq!(position(&mut t).1, 0);
}

#[test]
fn tap_84_failing_segment_keeps_earlier_ones() {
    let (mut t, f, _) = setup(&[], 4, 512);
    let l = list(
        0,
        &[
            segment(DISK_ID, TAPE_ID, 512, 1, 0),
            segment(DISK_ID, TAPE_ID, 512, 2, 3),
        ],
    );
    assert_eq!(copy(&mut t, false, &l), [0x02]);
    let b = sense_bytes(&mut t);
    // Segment number 1 in byte 1, no device sense pointers.
    assert_eq!((b[0], b[1], b[8], b[9]), (0xF0, 1, 0, 0));
    assert_eq!((b[2], b[12], &b[3..7]), (0x0A, 0x21, &[0, 0, 0, 2][..]));
    assert_eq!(f.file(0), block(1, 512));
    assert_eq!(position(&mut t).1, 1);
}

#[test]
fn tap_85_disk_read_failure_reports_blocks_not_copied() {
    let (mut t, _, _) = setup(&[], 0, 512);
    let mut m = Mem::new(&disk_data(16, 512));
    m.fail_at = Some((12 * 512, spork_disk::StoreError::Read));
    t.unit()
        .peers()
        .disks
        .borrow_mut()
        .insert(DISK_ID, (m, 512));
    let l = list(0, &[segment(DISK_ID, TAPE_ID, 512, 16, 0)]);
    assert_eq!(copy(&mut t, false, &l), [0x02]);
    let s = sense(&mut t);
    // The first chunk (9 blocks) was copied.
    assert_eq!((s.byte2, s.asc, s.info), (0x0A, 0x11, 7));
}

#[test]
fn tap_85_capacity_limit() {
    let mut c = config();
    c.capacity_mb = 1;
    let f = Folder::single(&vec![0u8; (1 << 20) - 512]);
    let mut t = target_with(c, f.clone(), Extension::Other);
    t.unit().peers().add(DISK_ID, 512, &disk_data(4, 512));
    good(&mut t, &space(3, 0));
    let l = list(0, &[segment(DISK_ID, TAPE_ID, 512, 2, 0)]);
    assert_eq!(copy(&mut t, false, &l), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (0x0D | EOM, 0, 2, 2));
    assert_eq!(f.file(0).len(), (1 << 20) - 512);
}

#[test]
fn tap_83_folder_backup_creates_tape_file() {
    let (mut t, f) = folder(&[("tape.000", &block(9, 512))]);
    t.unit().peers().add(DISK_ID, 512, &disk_data(2, 512));
    good(&mut t, &space(3, 0));
    let l = list(0, &[segment(DISK_ID, TAPE_ID, 512, 2, 0)]);
    assert_eq!(copy(&mut t, false, &l), [0x00]);
    assert_eq!(f.names(), ["tape.000", "tape.001"]);
    assert_eq!(f.file(1), disk_data(2, 512));
}

#[test]
fn tap_82_header_without_segments_copies_nothing() {
    for tdc in [false, true] {
        let mut c = config();
        if tdc {
            c = c.tdc3820(spork_tape::TDC3820_DENSITY, *b"120126");
        }
        let f = Folder::single(&[7; 1024]);
        let mut t = target_with(c, f.clone(), Extension::Other);
        t.unit().peers().add(DISK_ID, 512, &disk_data(4, 512));
        for function in [0, 1] {
            assert_eq!(copy(&mut t, false, &list(function, &[])), [0x00]);
        }
        assert_eq!(f.file(0), [7; 1024]);
    }
}
