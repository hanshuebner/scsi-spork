//! Identification, tray and media changes, media events and mode pages
//! (DSK-2, DSK-73a, DSK-75, DSK-86, CDR-34, CDR-60 to CDR-72, TGT-171,
//! TGT-172).

mod common;

use common::*;
use embassy_futures::block_on;
use scsi_target::mock::{Initiator, check_mode_page_lengths, mode_round_trip, select, select_from};
use scsi_target::{LogicalUnit, Target};
use spork_cdrom::{CdConfig, CdFiles, CdRom, Disc, SingleImage};
use spork_config::settings::Quirks;

const EJECT: [u8; 6] = [0x1B, 0, 0, 0, 0x02, 0];
const LOAD: [u8; 6] = [0x1B, 0, 0, 0, 0x03, 0];
const INQUIRY: [u8; 6] = [0x12, 0, 0, 0, 96, 0];

fn gesn(media: bool) -> [u8; 10] {
    [
        0x4A,
        0x01,
        0,
        0,
        if media { 0x10 } else { 0 },
        0,
        0,
        0,
        8,
        0,
    ]
}

#[test]
fn dsk_2_dsk_10_inquiry() {
    let mut t = iso(config(), 8);
    let d = good(&mut t, &INQUIRY);
    assert_eq!(&d[..2], &[0x05, 0x80]);
    assert_eq!(d[2], 0x02);
    assert_eq!(&d[8..16], b"SPORK   ");
    assert_eq!(&d[36..36 + 26], b"scsi-spork Picov2026.12.01");
    assert_eq!(d[36 + 26], 0);
    assert_eq!(usize::from(d[4]) + 5, d.len());
}

#[test]
fn dsk_75_no_disc_is_not_present() {
    let mut t = target::<SingleImage<Mem>>(config(), None);
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
    assert_eq!(check(&mut t, &read_toc(false, 0, 0, 100)), NOT_PRESENT);
    // GET CONFIGURATION works without a disc.
    let d = good(&mut t, &[0x46, 0, 0, 0, 0, 0, 0, 0x01, 0, 0]);
    assert_eq!(&d[6..8], &[0, 0]);
}

#[test]
fn cdr_60_cdr_63_eject_then_reinsert_after_eject() {
    let mut t = iso(config(), 8);
    good(&mut t, &EJECT);
    assert!(t.unit().is_ejected());
    assert!(t.unit_mut().take_events().ejected);
    // DSK-82: 02/3A00 once, then the tray closes.
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
    good(&mut t, &TUR);
    // Eject when already ejected, load when closed: no effect.
    good(&mut t, &LOAD);
    good(&mut t, &EJECT);
    good(&mut t, &EJECT);
    // START STOP UNIT without LoEj does nothing to the tray.
    good(&mut t, &[0x1B, 0, 0, 0, 0x00, 0]);
    assert!(t.unit().is_ejected());
    good(&mut t, &LOAD);
    assert!(!t.unit().is_ejected());
}

