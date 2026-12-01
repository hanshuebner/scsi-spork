//! Random and mutated input for the configuration readers: the TOML
//! reader and the settings from `spork.toml` (SCF-1, SCF-5, SCF-10,
//! SCF-40), `bluescsi.ini` with its conversion (CFG-003, SCF-30, SCF-31)
//! and the name parsers. Every input must end in values or diagnostics,
//! never in a panic or a hang. Long runs: see the `spork-fuzz` crate.

use spork_config::convert::{self, KEYS, Kind};
use spork_config::toml::{self, Document, Value};
use spork_config::{Board, Ini, Settings, discovery, identity, image_name, ini, scf};
use spork_fuzz::{Rng, mutate, run};

const V2: Board = Board {
    ids: 8,
    max_width: 0,
    cd_audio_default: false,
};

const WIDE: Board = Board {
    ids: 16,
    max_width: 1,
    cd_audio_default: true,
};

/// Tokens of TOML and of `bluescsi.ini`.
const TOKENS: &[&[u8]] = &[
    b"[",
    b"]",
    b"[[",
    b"]]",
    b"=",
    b"\"",
    b"'",
    b"\"\"\"",
    b"'''",
    b"\\",
    b"\\u",
    b"\\U0001F600",
    b"\\x",
    b"\\n",
    b"#",
    b".",
    b",",
    b"{",
    b"}",
    b"\n",
    b"\r\n",
    b"\t",
    b" ",
    b"0x",
    b"0o",
    b"0b",
    b"_",
    b"+",
    b"-",
    b"e",
    b"E",
    b"inf",
    b"nan",
    b"true",
    b"false",
    b"1979-05-27",
    b"07:32:00",
    b"T",
    b"Z",
    b"9223372036854775807",
    b"-9223372036854775808",
    b"9223372036854775808",
    b"\x01\x05\x00",
    b"\x02\x05\x00\x01\x00",
    b"\xEF\xBB\xBF",
    b"\xC3\xA4",
    b"\xFF",
    b"[SCSI]",
    b"[SCSI3]",
    b"[SCSI15]",
    b"[SCSI16]",
    b"[device.3]",
    b"[system]",
    b"[defaults]",
    b"[wifi]",
    b"[timing]",
    b"lun.0.",
    b"device.",
    b";",
];

/// `spork.toml` keys (docs/configuration.md).
const TOML_KEYS: &[&str] = &[
    "block-size",
    "bus-free-delay",
    "bus-width",
    "cda-volume",
    "data-phase-delay",
    "debug-ids",
    "debug-ignore-busy-free",
    "debug",
    "device",
    "dirs",
    "disable-i2c",
    "disable-mac-sanity-check",
    "disable-rom-drive",
    "disable-status-led",
    "eject-blink-period",
    "eject-blink-times",
    "eject-buttons",
    "enable-cd-audio",
    "enable-parity",
    "enable-scsi2",
    "enable-sel-latch",
    "enable-toolbox",
    "enable-unit-attention",
    "enable-usb-mass-storage",
    "ewsd-status-delay",
    "heads-per-cylinder",
    "hostname",
    "id",
    "image-dir",
    "image-handling",
    "images",
    "image",
    "init-post-delay",
    "init-pre-delay",
    "initiator-start-sector",
    "invert-status-led",
    "mac-address",
    "map-luns-to-ids",
    "max-bus-width",
    "max-retry",
    "max-sync-speed",
    "max-volume",
    "mode",
    "msc-disable-prefetch",
    "msc-init-delay",
    "msc-prefetch-sectors",
    "msc-read-only",
    "msc-status-interval",
    "name-from-image",
    "password",
    "phase-change-delay",
    "phy-mode",
    "prefetch",
    "product",
    "quirks",
    "reinsert-after-eject",
    "reinsert-cd-on-inquiry",
    "right-align-strings",
    "rom-drive-scsi-id",
    "sca-model-led-enable",
    "scan",
    "sector-sd-begin",
    "sector-sd-end",
    "sectors-per-track",
    "security",
    "selection-delay",
    "serial",
    "speed-grade",
    "ssid",
    "start-ejected",
    "system",
    "tape-capacity",
    "tape-create-volumes",
    "tape-density",
    "tape-early-warning",
    "toolbox-shared-dir",
    "type-modifier",
    "type",
    "usb-address",
    "usb-mass-storage-present-images",
    "usb-mass-storage-wait-period",
    "use-fat-alloc-size",
    "use-read10",
    "vendor-extensions",
    "vendor",
    "version",
    "vhd",
    "wifi-address",
    "wifi-gateway",
    "wifi-netmask",
    "enabled",
    "initiator-id",
];

