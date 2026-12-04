//! SIMH TAP and TPC record images through the engine
//! (docs/requirements/tape-printer-network.md section 1.5).

mod common;

use common::*;
use spork_tape::{Extension, Format, Framing};

fn tap(objects: &[Vec<u8>]) -> Vec<u8> {
    objects.concat()
}

fn rec(tag: u8, len: usize) -> Vec<u8> {
    tap_record(&block(tag, len), 0, true)
}

fn fm() -> Vec<u8> {
    TAP_FM.to_vec()
}

fn framing(t: &scsi_target::Target<TestTape>) -> Option<Framing> {
    t.unit().framing()
}

const TAP_PADDED: Framing = Framing {
    format: Format::Tap,
    padded: true,
};

#[test]
fn tap_40_tap_41_detection() {
    // SIMH TAP by content, whatever the name.
    let (t, _) = record(&tap(&[rec(1, 80), fm()]), Extension::Other);
    assert_eq!(framing(&t), Some(TAP_PADDED));
    // An odd record without pad byte: the unpadded variant.
    let unpadded = tap(&[tap_record(&[1, 2, 3], 0, false), fm()]);
    let (t, _) = record(&unpadded, Extension::Tap);
    assert_eq!(
        framing(&t),
        Some(Framing {
            format: Format::Tap,
            padded: false
        })
    );
    // TPC only in *.tpc files.
    let tpc = [tpc_record(&[1, 2, 3], true), TPC_FM.to_vec()].concat();
    let (t, _) = record(&tpc, Extension::Tpc);
    assert_eq!(framing(&t).map(|f| f.format), Some(Format::Tpc));
    let (t, _) = record(&tpc, Extension::Other);
    assert_eq!(framing(&t), None);
    // Raw data named *.tap stays raw.
    let (t, _) = record(&[0x55; 1024], Extension::Tap);
    assert_eq!(framing(&t), None);
    // More than three filemarks in front of the first record.
    let (t, _) = record(&tap(&[fm(), fm(), fm(), fm(), rec(1, 2)]), Extension::Tap);
    assert_eq!(framing(&t), None);
    let (t, _) = record(&tap(&[fm(), fm()]), Extension::Other);
    assert_eq!(framing(&t), Some(TAP_PADDED));
    // Damage within the first objects.
    let mut damaged = rec(1, 10);
    damaged[16] ^= 1;
    let (t, _) = record(&damaged, Extension::Tap);
    assert_eq!(framing(&t), None);
}

#[test]
fn tap_40_empty_files() {
    let (t, _) = record(&[], Extension::Tap);
    assert_eq!(framing(&t), Some(TAP_PADDED));
    let (t, _) = record(&[], Extension::Tpc);
    assert_eq!(framing(&t).map(|f| f.format), Some(Format::Tpc));
    let (t, _) = record(&[], Extension::Other);
    assert_eq!(framing(&t), None);
}

#[test]
fn tap_15_tap_60_variable_read() {
    let (mut t, _) = record(&tap(&[rec(1, 100), rec(2, 30), fm()]), Extension::Tap);
    // Variable mode is the default on a record image.
    let d = good(&mut t, &[0x1A, 0, 0, 0, 255, 0]);
    assert_eq!(&d[9..12], &[0, 0, 0]);
    assert_eq!(good(&mut t, &read6(false, false, 100)), block(1, 100));
    // Overlength record: requested bytes, negative information.
    let ini = run(&mut t, &read6(false, false, 10));
    assert_eq!(ini.data_in(), block(2, 10));
    let s = sense(&mut t);
    assert_eq!((s.byte0, s.byte2, s.info), (0xF0, ILI, -20));
    let s = check(&mut t, &read6(false, false, 64));
    assert_eq!((s.byte2, s.ascq, s.info), (FILEMARK, 1, 64));
    let s = check(&mut t, &read6(false, false, 64));
    assert_eq!((s.byte2, s.ascq, s.info), (0x08, 5, 64));
    assert_eq!(position(&mut t).1, 3);
    // FIXED=1 in variable mode.
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
}

