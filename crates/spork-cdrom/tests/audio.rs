//! CD audio commands and playback state (CDR-38, CDR-39, CDR-41 to
//! CDR-55).

mod common;

use common::*;
use embassy_futures::block_on;
use scsi_target::mock::{Initiator, select, select_from};
use scsi_target::{BusDelays, LogicalUnit, Target, TargetConfig};
use spork_cdrom::{AudioFrame, AudioStatus, CdFiles, CdRom, Disc, SingleImage};

fn play10(lba: u32, len: u16) -> [u8; 10] {
    let l = lba.to_be_bytes();
    let n = len.to_be_bytes();
    [0x45, 0, l[0], l[1], l[2], l[3], 0, n[0], n[1], 0]
}

fn play12(lba: u32, len: u32) -> [u8; 12] {
    let l = lba.to_be_bytes();
    let n = len.to_be_bytes();
    [
        0xA5, 0, l[0], l[1], l[2], l[3], n[0], n[1], n[2], n[3], 0, 0,
    ]
}

fn play_msf(start: [u8; 3], end: [u8; 3]) -> [u8; 10] {
    [
        0x47, 0, 0, start[0], start[1], start[2], end[0], end[1], end[2], 0,
    ]
}

fn play_track(from: u8, to: u8) -> [u8; 10] {
    [0x48, 0, 0, 0, from, 1, 0, to, 1, 0]
}

const PAUSE: [u8; 10] = [0x4B, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const RESUME: [u8; 10] = [0x4B, 0, 0, 0, 0, 0, 0, 0, 1, 0];
const STOP: [u8; 10] = [0x4E, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn sub_channel(msf: bool, sub_q: bool) -> [u8; 10] {
    [
        0x42,
        if msf { 0x02 } else { 0 },
        if sub_q { 0x40 } else { 0 },
        0x01,
        0,
        0,
        0,
        0,
        16,
        0,
    ]
}

/// Pulls sectors from the audio output side until playback ends; returns
/// the LBAs played and the silent frames.
fn drain<F: CdFiles>(t: &mut Target<CdRom<F, Delays>>, max: usize) -> (Vec<u32>, Vec<Vec<u8>>) {
    let mut lbas = Vec::new();
    let mut sectors = Vec::new();
    let mut out = [0u8; 2352];
    for _ in 0..max {
        match block_on(t.unit_mut().next_audio_sector(&mut out)) {
            AudioFrame::Sector(lba) => {
                lbas.push(lba);
                sectors.push(out.to_vec());
            }
            AudioFrame::Silence => sectors.push(out.to_vec()),
            AudioFrame::Idle => break,
        }
    }
    (lbas, sectors)
}

fn status<L: LogicalUnit>(t: &mut Target<L>) -> u8 {
    good(t, &sub_channel(false, false))[1]
}

#[test]
fn cdr_42_cdr_52_audio_unavailable() {
    let mut c = config();
    c.audio = false;
    let (mut t, _) = mixed(c);
    let none = (0x05, 0x00, 0x00);
    assert_eq!(check(&mut t, &play10(250, 10)), none);
    assert_eq!(check(&mut t, &play12(250, 10)), none);
    assert_eq!(check(&mut t, &play_msf([0, 5, 25], [0, 5, 25])), none);
    assert_eq!(check(&mut t, &play_track(2, 3)), none);
    assert_eq!(check(&mut t, &PAUSE), none);
    good(&mut t, &STOP);
    assert_eq!(good(&mut t, &sub_channel(false, false)), [0, 0x00, 0, 0]);
}

#[test]
fn cdr_43_cdr_45_play_audio_streams_the_track() {
    let (mut t, f) = mixed(config());
    good(&mut t, &play10(250, 3));
    assert!(t.unit_mut().take_events().audio_started);
    assert_eq!(status(&mut t), 0x11);
    let (lbas, sectors) = drain(&mut t, 10);
    assert_eq!(lbas, [250, 251, 252]);
    assert_eq!(sectors[0], f.bytes(0, 250 * 2352, 2352));
    assert_eq!(sectors[2], f.bytes(0, 252 * 2352, 2352));
    // CDR-52: completed is reported once.
    assert_eq!(status(&mut t), 0x13);
    assert_eq!(status(&mut t), 0x15);
}

#[test]
fn cdr_43_play_from_the_current_position_and_msf() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play12(300, 2));
    drain(&mut t, 1);
    // FFFFFFFF: the current position (the sector being played, 300).
    good(&mut t, &play10(0xFFFF_FFFF, 2));
    assert_eq!(drain(&mut t, 10).0, [300, 301]);
    // MSF 00:05:25–00:05:27 are LBAs 250 and 251.
    good(&mut t, &play_msf([0, 5, 25], [0, 5, 27]));
    assert_eq!(drain(&mut t, 10).0, [250, 251]);
    good(&mut t, &play_msf([0xFF, 0xFF, 0xFF], [0, 5, 27]));
    assert_eq!(drain(&mut t, 10).0, [251]);
    assert_eq!(
        check(&mut t, &play_msf([0, 5, 27], [0, 5, 25])),
        INVALID_FIELD
    );
}