/// String values the settings understand, plus near misses.
const WORDS: &[&str] = &[
    "400us",
    "1ms",
    "2s",
    "0us",
    "4294967296us",
    "18446744073709551615ms",
    "auto",
    "650M",
    "1G",
    "17179869184G",
    "2048K",
    "0K",
    "fast-5",
    "fast-10",
    "fast-20",
    "async",
    "fixed",
    "removable",
    "cdrom",
    "floppy",
    "mo",
    "tape",
    "network",
    "zip100",
    "amiga-network",
    "printer",
    "apple",
    "-apple",
    "omti",
    "xebec",
    "vms",
    "x68000",
    "ewsd",
    "as400",
    "pc-9801-55",
    "inquiry-254",
    "sense-22",
    "mac",
    "mac-plus",
    "MacPlus",
    "next",
    "generic",
    "mega-ste",
    "x68000-sasi",
    "tdc3820",
    "tz30",
    "st32430n",
    "wpa2",
    "wpa3",
    "02:00:a1:b2:c3:04",
    "02:00",
    "/images",
    "HD3.img",
    "",
    " ",
    "Turbo",
    "Default",
    "plextor-d8",
    "x",
    "-",
    "0",
    "1",
    "-1",
];

fn ident(rng: &mut Rng) -> String {
    match rng.below(10) {
        0 => format!("\"{}\"", rng.pick(WORDS)),
        1 => format!("{}", rng.below(20)),
        2 => "lun".into(),
        _ => rng.pick(TOML_KEYS).to_string(),
    }
}

fn toml_value(rng: &mut Rng, depth: u32) -> String {
    match rng.below(if depth > 2 { 6 } else { 8 }) {
        0 => format!("{}", rng.number() as i64),
        1 => format!("0x{:X}", rng.number()),
        2 => rng
            .pick(&[
                "true", "false", "1.5", "-inf", "nan", "1e3", "0o17", "0b101",
            ])
            .to_string(),
        3 | 4 => format!("\"{}\"", rng.pick(WORDS)),
        5 => format!("'{}'", rng.pick(WORDS)),
        6 => {
            let n = rng.below(5);
            let items: Vec<String> = (0..n).map(|_| toml_value(rng, depth + 1)).collect();
            format!("[{}]", items.join(", "))
        }
        _ => {
            let n = rng.below(4);
            let items: Vec<String> = (0..n)
                .map(|_| format!("{} = {}", ident(rng), toml_value(rng, depth + 1)))
                .collect();
            format!("{{ {} }}", items.join(", "))
        }
    }
}

/// A `spork.toml` text made of tables and keys the reader knows.
fn toml_text(rng: &mut Rng) -> Vec<u8> {
    let mut s = String::new();
    for _ in 0..rng.below(24) {
        match rng.below(8) {
            0 => {
                let t = match rng.below(8) {
                    0 => "system".into(),
                    1 => "defaults".into(),
                    2 => "wifi".into(),
                    3 => "web".into(),
                    4 => "initiator".into(),
                    5 => format!("timing.{}", rng.pick(&["pll", "scsi", "scsi-20", "audio"])),
                    6 => format!("device.{}.lun.{}", rng.below(17), rng.below(3)),
                    _ => format!("device.{}", rng.below(17)),
                };
                if rng.one_in(8) {
                    s += &format!("[[{t}]]\n");
                } else {
                    s += &format!("[{t}]\n");
                }
            }
            1 => s += &format!("# {}\n", rng.pick(WORDS)),
            _ => {
                let mut key = ident(rng);
                for _ in 0..rng.below(3) {
                    key = format!("{key}.{}", ident(rng));
                }
                s += &format!("{key} = {}\n", toml_value(rng, 0));
            }
        }
    }
    s.into_bytes()
}

fn walk(doc: &Document<'_>) -> usize {
    let mut n = 0;
    for e in doc.entries() {
        n += 1;
        let _ = format!("{} {}", e.path, doc.line(e.pos));
        if let Value::Array(a) = e.value {
            for (v, pos) in a.iter() {
                let _ = (v, doc.line(pos));
            }
        }
        if let Value::Str(s) = e.value {
            let _ = format!("{}", toml::Bytes(s));
        }
        let segs: Vec<&str> = e
            .path
            .segments()
            .iter()
            .map(|s| std::str::from_utf8(s).unwrap_or("x"))
            .collect();
        let _ = doc.get(&segs);
    }
    n
}

