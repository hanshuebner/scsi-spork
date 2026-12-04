//! TOC, disc and track information, configuration and capacity
//! (CDR-22 to CDR-37).

mod common;

use common::*;
use spork_config::settings::Quirks;

#[test]
fn cdr_22_cdr_24_toc_of_an_iso() {
    let mut t = iso(config(), 64);
    let lba = good(&mut t, &read_toc(false, 0, 0, 100));
    assert_eq!(
        lba,
        [
            0x00, 0x12, 0x01, 0x01, //
            0x00, 0x14, 0x01, 0x00, 0, 0, 0, 0, //
            0x00, 0x14, 0xAA, 0x00, 0, 0, 0, 64,
        ]
    );
    // CDR-23: MSF addresses are LBA + 150 frames.
    let msf = good(&mut t, &read_toc(true, 0, 1, 100));
    assert_eq!(&msf[8..12], &[0, 0, 2, 0]);
    assert_eq!(&msf[16..20], &[0, 0, 2, 64]);
    let aa = good(&mut t, &read_toc(false, 0, 0xAA, 100));
    assert_eq!(
        aa,
        [0x00, 0x0A, 0x01, 0x01, 0x00, 0x14, 0xAA, 0x00, 0, 0, 0, 64]
    );
    assert_eq!(check(&mut t, &read_toc(false, 0, 2, 100)), INVALID_FIELD);
    assert_eq!(check(&mut t, &read_toc(false, 3, 0, 100)), INVALID_FIELD);
    // Truncated to the allocation length.
    assert_eq!(good(&mut t, &read_toc(false, 0, 0, 6)).len(), 6);
    assert_eq!(good(&mut t, &read_toc(false, 0, 0, 0)).len(), 0);
}

#[test]
fn cdr_25_toc_from_a_cue_sheet() {
    let (mut t, _) = mixed(config());
    let d = good(&mut t, &read_toc(false, 0, 0, 1000));
    assert_eq!(
        d,
        [
            0x00, 0x22, 0x01, 0x03, //
            0x00, 0x14, 0x01, 0x00, 0, 0, 0, 0, //
            0x00, 0x10, 0x02, 0x00, 0, 0, 0, 250, //
            0x00, 0x10, 0x03, 0x00, 0, 0, 0x01, 0x81, //
            0x00, 0x10, 0xAA, 0x00, 0, 0, 0x01, 0xCC,
        ]
    );
    let d = good(&mut t, &read_toc(true, 0, 2, 1000));
    assert_eq!(&d[..4], &[0x00, 0x1A, 0x01, 0x03]);
    assert_eq!(&d[4..12], &[0x00, 0x10, 0x02, 0x00, 0, 0, 5, 25]);
    assert_eq!(&d[20..28], &[0x00, 0x10, 0xAA, 0x00, 0, 0, 8, 10]);
    assert_eq!(check(&mut t, &read_toc(false, 0, 4, 1000)), INVALID_FIELD);
}

#[test]
fn cdr_26_session_information() {
    let (mut t, _) = multi(config());
    assert_eq!(
        good(&mut t, &read_toc(false, 1, 0, 100)),
        [0x00, 0x0A, 0x01, 0x01, 0x00, 0x14, 0x01, 0x00, 0, 0, 0, 0]
    );
    let mut t = iso(config(), 8);
    assert_eq!(
        good(&mut t, &read_toc(true, 1, 0, 100)),
        [0x00, 0x0A, 0x01, 0x01, 0x00, 0x14, 0x01, 0x00, 0, 0, 2, 0]
    );
}

fn full_toc_mixed(bcd: bool) -> Vec<u8> {
    let b = |v: u8| if bcd { v / 10 * 16 + v % 10 } else { v };
    let mut d = vec![0x00, 0x44, 0x01, 0x01];
    for (control, point, p) in [
        (0x14, 0xA0, [1, 0, 0]),
        (0x10, 0xA1, [3, 0, 0]),
        (0x10, 0xA2, [0, b(8), b(10)]),
        (0x14, 1, [0, b(2), 0]),
        (0x10, 2, [0, b(5), b(25)]),
        (0x10, 3, [0, b(7), b(10)]),
    ] {
        d.extend([0x01, control, 0x00, point, 0, 0, 0, 0]);
        d.extend(p);
    }
    d
}

