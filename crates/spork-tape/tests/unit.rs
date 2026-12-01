//! INQUIRY, MODE SENSE/SELECT and sense data of a generic tape
//! (docs/requirements/tape-printer-network-toolbox.md sections 1.1–1.3).

mod common;

use common::*;
use spork_tape::Extension;

fn mode_select(t: &mut scsi_target::Target<TestTape>, list: &[u8]) -> Vec<u8> {
    let ini = run_out(t, &[0x15, 0x10, 0, 0, list.len() as u8, 0], list);
    ini.status()
}

fn mode_sense(t: &mut scsi_target::Target<TestTape>, page: u8, pc: u8) -> Vec<u8> {
    good(t, &[0x1A, 0, pc << 6 | page, 0, 255, 0])
}

#[test]
fn tap_1_tap_3_inquiry() {
    let (mut t, _) = raw(&[]);
    let d = good(&mut t, &[0x12, 0, 0, 0, 255, 0]);
    assert_eq!((d[0], d[1], d[2], d[3], d[7]), (0x01, 0x80, 2, 2, 0x18));
    assert_eq!(&d[8..16], b"SPORK   ");
    assert_eq!(&d[16..32], b"TAPE            ");
    assert_eq!(&d[36..], b"Spork Pico v2026.12.01\0");
    assert_eq!(usize::from(d[4]) + 5, d.len());
}

#[test]
fn tap_14_mode_sense_defaults() {
    let (mut t, _) = raw(&[0; 2048]);
    let d = mode_sense(&mut t, 0x10, 0);
    assert_eq!(&d[0..4], &[3 + 8 + 16, 0, 0x00, 8]);
    assert_eq!(&d[4..12], &[0x13, 0, 0, 0, 0, 0, 0x02, 0x00]);
}

#[test]
fn tap_13_tap_14_mode_select_stores_parameters() {
    let (mut t, _) = raw(&[]);
    assert_eq!(
        mode_select(&mut t, &[0, 0, 0x30, 8, 0x10, 0, 0, 0, 0, 0, 0x04, 0x00]),
        [0x00]
    );
    let d = mode_sense(&mut t, 0x10, 0);
    assert_eq!(d[2], 0x30);
    assert_eq!(&d[4..12], &[0x10, 0, 0, 0, 0, 0, 0x04, 0x00]);
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0, 0x04, 0x00, 0x04, 0x00]
    );
    // Block length 0 selects variable mode and keeps the fixed length.
    assert_eq!(
        mode_select(&mut t, &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0]),
        [0x00]
    );
    // Density 0 is "none selected": TapeDensity is reported.
    let d = mode_sense(&mut t, 0x10, 0);
    assert_eq!((d[2], d[4]), (0x00, 0x13));
    assert_eq!(&d[9..12], &[0, 0, 0]);
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0, 0x04, 0x00, 0x04, 0x00]
    );
    // Out of range: nothing changes.
    assert_eq!(
        mode_select(&mut t, &[0, 0, 0x10, 8, 0x42, 0, 0, 0, 0, 0, 0x00, 0x20]),
        [0x02]
    );
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc), (0x05, 0x26));
    let d = mode_sense(&mut t, 0x10, 0);
    assert_eq!((d[2], d[4]), (0x00, 0x13));
    // Shorter than the header.
    assert_eq!(mode_select(&mut t, &[0, 0, 0]), [0x02]);
    assert_eq!(sense(&mut t).asc, 0x1A);
}

#[test]
fn tap_12_bus_reset_resets_live_parameters() {
    let (mut t, _) = raw(&[]);
    mode_select(&mut t, &[0, 0, 0x10, 8, 0x10, 0, 0, 0, 0, 0, 0x04, 0x00]);
    t.bus_reset();
    let d = mode_sense(&mut t, 0x10, 0);
    assert_eq!(d[2], 0x00);
    assert_eq!(&d[4..12], &[0x13, 0, 0, 0, 0, 0, 0x02, 0x00]);
}

#[test]
fn tap_16_tap_17_device_configuration_page() {
    let (mut t, _) = raw(&[0; 4096]);
    let d = mode_sense(&mut t, 0x10, 0);
    assert_eq!(
        &d[12..],
        &[0x10, 0x0E, 0, 0, 0, 0, 0, 0x01, 0, 0x10, 0, 0, 0, 0, 0, 0]
    );
    let d = mode_sense(&mut t, 0x10, 1);
    assert_eq!(&d[12..14], &[0x10, 0x0E]);
    assert!(d[14..].iter().all(|&b| b == 0));
    // All pages: no notch page 0Ch, page 10h present.
    let d = good(&mut t, &[0x1A, 0x08, 0x3F, 0, 255, 0]);
    let mut codes = Vec::new();
    let mut i = 4;
    while i < d.len() {
        codes.push(d[i] & 0x3F);
        i += 2 + usize::from(d[i + 1]);
    }
    assert_eq!(
        codes,
        [0x01, 0x02, 0x03, 0x04, 0x07, 0x08, 0x0A, 0x10, 0x00]
    );
    let ini = run(&mut t, &[0x1A, 0, 0x0C, 0, 255, 0]);
    assert_eq!(ini.status(), [0x02]);
}

#[test]
fn tap_15_record_image_defaults_to_variable() {
    let (mut t, _) = record(&[], Extension::Tap);
    let d = mode_sense(&mut t, 0x10, 0);
    assert_eq!(&d[9..12], &[0, 0, 0]);
}

#[test]
fn tap_18_tgt_81_sense_always_valid() {
    let (mut t, _) = raw(&[]);
    let s = check(&mut t, &[0x5F, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((s.byte0, s.byte2, s.asc, s.info), (0xF0, 0x05, 0x20, 0));
    // Cleared after reporting; still VALID.
    let s = sense(&mut t);
    assert_eq!((s.byte0, s.byte2, s.asc), (0xF0, 0x00, 0x00));
    assert_eq!(sense_bytes(&mut t).len(), 18);
}

#[test]
fn tap_18_tap_20_flags_cleared_by_next_command() {
    let (mut t, _) = raw(&[0; 512]);
    let ini = run(&mut t, &read6(true, false, 2));
    assert_eq!(ini.status(), [0x02]);
    good(&mut t, &[0, 0, 0, 0, 0, 0]);
    let s = sense(&mut t);
    assert_eq!((s.byte2, s.asc, s.ascq, s.info), (0, 0, 0, 0));
}