fn check_toml(text: &[u8]) {
    let mut buf = text.to_vec();
    let len = buf.len();
    let mut errors = Vec::new();
    let doc = Document::parse(&mut buf, |e| errors.push(e));
    for e in &errors {
        let _ = e.to_string();
        assert!(e.line >= 1 && e.col >= 1, "{e:?}");
    }
    assert_eq!(doc.text().len(), len, "canonical text keeps its length");
    walk(&doc);
    for board in [V2, WIDE] {
        let s = Settings::from_toml(&doc, board, |d| {
            let _ = d.to_string();
        });
        let _ = (s.max_sync_speed(0), s.max_sync_speed(15));
    }
}

#[test]
fn scf_40_toml_reader_on_random_documents() {
    run("toml", 3000, |rng| {
        let mut text = toml_text(rng);
        if rng.bool() {
            mutate(rng, &mut text, TOKENS, 16 * 1024);
        }
        check_toml(&text);
    });
}

#[test]
fn scf_40_toml_reader_on_random_bytes() {
    run("toml-bytes", 3000, |rng| {
        let len = rng.len(600);
        let text: Vec<u8> = (0..len)
            .map(|_| match rng.below(4) {
                0 => rng.u8(),
                _ => *rng.pick(b"[]=\"'\\#.,{}\n \tax0123_-+e"),
            })
            .collect();
        check_toml(&text);
    });
}

fn ini_value(rng: &mut Rng, kind: Kind) -> String {
    match rng.below(4) {
        0 => rng.pick(WORDS).to_string(),
        1 => format!("{}", rng.number() as i64),
        2 => format!("0x{:x}", rng.number()),
        _ => match kind {
            Kind::Bool => rng
                .pick(&["Yes", "No", "1", "0", "true", "maybe"])
                .to_string(),
            Kind::SystemPreset => rng
                .pick(&["Mac", "MacPlus", "X68000-SASI", "AS400"])
                .to_string(),
            Kind::DevicePreset => rng.pick(&["ST32430N", "TDC3820", "TZ30"]).to_string(),
            Kind::WifiSecurity => rng.pick(&["WPA2", "WPA3WPA2", "WPA9"]).to_string(),
            Kind::Mac => "02:00:a1:b2:c3:04".into(),
            Kind::Str => "VALUE \"q\" \\ x".into(),
            _ => format!("{}", rng.below(300)),
        },
    }
}

/// A `bluescsi.ini` text of CFG- keys with random values.
fn ini_text(rng: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..rng.below(24) {
        match rng.below(8) {
            0 => {
                s += &match rng.below(4) {
                    0 => "[SCSI]\n".to_string(),
                    1 => format!("[SCSI{}]\n", rng.below(17)),
                    2 => format!("[{}]\n", rng.pick(WORDS)),
                    _ => "[ scsi2 ]\n".into(),
                }
            }
            1 => s += &format!(";{}\n", rng.pick(WORDS)),
            _ => {
                let k = rng.pick(&KEYS);
                let key = match rng.below(8) {
                    0 => format!("Dir{}", rng.below(11)),
                    1 => format!("IMG{}", rng.below(11)),
                    2 => k.ini.to_ascii_lowercase(),
                    _ => k.ini.to_string(),
                };
                let sep = rng.pick(&["=", " = ", " =", "= "]);
                s += &format!("{key}{sep}{}", ini_value(rng, k.kind));
                s += rng.pick(&["\n", "\r\n", " ; c\n", " # c\n"]);
            }
        }
    }
    s
}

