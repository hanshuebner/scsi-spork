//! Data reads through the engine: READ, READ CD, READ CD-DA, VERIFY and
//! writes (CDR-11 to CDR-21, CDR-40, CDR-56 to CDR-59).

mod common;

use common::*;
use scsi_target::mock::select;
use spork_cdrom::Disc;
use spork_config::settings::Quirks;

#[test]
fn cdr_11_dsk_53_read_from_an_iso() {
    let mut t = iso(config(), 64);
    let d = good(&mut t, &read10(5, 3));
    let expected: Vec<u8> = (5 * 2048..8 * 2048).map(|o| pattern(0, o)).collect();
    assert_eq!(d, expected);
    // READ(6) and READ(12) address the same blocks.
    assert_eq!(good(&mut t, &[0x08, 0, 0, 5, 3, 0]), expected);
    assert_eq!(
        good(&mut t, &[0xA8, 0, 0, 0, 0, 5, 0, 0, 0, 3, 0, 0]),
        expected
    );
}

#[test]
fn cdr_11_dsk_56_plain_reads_follow_the_block_size() {
    let mut t = iso(config(), 64);
    assert_eq!(check(&mut t, &read10(63, 2)), OUT_OF_RANGE);
    // MODE SELECT to 512-byte blocks: four blocks per sector.
    let list = [0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x02, 0x00];
    let ini = select(&mut t, cmd(&[0x15, 0x10, 0, 0, 12, 0]).data(&list));
    assert_eq!(ini.status(), [0x00]);
    let d = good(&mut t, &read10(9, 2));
    let expected: Vec<u8> = (9 * 512..11 * 512).map(|o| pattern(0, o)).collect();
    assert_eq!(d, expected);
    let cap = good(&mut t, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(cap, [0, 0, 0, 255, 0, 0, 0x02, 0x00]);
}

#[test]
fn cdr_12_user_data_of_raw_mode1_sectors() {
    let (mut t, f) = mixed(config());
    let d = good(&mut t, &read10(98, 2));
    let mut expected = f.bytes(0, 98 * 2352 + 16, 2048);
    expected.extend(f.bytes(0, 99 * 2352 + 16, 2048));
    assert_eq!(d, expected);
}

#[test]
fn cdr_12_mode2_form1_data_at_offset_24() {
    let f = Files::new(&[("vcd.bin", 10 * 2352)]);
    let mut t = cue_cd(
        config(),
        &f,
        "FILE vcd.bin BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n",
    );
    assert_eq!(good(&mut t, &read10(3, 1)), f.bytes(0, 3 * 2352 + 24, 2048));
}

#[test]
fn cdr_12_reading_an_audio_track_fails() {
    let (mut t, _) = mixed(config());
    assert_eq!(check(&mut t, &read10(99, 2)), ILLEGAL_MODE);
    assert_eq!(check(&mut t, &read10(260, 1)), ILLEGAL_MODE);
}

#[test]
fn cdr_13_reads_continue_into_the_next_file() {
    // Two data files: the read crosses from one file into the next.
    let f = Files::new(&[("a.iso", 10 * 2048), ("b.bin", 10 * 2352)]);
    let mut t = cue_cd(
        config(),
        &f,
        "FILE a.iso BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n\
         FILE b.bin BINARY\nTRACK 02 MODE1/2352\nINDEX 01 00:00:00\n",
    );
    let d = good(&mut t, &read10(8, 4));
    let mut expected = f.bytes(0, 8 * 2048, 2 * 2048);
    expected.extend(f.bytes(1, 16, 2048));
    expected.extend(f.bytes(1, 2352 + 16, 2048));
    assert_eq!(d, expected);
    assert_eq!(*f.opened.borrow(), [0, 1]);
}

#[test]
fn cdr_14_reads_beyond_the_lead_out_and_read_errors() {
    let (mut t, _) = multi(config());
    assert_eq!(check(&mut t, &read10(104, 2)), OUT_OF_RANGE);
    // DSK-55: 64-bit ranges without wrap-around.
    let mut read16 = [0u8; 16];
    read16[0] = 0x88;
    read16[2..10].fill(0xFF);
    read16[13] = 2;
    assert_eq!(check(&mut t, &read16), OUT_OF_RANGE);
    let mut t = iso(config(), 16);
    assert_eq!(check(&mut t, &read16), OUT_OF_RANGE);

    let mut f = multi_files();
    f.files[0].1.fail_at = Some(7 * 2048 + 100);
    let mut t = cue_cd(config(), &f, MULTI_CUE);
    let (status, _) = run(&mut t, &read10(5, 4));
    assert_eq!(status, 0x02);
    let (key, asc, ascq, info) = sense_of(&mut t);
    assert_eq!((key, asc, ascq), (0x03, 0x11, 0x06));
    assert!(info.is_some());
}

#[test]
fn cdr_15_unstored_pregap_reads_as_zeros() {
    // LBAs 40–49: unstored pregap of the audio track 2.
    let (mut t, f) = multi(config());
    let d = good(&mut t, &read10(38, 4));
    let mut expected = f.bytes(0, 38 * 2048, 2 * 2048);
    expected.extend(vec![0; 2 * 2048]);
    assert_eq!(d, expected);
    let d = good(&mut t, &read_cd(1, 45, 1, 0xF8, 0));
    assert_eq!(d, vec![0; 2352]);
}

#[test]
fn cdr_16_cdr_18_read_cd_audio_sectors_are_raw() {
    let (mut t, f) = multi(config());
    // Track 2 data starts at LBA 50, file offset 0; track 3 at LBA 85
    // after its stored pregap of 5 sectors from LBA 80.
    for main in [0x10, 0xF8, 0x01] {
        assert_eq!(
            good(&mut t, &read_cd(0, 52, 1, main, 0)),
            f.bytes(1, 2 * 2352, 2352)
        );
    }
    let d = good(&mut t, &read_cd(1, 79, 2, 0x10, 0));
    let mut expected = f.bytes(1, 29 * 2352, 2352);
    expected.extend(f.bytes(2, 0, 2352));
    assert_eq!(d, expected);
    assert_eq!(good(&mut t, &read_cd(0, 52, 3, 0x00, 0)), Vec::<u8>::new());
}

#[test]
fn cdr_18_read_cd_on_data_tracks() {
    let (mut t, f) = mixed(config());
    // MODE1/2352: 10 → user data, F8 → the stored sector.
    assert_eq!(
        good(&mut t, &read_cd(2, 4, 1, 0x10, 0)),
        f.bytes(0, 4 * 2352 + 16, 2048)
    );
    assert_eq!(
        good(&mut t, &read_cd(2, 4, 2, 0xF8, 0)),
        f.bytes(0, 4 * 2352, 2 * 2352)
    );
    // Other selections fail.
    assert_eq!(check(&mut t, &read_cd(0, 4, 1, 0x20, 0)), ILLEGAL_MODE);

    let (mut t, f) = multi(config());
    // MODE1/2048 with F8: sync, BCD header of LBA 3 + 150 frames, data,
    // 288 zero bytes.
    let d = good(&mut t, &read_cd(0, 3, 1, 0xF8, 0));
    assert_eq!(d.len(), 2352);
    assert_eq!(
        &d[..12],
        &[
            0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0
        ]
    );
    assert_eq!(&d[12..16], &[0x00, 0x02, 0x03, 0x01]);
    assert_eq!(&d[16..2064], f.bytes(0, 3 * 2048, 2048).as_slice());
    assert!(d[2064..].iter().all(|&b| b == 0));
    assert_eq!(
        good(&mut t, &read_cd(2, 3, 2, 0x10, 0)),
        f.bytes(0, 3 * 2048, 4096)
    );
}

#[test]
fn cdr_17_expected_sector_type_must_match() {
    let (mut t, _) = mixed(config());
    assert_eq!(check(&mut t, &read_cd(1, 4, 1, 0x10, 0)), ILLEGAL_MODE);
    assert_eq!(check(&mut t, &read_cd(2, 260, 1, 0x10, 0)), ILLEGAL_MODE);
    assert_eq!(check(&mut t, &read_cd(3, 4, 1, 0x10, 0)), ILLEGAL_MODE);
    // A range spanning both kinds fails for either type.
    assert_eq!(check(&mut t, &read_cd(2, 99, 2, 0x10, 0)), ILLEGAL_MODE);
    // Type 0 reads data as user data and audio raw.
    let d = good(&mut t, &read_cd(0, 99, 2, 0x10, 0));
    assert_eq!(d.len(), 2048 + 2352);
}

#[test]
fn cdr_19_formatted_q_sub_channel() {
    let (mut t, f) = mixed(config());
    // LBA 245: track 2, index 00, 5 frames before its data start 250.
    let d = good(&mut t, &read_cd(0, 245, 2, 0x10, 0x02));
    assert_eq!(d.len(), 2 * (2352 + 16));
    assert_eq!(&d[..2352], f.bytes(0, 245 * 2352, 2352).as_slice());
    let q = &d[2352..2368];
    assert_eq!(q, &[0x10, 2, 0, 0, 0, 5, 0, 0, 5, 20, 0, 0, 0, 0, 0, 0]);
    let q = &d[2 * 2352 + 16..];
    assert_eq!(q, &[0x10, 2, 0, 0, 0, 4, 0, 0, 5, 21, 0, 0, 0, 0, 0, 0]);
    // Q only: main channel 00.
    let d = good(&mut t, &read_cd(0, 251, 1, 0x00, 0x02));
    assert_eq!(d, [0x10, 2, 1, 0, 0, 1, 0, 0, 5, 26, 0, 0, 0, 0, 0, 0]);
    // Data track control 14.
    let d = good(&mut t, &read_cd(0, 0, 1, 0x00, 0x02));
    assert_eq!(&d[..3], &[0x14, 1, 1]);
    assert_eq!(check(&mut t, &read_cd(0, 0, 1, 0x10, 0x01)), INVALID_FIELD);
}

#[test]
fn cdr_16_read_cd_msf() {
    let (mut t, f) = mixed(config());
    // 00:02:04 to 00:02:06: LBAs 4 and 5.
    let d = good(&mut t, &[0xB9, 0, 0, 0, 2, 4, 0, 2, 6, 0x10, 0, 0]);
    assert_eq!(
        d,
        [
            f.bytes(0, 4 * 2352 + 16, 2048),
            f.bytes(0, 5 * 2352 + 16, 2048)
        ]
        .concat()
    );
    assert_eq!(
        check(&mut t, &[0xB9, 0, 0, 0, 2, 6, 0, 2, 4, 0x10, 0, 0]),
        INVALID_FIELD
    );
}

#[test]
fn cdr_20_read_cd_without_cue_sheet() {
    let mut t = iso(config(), 16);
    let expected: Vec<u8> = (2 * 2048..4 * 2048).map(|o| pattern(0, o)).collect();
    assert_eq!(good(&mut t, &read_cd(0, 2, 2, 0x10, 0)), expected);
    assert_eq!(good(&mut t, &read_cd(2, 2, 2, 0x10, 0)), expected);
    assert_eq!(check(&mut t, &read_cd(1, 2, 2, 0x10, 0)), ILLEGAL_MODE);
    // The single Mode 1 track in raw form.
    let d = good(&mut t, &read_cd(0, 2, 1, 0xF8, 0x02));
    assert_eq!(&d[12..16], &[0x00, 0x02, 0x02, 0x01]);
    assert_eq!(&d[16..2064], &expected[..2048]);
    assert_eq!(&d[2352..2355], &[0x14, 1, 1]);
    assert_eq!(check(&mut t, &read_cd(0, 15, 2, 0x10, 0)), OUT_OF_RANGE);
}

#[test]
fn cdr_20_raw_read_cd_without_cue_sheet_stays_in_the_image() {
    // 512-byte blocks: capacity 64 (CDR-9), raw sectors are 2048 bytes
    // of user data each, 16 of them in the image.
    let mut c = config();
    c.block_size = 512;
    let mut t = iso(c, 16);
    let d = good(&mut t, &read_cd(0, 15, 1, 0xF8, 0));
    assert_eq!(d.len(), 2352);
    assert_eq!(check(&mut t, &read_cd(0, 16, 1, 0xF8, 0)), OUT_OF_RANGE);
    assert_eq!(check(&mut t, &read_cd(0, 63, 1, 0x10, 0x02)), OUT_OF_RANGE);
}

#[test]
fn cdr_40_dsk_63_writes_are_write_protected() {
    let mut t = iso(config(), 16);
    for cdb in [
        &[0x0A, 0, 0, 0, 1, 0][..],
        &[0x2A, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        &[0x2E, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        &[0x41, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        &[0xAA, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0],
    ] {
        assert_eq!(check(&mut t, cdb), (0x07, 0x27, 0x00));
    }
}

#[test]
fn cdr_40_dsk_64_verify() {
    let (mut t, f) = multi(config());
    assert_eq!(
        good(&mut t, &[0x2F, 0, 0, 0, 0, 2, 0, 0, 4, 0]),
        Vec::<u8>::new()
    );
    assert_eq!(
        check(&mut t, &[0x2F, 0, 0, 0, 0, 104, 0, 0, 4, 0]),
        OUT_OF_RANGE
    );
    // BytChk: the host's data compared with the user data.
    let data = f.bytes(0, 2 * 2048, 2 * 2048);
    let ini = select(
        &mut t,
        cmd(&[0x2F, 0x02, 0, 0, 0, 2, 0, 0, 2, 0]).data(&data),
    );
    assert_eq!(ini.status(), [0x00]);
    let mut bad = data.clone();
    bad[3000] ^= 1;
    let ini = select(
        &mut t,
        cmd(&[0x2F, 0x02, 0, 0, 0, 2, 0, 0, 2, 0]).data(&bad),
    );
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_of(&mut t), (0x0E, 0x1D, 0x00, Some(3)));
}

fn d8(lun: u8, lba: u32, count: u32, sub: u8) -> [u8; 12] {
    let l = lba.to_be_bytes();
    let n = count.to_be_bytes();
    [
        0xD8, lun, l[0], l[1], l[2], l[3], n[0], n[1], n[2], n[3], sub, 0,
    ]
}

#[test]
fn cdr_58_plextor_read_cd_da() {
    let mut c = config();
    c.vendor_extensions = 1;
    let (mut t, f) = multi(c);
    let d = good(&mut t, &d8(0, 51, 2, 0));
    assert_eq!(d, f.bytes(1, 2352, 2 * 2352));
    // The unstored pregap reads as silence.
    assert_eq!(good(&mut t, &d8(0, 49, 1, 0)), vec![0; 2352]);
    assert_eq!(check(&mut t, &d8(1, 51, 1, 0)), INVALID_FIELD);
    assert_eq!(check(&mut t, &d8(0, 51, 1, 1)), INVALID_FIELD);
    assert_eq!(check(&mut t, &d8(0, 104, 2, 0)), OUT_OF_RANGE);
    // The 2048-byte data track has no raw sectors.
    assert_eq!(check(&mut t, &d8(0, 1, 1, 0)), ILLEGAL_MODE);
}

#[test]
fn cdr_56_apple_read_cd_da_and_msf() {
    let mut c = config();
    c.quirks = Quirks::Apple;
    let (mut t, f) = multi(c);
    let d = good(&mut t, &d8(0, 86, 1, 3));
    assert_eq!(d, f.bytes(2, 6 * 2352, 2352));
    assert!(t.unit_mut().take_events().sub_sector_type);
    // D9: 00:03:11 to 00:03:13 are LBAs 86 and 87.
    let d = good(&mut t, &[0xD9, 0, 0, 0, 3, 11, 0, 0, 3, 13, 0, 0]);
    assert_eq!(d, f.bytes(2, 6 * 2352, 2 * 2352));
}

#[test]
fn cdr_56_cdr_58_plextor_layout_with_the_apple_quirk() {
    let mut c = config();
    c.quirks = Quirks::Apple;
    c.vendor_extensions = 1;
    let (mut t, f) = multi(c);
    assert_eq!(check(&mut t, &d8(0, 86, 1, 3)), INVALID_FIELD);
    let d = good(&mut t, &[0xD9, 0, 0, 0, 3, 11, 0, 0, 3, 12, 0, 0]);
    assert_eq!(d, f.bytes(2, 6 * 2352, 2352));
}

#[test]
fn cdr_57_apple_scan_is_not_handled() {
    let mut c = config();
    c.quirks = Quirks::Apple;
    let mut t = iso(c, 16);
    assert_eq!(
        check(&mut t, &[0xCD, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        (0x05, 0x20, 0x00)
    );
}

#[test]
fn cdr_59_toolbox_takes_d0_to_da() {
    let mut c = config();
    c.vendor_extensions = 1;
    c.toolbox = true;
    let mut t = iso(c, 16);
    // A 10-byte Toolbox CDB, not handled by the CD-ROM itself.
    assert_eq!(
        check(&mut t, &[0xD8, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        (0x05, 0x20, 0x00)
    );
    // Without Toolbox and vendor extension, D8 is an unknown opcode.
    let mut t = iso(config(), 16);
    assert_eq!(check(&mut t, &[0xD8, 0, 0, 0, 0, 0]), (0x05, 0x20, 0x00));
}

#[test]
fn cdr_3_files_are_opened_one_at_a_time() {
    let (mut t, f) = multi(config());
    good(&mut t, &read_cd(0, 0, 105, 0x10, 0));
    assert_eq!(*f.opened.borrow(), [0, 1, 2]);
    let old = embassy_futures::block_on(t.unit_mut().replace_disc(None));
    assert!(old.is_some());
    assert_eq!(*f.open_now.borrow(), 0);
    let _ = Disc::plain(f);
}
