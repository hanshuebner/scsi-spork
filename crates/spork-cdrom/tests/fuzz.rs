//! Random and mutated cue sheets (CDR-4 to CDR-8) and random commands with
//! random DATA OUT against CD-ROM targets on ISO and cue-sheet discs.
//! Every sheet ends in a layout or an error, every command in a status
//! with consistent sense, never in a panic or a hang. Long runs: see the
//! `spork-fuzz` crate.

mod common;

use common::*;
use embassy_futures::block_on;
use scsi_target::mock::fuzz::Session;
use spork_cdrom::cue::{self, CueParser, MAX_TRACKS};
use spork_cdrom::{CdConfig, CueSheet, Disc, FileType, SingleImage};
use spork_config::settings::Quirks;
use spork_fuzz::{Rng, mutate, run};

const MODES: &[&str] = &[
    "AUDIO",
    "MODE1/2048",
    "MODE1/2352",
    "MODE2/2048",
    "MODE2/2324",
    "MODE2/2336",
    "MODE2/2352",
    "CDI/2336",
    "CDI/2352",
    "CDG",
    "MODE3/2352",
];

const CUE_TOKENS: &[&[u8]] = &[
    b"FILE ",
    b"TRACK ",
    b"INDEX ",
    b"PREGAP ",
    b"POSTGAP ",
    b"REM ",
    b"\"",
    b" BINARY",
    b" WAVE",
    b" MOTOROLA",
    b"00:00:00",
    b"99:59:74",
    b"00:00:75",
    b":",
    b"\r\n",
    b"\n",
    b"01",
    b"99",
    b"00",
    b"4294967295",
    b"./",
    b".\\",
    b"\t",
    b" ",
];

fn time(rng: &mut Rng) -> String {
    match rng.below(6) {
        0 => format!(
            "{}:{:02}:{:02}",
            rng.number() % 100_000,
            rng.below(100),
            rng.below(100)
        ),
        1 => format!("{}", rng.number()),
        _ => format!(
            "{:02}:{:02}:{:02}",
            rng.below(5),
            rng.below(60),
            rng.below(75)
        ),
    }
}

/// A cue sheet with up to `files` data files named `f<n>.bin`.
fn sheet_text(rng: &mut Rng, files: usize) -> String {
    let mut s = String::new();
    let mut track = 1;
    for _ in 0..rng.range(1, 40) {
        match rng.below(10) {
            0 => {
                s += &format!(
                    "FILE \"{}f{}.bin\" {}\n",
                    rng.pick(&["", "./", ".\\"]),
                    rng.below(files as u64 + 1),
                    rng.pick(&["BINARY", "WAVE", "MOTOROLA", "MP3", "X"])
                )
            }
            1 | 2 => {
                let n = if rng.one_in(8) { rng.below(120) } else { track };
                track += 1;
                s += &format!("  TRACK {n:02} {}\n", rng.pick(MODES));
            }
            3 => s += &format!("    PREGAP {}\n", time(rng)),
            4 => s += &format!("    POSTGAP {}\n", time(rng)),
            5 => s += "REM COMMENT x\n",
            _ => s += &format!("    INDEX {:02} {}\n", rng.below(3), time(rng)),
        }
    }
    s
}

/// A plausible sheet: every file has tracks with increasing indexes.
fn good_sheet_text(rng: &mut Rng, files: usize) -> String {
    let mut s = String::new();
    let mut track = 1;
    for f in 0..files {
        s += &format!("FILE \"f{f}.bin\" BINARY\n");
        let mut frame = 0u64;
        for t in 0..rng.range(1, 4) {
            if track > 99 {
                break;
            }
            s += &format!("  TRACK {track:02} {}\n", rng.pick(MODES));
            track += 1;
            if rng.one_in(3) {
                s += &format!("    PREGAP 00:0{}:00\n", rng.below(3));
            }
            if t > 0 && rng.bool() {
                s += &format!("    INDEX 00 {}\n", msf(frame));
                frame += rng.below(200);
            }
            s += &format!("    INDEX 01 {}\n", msf(frame));
            frame += rng.below(400);
            if rng.one_in(4) {
                s += &format!("    POSTGAP 00:01:{:02}\n", rng.below(75));
            }
        }
    }
    s
}

fn msf(frames: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        frames / 75 / 60,
        frames / 75 % 60,
        frames % 75
    )
}

fn file_size(rng: &mut Rng) -> Option<u64> {
    match rng.below(10) {
        0 => None,
        1 => Some(rng.number()),
        2 => Some(0),
        _ => Some(rng.below(600) * *rng.pick(&[2048, 2352, 2336, 1]) + rng.below(4)),
    }
}

