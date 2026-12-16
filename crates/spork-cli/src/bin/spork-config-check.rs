//! `spork-config-check`: reads a card configuration as the firmware does
//! and prints the messages it would log and the settings in effect.
//!
//! ```text
//! spork-config-check toml|ini < FILE
//! ```
//!
//! A `bluescsi.ini` is also shown as the `spork.toml` the firmware converts
//! it to. Exit code 0: no problem; 1: problems were reported; 2: usage.

use std::fmt::Write as _;
use std::io::Read as _;
use std::process::ExitCode;

use spork_config::quirks::QuirkSet;
use spork_config::toml::{Bytes, Document};
use spork_config::{Board, Diagnostic, Ini, Settings, convert};

/// The BlueSCSI v2 Desktop board.
const BOARD: Board = Board {
    ids: 8,
    max_width: 0,
    cd_audio_default: false,
};

/// The single quirks of `set` by name.
fn quirks(set: QuirkSet) -> String {
    let names: Vec<_> = QuirkSet::names()
        .filter(|n| {
            QuirkSet::named(n.as_bytes()).is_some_and(|q| q.0.count_ones() == 1 && set.0 & q.0 != 0)
        })
        .collect();
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

/// The settings that decide how a host sees the board.
fn summary(s: &Settings<'_>) -> String {
    let mut o = String::new();
    let y = &s.system;
    let _ = writeln!(o, "card-mode = {}", y.card_mode.toml_name());
    if let Some(p) = y.preset {
        let _ = writeln!(o, "system = {}", p.toml_name());
    }
    let _ = writeln!(o, "enable-parity = {}", y.enable_parity);
    let _ = writeln!(o, "map-luns-to-ids = {}", y.map_luns_to_ids);
    let _ = writeln!(o, "enable-scsi2 = {}", y.enable_scsi2);
    let _ = writeln!(o, "enable-unit-attention = {}", y.enable_unit_attention);
    let _ = match y.selection_delay {
        255 => writeln!(o, "selection-delay = auto"),
        ms => writeln!(o, "selection-delay = {ms} ms"),
    };
    let _ = writeln!(o, "max-sync-speed = {}", y.max_sync_speed);
    let _ = writeln!(o, "debug = {}", y.debug);
    let _ = writeln!(o, "quirks = {}", quirks(y.quirk_set));
    let default = Settings::defaults(BOARD).devices[0];
    for (id, d) in s.devices.iter().enumerate().take(usize::from(BOARD.ids)) {
        let images: Vec<_> = d.images.iter().flatten().map(|i| Bytes(i)).collect();
        let own_quirks = d.quirks != y.quirk_set;
        if images.is_empty()
            && d.img_dir.is_none()
            && d.device_type == default.device_type
            && d.block_size == default.block_size
            && d.preset.is_none()
            && d.enabled
            && !own_quirks
        {
            continue;
        }
        let _ = write!(o, "ID {id}:");
        if !d.enabled {
            let _ = write!(o, " disabled,");
        }
        let _ = match d.device_type {
            Some(t) => write!(o, " type {t:?}"),
            None => write!(o, " type from the image name"),
        };
        if let Some(b) = d.block_size {
            let _ = write!(o, ", block size {b}");
        }
        for i in images {
            let _ = write!(o, ", image {i}");
        }
        if let Some(dir) = d.img_dir {
            let _ = write!(o, ", image directory {}", Bytes(dir));
        }
        if own_quirks {
            let _ = write!(o, ", quirks {}", quirks(d.quirks));
        }
        o.push('\n');
    }
    o
}

/// The report on `text`, and whether it has no problem.
fn check(format: &str, text: &[u8]) -> Result<(String, bool), String> {
    let mut out = String::new();
    let mut good = true;
    let mut toml;
    if format == "ini" {
        toml = vec![0; text.len() * 8 + 4096];
        let n = convert::convert(&Ini::new(text), &mut toml, false, |n| {
            good = false;
            let _ = writeln!(out, "PROBLEM {n}");
        })
        .map_err(|_| "the file is too large".to_string())?;
        toml.truncate(n);
        let _ = writeln!(out, "As spork.toml:\n{}", String::from_utf8_lossy(&toml));
    } else {
        toml = text.to_vec();
    }
    let mut lines = Vec::new();
    let doc = Document::parse(&mut toml, |e| {
        lines.push((true, Diagnostic::Syntax(e).to_string()))
    });
    let settings = Settings::from_toml(&doc, BOARD, |d| {
        let line = if format == "ini" {
            d.without_line().to_string()
        } else {
            d.to_string()
        };
        lines.push((d.is_problem(), line));
    });
    for (problem, line) in lines {
        good &= !problem;
        let _ = writeln!(out, "{} {line}", if problem { "PROBLEM" } else { "NOTE" });
    }
    if good {
        out.push_str("No problems found.\n");
    }
    let _ = write!(out, "\nSettings in effect:\n{}", summary(&settings));
    Ok((out, good))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [format] = args.as_slice() else {
        eprintln!("usage: spork-config-check toml|ini < FILE");
        return ExitCode::from(2);
    };
    if format != "toml" && format != "ini" {
        eprintln!("unknown format {format}: toml or ini");
        return ExitCode::from(2);
    }
    let mut text = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut text) {
        eprintln!("{e}");
        return ExitCode::from(2);
    }
    match check(format, &text) {
        Ok((report, good)) => {
            println!("spork-config-check {}\n{report}", env!("CARGO_PKG_VERSION"));
            ExitCode::from(u8::from(!good))
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scf_10_a_misspelled_key_is_a_problem() {
        let (report, good) = check("toml", b"[system]\nenable-partiy = false\n").unwrap();
        assert!(!good);
        assert!(report.contains("did you mean enable-parity"), "{report}");
        assert!(report.contains("enable-parity = true"), "{report}");
    }

    #[test]
    fn scf_30_an_ini_is_shown_converted_with_its_settings() {
        let ini = b"[SCSI]\nEnableParity = 0\nMapLunsToIDs = 1\n[SCSI0]\nBlockSize = 256\n";
        let (report, good) = check("ini", ini).unwrap();
        assert!(good, "{report}");
        for line in [
            "enable-parity = false",
            "map-luns-to-ids = true",
            "block size 256",
        ] {
            assert!(report.contains(line), "{line}: {report}");
        }
    }
}