#[test]
fn cdr_27_full_toc() {
    let (mut t, _) = mixed(config());
    assert_eq!(
        good(&mut t, &read_toc(false, 2, 0, 1000)),
        full_toc_mixed(false)
    );
    assert_eq!(
        good(&mut t, &read_toc(false, 2, 1, 1000)),
        full_toc_mixed(false)
    );
    assert_eq!(check(&mut t, &read_toc(false, 2, 2, 1000)), INVALID_FIELD);
    // Without a cue sheet: one data track at 00:02:00.
    let mut t = iso(config(), 64);
    let d = good(&mut t, &read_toc(false, 2, 0, 1000));
    assert_eq!(&d[..4], &[0x00, 0x2E, 0x01, 0x01]);
    assert_eq!(
        &d[4 + 22..4 + 33],
        &[1, 0x14, 0, 0xA2, 0, 0, 0, 0, 0, 2, 64]
    );
    assert_eq!(&d[4 + 33..], &[1, 0x14, 0, 1, 0, 0, 0, 0, 0, 2, 0]);
}

#[test]
fn cdr_29_apple_toc_variants() {
    let mut c = config();
    c.quirks = Quirks::Apple;
    let (mut t, _) = mixed(c);
    let mut cdb = read_toc(false, 0, 0, 1000);
    cdb[9] = 0x80;
    assert_eq!(good(&mut t, &cdb), full_toc_mixed(true));
    cdb[9] = 0x40;
    assert_eq!(good(&mut t, &cdb).len(), 12);
    // Without the quirk the control byte selects nothing.
    let (mut t, _) = mixed(config());
    cdb[9] = 0x80;
    assert_eq!(good(&mut t, &cdb).len(), 36);
}

#[test]
fn cdr_29_bcd_track_numbers() {
    let mut cue = String::from("FILE a.bin BINARY\n");
    for i in 1..=12 {
        cue += &format!("TRACK {i:02} AUDIO\nINDEX 01 00:00:{:02}\n", (i - 1) * 2);
    }
    let f = Files::new(&[("a.bin", 30 * 2352)]);
    let mut c = config();
    c.quirks = Quirks::Apple;
    let mut t = cue_cd(c, &f, &cue);
    let mut cdb = read_toc(false, 0, 0, 1000);
    cdb[9] = 0x80;
    let d = good(&mut t, &cdb);
    assert_eq!(
        &d[4 + 11..4 + 11 + 11],
        &[1, 0x10, 0, 0xA1, 0, 0, 0, 0, 0x12, 0, 0]
    );
    // Track 12 starts at LBA 22: 00:02:22.
    let last = &d[d.len() - 11..];
    assert_eq!(last, &[1, 0x10, 0, 0x12, 0, 0, 0, 0, 0x00, 0x02, 0x22]);
}

#[test]
fn cdr_30_read_header() {
    let (mut t, _) = mixed(config());
    assert_eq!(
        good(&mut t, &[0x44, 0, 0, 0, 0, 5, 0, 0, 8, 0]),
        [0x01, 0, 0, 0, 0, 0, 0, 5]
    );
    // An audio track has no header (SCSI-2 14.1.7).
    assert_eq!(
        check(&mut t, &[0x44, 0x02, 0, 0, 0x01, 0x2C, 0, 0, 8, 0]),
        WRONG_TRACK
    );
    assert_eq!(
        check(&mut t, &[0x44, 0, 0, 0, 0x01, 0xCC, 0, 0, 8, 0]),
        OUT_OF_RANGE
    );
    // Truncated to the allocation length.
    assert_eq!(
        good(&mut t, &[0x44, 0, 0, 0, 0, 5, 0, 0, 3, 0]),
        [0x01, 0, 0]
    );
    // A Mode 2 track reports data mode 02 (SCSI-2 Table 250).
    let f = Files::new(&[("vcd.bin", 10 * 2352)]);
    let mut t = cue_cd(
        config(),
        &f,
        "FILE vcd.bin BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n",
    );
    assert_eq!(
        good(&mut t, &[0x44, 0x02, 0, 0, 0, 0, 0, 0, 8, 0]),
        [0x02, 0, 0, 0, 0, 0, 2, 0]
    );
}