fn sizes(rng: &mut Rng, files: usize) -> Vec<Option<u64>> {
    (0..files).map(|_| file_size(rng)).collect()
}

fn lookup(sizes: &[Option<u64>], name: &[u8]) -> Option<u64> {
    let name = std::str::from_utf8(name).ok()?;
    let n: usize = name.strip_prefix('f')?.strip_suffix(".bin")?.parse().ok()?;
    *sizes.get(n)?
}

/// The layout of a parsed sheet is ordered and stays inside its files.
fn check_layout(sheet: &CueSheet, sizes: &[Option<u64>], order: &[usize]) {
    let t = sheet.tracks();
    assert!(!t.is_empty() && t.len() <= MAX_TRACKS);
    for (i, track) in t.iter().enumerate() {
        assert!(
            track.start <= track.stored && track.stored <= track.stored_end,
            "track {i}: {track:?}"
        );
        assert!(track.start <= track.data, "track {i}: {track:?}");
        assert!(
            (track.file as usize) < sheet.files(),
            "track {i}: {track:?}"
        );
        if let Some(next) = t.get(i + 1) {
            assert!(
                track.stored_end <= next.start,
                "tracks {i}, {}: {t:?}",
                i + 1
            );
            assert!(track.start <= next.start, "tracks {i}, {}: {t:?}", i + 1);
        } else {
            assert!(track.stored_end <= sheet.lead_out(), "{t:?}");
        }
        let size = sizes[order[track.file as usize]].unwrap();
        let end = track.offset
            + u64::from(track.stored_end - track.stored) * u64::from(track.sector_size());
        assert!(
            end <= size,
            "track {i} ends at {end} in a file of {size}: {track:?}"
        );
    }
    for lba in [0, sheet.lead_out().saturating_sub(1), sheet.lead_out()] {
        if let Some(i) = sheet.track_index(lba) {
            assert!(t[i].start <= lba && t.get(i + 1).is_none_or(|n| lba < n.start));
            let _ = t[i].file_offset(lba);
        }
    }
}

fn check_sheet(rng: &mut Rng, text: &[u8], sizes: &[Option<u64>]) -> Option<CueSheet> {
    let mut order = Vec::new();
    let whole = cue::parse(text, |name, _| {
        let s = lookup(sizes, name);
        if s.is_some() {
            let n: usize = std::str::from_utf8(name).unwrap()[1..]
                .trim_end_matches(".bin")
                .parse()
                .unwrap();
            order.push(n);
        }
        s
    });
    // The same sheet in chunks.
    let mut p = CueParser::new();
    let mut f = |name: &[u8], _: FileType| lookup(sizes, name);
    let mut rest = text;
    let mut chunked = Ok(());
    while !rest.is_empty() && chunked.is_ok() {
        let n = rng.range(1, rest.len() as u64) as usize;
        chunked = p.feed(&rest[..n], &mut f);
        rest = &rest[n..];
    }
    let chunked = chunked.and_then(|()| p.finish(&mut f));
    assert_eq!(whole, chunked, "parsed whole and in chunks");
    let sheet = whole.ok()?;
    check_layout(&sheet, sizes, &order);
    Some(sheet)
}

#[test]
fn cdr_4_cdr_8_cue_sheets_from_random_statements() {
    run("cue", 20_000, |rng| {
        let files = rng.range(1, 6) as usize;
        let mut text = if rng.bool() {
            good_sheet_text(rng, files)
        } else {
            sheet_text(rng, files)
        }
        .into_bytes();
        if rng.one_in(3) {
            mutate(rng, &mut text, CUE_TOKENS, 8 * 1024);
        }
        let sizes = sizes(rng, files + 1);
        check_sheet(rng, &text, &sizes);
    });
}

#[test]
fn cdr_4_cue_sheets_of_random_bytes() {
    run("cue-bytes", 20_000, |rng| {
        let n = rng.len(2000);
        let text: Vec<u8> = (0..n)
            .map(|_| match rng.below(3) {
                0 => rng.u8(),
                _ => *rng.pick(b"FILETRACKINDEXPREGAP 0123456789:\"\n\r/"),
            })
            .collect();
        let sizes = sizes(rng, 4);
        check_sheet(rng, &text, &sizes);
    });
}