#[test]
fn cdr_44_play_checks() {
    let (mut t, _) = mixed(config());
    // Length 0 only sets the position.
    good(&mut t, &play10(310, 0));
    assert_eq!(t.unit().audio_status(), AudioStatus::None);
    assert_eq!(t.unit().audio_position(), 310);
    good(&mut t, &play_msf([0, 2, 0], [0, 2, 0]));
    assert_eq!(t.unit().audio_position(), 0);
    assert_eq!(check(&mut t, &play10(10, 5)), WRONG_TRACK);
    assert_eq!(check(&mut t, &play10(460, 5)), OUT_OF_RANGE);
    let mut iso = iso(config(), 64);
    assert_eq!(check(&mut iso, &play10(10, 5)), WRONG_TRACK);
    // A new play request replaces the running one.
    good(&mut t, &play10(250, 100));
    good(&mut t, &play10(300, 1));
    assert_eq!(drain(&mut t, 10).0, [300]);
}

#[test]
fn cdr_45_unstored_pregaps_play_as_silence_across_files() {
    let (mut t, f) = multi(config());
    // LBAs 48–49 are track 2's unstored pregap; 78–82 cross from
    // track02.bin into the stored pregap of track03.bin.
    good(&mut t, &play10(48, 4));
    let (lbas, sectors) = drain(&mut t, 10);
    assert_eq!(lbas, [48, 49, 50, 51]);
    assert_eq!(sectors[0], vec![0; 2352]);
    assert_eq!(sectors[2], f.bytes(1, 0, 2352));
    good(&mut t, &play10(78, 4));
    let (lbas, sectors) = drain(&mut t, 10);
    assert_eq!(lbas, [78, 79, 80, 81]);
    assert_eq!(sectors[1], f.bytes(1, 29 * 2352, 2352));
    assert_eq!(sectors[2], f.bytes(2, 0, 2352));
}

#[test]
fn cdr_49_playback_ends_when_the_audio_runs_out() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(455, 100));
    assert_eq!(drain(&mut t, 200).0, [455, 456, 457, 458, 459]);
    assert_eq!(status(&mut t), 0x13);
    // Audio followed by a data track stops at the data track.
    let f = Files::new(&[("a.bin", 20 * 2352)]);
    let mut t = cue_cd(
        config(),
        &f,
        "FILE a.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 MODE1/2352\nINDEX 01 00:00:10\n",
    );
    good(&mut t, &play10(8, 10));
    assert_eq!(drain(&mut t, 20).0, [8, 9]);
}

#[test]
fn cdr_49_read_errors_end_playback_with_error_status() {
    let mut f = mixed_files();
    f.files[0].1.fail_at = Some(252 * 2352);
    let mut t = cue_cd(config(), &f, MIXED_CUE);
    good(&mut t, &play10(250, 10));
    assert_eq!(drain(&mut t, 20).0, [250, 251]);
    assert_eq!(status(&mut t), 0x14);
    assert_eq!(status(&mut t), 0x15);
}

#[test]
fn cdr_46_play_track_index() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play_track(2, 2));
    let (lbas, _) = drain(&mut t, 1000);
    assert_eq!(
        (lbas[0], *lbas.last().unwrap(), lbas.len()),
        (250, 374, 125)
    );
    // Through track 3 (end track beyond the last plays to the end).
    good(&mut t, &play_track(3, 99));
    let (lbas, _) = drain(&mut t, 1000);
    assert_eq!((lbas[0], *lbas.last().unwrap()), (385, 459));
    assert_eq!(check(&mut t, &play_track(1, 3)), WRONG_TRACK);
    assert_eq!(check(&mut t, &play_track(5, 6)), INVALID_FIELD);
    assert_eq!(check(&mut t, &play_track(3, 2)), INVALID_FIELD);
    // The same track with the start index behind the end index.
    let mut c = play_track(2, 2);
    c[5] = 2;
    c[8] = 1;
    assert_eq!(check(&mut t, &c), INVALID_FIELD);
    c[8] = 2;
    good(&mut t, &c);
}

