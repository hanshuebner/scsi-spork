//! Raw tapes, single-file and folder, through the engine
//! (docs/requirements/tape-printer-network.md sections 1.4 and 1.6).

mod common;

use common::*;
use spork_tape::{Extension, SingleFile, Tape};

fn blocks(tags: &[u8]) -> Vec<u8> {
    tags.iter().flat_map(|&t| block(t, 512)).collect()
}

#[test]
fn tap_50_fixed_read_up_to_filemark_then_blank_check() {
    let (mut t, _) = raw(&blocks(&[1, 2, 3]));
    assert_eq!(good(&mut t, &read6(true, false, 2)), blocks(&[1, 2]));
    // One block is left; the read passes the filemark.
    let ini = run(&mut t, &read6(true, false, 2));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(ini.data_in(), blocks(&[3]));
    let s = sense(&mut t);
    assert_eq!(
        (s.byte0, s.byte2, s.asc, s.ascq, s.info),
        (0xF0, FILEMARK, 0, 1, 1)
    );
    assert_eq!(position(&mut t).1, 4);
    // Behind the last filemark is end of data.
    let s = check(&mut t, &read6(true, false, 5));
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (0x08, 0, 5, 5));
    assert_eq!(position(&mut t).1, 4);
}

#[test]
fn tap_50_tap_91_read_ending_at_file_end_is_good_next_read_reports_filemark() {
    let (mut t, _) = raw(&blocks(&[1, 2]));
    assert_eq!(good(&mut t, &read6(true, false, 2)), blocks(&[1, 2]));
    let ini = run(&mut t, &read6(true, false, 1));
    assert_eq!(ini.status(), [0x02]);
    assert!(ini.data_in().is_empty());
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.ascq, s.info), (FILEMARK, 1, 1));
}

#[test]
fn tap_50_variable_read_reports_incorrect_length() {
    let (mut t, _) = raw(&blocks(&[1, 2, 3]));
    let ini = run(&mut t, &read6(false, false, 100));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(ini.data_in(), block(1, 100));
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (ILI, 0, 0, 100 - 512));
    // SILI hides an underlength block: a request longer than the block
    // is GOOD.
    assert_eq!(good(&mut t, &read6(false, true, 600)), block(2, 512));
    let ini = run(&mut t, &read6(false, false, 600));
    assert_eq!(ini.data_in(), block(3, 512));
    assert_eq!(sense(&mut t).info, 88);
    // At the end of the tape file: filemark with the requested length.
    let s = check(&mut t, &read6(false, false, 512));
    assert_eq!((s.byte2, s.info), (FILEMARK, 512));
}

#[test]
fn tap_50_fixed_bit_checks_and_zero_length() {
    let (mut t, _) = raw(&blocks(&[1]));
    let s = check(&mut t, &read6(true, true, 1));
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
    assert!(run(&mut t, &read6(true, false, 0)).data_in().is_empty());
    assert_eq!(position(&mut t).1, 0);
    // Variable mode selected by the host: FIXED=1 is invalid.
    let ini = run_out(
        &mut t,
        &[0x15, 0x10, 0, 0, 12, 0],
        &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(ini.status(), [0x00]);
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
}

#[test]
fn tap_6_tap_32_tap_93_blank_tape_reports_end_of_data() {
    let (mut t, _) = raw(&[]);
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (0x08, 0, 5, 1));
    assert_eq!(position(&mut t), (0x80, 0));
}

#[test]
fn tap_50_no_tape_is_not_ready() {
    let mut t = scsi_target::Target::new(
        scsi_target::TargetConfig {
            id: TAPE_ID,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: scsi_target::BusDelays::default(),
        },
        Tape::<Folder, Disks, Delays>::new(config(), Disks::default(), Delays::default()),
    );
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!((s.byte2, s.asc), (0x02, 0x3A));
    let s = check(&mut t, &[0, 0, 0, 0, 0, 0]);
    assert_eq!((s.byte2, s.asc), (0x02, 0x3A));
}