#[test]
fn cdr_31_read_disc_information() {
    let (mut t, _) = mixed(config());
    let d = good(&mut t, &[0x51, 0, 0, 0, 0, 0, 0, 0, 34, 0]);
    let mut expected = vec![0u8; 34];
    expected[..7].copy_from_slice(&[0x00, 0x20, 0x0E, 0x01, 0x01, 0x01, 0x03]);
    assert_eq!(d, expected);
    let mut t = iso(config(), 8);
    let d = good(&mut t, &[0x51, 0, 0, 0, 0, 0, 0, 0, 8, 0]);
    assert_eq!(d, [0x00, 0x20, 0x0E, 0x01, 0x01, 0x01, 0x01, 0x00]);
}

fn track_info(kind: u8, value: u32) -> [u8; 10] {
    let v = value.to_be_bytes();
    [0x52, kind, v[0], v[1], v[2], v[3], 0, 0, 28, 0]
}

#[test]
fn cdr_32_read_track_information() {
    let (mut t, _) = mixed(config());
    let d = good(&mut t, &track_info(1, 2));
    assert_eq!(
        d,
        [
            0x00, 0x1A, 0x02, 0x01, 0x00, 0x00, 0x8F, 0x00, //
            0, 0, 0, 250, 0xFF, 0xFF, 0xFF, 0xFF, //
            0, 0, 0, 0, 0, 0, 0, 0, //
            0, 0, 0, 135,
        ]
    );
    // By LBA: the track containing it.
    let d = good(&mut t, &track_info(0, 99));
    assert_eq!((d[2], d[5], &d[24..28]), (1, 0x04, &[0, 0, 0, 250][..]));
    let d = good(&mut t, &track_info(0, 459));
    assert_eq!((d[2], &d[24..28]), (3, &[0, 0, 0, 75][..]));
    // Session 1 is the first track.
    assert_eq!(good(&mut t, &track_info(2, 1))[2], 1);
    assert_eq!(check(&mut t, &track_info(2, 2)), INVALID_FIELD);
    assert_eq!(check(&mut t, &track_info(3, 1)), INVALID_FIELD);
    assert_eq!(check(&mut t, &track_info(1, 4)), INVALID_FIELD);
    assert_eq!(check(&mut t, &track_info(0, 460)), INVALID_FIELD);

    let mut t = iso(config(), 64);
    let d = good(&mut t, &track_info(0, 63));
    assert_eq!((d[2], &d[24..28]), (1, &[0, 0, 0, 64][..]));
    assert_eq!(check(&mut t, &track_info(0, 64)), INVALID_FIELD);
}

fn get_configuration(rt: u8, start: u16) -> [u8; 10] {
    let s = start.to_be_bytes();
    [0x46, rt, s[0], s[1], 0, 0, 0, 0x01, 0x00, 0]
}

/// Feature codes of a GET CONFIGURATION response.
fn features(d: &[u8]) -> Vec<u16> {
    let mut codes = Vec::new();
    let mut i = 8;
    while i < d.len() {
        codes.push(u16::from_be_bytes([d[i], d[i + 1]]));
        i += 4 + usize::from(d[i + 3]);
    }
    codes
}