/// Settings with `Dir` and `IMG1` to `IMG9` slots compacted, as SCF-31
/// compares them (tests/convert.rs).
fn compacted(mut s: Settings<'_>) -> Settings<'_> {
    fn compact(slots: &mut [Option<&[u8]>]) {
        let set: Vec<_> = slots.iter().flatten().copied().collect();
        for (i, slot) in slots.iter_mut().enumerate() {
            *slot = set.get(i).copied();
        }
    }
    compact(&mut s.system.dirs);
    for d in &mut s.devices {
        compact(&mut d.images[1..]);
    }
    s
}

fn check_ini(text: &[u8], rng: &mut Rng, same_meaning: bool) {
    let ini = Ini::new(text);
    for e in ini.entries() {
        let _ = (ini::parse_int(e.value), ini::parse_bool(e.value));
    }
    let _ = ini.get_int("SCSI", "SelectionDelay");
    let _ = ini.get_bool("SCSI3", "EnableSCSI2");
    let _ = ini.has_section("SCSI1");
    for board in [V2, WIDE] {
        let direct = compacted(Settings::from_ini(&ini, board, |d| {
            let _ = d.to_string();
        }));
        for comments in [false, true] {
            // A short buffer reports overflow.
            let cap = if rng.one_in(4) {
                rng.len(256)
            } else {
                256 * 1024
            };
            let mut out = vec![0u8; cap];
            let Ok(n) = convert::convert(&ini, &mut out, comments, |n| {
                let _ = n.to_string();
            }) else {
                continue;
            };
            out.truncate(n);
            if comments {
                for line in 1..=out.iter().filter(|&&b| b == b'\n').count() as u32 + 1 {
                    let _ = convert::origin(&out, line);
                }
            }
            let text = out.clone();
            let mut errors = Vec::new();
            let doc = Document::parse(&mut out, |e| errors.push(e));
            assert!(
                errors.is_empty(),
                "SCF-30: conversion is valid TOML: {errors:?}\n--- ini\n{}\n--- toml\n{}",
                String::from_utf8_lossy(ini.text()),
                String::from_utf8_lossy(&text)
            );
            let via = Settings::from_toml(&doc, board, |_| {});
            if same_meaning {
                let (a, b) = (compacted(via), &direct);
                assert_eq!(
                    a.system,
                    b.system,
                    "SCF-31\n--- ini\n{}\n--- toml\n{}",
                    String::from_utf8_lossy(ini.text()),
                    String::from_utf8_lossy(&text)
                );
                for (id, (x, y)) in a.devices.iter().zip(&b.devices).enumerate() {
                    assert_eq!(
                        x,
                        y,
                        "SCF-31 ID {id}\n--- ini\n{}\n--- toml\n{}",
                        String::from_utf8_lossy(ini.text()),
                        String::from_utf8_lossy(&text)
                    );
                }
            }
        }
    }
    let mut out = vec![
        0u8;
        if rng.one_in(4) {
            rng.len(256)
        } else {
            64 * 1024
        }
    ];
    if let Ok(n) = convert::convert_timings(&ini, &mut out, rng.bool()) {
        let mut errors = Vec::new();
        let _ = Document::parse(&mut out[..n], |e| errors.push(e));
    }
}

#[test]
fn scf_30_scf_31_ini_conversion_of_random_files() {
    run("ini", 1500, |rng| {
        let text = ini_text(rng);
        check_ini(text.as_bytes(), rng, true);
    });
}

#[test]
fn scf_30_ini_reader_and_conversion_of_mutated_files() {
    run("ini-mutated", 1500, |rng| {
        let mut text = ini_text(rng).into_bytes();
        mutate(rng, &mut text, TOKENS, 16 * 1024);
        check_ini(&text, rng, false);
    });
}

#[test]
fn cfg_name_parsers_on_random_names() {
    run("names", 5000, |rng| {
        let mut name = rng
            .pick(&[
                &b"HD10_512.hda"[..],
                b"CD3.iso",
                b"TP2.tap",
                b"raw:0x100:0x2000",
                b"RAW:0:FFFFFFFFFFFFFFFF",
                b"/images/sub/HD0.img",
                b"MO5_2048 name.img",
                b"FD1.img",
                b"HDA_4096.hda",
                b"NE4.img",
                b"ZP7.img",
            ])
            .to_vec();
        mutate(
            rng,
            &mut name,
            &[b"_", b".", b":", b"/", b"0x", b"raw:", b"HD"],
            300,
        );
        let wide = rng.bool();
        let _ = image_name::classify(&name, wide);
        let _ = image_name::image_name(&name, wide);
        let _ = image_name::extension(&name);
        let _ = image_name::excluded(&name);
        if let Some((a, b)) = discovery::parse_raw(&name) {
            let _ = (a, b);
        }
        let (dir, file) = discovery::split_path(&name);
        let _ = discovery::join(dir, file);
        let n = rng.len(20);
        let other = rng.bytes(n);
        let ab = discovery::name_cmp(&name, &other);
        assert_eq!(ab.reverse(), discovery::name_cmp(&other, &name));
        let _ = identity::field::<8>(&name, rng.bool());
        let _ = identity::field::<16>(&name, rng.bool());
        let _ = scf::closest(&name, TOML_KEYS.iter().copied());
        let _ = toml::parse_integer(&name);
        let _ = toml::line_col(&name, rng.len(400));
    });
}