#[test]
fn tap_51_write_fixed_and_variable() {
    let (mut t, f) = raw(&[]);
    let ini = run_out(&mut t, &write6(true, 2), &blocks(&[7, 8]));
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(f.file(0), blocks(&[7, 8]));
    // FIXED=0 writes one block of exactly the block length.
    let ini = run_out(&mut t, &write6(false, 512), &blocks(&[9]));
    assert_eq!(ini.status(), [0x00]);
    let s = check(&mut t, &write6(false, 100));
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
    assert_eq!(f.file(0), blocks(&[7, 8, 9]));
    assert_eq!(position(&mut t).1, 3);
    // Writing in the middle cuts the tape there.
    good(&mut t, &REWIND);
    good(&mut t, &space(0, 1));
    run_out(&mut t, &write6(true, 1), &blocks(&[5]));
    assert_eq!(f.file(0), blocks(&[7, 5]));
}

#[test]
fn tap_51_write_protected() {
    let (t, f) = raw(&blocks(&[1]));
    drop(t);
    f.set_read_only();
    let mut t = target_with(config(), f.clone(), Extension::Other);
    let s = check(&mut t, &write6(true, 1));
    assert_eq!((s.byte2, s.asc), (0x07, 0x27));
    let s = check(&mut t, &write_filemarks(1));
    assert_eq!((s.byte2, s.asc), (0x07, 0x27));
    let s = check(&mut t, &ERASE);
    assert_eq!((s.byte2, s.asc), (0x07, 0x27));
    // Count 0 only flushes.
    good(&mut t, &write_filemarks(0));
    // MODE SENSE reports WP.
    let d = good(&mut t, &[0x1A, 0, 0x00, 0, 255, 0]);
    assert_eq!(d[2] & 0x80, 0x80);
}

#[test]
fn tap_51_tap_21_capacity_limit() {
    let mut c = config();
    c.capacity_mb = 1;
    let data = vec![1u8; (1 << 20) - 1024];
    let f = Folder::single(&data);
    let mut t = target_with(c, f.clone(), Extension::Other);
    good(&mut t, &space(0, 2046));
    // Two blocks fit exactly and reach early warning, which is the end
    // without an early-warning zone (TAP-96); a third does not fit.
    let ini = run_out(&mut t, &write6(true, 2), &blocks(&[2, 2]));
    assert_eq!(ini.status(), [0x02]);
    let s = sense(&mut t);
    assert_eq!(
        (s.byte0, s.byte2, s.asc, s.ascq, s.info),
        (0xF0, EOM, 0, 2, 0)
    );
    let ini = run(&mut t, &write6(true, 3));
    assert_eq!(ini.status(), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (0x0D | EOM, 0, 2, 3));
    assert_eq!(f.file(0).len(), 1 << 20);
    let (flags, _) = position(&mut t);
    assert_eq!(flags & 0x40, 0x40);
}

/// VOLUME OVERFLOW / 00 02 with EOM and the filemarks not written.
fn assert_overflow(t: &mut scsi_target::Target<TestTape>, info: i32) {
    let s = sense(t);
    assert_eq!(
        (s.byte0, s.byte2, s.asc, s.ascq, s.info),
        (0xF0, 0x0D | EOM, 0, 2, info)
    );
}

fn raw_quirk(data: &[u8]) -> (scsi_target::Target<TestTape>, Folder) {
    let mut c = config();
    c.raw_filemarks = true;
    let f = Folder::single(data);
    (target_with(c, f.clone(), Extension::Other), f)
}

