//! INQUIRY, MODE SENSE/SELECT and sense data of a generic tape
//! (docs/requirements/tape-printer-network.md sections 1.1–1.3).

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
    // Linked; no Sync on the asynchronous test target (TGT-97).
    assert_eq!((d[0], d[1], d[2], d[3], d[7]), (0x01, 0x80, 2, 2, 0x08));
    assert_eq!(&d[8..16], b"SPORK   ");
    assert_eq!(&d[16..32], b"TAPE            ");
    // TGT-97: the identification padded to byte 55.
    assert_eq!(&d[36..], b"spork Pico 261204\0\0\0");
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
    // The limits cover what MODE SELECT accepts (TAP-56).
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0, 0x20, 0x00, 0x00, 0x40]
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
    // The limits cover what MODE SELECT accepts (TAP-56).
    assert_eq!(
        good(&mut t, &READ_BLOCK_LIMITS),
        [0, 0, 0x20, 0x00, 0x00, 0x40]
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
    let p = &d[12..];
    assert_eq!(
        p,
        &[
            0x10, 0x0E, 0, 0, 0, 0, 0, 0x01, 0x40, 0, 0x18, 0, 0, 0, 0, 0
        ]
    );
    // SCSI-2 table 200: write delay time 1, BIS set, REW clear, gap size
    // 0, EOD defined 0 with EEG and SEW set, no compression.
    assert_eq!(u16::from_be_bytes([p[6], p[7]]), 1);
    assert_eq!((p[8], p[9], p[10]), (0x40, 0, 0x18));
    assert_eq!(p.len(), usize::from(p[1]) + 2);
    // Changeable: REW only (TAP-96).
    let d = mode_sense(&mut t, 0x10, 1);
    assert_eq!(&d[12..14], &[0x10, 0x0E]);
    assert_eq!(d[20], 0x01);
    assert!(d[14..].iter().enumerate().all(|(i, &b)| b == 0 || i == 6));
    // All pages: page 10h, and none of the pages SCSI-2 table 199
    // reserves for tapes (03h to 08h, 0Ch).
    let d = good(&mut t, &[0x1A, 0x08, 0x3F, 0, 255, 0]);
    let mut codes = Vec::new();
    let mut i = 4;
    while i < d.len() {
        codes.push(d[i] & 0x3F);
        i += 2 + usize::from(d[i + 1]);
    }
    assert_eq!(codes, [0x01, 0x02, 0x0A, 0x10, 0x00]);
    for page in [0x03, 0x04, 0x07, 0x08, 0x0C] {
        let ini = run(&mut t, &[0x1A, 0, page, 0, 255, 0]);
        assert_eq!(ini.status(), [0x02], "page {page:02X}h");
    }
}

#[test]
fn tap_15_record_image_defaults_to_variable() {
    let (mut t, _) = record(&[], Extension::Tap);
    let d = mode_sense(&mut t, 0x10, 0);
    assert_eq!(&d[9..12], &[0, 0, 0]);
}