#[test]
fn tap_42_tap_60_bad_records_gaps_and_end_of_medium() {
    let gap = 0xFFFE_FFFFu32.to_le_bytes().to_vec();
    let eom = 0xFFFF_FFFFu32.to_le_bytes().to_vec();
    let image = tap(&[
        rec(1, 4),
        gap.clone(),
        tap_record(&block(2, 6), 8, true),
        gap,
        rec(3, 4),
        eom,
        rec(4, 4),
    ]);
    let (mut t, _) = record(&image, Extension::Tap);
    assert_eq!(good(&mut t, &read6(false, false, 4)), block(1, 4));
    let ini = run(&mut t, &read6(false, false, 10));
    assert_eq!(ini.data_in(), block(2, 6));
    // FIXED = 0: the information field is the requested length (SCSI-2
    // 10.1.8).
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.info), (0x03, 0x11, 10));
    assert_eq!(good(&mut t, &read6(false, false, 4)), block(3, 4));
    // The end-of-medium marker is end of data; the head does not pass it.
    let s = check(&mut t, &read6(false, false, 4));
    assert_eq!((s.byte2, s.ascq), (0x08, 5));
    assert_eq!(position(&mut t).1, 3);
    // Reverse motion skips the gaps.
    good(&mut t, &space(0, -2));
    assert_eq!(position(&mut t).1, 1);
    let ini = run(&mut t, &read6(false, true, 6));
    assert_eq!(ini.data_in(), block(2, 6));
}

#[test]
fn tap_60_fixed_read() {
    let image = tap(&[rec(1, 512), rec(2, 512), rec(3, 100), rec(4, 512), fm()]);
    let (mut t, _) = record(&image, Extension::Tap);
    // Select fixed 512-byte blocks.
    let ini = run_out(
        &mut t,
        &[0x15, 0x10, 0, 0, 12, 0],
        &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x02, 0x00],
    );
    assert_eq!(ini.status(), [0x00]);
    let ini = run(&mut t, &read6(true, false, 4));
    assert_eq!(ini.data_in(), [block(1, 512), block(2, 512)].concat());
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.info), (ILI, 2));
    assert_eq!(position(&mut t).1, 3);
    let ini = run(&mut t, &read6(true, false, 3));
    assert_eq!(ini.data_in(), block(4, 512));
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.info), (FILEMARK, 2));
    // FIXED=0 is accepted in fixed mode.
    good(&mut t, &REWIND);
    assert_eq!(good(&mut t, &read6(false, false, 512)), block(1, 512));
}

#[test]
fn tap_44_tap_61_write_layout_and_read_back() {
    let (mut t, f) = record(&[], Extension::Tap);
    let ini = run_out(&mut t, &write6(false, 3), &[0xA, 0xB, 0xC]);
    assert_eq!(ini.status(), [0x00]);
    good(&mut t, &write_filemarks(1));
    assert_eq!(
        f.file(0),
        [3, 0, 0, 0, 0xA, 0xB, 0xC, 0, 3, 0, 0, 0, 0, 0, 0, 0]
    );
    assert!(*f.files.borrow()[0].1.flushes.borrow() >= 2);
    good(&mut t, &REWIND);
    assert_eq!(good(&mut t, &read6(false, false, 3)), [0xA, 0xB, 0xC]);
    // A write in the middle discards everything behind the head.
    good(&mut t, &REWIND);
    run_out(&mut t, &write6(false, 2), &[1, 2]);
    assert_eq!(f.file(0), [2, 0, 0, 0, 1, 2, 2, 0, 0, 0]);
}

#[test]
fn tap_44_tpc_write_layout() {
    let (mut t, f) = record(&[], Extension::Tpc);
    run_out(&mut t, &write6(false, 3), &[7, 8, 9]);
    good(&mut t, &write_filemarks(1));
    assert_eq!(f.file(0), [3, 0, 7, 8, 9, 0, 0, 0]);
    // Fixed writes: N records of the block length.
    let ini = run_out(
        &mut t,
        &[0x15, 0x10, 0, 0, 12, 0],
        &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0x40],
    );
    assert_eq!(ini.status(), [0x00]);
    run_out(&mut t, &write6(true, 2), &[5u8; 128]);
    assert_eq!(f.file(0).len(), 8 + 2 * 66);
    assert_eq!(position(&mut t).1, 4);
}

#[test]
fn tap_45_record_length_limit() {
    let (mut t, f) = record(&[], Extension::Tpc);
    let s = check(&mut t, &write6(false, 65_535));
    assert_eq!((s.byte2, s.asc, s.info), (0x05, 0x24, 65_535));
    assert!(f.file(0).is_empty());
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0x00, 0xFF, 0xFE, 0, 1]
    );
    let (mut t, _) = record(&[], Extension::Tap);
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0xFF, 0xFF, 0xFF, 0, 1]
    );
}