#[test]
fn tap_52_tap_32_filemarks_a_single_file_tape_cannot_hold() {
    let (mut t, f) = raw(&[]);
    // A blank single-file tape holds no filemark: nothing is written.
    assert_eq!(run(&mut t, &write_filemarks(1)).status(), [0x02]);
    assert_overflow(&mut t, 1);
    assert!(f.file(0).is_empty());
    assert_eq!(position(&mut t), (0x80, 0));
    // The end of the file is the one filemark; the second is refused.
    run_out(&mut t, &write6(true, 1), &blocks(&[4]));
    assert_eq!(run(&mut t, &write_filemarks(3)).status(), [0x02]);
    assert_overflow(&mut t, 2);
    assert_eq!(t.unit_mut().take_events().filemarks_dropped, 0);
    assert_eq!(position(&mut t).1, 2);
    // Behind the filemark the tape holds nothing more.
    assert_eq!(run(&mut t, &write_filemarks(1)).status(), [0x02]);
    assert_overflow(&mut t, 1);
    assert_eq!(f.file(0), blocks(&[4]));
    // At beginning of a recorded tape the filemark is refused too, and the
    // data stays.
    good(&mut t, &REWIND);
    assert_eq!(run(&mut t, &write_filemarks(1)).status(), [0x02]);
    assert_overflow(&mut t, 1);
    assert_eq!(f.file(0), blocks(&[4]));
    // Setmarks are not supported.
    let s = check(&mut t, &[0x10, 0x02, 0, 0, 1, 0]);
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
}

#[test]
fn qrk_701_tap_52_tap_32_filemarks_dropped_on_single_file_tape() {
    let (mut t, f) = raw_quirk(&[]);
    // A filemark on a blank tape is not stored.
    good(&mut t, &write_filemarks(1));
    assert!(f.file(0).is_empty());
    good(&mut t, &REWIND);
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!(s.byte2, 0x08);
    run_out(&mut t, &write6(true, 1), &blocks(&[4]));
    good(&mut t, &write_filemarks(3));
    let events = t.unit_mut().take_events();
    assert_eq!(events.filemarks_dropped, 2);
    assert_eq!(position(&mut t).1, 2);
}

#[test]
fn tap_52_tap_32_folder_tape_at_beginning() {
    let (mut t, f) = folder(&[("tape.000", &blocks(&[1]))]);
    // A single filemark at beginning of tape would leave it blank.
    assert_eq!(run(&mut t, &write_filemarks(1)).status(), [0x02]);
    assert_overflow(&mut t, 1);
    assert_eq!(f.file(0), blocks(&[1]));
    // Two become empty tape files.
    good(&mut t, &write_filemarks(2));
    assert_eq!(f.names(), ["tape.000", "tape.001"]);
    assert!(f.file(0).is_empty() && f.file(1).is_empty());
}

#[test]
fn tap_34_data_behind_the_filemark_of_a_single_file_tape_is_refused() {
    let (mut t, f) = raw(&blocks(&[1]));
    good(&mut t, &space(1, 1));
    assert_eq!(
        run_out(&mut t, &write6(true, 1), &blocks(&[2])).status(),
        [0x02]
    );
    assert_overflow(&mut t, 1);
    assert_eq!(f.file(0), blocks(&[1]));
    assert!(!t.unit_mut().take_events().single_file_extended);
    // FIXED = 0: the information field is the byte count.
    assert_eq!(run(&mut t, &write6(false, 512)).status(), [0x02]);
    assert_overflow(&mut t, 512);
}

#[test]
fn qrk_701_tap_34_data_behind_last_filemark_extends_single_file() {
    let (mut t, f) = raw_quirk(&blocks(&[1]));
    good(&mut t, &space(1, 1));
    run_out(&mut t, &write6(true, 1), &blocks(&[2]));
    assert_eq!(f.file(0), blocks(&[1, 2]));
    assert!(t.unit_mut().take_events().single_file_extended);
    good(&mut t, &REWIND);
    assert_eq!(good(&mut t, &read6(true, false, 2)), blocks(&[1, 2]));
}