#[test]
fn cdr_33_get_configuration() {
    let mut t = iso(config(), 8);
    let d = good(&mut t, &get_configuration(0, 0));
    assert_eq!(&d[..8], &[0, 0, 0, 76, 0, 0, 0x00, 0x08]);
    assert_eq!(
        features(&d),
        [
            0x0000, 0x0001, 0x0002, 0x0003, 0x0010, 0x001D, 0x001E, 0x0103
        ]
    );
    assert_eq!(
        &d[8..20],
        &[
            0, 0, 0x03, 0x08, 0x00, 0x08, 0x01, 0x00, 0x00, 0x02, 0x00, 0x00
        ]
    );
    assert_eq!(&d[20..32], &[0, 1, 0x0B, 0x08, 0, 0, 0, 1, 0x03, 0, 0, 0]);
    assert_eq!(&d[32..40], &[0, 2, 0x07, 0x04, 0x02, 0, 0, 0]);
    assert_eq!(&d[40..48], &[0, 3, 0x03, 0x04, 0x29, 0, 0, 0]);
    assert_eq!(
        &d[48..60],
        &[0, 0x10, 0x01, 0x08, 0, 0, 0x08, 0, 0, 1, 0, 0]
    );
    assert_eq!(&d[60..64], &[0, 0x1D, 0x01, 0x00]);
    assert_eq!(&d[64..72], &[0, 0x1E, 0x09, 0x04, 0, 0, 0, 0]);
    assert_eq!(
        &d[72..80],
        &[0x01, 0x03, 0x05, 0x04, 0x03, 0x00, 0x01, 0x00]
    );

    let d = good(&mut t, &get_configuration(2, 0x001E));
    assert_eq!(features(&d), [0x001E]);
    assert_eq!(&d[..4], &[0, 0, 0, 12]);
    assert_eq!(
        features(&good(&mut t, &get_configuration(0, 0x0010))),
        [0x0010, 0x001D, 0x001E, 0x0103]
    );
    assert_eq!(check(&mut t, &get_configuration(3, 0)), INVALID_FIELD);

    // Ejected: no current profile, no medium features in RT 1.
    t.unit_mut().eject();
    let d = good(&mut t, &get_configuration(1, 0));
    assert_eq!(&d[6..8], &[0, 0]);
    assert_eq!(features(&d), [0x0000, 0x0001, 0x0002, 0x0003]);
    assert_eq!(d[14], 0x00);
    let d = good(&mut t, &get_configuration(0, 0));
    assert_eq!(
        &d[48..60],
        &[0, 0x10, 0x00, 0x08, 0, 0, 0x08, 0, 0, 0, 0, 0]
    );

    // Builds without audio leave out CD audio external play.
    let mut c = config();
    c.audio = false;
    let mut t = iso(c, 8);
    let d = good(&mut t, &get_configuration(0, 0));
    assert!(!features(&d).contains(&0x0103));
}

#[test]
fn cdr_35_cdr_36_mechanism_status_and_speed() {
    let mut t = iso(config(), 8);
    assert_eq!(
        good(&mut t, &[0xBD, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0]),
        [0; 8]
    );
    assert_eq!(
        good(&mut t, &[0xBB, 0, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0]),
        Vec::<u8>::new()
    );
}

#[test]
fn cdr_37_read_capacity() {
    let (mut t, _) = mixed(config());
    let d = good(&mut t, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(d, [0, 0, 0x01, 0xCB, 0, 0, 0x08, 0x00]);
    assert_eq!(
        check(&mut t, &[0x25, 0x01, 0, 0, 0, 0, 0, 0, 0, 0]),
        INVALID_FIELD
    );
    assert_eq!(
        check(&mut t, &[0x25, 0, 0, 0, 0, 1, 0, 0, 0, 0]),
        INVALID_FIELD
    );
    assert_eq!(good(&mut t, &[0x25, 0, 0, 0, 0, 1, 0, 0, 1, 0]).len(), 8);
    let d = good(
        &mut t,
        &[0x9E, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32, 0, 0],
    );
    assert_eq!(&d[..12], &[0, 0, 0, 0, 0, 0, 0x01, 0xCB, 0, 0, 0x08, 0x00]);

    // An empty image reports last LBA 0 with a warning.
    let mut t = iso(config(), 0);
    let d = good(&mut t, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(d, [0, 0, 0, 0, 0, 0, 0x08, 0x00]);
    assert!(t.unit_mut().take_events().empty_capacity);
}

#[test]
fn cdr_28_toc_does_not_stop_audio() {
    let (mut t, _) = mixed(config());
    good(&mut t, &[0x45, 0, 0, 0, 0x01, 0x2C, 0, 0, 10, 0]);
    good(&mut t, &read_toc(false, 0, 0, 1000));
    good(&mut t, &[0x51, 0, 0, 0, 0, 0, 0, 0, 34, 0]);
    good(&mut t, &track_info(1, 2));
    assert!(t.unit().is_playing());
}