#[test]
fn tap_47_tap_69_capacity_includes_framing() {
    let mut c = config();
    c.capacity_mb = 1;
    let filler = tap_record(&vec![0u8; (1 << 20) - 20], 0, true);
    let f = Folder::single(&filler);
    let mut t = target_with(c, f.clone(), Extension::Tap);
    good(&mut t, &space(3, 0));
    // 12 bytes left: a 4-byte record (12 bytes) fits, then nothing.
    let ini = run_out(&mut t, &write6(false, 5), &[1; 5]);
    assert_eq!(ini.status(), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (0x0D | EOM, 0, 2, 5));
    let ini = run_out(&mut t, &write6(false, 4), &[1; 4]);
    assert_eq!(ini.status(), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (EOM, 0, 2, 0));
    let (flags, _) = position(&mut t);
    assert_eq!(flags, 0x40);
    let s = check(&mut t, &write_filemarks(1));
    assert_eq!((s.byte2, s.info), (0x0D | EOM, 1));
    assert_eq!(f.file(0).len(), 1 << 20);
}

#[test]
fn tap_61_parity_error_discards_record() {
    let (mut t, f) = record(&tap(&[rec(1, 4)]), Extension::Tap);
    good(&mut t, &space(3, 0));
    let mut ini = cmd(&write6(false, 6)).data(&[1, 2, 3, 4, 5, 6]);
    ini.data_out_parity_error_at = Some(2);
    let ini = scsi_target::mock::select(&mut t, ini);
    assert_eq!(ini.status(), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc), (0x0B, 0x47));
    assert_eq!(f.file(0), rec(1, 4));
    assert_eq!(position(&mut t).1, 1);
}

#[test]
fn tap_61_write_failure_cuts_the_record() {
    let (t, f) = record(&tap(&[rec(1, 4)]), Extension::Tap);
    drop(t);
    f.files.borrow_mut()[0].1.fail_at = Some((20, spork_disk::StoreError::Write));
    let mut t = target_with(config(), f.clone(), Extension::Tap);
    good(&mut t, &space(3, 0));
    let ini = run_out(&mut t, &write6(false, 8), &[9; 8]);
    assert_eq!(ini.status(), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.info), (0x03, 0x0C, 8));
    assert_eq!(f.file(0), rec(1, 4));
}

#[test]
fn tap_63_verified_space_example() {
    let image = tap(&[
        rec(1, 8),
        rec(2, 8),
        rec(3, 8),
        fm(),
        rec(4, 8),
        rec(5, 8),
        rec(6, 8),
        fm(),
    ]);
    let (mut t, _) = record(&image, Extension::Tap);
    let s = check(&mut t, &space(0, 5));
    assert_eq!((s.byte2, s.ascq, s.info), (FILEMARK, 1, 2));
    assert_eq!(position(&mut t).1, 4);
    let s = check(&mut t, &space(0, -5));
    assert_eq!((s.byte2, s.ascq, s.info), (FILEMARK, 1, -5));
    assert_eq!(position(&mut t).1, 3);
    let s = check(&mut t, &space(0, -5));
    assert_eq!((s.byte2, s.ascq, s.info), (EOM, 4, -2));
    assert_eq!(position(&mut t), (0x80, 0));
}

#[test]
fn tap_63_space_filemarks_end_of_data_and_damage() {
    let image = tap(&[rec(1, 8), fm(), rec(2, 8), fm(), rec(3, 8)]);
    let (mut t, _) = record(&image, Extension::Tap);
    good(&mut t, &space(1, 2));
    assert_eq!(position(&mut t).1, 4);
    let s = check(&mut t, &space(1, 1));
    assert_eq!((s.byte2, s.ascq, s.info), (0x08, 5, 1));
    assert_eq!(position(&mut t).1, 5);
    good(&mut t, &space(1, -1));
    assert_eq!(position(&mut t).1, 3);
    let s = check(&mut t, &space(1, -3));
    assert_eq!((s.byte2, s.ascq, s.info), (EOM, 4, -2));
    good(&mut t, &space(3, 0));
    assert_eq!(position(&mut t).1, 5);
    for code in [2, 4, 5] {
        let s = check(&mut t, &space(code, 1));
        assert_eq!((s.byte2, s.asc), (0x05, 0x24));
    }
    // A damaged object behind the detection window stops forward motion.
    let mut image: Vec<u8> = (0..33).flat_map(|i| rec(i, 8)).collect();
    let mut damaged = rec(99, 8);
    damaged[13] ^= 1;
    image.extend(damaged);
    let mut t = target_with(config(), Folder::single(&image), Extension::Tap);
    let s = check(&mut t, &space(0, 40));
    assert_eq!((s.byte2, s.asc, s.info), (0x03, 0x11, 7));
    assert_eq!(position(&mut t).1, 33);
}