#[test]
fn tap_30_tap_34_tap_36_folder_tape_files() {
    let (mut t, f) = folder(&[("tape.000", &blocks(&[1, 2]))]);
    good(&mut t, &space(3, 0));
    // Data behind the last filemark goes into a new tape file.
    run_out(&mut t, &write6(true, 1), &blocks(&[3]));
    good(&mut t, &write_filemarks(2));
    assert_eq!(f.names(), ["tape.000", "tape.001", "tape.002"]);
    assert_eq!(f.file(1), blocks(&[3]));
    assert!(f.file(2).is_empty());
    good(&mut t, &REWIND);
    good(&mut t, &space(1, 1));
    assert_eq!(good(&mut t, &read6(true, false, 1)), blocks(&[3]));
    // The empty third tape file is a filemark directly.
    good(&mut t, &space(1, 1));
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!((s.byte2, s.info), (FILEMARK, 1));
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!(s.byte2, 0x08);
    // Position counts blocks and filemarks of all files: 2+1, 1+1, 0+1.
    assert_eq!(position(&mut t).1, 6);
}

#[test]
fn tap_31_empty_folder_gets_tape_000() {
    let (mut t, f) = folder(&[]);
    assert_eq!(f.names(), ["tape.000"]);
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!(s.byte2, 0x08);
    // A second filemark on the blank tape makes it non-blank.
    good(&mut t, &write_filemarks(2));
    assert_eq!(f.names(), ["tape.000", "tape.001"]);
    good(&mut t, &REWIND);
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!((s.byte2, s.info), (FILEMARK, 1));
}

#[test]
fn tap_35_writing_cuts_following_files() {
    let (mut t, f) = folder(&[
        ("a.tar", &blocks(&[1, 1])),
        ("b.tar", &blocks(&[2, 2])),
        ("c.tar", &blocks(&[3])),
    ]);
    good(&mut t, &space(1, 1));
    good(&mut t, &space(0, 1));
    run_out(&mut t, &write6(true, 1), &blocks(&[9]));
    assert_eq!(f.names(), ["a.tar", "b.tar"]);
    assert_eq!(f.file(1), blocks(&[2, 9]));
    good(&mut t, &space(0, -1));
    // ERASE with LONG = 0 writes a gap of length 0: nothing changes.
    good(&mut t, &ERASE_GAP);
    assert_eq!(f.file(1), blocks(&[2, 9]));
    // ERASE with LONG = 1 cuts without moving the head.
    good(&mut t, &ERASE);
    assert_eq!(f.file(1), blocks(&[2]));
    assert_eq!(position(&mut t).1, 4);
}

#[test]
fn tap_36_new_file_name_variants() {
    let (mut t, f) = folder(&[("backup.tap", &blocks(&[1]))]);
    good(&mut t, &space(3, 0));
    run_out(&mut t, &write6(true, 1), &blocks(&[2]));
    good(&mut t, &write_filemarks(1));
    run_out(&mut t, &write6(true, 1), &blocks(&[3]));
    assert_eq!(
        f.names(),
        ["backup.tap", "backup_001.tap", "backup_002.tap"]
    );
}

#[test]
fn tap_53_tap_63_space_blocks_example_on_raw_folder() {
    // R R R FM R R R FM as two tape files of three blocks.
    let (mut t, _) = folder(&[
        ("t.000", &blocks(&[1, 2, 3])),
        ("t.001", &blocks(&[4, 5, 6])),
    ]);
    let s = check(&mut t, &space(0, 5));
    assert_eq!((s.byte2, s.ascq, s.info), (FILEMARK, 1, 2));
    assert_eq!(position(&mut t).1, 4);
    let s = check(&mut t, &space(0, -5));
    assert_eq!((s.byte2, s.ascq, s.info), (FILEMARK, 1, -5));
    assert_eq!(position(&mut t).1, 3);
    let s = check(&mut t, &space(0, -5));
    assert_eq!((s.byte2, s.ascq, s.info), (EOM, 4, -2));
    assert_eq!(position(&mut t), (0x80, 0));
    // Filemarks forward and to end of data.
    good(&mut t, &space(1, 2));
    assert_eq!(position(&mut t).1, 8);
    let s = check(&mut t, &space(0, 1));
    assert_eq!((s.byte2, s.ascq, s.info), (0x08, 5, 1));
    let s = check(&mut t, &space(1, -3));
    assert_eq!((s.byte2, s.ascq, s.info), (EOM, 4, -1));
    good(&mut t, &space(3, 0));
    assert_eq!(position(&mut t).1, 8);
    // Filemarks backward: the head ends on the BOT side of the filemark.
    good(&mut t, &space(1, -1));
    assert_eq!(position(&mut t).1, 7);
    good(&mut t, &space(0, 0));
    let s = check(&mut t, &space(2, 1));
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
}