#[test]
fn tap_18_tgt_81_valid_only_with_information() {
    let (mut t, _) = raw(&[0; 512]);
    // ILLEGAL REQUEST carries no information: VALID clear.
    let s = check(&mut t, &[0x5F, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((s.byte0, s.byte2, s.asc, s.info), (0x70, 0x05, 0x20, 0));
    // Cleared after reporting.
    let s = sense(&mut t);
    assert_eq!((s.byte0, s.byte2, s.asc), (0x70, 0x00, 0x00));
    assert_eq!(sense_bytes(&mut t).len(), 18);
    // Reading past the data reports the residue: VALID set.
    let ini = run(&mut t, &read6(true, false, 2));
    assert_eq!(ini.status(), [0x02]);
    let s = sense(&mut t);
    assert_eq!((s.byte0, s.info), (0xF0, 1));
}

#[test]
fn tap_18_no_error_four_byte_sense_is_70() {
    let (mut t, _) = raw(&[]);
    let d = good(&mut t, &[0x03, 0, 0, 0, 4, 0]);
    assert_eq!(d, [0x70, 0, 0, 0]);
}

#[test]
fn tgt_143_tap_13_pf0_trailing_vendor_byte_after_descriptor_accepted() {
    let (mut t, _) = raw(&[0; 2048]);
    // Fixed 1024-byte blocks first.
    assert_eq!(
        mode_select(&mut t, &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00]),
        [0x00]
    );
    // PF = 0: buffered mode 1, density 0, block length 0, one vendor byte.
    let list = [0, 0, 0x10, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0x01];
    let ini = run_out(&mut t, &[0x15, 0x00, 0, 0, list.len() as u8, 0], &list);
    assert_eq!(ini.status(), [0x00]);
    let d = mode_sense(&mut t, 0x10, 0);
    assert_eq!(d[2], 0x10);
    assert_eq!(&d[9..12], &[0, 0, 0]);
    // PF = 1: the same byte is an incomplete page header.
    let ini = run_out(&mut t, &[0x15, 0x10, 0, 0, list.len() as u8, 0], &list);
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense(&mut t).asc, 0x1A);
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

/// Raw, folder and record tapes, and folder and record tapes with the Apple
/// quirk.
fn tapes() -> Vec<scsi_target::Target<TestTape>> {
    let mut v = vec![
        raw(&[0; 4096]).0,
        folder(&[("1.img", &[0; 1024]), ("2.img", &[])]).0,
        record(&[], Extension::Tap).0,
        record(&[], Extension::Tpc).0,
    ];
    let mut c = config();
    c.quirks = spork_config::settings::Quirks::Apple;
    v.push(target_with(c, Folder::single(&[0; 512]), Extension::Other));
    v.push(target_with(c, Folder::single(&[]), Extension::Tap));
    v
}

#[test]
fn tgt_171_tgt_172_tap_16_tape_mode_pages() {
    for mut t in tapes() {
        check_mode_pages(&mut t);
        // Again in the other block mode.
        let variable = mode_sense(&mut t, 0x10, 0)[9..12] == [0, 0, 0];
        let list: &[u8] = if variable {
            &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x02, 0x00]
        } else {
            &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0]
        };
        assert_eq!(mode_select(&mut t, list), [0x00]);
        assert_ne!(mode_sense(&mut t, 0x10, 0)[9..12] == [0, 0, 0], variable);
        check_mode_pages(&mut t);
    }
}

#[test]
fn tap_94_tap_13_tap_14_vms_mount_selects_variable_mode() {
    for mut t in [raw(&[0; 1024]).0, record(&[], Extension::Tap).0] {
        // Fixed 1024-byte blocks first, then the VMS mount.
        assert_eq!(
            mode_select(&mut t, &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00]),
            [0x00]
        );
        assert_eq!(
            mode_select(&mut t, &[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0]),
            [0x00]
        );
        let d = mode_sense(&mut t, 0x10, 0);
        assert_eq!(&d[9..12], &[0, 0, 0]);
        let d = good(&mut t, &[0x5A, 0, 0x10, 0, 0, 0, 0, 0, 255, 0]);
        assert_eq!(&d[13..16], &[0, 0, 0]);
    }
}

#[test]
fn tap_13_tap_14_density_7f_keeps_the_density() {
    let (mut t, _) = raw(&[]);
    assert_eq!(
        mode_select(&mut t, &[0, 0, 0, 8, 0x10, 0, 0, 0, 0, 0, 0x02, 0]),
        [0x00]
    );
    assert_eq!(
        mode_select(&mut t, &[0, 0, 0, 8, 0x7F, 0, 0, 0, 0, 0, 0x02, 0]),
        [0x00]
    );
    assert_eq!(mode_sense(&mut t, 0x00, 0)[4], 0x10);
}