#[test]
fn cdr_47_cdr_48_pause_resume_and_stop() {
    let (mut t, _) = mixed(config());
    assert_eq!(check(&mut t, &PAUSE), (0x05, 0x2C, 0x00));
    good(&mut t, &play10(250, 5));
    drain(&mut t, 1);
    good(&mut t, &PAUSE);
    assert_eq!(status(&mut t), 0x12);
    let mut out = [1u8; 2352];
    assert_eq!(
        block_on(t.unit_mut().next_audio_sector(&mut out)),
        AudioFrame::Silence
    );
    assert_eq!(out, [0; 2352]);
    good(&mut t, &RESUME);
    assert_eq!(status(&mut t), 0x11);
    assert_eq!(drain(&mut t, 10).0, [251, 252, 253, 254]);
    good(&mut t, &play10(250, 5));
    good(&mut t, &STOP);
    assert_eq!(status(&mut t), 0x15);
    assert_eq!(drain(&mut t, 10).0, Vec::<u32>::new());
    assert_eq!(check(&mut t, &RESUME), (0x05, 0x2C, 0x00));
}

#[test]
fn cdr_49_commands_that_stop_playback() {
    let stops: [&[u8]; 6] = [
        &[0x1B, 0, 0, 0, 0x01, 0],
        &read_cd(0, 0, 1, 0x10, 0),
        &[0x44, 0, 0, 0, 0, 5, 0, 0, 8, 0],
        &[0x2B, 0, 0, 0, 0, 5, 0, 0, 0, 0],
        &[0x0B, 0, 0, 5, 0, 0],
        &[0x01, 0, 0, 0, 0, 0],
    ];
    for cdb in stops {
        let (mut t, _) = mixed(config());
        good(&mut t, &play10(250, 5));
        good(&mut t, cdb);
        assert!(!t.unit().is_playing(), "CDB {cdb:02X?}");
    }
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(250, 5));
    t.unit_mut().eject();
    assert!(!t.unit().is_playing());
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(250, 5));
    t.bus_reset();
    assert!(!t.unit().is_playing());
    // READ, READ TOC and MODE SENSE keep it playing.
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(250, 5));
    good(&mut t, &read10(0, 1));
    good(&mut t, &[0x1A, 0x08, 0x3F, 0, 255, 0]);
    assert!(t.unit().is_playing());
}

#[test]
fn cdr_51_cdr_53_read_sub_channel_position() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(250, 10));
    drain(&mut t, 2);
    let d = good(&mut t, &sub_channel(false, true));
    assert_eq!(
        d,
        [
            0, 0x11, 0, 0x0C, 0x01, 0x10, 0x02, 0x01, 0, 0, 0, 251, 0, 0, 0, 1
        ]
    );
    let d = good(&mut t, &sub_channel(true, true));
    assert_eq!(&d[8..], &[0, 0, 5, 26, 0, 0, 0, 1]);
    // In the stored pregap: index 00 and a negative relative address.
    good(&mut t, &STOP);
    good(&mut t, &[0x2B, 0, 0, 0, 0, 245, 0, 0, 0, 0]);
    let d = good(&mut t, &sub_channel(false, true));
    assert_eq!(
        &d[4..],
        &[0x01, 0x10, 0x02, 0x00, 0, 0, 0, 245, 0xFF, 0xFF, 0xFF, 0xFB]
    );
    let d = good(&mut t, &sub_channel(true, true));
    assert_eq!(&d[12..], &[0, 0, 0, 5]);
    // Format 04 and above fail.
    let mut cdb = sub_channel(false, true);
    cdb[3] = 4;
    assert_eq!(check(&mut t, &cdb), INVALID_FIELD);
    // Truncated to the allocation length.
    cdb[3] = 1;
    cdb[8] = 6;
    assert_eq!(good(&mut t, &cdb).len(), 6);
}

#[test]
fn cdr_35_mechanism_status_while_playing() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(300, 10));
    drain(&mut t, 1);
    let d = good(&mut t, &[0xBD, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0]);
    assert_eq!(d, [0, 0x20, 0, 0x01, 0x2C, 0, 0, 0]);
}

#[test]
fn cdr_38_seek_sets_the_audio_position() {
    let (mut t, _) = mixed(config());
    good(&mut t, &[0x2B, 0, 0, 0, 0x01, 0x40, 0, 0, 0, 0]);
    assert_eq!(t.unit().audio_position(), 320);
    assert_eq!(
        check(&mut t, &[0x2B, 0, 0, 0, 0x01, 0xCC, 0, 0, 0, 0]),
        OUT_OF_RANGE
    );
    good(&mut t, &play10(0xFFFF_FFFF, 1));
    assert_eq!(drain(&mut t, 5).0, [320]);
}