#[test]
fn tap_54_tap_55_locate_and_read_position() {
    let (mut t, _) = folder(&[("t.000", &blocks(&[1, 2])), ("t.001", &blocks(&[3]))]);
    assert_eq!(position(&mut t), (0x80, 0));
    good(&mut t, &locate(3));
    assert_eq!(position(&mut t), (0, 3));
    assert_eq!(good(&mut t, &read6(true, false, 1)), blocks(&[3]));
    assert_eq!(t.unit().delay().0.borrow().as_slice(), [10_000]);
    let s = check(&mut t, &locate(9));
    assert_eq!((s.byte2, s.ascq, s.info), (0x08, 5, 0));
    assert_eq!(position(&mut t).1, 5);
    // CP with a partition other than 0.
    let s = check(&mut t, &[0x2B, 0x02, 0, 0, 0, 0, 0, 0, 1, 0]);
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
}

#[test]
fn tap_56_read_block_limits_cover_mode_select() {
    let (mut t, _) = raw(&blocks(&[1]));
    // Maximum 8192, minimum 64: fixed and variable block mode.
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0, 0x20, 0x00, 0x00, 0x40]
    );
    // A live block length outside that range widens the limits.
    let mut c = config();
    c.block_size = 32768;
    let mut t = target_with(c, Folder::single(&[]), Extension::Other);
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0, 0x80, 0x00, 0x00, 0x40]
    );
}

#[test]
fn tap_57_verify_moves_without_data() {
    let (mut t, _) = raw(&blocks(&[1, 2, 3]));
    assert!(good(&mut t, &verify6(true, 2)).is_empty());
    assert_eq!(position(&mut t).1, 2);
    let s = check(&mut t, &verify6(true, 3));
    assert_eq!((s.byte2, s.info), (FILEMARK, 2));
    let s = check(&mut t, &verify6(false, 512));
    assert_eq!((s.byte2, s.ascq, s.info), (0x08, 5, 512));
    let s = check(&mut t, &[0x13, 0x02, 0, 0, 1, 0]);
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
}

#[test]
fn tap_57_verify_reports_incorrect_length_as_read() {
    let (mut t, _) = raw(&blocks(&[1, 2]));
    let ini = run(&mut t, &verify6(false, 100));
    assert_eq!(ini.status(), [0x02]);
    assert!(ini.data_in().is_empty());
    let s = sense(&mut t);
    assert_eq!((s.byte0, s.byte2, s.info), (0xF0, ILI, 100 - 512));
    assert_eq!(position(&mut t).1, 1);
    assert!(good(&mut t, &verify6(false, 512)).is_empty());
}

#[test]
fn tap_50_sili_reports_overlength_block_in_fixed_mode_only() {
    let (mut t, _) = raw(&blocks(&[1, 2]));
    // Fixed block mode (raw default): the overlength block sets ILI.
    let ini = run(&mut t, &read6(false, true, 10));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(ini.data_in(), block(1, 10));
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.info), (ILI, 10 - 512));
    // Variable block mode: SILI hides it.
    let ini = run_out(
        &mut t,
        &[0x15, 0x10, 0, 0, 12, 0],
        &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(good(&mut t, &read6(false, true, 10)), block(2, 10));
}

