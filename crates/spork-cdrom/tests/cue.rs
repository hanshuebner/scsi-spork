//! Cue sheet parsing and disc layout (CDR-4 to CDR-8).

use spork_cdrom::cue::{self, CueParser, MAX_TRACKS, names_image};
use spork_cdrom::{CueErrorKind, FileType, Track, TrackMode};

fn sizes<'a>(files: &'a [(&'a str, u64)]) -> impl FnMut(&[u8], FileType) -> Option<u64> + 'a {
    move |name, _| {
        files
            .iter()
            .find(|(n, _)| n.as_bytes() == name)
            .map(|&(_, s)| s)
    }
}

fn layout(t: &Track) -> (u8, u32, u32, u32, u32, u64) {
    (t.number, t.start, t.stored, t.data, t.stored_end, t.offset)
}

#[test]
fn cdr_4_cdr_8_single_bin_with_stored_and_unstored_pregaps() {
    let files = [("game.bin", 450 * 2352)];
    let s = cue::parse(
        b"FILE \"game.bin\" BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n\
          TRACK 02 AUDIO\r\n INDEX 00 00:01:25\r\n INDEX 01 00:03:25\r\n\
          TRACK 03 AUDIO\r\n PREGAP 00:00:10\r\n INDEX 01 00:05:00\r\n",
        sizes(&files),
    )
    .unwrap();
    let t = s.tracks();
    assert_eq!(t.len(), 3);
    assert_eq!(layout(&t[0]), (1, 0, 0, 0, 100, 0));
    assert_eq!(layout(&t[1]), (2, 100, 100, 250, 375, 100 * 2352));
    assert_eq!(layout(&t[2]), (3, 375, 385, 385, 460, 375 * 2352));
    assert_eq!(t[0].mode, TrackMode::Mode1_2352);
    assert_eq!(t[2].mode, TrackMode::Audio);
    // CDR-8: last data start + (file size − its offset) / sector size.
    assert_eq!(s.lead_out(), 460);
    assert_eq!(s.files(), 1);
    assert!(!s.has_unsupported());
    assert_eq!(s.track_index(99), Some(0));
    assert_eq!(s.track_index(384), Some(2));
    assert_eq!(s.track_index(460), None);
    // Unstored pregap of track 3, stored data after it.
    assert_eq!(t[2].file_offset(380), None);
    assert_eq!(t[2].file_offset(386), Some(376 * 2352));
    assert_eq!(t[1].file_offset(100), Some(100 * 2352));
}

#[test]
fn cdr_4_multiple_files_start_after_the_previous_file() {
    let files = [
        ("data.iso", 40 * 2048),
        ("track02.bin", 30 * 2352),
        ("track03.bin", 25 * 2352),
    ];
    let mut names = Vec::new();
    let s = cue::parse(
        b"FILE \"data.iso\" BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n\
          FILE \"track02.bin\" BINARY\nTRACK 02 AUDIO\nPREGAP 00:00:10\nINDEX 01 00:00:00\n\
          FILE \"./track03.bin\" BINARY\nTRACK 03 AUDIO\nINDEX 00 00:00:00\nINDEX 01 00:00:05\n",
        |name, ty| {
            names.push((String::from_utf8(name.to_vec()).unwrap(), ty));
            sizes(&files)(name, ty)
        },
    )
    .unwrap();
    assert_eq!(
        names.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["data.iso", "track02.bin", "track03.bin"]
    );
    let t = s.tracks();
    assert_eq!(layout(&t[0]), (1, 0, 0, 0, 40, 0));
    assert_eq!(layout(&t[1]), (2, 40, 50, 50, 80, 0));
    assert_eq!(layout(&t[2]), (3, 80, 80, 85, 105, 0));
    assert_eq!([t[0].file, t[1].file, t[2].file], [0, 1, 2]);
    assert_eq!(s.lead_out(), 105);
    assert_eq!(s.files(), 3);
}

#[test]
fn cdr_4_pregaps_of_one_file_accumulate() {
    // Two audio tracks behind unstored pregaps in one file: every later
    // LBA moves by all earlier pregaps.
    let files = [("a.bin", 300 * 2352)];
    let s = cue::parse(
        b"FILE a.bin BINARY\nTRACK 1 AUDIO\nINDEX 1 00:00:00\n\
          TRACK 2 AUDIO\nPREGAP 00:02:00\nINDEX 1 00:01:00\n\
          TRACK 3 AUDIO\nPREGAP 00:00:30\nINDEX 1 00:02:00\n",
        sizes(&files),
    )
    .unwrap();
    let t = s.tracks();
    assert_eq!(layout(&t[1]), (2, 75, 225, 225, 300, 75 * 2352));
    assert_eq!(layout(&t[2]), (3, 300, 330, 330, 480, 150 * 2352));
    assert_eq!(s.lead_out(), 480);
}

#[test]
fn cdr_4_postgap_shifts_later_tracks() {
    let files = [("a.bin", 200 * 2352)];
    let s = cue::parse(
        b"FILE a.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nPOSTGAP 00:00:20\n\
          TRACK 02 AUDIO\nINDEX 01 00:01:25\n",
        sizes(&files),
    )
    .unwrap();
    let t = s.tracks();
    assert_eq!(layout(&t[0]), (1, 0, 0, 0, 100, 0));
    assert_eq!(layout(&t[1]), (2, 120, 120, 120, 220, 100 * 2352));
    assert_eq!(t[0].file_offset(110), None);
    assert_eq!(s.track_index(119), Some(0));
}

#[test]
fn cdr_4_keywords_case_insensitive_and_unknown_modes() {
    let files = [("x.bin", 100 * 2048)];
    let s = cue::parse(
        b"catalog 0000000000000\ntitle \"x\"\nfile x.bin motorola\n track 01 mode3/9999\n flags dcp\n index 01 00:00:00\n index 02 00:00:10",
        sizes(&files),
    )
    .unwrap();
    assert_eq!(s.tracks()[0].mode, TrackMode::Mode1_2048);
    assert_eq!(s.lead_out(), 100);
    // CDR-5: unknown mode and non-BINARY file type are logged, not refused.
    assert!(s.has_unsupported());
}

#[test]
fn cdr_5_rejections() {
    let files = [("a.bin", 10 * 2352)];
    let kind = |text: &[u8]| cue::parse(text, sizes(&files)).unwrap_err().kind;
    assert_eq!(kind(b"REM nothing\n"), CueErrorKind::NoTrack);
    assert_eq!(
        kind(b"FILE b.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n"),
        CueErrorKind::MissingFile
    );
    assert_eq!(
        kind(b"FILE a.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:11\n"),
        CueErrorKind::OffsetBeyondFile
    );
    assert_eq!(kind(b"TRACK 01 AUDIO\n"), CueErrorKind::Misplaced);
    assert_eq!(
        kind(b"FILE a.bin BINARY\nTRACK 01 AUDIO\n"),
        CueErrorKind::NoIndex01
    );
    assert_eq!(
        kind(b"FILE a.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:00:00\nTRACK 03 AUDIO\nINDEX 00 00:00:02\nINDEX 01 00:00:01\n"),
        CueErrorKind::Order
    );
    let e = cue::parse(
        b"FILE a.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 0:61:00\n",
        sizes(&files),
    )
    .unwrap_err();
    assert_eq!((e.kind, e.line), (CueErrorKind::Syntax, 3));
}

#[test]
fn cdr_7_ninety_nine_tracks_in_small_chunks() {
    let mut text = String::from("FILE \"long.bin\" BINARY\n");
    for i in 1..=99 {
        text += &format!(
            "  TRACK {i:02} AUDIO\n    TITLE \"Track {i} with a long title\"\n    INDEX 01 00:{:02}:{:02}\n",
            i / 75,
            i % 75
        );
    }
    let files = [("long.bin", 200 * 2352)];
    let mut sizes = sizes(&files);
    let mut p = CueParser::new();
    for chunk in text.as_bytes().chunks(7) {
        p.feed(chunk, &mut sizes).unwrap();
    }
    let s = p.finish(&mut sizes).unwrap();
    assert_eq!(s.tracks().len(), MAX_TRACKS);
    assert_eq!(s.tracks()[98].number, 99);
    assert_eq!(s.tracks()[98].data, 99);
    assert_eq!(s.lead_out(), 200);
}

#[test]
fn cdr_7_more_than_99_tracks_are_rejected() {
    let mut text = String::from("FILE a.bin BINARY\n");
    for i in 0..100 {
        text += &format!(
            "TRACK {:02} AUDIO\nINDEX 01 00:{:02}:{:02}\n",
            i % 99 + 1,
            i / 75,
            i % 75
        );
    }
    let files = [("a.bin", 200 * 2352)];
    let e = cue::parse(text.as_bytes(), sizes(&files)).unwrap_err();
    assert_eq!(e.kind, CueErrorKind::TooManyTracks);
}

#[test]
fn cdr_7_long_lines() {
    let files = [("a.bin", 10 * 2352)];
    // A long comment is skipped; a FILE line too long to keep is refused.
    let mut text = format!("REM {}\n", "x".repeat(1000));
    text += "FILE a.bin BINARY\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n";
    assert!(cue::parse(text.as_bytes(), sizes(&files)).is_ok());
    let text = format!("FILE \"{}.bin\" BINARY\n", "y".repeat(400));
    let e = cue::parse(text.as_bytes(), sizes(&files)).unwrap_err();
    assert_eq!(e.kind, CueErrorKind::LineTooLong);
}

#[test]
fn cdr_6_first_file_names_the_image() {
    assert!(names_image(b"castles.bin", b"CD3_castles.bin"));
    assert!(names_image(b"C:\\rips\\CASTLES.BIN", b"cd3-castles.bin"));
    assert!(!names_image(b"castles.bin", b"CD3castles.bin"));
}

#[test]
fn cdr_8_stored_end_beyond_32_bits_is_too_large() {
    // 95 tracks of pregap fill the LBA range; track 96 ends 290 frames
    // before 2^32 and track 97 starts 750 frames into the file.
    let mut sheet = String::from("FILE \"big.bin\" BINARY\n");
    for n in 1..=95 {
        sheet += &format!("TRACK {n:02} MODE1/2048\nPREGAP 9999:59:74\nINDEX 01 00:00:00\n");
    }
    sheet += "TRACK 96 MODE1/2048\nPREGAP 4437:08:00\nINDEX 01 00:00:00\n";
    sheet += "TRACK 97 MODE1/2048\nINDEX 01 00:10:00\n";
    let files = [("big.bin", 1_000_000 * 2048)];
    let e = cue::parse(sheet.as_bytes(), sizes(&files)).unwrap_err();
    assert_eq!(e.kind, CueErrorKind::TooLarge);
}