#[test]
fn tap_46_reverse_motion_over_long_tpc_tape() {
    let mut objects = Vec::new();
    for i in 0..1000u32 {
        objects.push(tpc_record(
            &block((i % 250) as u8, 3 + (i % 5) as usize),
            true,
        ));
        if i % 100 == 99 {
            objects.push(TPC_FM.to_vec());
        }
    }
    let (mut t, _) = record(&objects.concat(), Extension::Tpc);
    good(&mut t, &space(3, 0));
    assert_eq!(position(&mut t).1, 1010);
    // Single steps back over the last filemark and records.
    let s = check(&mut t, &space(0, -1));
    assert_eq!((s.byte2, s.info), (FILEMARK, -1));
    for _ in 0..2 {
        good(&mut t, &space(0, -1));
    }
    assert_eq!(position(&mut t).1, 1007);
    // Back over many records, stopping at a filemark.
    let s = check(&mut t, &space(0, -500));
    assert_eq!((s.byte2, s.info), (FILEMARK, -(500 - 98)));
    assert_eq!(position(&mut t).1, 908);
    good(&mut t, &space(0, -50));
    assert_eq!(position(&mut t).1, 858);
    // Object 858 is record 850 (8 filemarks in front of it): 3 bytes of
    // 850 % 250.
    let ini = run(&mut t, &read6(false, true, 16));
    assert_eq!(ini.data_in(), block(100, 3));
    good(&mut t, &locate(5));
    assert_eq!(good(&mut t, &read6(false, true, 16)), block(5, 3));
}

#[test]
fn tap_64_tap_65_tap_68_verify_erase_locate() {
    let image = tap(&[rec(1, 8), rec(2, 8), fm(), rec(3, 8)]);
    let (mut t, f) = record(&image, Extension::Tap);
    good(&mut t, &verify6(false, 8));
    assert_eq!(position(&mut t).1, 1);
    good(&mut t, &verify6(false, 8));
    assert_eq!(position(&mut t).1, 2);
    let s = check(&mut t, &verify6(false, 8));
    assert_eq!((s.byte2, s.info), (FILEMARK, 8));
    good(&mut t, &locate(1));
    assert_eq!(good(&mut t, &read6(false, false, 8)), block(2, 8));
    let s = check(&mut t, &locate(10));
    assert_eq!((s.byte2, s.ascq, s.info), (0x08, 5, 0));
    assert_eq!(position(&mut t).1, 4);
    good(&mut t, &locate(2));
    good(&mut t, &ERASE);
    assert_eq!(f.file(0), tap(&[rec(1, 8), rec(2, 8)]));
    let s = check(&mut t, &read6(false, false, 8));
    assert_eq!(s.byte2, 0x08);
}

#[test]
fn tap_70_copy_on_record_image_is_invalid_opcode() {
    let (mut t, _) = record(&tap(&[rec(1, 8)]), Extension::Tap);
    let ini = run(&mut t, &[0x18, 0, 0, 0, 16, 0]);
    assert_eq!(ini.status(), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc), (0x05, 0x20));
}

#[test]
fn tap_92_vms_selects_variable_mode() {
    let (mut t, _) = record(&tap(&[rec(1, 80)]), Extension::Tap);
    let ini = run_out(
        &mut t,
        &[0x15, 0x10, 0, 0, 12, 0],
        &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(good(&mut t, &read6(false, false, 80)), block(1, 80));
}

#[test]
fn tap_94_tap_60_vms_label_read_reports_ili_and_residue() {
    let label = |tag: &[u8]| {
        let mut l = tag.to_vec();
        l.resize(80, b' ');
        tap_record(&l, 0, true)
    };
    let image = tap(&[label(b"VOL1"), label(b"HDR1"), fm(), rec(7, 2048), fm()]);
    let (mut t, _) = record(&image, Extension::Tap);
    let ini = run_out(
        &mut t,
        &[0x15, 0x10, 0, 0, 12, 0],
        &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(ini.status(), [0x00]);
    for tag in [b"VOL1", b"HDR1"] {
        let ini = run(&mut t, &read6(false, false, 65535));
        assert_eq!(ini.status(), [0x02]);
        let d = ini.data_in();
        assert_eq!(d.len(), 80);
        assert_eq!(&d[..4], tag);
        let s = sense(&mut t);
        assert_eq!((s.byte0, s.byte2, s.asc, s.ascq), (0xF0, ILI, 0, 0));
        assert_eq!(s.info, 65535 - 80);
    }
    let s = check(&mut t, &read6(false, false, 65535));
    assert_eq!((s.byte2, s.ascq, s.info), (FILEMARK, 1, 65535));
    let ini = run(&mut t, &read6(false, false, 65535));
    assert_eq!(ini.data_in(), block(7, 2048));
    assert_eq!(sense(&mut t).info, 65535 - 2048);
}