#[test]
fn tap_59_tap_75_rewind_and_load_unload() {
    let (mut t, _) = raw(&blocks(&[1, 2]));
    good(&mut t, &space(0, 2));
    good(&mut t, &REWIND);
    assert_eq!(position(&mut t).1, 0);
    good(&mut t, &space(0, 1));
    // UNLOAD rewinds and ejects; the firmware mounts the next image.
    good(&mut t, &[0x1B, 0, 0, 0, 0, 0]);
    assert!(t.unit_mut().take_events().ejected);
    let s = check(&mut t, &[0, 0, 0, 0, 0, 0]);
    assert_eq!((s.byte2, s.asc), (0x02, 0x3A));
    good(&mut t, &[0x1B, 0, 0, 0, 1, 0]);
    good(&mut t, &[0, 0, 0, 0, 0, 0]);
    assert_eq!(position(&mut t).1, 0);
    // EOT with LOAD is invalid; RETEN and EOT on an unload are taken.
    good(&mut t, &space(0, 1));
    let s = check(&mut t, &[0x1B, 0, 0, 0, 0x05, 0]);
    assert_eq!((s.byte2, s.asc), (0x05, 0x24));
    assert_eq!(position(&mut t).1, 1);
    assert!(!t.unit_mut().take_events().ejected);
    good(&mut t, &[0x1B, 0x01, 0, 0, 0x03, 0]);
    assert_eq!(position(&mut t).1, 0);
    good(&mut t, &[0x1B, 0, 0, 0, 0x04, 0]);
    assert!(t.unit_mut().take_events().ejected);
}

#[test]
fn tap_10_reinsert_resets_head() {
    let (mut t, f) = raw(&blocks(&[1, 2]));
    good(&mut t, &space(0, 2));
    let folder = embassy_futures::block_on(t.unit_mut().remove()).unwrap();
    assert!(embassy_futures::block_on(t.unit_mut().insert(folder, Extension::Other)).is_ok());
    assert_eq!(position(&mut t).1, 0);
    assert_eq!(f.file(0).len(), 1024);
}

#[test]
fn tap_23_omti_reads_raw_as_fixed() {
    let mut c = config();
    c.quirks = spork_config::settings::Quirks::Omti;
    let mut t = target_with(c, Folder::single(&blocks(&[1, 2])), Extension::Other);
    assert_eq!(good(&mut t, &read6(false, false, 2)), blocks(&[1, 2]));
}

#[test]
fn tap_30_single_file_adapter() {
    let mut tape: Tape<SingleFile<Mem>, Disks, Delays> =
        Tape::new(config(), Disks::default(), Delays::default());
    let image = Mem::new(&blocks(&[1]));
    assert!(
        embassy_futures::block_on(tape.insert(SingleFile::new(image.clone()), Extension::Other))
            .is_ok()
    );
    let mut t = scsi_target::Target::new(
        scsi_target::TargetConfig {
            id: TAPE_ID,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: scsi_target::BusDelays::default(),
        },
        tape,
    );
    let ini = scsi_target::mock::select(&mut t, cmd(&space(0, 1)));
    assert_eq!(ini.status(), [0x00]);
    let ini = scsi_target::mock::select(&mut t, cmd(&write6(true, 1)).data(&blocks(&[2])));
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(image.bytes(), blocks(&[1, 2]));
}

#[test]
fn tap_30_oq_tap_2_short_last_block_reads_zero_padded() {
    let (mut t, f) = raw(&block(5, 700));
    let mut expected = block(5, 700);
    expected.resize(1024, 0);
    assert_eq!(good(&mut t, &read6(true, false, 2)), expected);
    // Writing behind it starts at the next block boundary.
    run_out(&mut t, &write6(true, 1), &block(6, 512));
    assert_eq!(f.file(0).len(), 1536);
    assert_eq!(&f.file(0)[700..1024], &[0u8; 324][..]);
}

#[test]
fn tap_37_tape_file_that_cannot_be_opened() {
    let (mut t, f) = folder(&[("t.000", &blocks(&[1])), ("t.001", &blocks(&[2]))]);
    *f.fail_open.borrow_mut() = Some(1);
    good(&mut t, &space(1, 1));
    // Reading: unrecovered read error.
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!((s.byte2, s.asc), (0x03, 0x11));
    // Writing: write error.
    good(&mut t, &locate(2));
    let s = check(&mut t, &write6(true, 1));
    assert_eq!((s.byte2, s.asc), (0x03, 0x0C));
}