#[test]
fn dsk_86_medium_access_while_ejected() {
    let mut c = config();
    c.reinsert_after_eject = false;
    let mut t = iso(c, 8);
    good(&mut t, &EJECT);
    for cdb in [
        &read10(0, 1)[..],
        &read_toc(false, 0, 0, 100),
        &read_cd(0, 0, 1, 0x10, 0),
        &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        &[0x42, 0, 0x40, 1, 0, 0, 0, 0, 16, 0],
        &[0x44, 0, 0, 0, 0, 0, 0, 0, 8, 0],
        &[0x51, 0, 0, 0, 0, 0, 0, 0, 34, 0],
        &[0x52, 1, 0, 0, 0, 1, 0, 0, 28, 0],
        &[0x45, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        &TUR,
    ] {
        assert_eq!(check(&mut t, cdb), NOT_PRESENT, "CDB {cdb:02X?}");
    }
    for cdb in [
        &INQUIRY[..],
        &[0x1A, 0x08, 0x3F, 0, 255, 0],
        &[0x46, 0, 0, 0, 0, 0, 0, 0x01, 0, 0],
        &gesn(true),
        &[0xBD, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0],
        &[0x1E, 0, 0, 0, 0, 0],
    ] {
        good(&mut t, cdb);
    }
}

#[test]
fn cdr_60_dsk_73a_locked_eject_fails() {
    let mut t = iso(config(), 8);
    good(&mut t, &[0x1E, 0, 0, 0, 0x01, 0]);
    assert_eq!(check(&mut t, &EJECT), (0x05, 0x53, 0x02));
    // Another initiator's ALLOW does not unlock it.
    let ini = select_from(&mut t, 6, cmd(&[0x1E, 0, 0, 0, 0x00, 0]));
    assert_eq!(ini.status(), [0x00]);
    assert!(t.unit().is_locked());
    // A short eject-button press leaves the disc in; a long one ejects
    // it and releases the lock.
    t.unit_mut().eject_button(false);
    assert!(!t.unit().is_ejected());
    assert!(t.unit_mut().take_events().eject_prevented);
    t.unit_mut().eject_button(true);
    assert!(t.unit().is_ejected());
    assert!(!t.unit().is_locked());
    good(&mut t, &[0x1E, 0, 0, 0, 0x01, 0]);
    // Bus reset clears the lock.
    t.bus_reset();
    assert!(!t.unit().is_locked());
}

#[test]
fn cdr_62_closing_posts_unit_attention() {
    let mut t = target_ua(
        config(),
        Some(Disc::plain(SingleImage::new(Mem::new(0, 8 * 2048)))),
        true,
    );
    good(&mut t, &EJECT);
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
    assert_eq!(check(&mut t, &TUR), (0x06, 0x28, 0x00));
    good(&mut t, &TUR);
}

#[test]
fn cdr_63_dsk_83_inquiry_closes_the_tray() {
    let mut c = config();
    c.reinsert_after_eject = false;
    let mut t = iso(c, 8);
    good(&mut t, &EJECT);
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
    good(&mut t, &INQUIRY);
    good(&mut t, &TUR);
    c.reinsert_on_inquiry = false;
    let mut t = iso(c, 8);
    good(&mut t, &EJECT);
    good(&mut t, &INQUIRY);
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
}

#[test]
fn cdr_34_event_status_notification() {
    let mut t = iso(config(), 8);
    assert_eq!(
        check(&mut t, &[0x4A, 0, 0, 0, 0x10, 0, 0, 0, 8, 0]),
        INVALID_FIELD
    );
    assert_eq!(good(&mut t, &gesn(false)), [0x00, 0x02, 0x80, 0x10]);
    assert_eq!(
        good(&mut t, &gesn(true)),
        [0, 6, 0x04, 0x10, 0x00, 0x02, 0, 0]
    );
    good(&mut t, &EJECT);
    // Removal, tray open; the tray then closes with a new-media event.
    assert_eq!(
        good(&mut t, &gesn(true)),
        [0, 6, 0x04, 0x10, 0x03, 0x01, 0, 0]
    );
    assert_eq!(
        good(&mut t, &gesn(true)),
        [0, 6, 0x04, 0x10, 0x02, 0x02, 0, 0]
    );
    assert_eq!(good(&mut t, &gesn(true))[4], 0x00);
    // Truncated to the allocation length.
    let mut cdb = gesn(true);
    cdb[8] = 2;
    assert_eq!(good(&mut t, &cdb).len(), 2);
}

/// A second disc for image switching.
fn other_disc() -> Disc<SingleImage<Mem>> {
    Disc::plain(SingleImage::new(Mem::new(5, 16 * 2048)))
}

#[test]
fn cdr_64_host_selected_image_reports_a_change_once() {
    let mut c = config();
    c.reinsert_after_eject = false;
    let mut t = iso(c, 8);
    let old = block_on(t.unit_mut().switch_disc(other_disc()));
    assert!(old.is_some());
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
    good(&mut t, &TUR);
    let cap = good(&mut t, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&cap[..4], &[0, 0, 0, 15]);
    assert_eq!(good(&mut t, &gesn(true))[4], 0x02);
}

#[test]
fn cdr_61_eject_then_next_image() {
    let mut t = iso(config(), 8);
    good(&mut t, &EJECT);
    assert!(t.unit_mut().take_events().ejected);
    block_on(t.unit_mut().replace_disc(Some(other_disc())));
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
    good(&mut t, &TUR);
    assert_eq!(t.unit().capacity(), 16);
}

#[test]
fn cdr_65_start_ejected_holds_the_tray_open() {
    let mut c = config();
    c.start_ejected = true;
    let mut t = iso(c, 8);
    for _ in 0..2 {
        assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
        good(&mut t, &INQUIRY);
        good(&mut t, &gesn(true));
        t.bus_reset();
        select(&mut t, cmd(&[0x03, 0, 0, 0, 18, 0]));
    }
    assert!(t.unit().is_ejected());
    good(&mut t, &LOAD);
    good(&mut t, &TUR);

    // An eject request clears the state too and keeps the tray open until
    // the next 02/3A00.
    let mut t = iso(c, 8);
    good(&mut t, &EJECT);
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
    good(&mut t, &TUR);

    // So does an image selection.
    let mut t = iso(c, 8);
    block_on(t.unit_mut().switch_disc(other_disc()));
    assert_eq!(check(&mut t, &TUR), NOT_PRESENT);
    good(&mut t, &TUR);

    // And an eject button, which closes the tray.
    let mut t = iso(c, 8);
    t.unit_mut().eject_button(false);
    good(&mut t, &TUR);
}

#[test]
fn cdr_66_reset_closes_the_tray_and_reports() {
    let mut c = config();
    c.reinsert_after_eject = false;
    c.reinsert_on_inquiry = false;
    let mut t = iso(c, 8);
    good(&mut t, &EJECT);
    t.unit_mut().take_events();
    t.bus_reset();
    assert!(!t.unit().is_ejected());
    assert!(t.unit_mut().take_events().reset);
    // BUS DEVICE RESET does the same; ABORT leaves the tray open.
    for (msg, ejected) in [(0x0C, false), (0x06, true)] {
        good(&mut t, &EJECT);
        let ini = select(
            &mut t,
            Initiator::default().send(scsi_target::Phase::MessageOut, &[0x80, msg]),
        );
        assert!(ini.released);
        assert_eq!(t.unit().is_ejected(), ejected, "message {msg:02X}");
    }
}

fn mode_sense6(pc: u8, page: u8) -> [u8; 6] {
    [0x1A, 0x08, pc << 6 | page, 0, 255, 0]
}

fn page_of<L: LogicalUnit>(t: &mut Target<L>, pc: u8, page: u8) -> Vec<u8> {
    good(t, &mode_sense6(pc, page))[4..].to_vec()
}

#[test]
fn cdr_68_mode_header_and_pages() {
    let mut t = iso(config(), 64);
    let d = good(&mut t, &[0x1A, 0, 0x3F, 0, 255, 0]);
    // Data only (SCSI-2 Table 264).
    assert_eq!(&d[1..4], &[0x01, 0x00, 0x08]);
    assert_eq!(&d[4..12], &[0x01, 0, 0, 0, 0, 0, 0x08, 0x00]);
    let codes: Vec<u8> = scsi_target::mock::mode_pages(false, &d)
        .iter()
        .map(|p| p[0] & 0x3F)
        .collect();
    assert_eq!(
        codes,
        [0x01, 0x02, 0x07, 0x08, 0x0A, 0x0D, 0x0E, 0x2A, 0x00]
    );
    assert_eq!(check(&mut t, &mode_sense6(0, 0x03)), INVALID_FIELD);
    // Data and audio combined.
    let (mut t, _) = mixed(config());
    assert_eq!(good(&mut t, &mode_sense6(0, 0x0D))[1], 0x03);
    // Audio only.
    let f = Files::new(&[("cd.bin", 100 * 2352)]);
    let mut t = cue_cd(
        config(),
        &f,
        "FILE \"cd.bin\" BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n",
    );
    assert_eq!(good(&mut t, &mode_sense6(0, 0x0D))[1], 0x02);

    let mut c = config();
    c.quirks = Quirks::Apple;
    let mut t = iso(c, 64);
    let d = good(&mut t, &[0x1A, 0, 0x01, 0, 255, 0]);
    assert_eq!(&d[1..5], &[0x00, 0x00, 0x08, 0x00]);
    assert_eq!(page_of(&mut t, 0, 0x30)[..2], [0x30, 0x16]);
}

#[test]
fn cdr_69_cdr_70_cd_pages() {
    let mut t = iso(config(), 8);
    assert_eq!(
        page_of(&mut t, 0, 0x0D),
        [0x0D, 0x06, 0x00, 0x0D, 0x00, 0x3C, 0x00, 0x4B]
    );
    assert_eq!(page_of(&mut t, 1, 0x0D), [0x0D, 0x06, 0, 0, 0, 0, 0, 0]);
    let current = [
        0x0E, 0x0E, 0x04, 0, 0, 0, 0, 0, 0x01, 0x3F, 0x02, 0x3F, 0, 0, 0, 0,
    ];
    assert_eq!(page_of(&mut t, 0, 0x0E), current);
    assert_eq!(
        page_of(&mut t, 1, 0x0E),
        [
            0x0E, 0x0E, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0
        ]
    );
    assert_eq!(page_of(&mut t, 2, 0x0E), current);
    // No saved pages (TGT-135).
    assert_eq!(check(&mut t, &[0x1A, 0x08, 0xCE, 0, 0xFF, 0]).1, 0x39);

    let mut c = config();
    c.audio = false;
    let mut t = iso(c, 8);
    assert_eq!(check(&mut t, &mode_sense6(0, 0x0E)), INVALID_FIELD);
}

fn mode_select_0e(page: &[u8]) -> Initiator {
    let mut list = vec![0, 0, 0, 0];
    list.extend(page);
    cmd(&[0x15, 0x10, 0, 0, list.len() as u8, 0]).data(&list)
}

#[test]
fn cdr_71_mode_select_audio_control() {
    let mut t = iso(config(), 8);
    let page = [
        0x0E, 0x0E, 0x04, 0, 0, 0, 0, 0, 0x02, 0x80, 0x01, 0x10, 0, 0, 0, 0,
    ];
    assert_eq!(select(&mut t, mode_select_0e(&page)).status(), [0x00]);
    let ports = t.unit().audio_ports();
    assert_eq!((ports.0[0].channel, ports.0[0].volume), (0x02, 0x80));
    assert_eq!((ports.0[1].channel, ports.0[1].volume), (0x01, 0x10));
    // The ports swap the disc channels.
    assert_eq!(ports.mix(100, [255, -255]), [-128, 16]);
    assert_eq!(page_of(&mut t, 0, 0x0E)[8..12], [0x02, 0x80, 0x01, 0x10]);
    // Default values stay.
    assert_eq!(page_of(&mut t, 2, 0x0E)[8..12], [0x01, 0x3F, 0x02, 0x3F]);

    let short = [0x0E, 0x0A, 0x04, 0, 0, 0, 0, 0, 0x01, 0x20, 0x02, 0x20];
    assert_eq!(select(&mut t, mode_select_0e(&short)).status(), [0x02]);
    assert_eq!(sense_of(&mut t).1, 0x26);

    let mut c = config();
    c.audio = false;
    let mut t = iso(c, 8);
    assert_eq!(select(&mut t, mode_select_0e(&page)).status(), [0x02]);
    assert_eq!(sense_of(&mut t).1, 0x26);
}

#[test]
fn cdr_72_capabilities_page() {
    let mut t = iso(config(), 8);
    let p = page_of(&mut t, 0, 0x2A);
    assert_eq!(
        p,
        [
            0x2A, 0x0E, 0x00, 0x00, 0x01, 0x03, 0x29, 0x03, 0x05, 0x62, 0x01, 0x00, 0x00, 0x40,
            0x05, 0x62,
        ]
    );
    good(&mut t, &[0x1E, 0, 0, 0, 0x01, 0]);
    assert_eq!(page_of(&mut t, 0, 0x2A)[6], 0x2B);
    assert!(page_of(&mut t, 1, 0x2A)[2..].iter().all(|&b| b == 0));

    let mut c = config();
    c.audio = false;
    let mut t = iso(c, 8);
    let p = page_of(&mut t, 0, 0x2A);
    assert_eq!((p[4], p[7], &p[10..12]), (0x00, 0x00, &[0, 0][..]));
}

fn configs() -> Vec<CdConfig> {
    let mut all = Vec::new();
    for bits in 0..4 {
        let mut c = config();
        c.audio = bits & 1 != 0;
        c.quirks = if bits & 2 != 0 {
            Quirks::Apple
        } else {
            Quirks::None
        };
        all.push(c);
    }
    all
}

fn hosts() -> [fn() -> Initiator; 2] {
    [scsi2, Initiator::default]
}

#[test]
fn tgt_171_cd_mode_pages_are_framed_exactly() {
    for c in configs() {
        for host in hosts() {
            let (mut t, _) = mixed(c);
            assert!(check_mode_page_lengths(&mut t, host) > 0);
        }
    }
}

fn round_trips<F: CdFiles>(t: &mut Target<CdRom<F, Delays>>, host: fn() -> Initiator) {
    for ten in [false, true] {
        for dbd in [false, true] {
            for page in [0x3F, 0x01, 0x0D, 0x0E, 0x2A, 0x00] {
                if !t.unit().config().audio && page == 0x0E {
                    continue;
                }
                let before = select(t, host().command(&mode_sense6(0, 0x3F))).data_in();
                assert_eq!(
                    mode_round_trip(t, host, ten, dbd, page),
                    (0, 0, 0),
                    "page {page:02X}h ten {ten} dbd {dbd}"
                );
                let after = select(t, host().command(&mode_sense6(0, 0x3F))).data_in();
                assert_eq!(before, after);
            }
        }
    }
}

#[test]
fn tgt_172_cd_mode_pages_round_trip() {
    for c in configs() {
        for host in hosts() {
            let (mut t, _) = mixed(c);
            round_trips(&mut t, host);
        }
    }
}

#[test]
fn qrk_503_dsk_92_cd_pages_01_and_07_lengths() {
    let mut t = iso(config(), 8);
    assert_eq!(page_of(&mut t, 0, 0x01), [0x01, 0x06, 0x26, 0, 0, 0, 0, 0]);
    assert_eq!(page_of(&mut t, 0, 0x07), [0x07, 0x06, 0, 0x01, 0, 0, 0, 0]);
    let mut c = config();
    c.original_mode_pages = true;
    let mut t = iso(c, 8);
    assert_eq!(page_of(&mut t, 0, 0x01)[..2], [0x01, 0x0A]);
    assert_eq!(page_of(&mut t, 0, 0x07)[..2], [0x07, 0x0A]);
}

#[test]
fn qrk_502_cdr_60_start_stop_without_loej() {
    for quirk in [false, true] {
        let mut c = config();
        c.stopped_unit_serves_media = quirk;
        let mut t = iso(c, 8);
        good(&mut t, &[0x1B, 0, 0, 0, 0x00, 0]);
        if quirk {
            good(&mut t, &TUR);
            assert_eq!(good(&mut t, &read10(0, 1)).len(), 2048);
        } else {
            assert_eq!(check(&mut t, &TUR), (0x02, 0x04, 0x02));
            assert_eq!(check(&mut t, &read10(0, 1)), (0x02, 0x04, 0x02));
            good(&mut t, &[0x1B, 0, 0, 0, 0x01, 0]);
            good(&mut t, &TUR);
        }
    }
}

#[test]
fn qrk_501_dsk_84_short_press_on_a_locked_cd() {
    for quirk in [false, true] {
        let mut c = config();
        c.eject_overrides_lock = quirk;
        let mut t = iso(c, 8);
        good(&mut t, &[0x1E, 0, 0, 0, 0x01, 0]);
        t.unit_mut().eject_button(false);
        assert_eq!(t.unit().is_ejected(), quirk);
        assert_eq!(t.unit_mut().take_events().eject_prevented, !quirk);
    }
}

#[test]
fn cdr_40_dsk_53a_format_unit_and_rel_adr() {
    let mut t = iso(config(), 8);
    assert_eq!(check(&mut t, &[0x04, 0, 0, 0, 0, 0]), (0x05, 0x20, 0x00));
    let mut c = read10(0, 1);
    c[1] = 0x01;
    assert_eq!(check(&mut t, &c), INVALID_FIELD);
}