fn random_config(rng: &mut Rng) -> CdConfig {
    let mut c = config();
    c.block_size = *rng.pick(&[2048, 2048, 2048, 512, 2352, 2336, 1024, 256]);
    c.quirks = *rng.pick(&[
        Quirks::None,
        Quirks::Apple,
        Quirks::Omti,
        Quirks::Xebec,
        Quirks::Vms,
        Quirks::X68000,
        Quirks::Ewsd,
        Quirks::Pc9801,
        Quirks::As400,
    ]);
    c.scsi2 = !rng.one_in(4);
    c.eject_overrides_lock = rng.bool();
    c.stopped_unit_serves_media = rng.bool();
    c.original_mode_pages = rng.bool();
    c.reinsert_after_eject = rng.bool();
    c.reinsert_on_inquiry = rng.bool();
    c.start_ejected = rng.one_in(4);
    c.audio = rng.bool();
    c.cda_volume = rng.u8();
    c.vendor_extensions = if rng.bool() { 1 } else { rng.u32() };
    c
}

/// Files for a random sheet: sizes that fit the sheet often enough.
fn random_disc(rng: &mut Rng) -> Option<(Files, CueSheet)> {
    let n = rng.range(1, 4) as usize;
    let lens: Vec<usize> = (0..n)
        .map(|_| rng.below(300) as usize * *rng.pick(&[2048usize, 2352, 2336]))
        .collect();
    let names: Vec<String> = (0..n).map(|i| format!("f{i}.bin")).collect();
    let specs: Vec<(&str, usize)> = names
        .iter()
        .zip(&lens)
        .map(|(n, l)| (n.as_str(), *l))
        .collect();
    let files = Files::new(&specs);
    let text = good_sheet_text(rng, n);
    let mut order = Vec::new();
    let sheet = cue::parse(text.as_bytes(), |name, _| {
        let i = files.files.iter().position(|(f, _)| f.as_bytes() == name)?;
        order.push(i);
        Some(lens[i] as u64)
    })
    .ok()?;
    (order == (0..order.len()).collect::<Vec<_>>()).then_some((files, sheet))
}

fn session_on<F: spork_cdrom::CdFiles>(
    rng: &mut Rng,
    mut t: scsi_target::Target<spork_cdrom::CdRom<F, Delays>>,
    hints: Vec<u64>,
    quirk_sense: bool,
) {
    let mut s = Session::new(t.id(), hints);
    s.quirk_sense = quirk_sense;
    for _ in 0..rng.range(1, 60) {
        match rng.below(40) {
            0 => t.unit_mut().eject(),
            1 => t.unit_mut().load(),
            2 => t.unit_mut().eject_button(rng.bool()),
            3 => t.unit_mut().stop_audio(),
            4 => t.bus_reset(),
            5 => {
                let _ = t.unit_mut().take_events();
            }
            6..=8 => {
                let mut out = [0u8; 2352];
                for _ in 0..rng.range(1, 20) {
                    let _ = block_on(t.unit_mut().next_audio_sector(&mut out));
                }
            }
            _ => {
                s.random_command(&mut t, rng);
            }
        }
        let _ = (t.unit().audio_status(), t.unit().audio_position());
    }
}

fn quirk_sense(c: &CdConfig) -> bool {
    matches!(c.quirks, Quirks::Omti | Quirks::Xebec)
}

#[test]
fn cdr_random_commands_on_iso_images() {
    run("cd-iso", 300, |rng| {
        let c = random_config(rng);
        let sectors = match rng.below(4) {
            0 => rng.below(3) as usize,
            _ => rng.range(1, 400) as usize,
        };
        let disc = (!rng.one_in(10)).then(|| {
            Disc::plain(SingleImage::new(Mem::new(
                0,
                sectors * 2048 + rng.below(3) as usize,
            )))
        });
        let t = target_ua(c, disc, rng.bool());
        let hints = vec![sectors as u64, 2048, 2352, 150, 75];
        session_on(rng, t, hints, quirk_sense(&c));
    });
}

#[test]
fn cdr_random_commands_on_cue_discs() {
    run("cd-cue", 300, |rng| {
        let c = random_config(rng);
        let (files, sheet) = match rng.below(4) {
            0 => {
                let f = mixed_files();
                let s = f.sheet(MIXED_CUE);
                (f, s)
            }
            1 => {
                let f = multi_files();
                let s = f.sheet(MULTI_CUE);
                (f, s)
            }
            _ => match random_disc(rng) {
                Some(d) => d,
                None => return,
            },
        };
        let lead_out = u64::from(sheet.lead_out());
        let mut hints = vec![lead_out, 150, 2352, 2048];
        hints.extend(sheet.tracks().iter().map(|t| u64::from(t.start)));
        let t = target_ua(c, Some(Disc::cue(files, sheet)), rng.bool());
        session_on(rng, t, hints, quirk_sense(&c));
    });
}