#[test]
fn tap_11_tap_98_unload_then_next_volume_raises_unit_attention() {
    let mut tape = Tape::new(config(), Disks::default(), Delays::default());
    assert!(
        embassy_futures::block_on(tape.insert(Folder::single(&blocks(&[1])), Extension::Other))
            .is_ok()
    );
    let mut t = scsi_target::Target::new(
        scsi_target::TargetConfig {
            id: TAPE_ID,
            sync: None,
            scsi2: true,
            report_unit_attention: true,
            delays: scsi_target::BusDelays::default(),
        },
        tape,
    );
    // Power on.
    let s = check(&mut t, &[0, 0, 0, 0, 0, 0]);
    assert_eq!((s.byte2, s.asc), (0x06, 0x29));
    good(&mut t, &[0x1B, 0, 0, 0, 0, 0]);
    // Unloaded: NOT READY until the next volume is loaded.
    let s = check(&mut t, &read6(true, false, 1));
    assert_eq!((s.byte2, s.asc), (0x02, 0x3A));
    let unit = t.unit_mut();
    assert!(unit.take_events().ejected);
    let old = embassy_futures::block_on(unit.remove()).unwrap();
    drop(old);
    assert!(
        embassy_futures::block_on(unit.insert(Folder::single(&blocks(&[2])), Extension::Other))
            .is_ok()
    );
    let s = check(&mut t, &[0, 0, 0, 0, 0, 0]);
    assert_eq!((s.byte2, s.asc), (0x06, 0x28));
    assert_eq!(good(&mut t, &read6(true, false, 1)), blocks(&[2]));
}

#[test]
fn tap_22_tgt_85_qrk_102_omti_sense_on_a_tape() {
    let (mut t, _) = raw(&blocks(&[1]));
    t.set_quirks(scsi_target::CoreQuirks {
        omti_sense: true,
        ..Default::default()
    });
    // A filemark: tape exception, tape sense byte 0 = exception and file
    // mark; no address on a tape.
    assert_eq!(run(&mut t, &read6(true, false, 2)).status(), [0x02]);
    let mut fm = vec![0u8; 12];
    fm[0] = 0x10;
    fm[4] = 0x81;
    assert_eq!(sense_bytes(&mut t), fm);
    // End of data: BLANK CHECK, tape sense byte 7 = exception and end of
    // data; the allocation length 2 still gets 4 bytes.
    assert_eq!(run(&mut t, &read6(true, false, 1)).status(), [0x02]);
    assert_eq!(
        run(&mut t, &[0x03, 0, 0, 0, 2, 0]).data_in(),
        [0x10, 0, 0, 0]
    );
    assert_eq!(run(&mut t, &read6(true, false, 1)).status(), [0x02]);
    let mut blank = vec![0u8; 12];
    blank[0] = 0x10;
    blank[11] = 0x88;
    assert_eq!(sense_bytes(&mut t), blank);
    // Standard: fixed-format sense.
    let (mut t, _) = raw(&blocks(&[1]));
    assert_eq!(run(&mut t, &read6(true, false, 2)).status(), [0x02]);
    assert_eq!(sense_bytes(&mut t).len(), 18);
}

#[test]
fn tgt_107_read_buffer_on_the_tape_buffer() {
    let (mut t, _) = raw(&blocks(&[1]));
    let ini = run(&mut t, &[0x3C, 0x03, 0, 0, 0, 0, 0, 0, 4, 0]);
    assert_eq!(ini.status(), [0x00]);
    let d = ini.data_in();
    let size = u32::from_be_bytes([0, d[1], d[2], d[3]]) as usize;
    assert!(size >= 4096);
    let ini = run_out(
        &mut t,
        &[0x3B, 0x02, 0, 0, 0, 0x10, 0, 0, 2, 0],
        &[0xAB, 0xCD],
    );
    assert_eq!(ini.status(), [0x00]);
    let ini = run(&mut t, &[0x3C, 0x02, 0, 0, 0, 0x10, 0, 0, 2, 0]);
    assert_eq!(ini.data_in(), [0xAB, 0xCD]);
}