#[test]
fn cdr_38_dsk_72_seek_delays() {
    let delays = Delays::default();
    let disc = Disc::plain(SingleImage::new(Mem::new(0, 64 * 2048)));
    let mut t = Target::new(
        TargetConfig {
            id: 3,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        CdRom::<_, _>::new(config(), Some(disc), delays.clone()),
    );
    good(&mut t, &[0x2B, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
    let ini = select(&mut t, Initiator::default().command(&[0x0B, 0, 0, 1, 0, 0]));
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(*delays.0.borrow(), [10, 10_000]);
    // Audio-capable builds set the position only with a cue sheet.
    assert_eq!(t.unit().audio_position(), 0);
}

#[test]
fn cdr_54_cdr_55_volume() {
    let mut c = config();
    c.cda_volume = 0x80;
    let (t, _) = mixed(c);
    let ports = t.unit().audio_ports();
    assert_eq!((ports.0[0].channel, ports.0[0].volume), (0x01, 0x80));
    assert_eq!((ports.0[1].channel, ports.0[1].volume), (0x02, 0x80));
    assert_eq!(ports.mix(50, [0x7FFF, 0x7FFF]), [8223, 8223]);
}

#[test]
fn cdr_50_starting_reports_the_event() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play_track(2, 3));
    assert!(t.unit_mut().take_events().audio_started);
    assert!(!t.unit_mut().take_events().audio_started);
    t.unit_mut().stop_audio();
    assert!(!t.unit().is_playing());
}

#[test]
fn cdr_51_read_sub_channel_formats_00_02_03() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(250, 10));
    drain(&mut t, 2);
    let mut cdb = sub_channel(false, true);
    cdb[8] = 0xFF;
    let position = good(&mut t, &cdb);
    // Format 00: the position block, then MCVal and TCVal clear.
    cdb[3] = 0;
    let d = good(&mut t, &cdb);
    assert_eq!(d.len(), 48);
    assert_eq!(&d[..4], &[0, 0x11, 0x00, 0x2C]);
    assert_eq!(d[4], 0x00);
    assert_eq!(&d[5..16], &position[5..16]);
    assert!(d[16..].iter().all(|&b| b == 0));
    // Format 02: media catalogue number, MCVal clear.
    cdb[3] = 2;
    let d = good(&mut t, &cdb);
    assert_eq!(d.len(), 24);
    assert_eq!(&d[2..5], &[0x00, 0x14, 0x02]);
    assert!(d[5..].iter().all(|&b| b == 0));
    // Format 03: ISRC of the track of byte 6, TCVal clear.
    cdb[3] = 3;
    cdb[6] = 1;
    let d = good(&mut t, &cdb);
    assert_eq!(d.len(), 24);
    assert_eq!(&d[2..9], &[0x00, 0x14, 0x03, 0x14, 0x01, 0x00, 0x00]);
    cdb[6] = 2;
    assert_eq!(&good(&mut t, &cdb)[4..7], &[0x03, 0x10, 0x02]);
    cdb[6] = 9;
    assert_eq!(check(&mut t, &cdb), INVALID_FIELD);
    // Without SubQ only the header.
    cdb[2] = 0;
    cdb[3] = 0;
    assert_eq!(good(&mut t, &cdb), [0, 0x11, 0, 0]);
}

#[test]
fn cdr_52_audio_status_only_for_the_initiator_that_played() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(250, 10));
    drain(&mut t, 1);
    let cdb = sub_channel(false, false);
    let ini = select_from(&mut t, 6, cmd(&cdb));
    assert_eq!(ini.data_in()[1], 0x15);
    assert_eq!(good(&mut t, &cdb)[1], 0x11);
    // Completion is reported once, to the requesting initiator.
    drain(&mut t, 100);
    let ini = select_from(&mut t, 6, cmd(&cdb));
    assert_eq!(ini.data_in()[1], 0x15);
    assert_eq!(good(&mut t, &cdb)[1], 0x13);
    assert_eq!(good(&mut t, &cdb)[1], 0x15);
}

#[test]
fn cdr_47_repeated_pause_and_resume_are_good() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(250, 10));
    good(&mut t, &PAUSE);
    good(&mut t, &PAUSE);
    assert_eq!(t.unit().audio_status(), AudioStatus::Paused);
    good(&mut t, &RESUME);
    good(&mut t, &RESUME);
    assert_eq!(t.unit().audio_status(), AudioStatus::Playing);
}

#[test]
fn cdr_66_abort_leaves_audio_playing() {
    let (mut t, _) = mixed(config());
    good(&mut t, &play10(250, 10));
    select(
        &mut t,
        Initiator::default().send(
            scsi_target::Phase::MessageOut,
            &[
                scsi_core::message::identify(0, false),
                scsi_core::message::code::ABORT,
            ],
        ),
    );
    assert_eq!(t.unit().audio_status(), AudioStatus::Playing);
    assert!(!t.unit_mut().take_events().reset);
}
