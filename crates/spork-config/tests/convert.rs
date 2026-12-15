//! Conversion of bluescsi.ini to spork.toml (docs/requirements/
//! configuration-files.md, SCF-4, SCF-30, SCF-31).

use spork_config::convert::{self, KEYS, Kind, NoteKind, Scope};
use spork_config::toml::Document;
use spork_config::{Board, Ini, Settings};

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

/// The converted text, with the notes of the conversion.
fn converted(ini: &str, comments: bool) -> (String, Vec<(u32, NoteKind)>) {
    let mut out = vec![0u8; 64 * 1024];
    let mut notes = Vec::new();
    let n = convert::convert(&Ini::new(ini.as_bytes()), &mut out, comments, |n| {
        notes.push((n.line, n.kind))
    })
    .expect("fits");
    out.truncate(n);
    (String::from_utf8(out).expect("UTF-8"), notes)
}

/// Settings from the converted text, with the reader's diagnostics.
fn from_converted(ini: &str, board: Board, comments: bool) -> (Settings<'static>, Vec<String>) {
    let (text, _) = converted(ini, comments);
    let buf: &'static mut [u8] = Box::leak(text.into_bytes().into_boxed_slice());
    let mut diags = Vec::new();
    let doc = Document::parse(buf, |e| diags.push(format!("syntax: {e}")));
    let doc: &'static Document<'static> = Box::leak(Box::new(doc));
    let s = Settings::from_toml(doc, board, |d| diags.push(d.to_string()));
    (s, diags)
}

/// Settings with `Dir` slots and `IMG1` to `IMG9` slots compacted:
/// discovery walks them in order and skips empty ones (CFG-060,
/// CFG-095), so their positions carry no meaning beyond the order.
fn compacted(mut s: Settings<'static>) -> Settings<'static> {
    fn compact(slots: &mut [Option<&'static [u8]>]) {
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

/// SCF-31: the same effective settings from the ini text and from its
/// conversion, on both board kinds and with and without comments.
fn assert_same(ini: &'static str) {
    for board in [V2, WIDE] {
        let direct = compacted(Settings::from_ini(&Ini::new(ini.as_bytes()), board, |_| {}));
        for comments in [false, true] {
            let (via, diags) = from_converted(ini, board, comments);
            let via = compacted(via);
            assert!(
                !diags
                    .iter()
                    .any(|d| d.starts_with("syntax") || d.contains("unknown key")),
                "{ini}: {diags:?}\n{}",
                converted(ini, comments).0
            );
            assert_eq!(
                via.system,
                direct.system,
                "{ini}\nconverted:\n{}",
                converted(ini, comments).0
            );
            for (id, (a, b)) in via.devices.iter().zip(&direct.devices).enumerate() {
                assert_eq!(
                    a,
                    b,
                    "ID {id}\n{ini}\nconverted:\n{}",
                    converted(ini, comments).0
                );
            }
        }
    }
}

/// Sample values per conversion kind: valid ones, edge values and values
/// the CFG- rules reject.
fn samples(key: &str, kind: Kind) -> &'static [&'static str] {
    match (key, kind) {
        ("BlockSize", _) => &["1024", "32", "0x200"],
        ("ROMDriveSCSIID" | "InitiatorID", _) => &["3", "12", "x"],
        ("MaxBusWidth" | "InitiatorBusWidth", _) => &["1", "0", "2"],
        ("MaxVolume", _) => &["50", "101"],
        (_, Kind::Bool) => &["Yes", "No", "maybe", "true"],
        (_, Kind::Int) => &["3", "0", "-1", "12abc", "0x1F", "abc"],
        (_, Kind::Str) => &["VALUE x", "with \"quotes\" and \\", "  "],
        (_, Kind::MsAuto255) => &["255", "0", "3", "300"],
        (_, Kind::UsAuto0) => &["0", "250", "-5"],
        (_, Kind::Type) => &["0", "2", "5", "9", "10", "cdrom"],
        (_, Kind::Quirks) => &["0", "1", "2", "4", "8", "16", "32", "64", "128", "3"],
        (_, Kind::SystemPreset) => &[
            "Mac",
            "macplus",
            "MPC3000",
            "MegaSTE",
            "X68000",
            "X68000-SCSI",
            "X68000-SASI",
            "NeXT",
            "PC-9801-55",
            "Generic",
            "AS400",
            "Mac-Plus",
            "bogus",
        ],
        (_, Kind::DevicePreset) => &[
            "ST32430N", "TDC3820", "tz30", "TZK10", "TLZ04", "TZ85", "TZ86", "TZ87", "TZ-30",
        ],
        (_, Kind::Ids) => &["0x0F", "0", "0xFFFFFFFF", "-1"],
        (_, Kind::Eject) => &["0", "1", "2", "3", "4"],
        (_, Kind::VendorExtensions) => &["1", "5", "0", "-1"],
        (_, Kind::Mib) => &["650", "0", "-1"],
        (_, Kind::Kib) => &["2048", "0", "x"],
        (_, Kind::ImageHandling) => &["0", "1", "2", "3"],
        (_, Kind::WifiSecurity) => &["WPA2", "wpa2aes", "WPA3", "WPA3WPA2", "WPA9"],
        (_, Kind::Mac) => &["02:00:a1:b2:c3:04", "02:00:a1"],
        (_, Kind::Dirs) => &["/x"],
        (_, Kind::Images) => &["img.iso"],
    }
}

#[test]
fn scf_30_scf_31_every_cfg_key_converts_with_the_same_meaning() {
    for key in KEYS {
        for &v in samples(key.ini, key.kind) {
            let sections: &[&str] = match key.scope {
                Scope::Device => &["SCSI", "SCSI3", "SCSI12"],
                _ => &["SCSI"],
            };
            for section in sections {
                let ini = format!("[{section}]\n{}={v}\n", key.ini);
                assert_same(Box::leak(ini.into_boxed_str()));
            }
        }
    }
}

#[test]
fn scf_30_key_names_are_kebab_case_without_table_prefixes() {
    let (text, _) = converted(
        "[SCSI]\nSelectionDelay=0\nWiFiSSID=net\nInitiatorMaxRetry=2\nVendor=V\n\
         IMG0=a\nIMG2=c\nDir2=/b\nQuirks=64\nType=2\n[SCSI3]\nIMG1=x\nTapeCapacityMB=90\n",
        false,
    );
    assert_eq!(
        text,
        "\n[system]\nselection-delay = 0\ndirs = [\"/\", \"/b\"]\nquirks = [\"pc-9801-55\"]\n\
         \n[defaults]\nvendor = \"V\"\nimages = [\"a\", \"c\"]\ntype = \"cdrom\"\n\
         \n[wifi]\nssid = \"net\"\n\
         \n[initiator]\nmax-retry = 2\n\
         \n[device.3]\nimages = [\"a\", \"x\", \"c\"]\ntape-capacity = \"90M\"\n"
    );
}

const SAMPLE: &str = "; bluescsi.ini of a Macintosh SE/30\r\n\
    [SCSI]\r\n\
    System=MacPlus\r\n\
    Debug=1\r\n\
    SelectionDelay=255\r\n\
    MaxSyncSpeed=10\r\n\
    EnableParity=No ; old host\r\n\
    Dir=/images\r\n\
    Dir3=/more\r\n\
    Vendor=\"QUAN;TUM\"\r\n\
    DebugLogMask=0x0B\r\n\
    Mystery=1\r\n\
    WiFiSSID=home\r\n\
    WiFiPassword=secret12\r\n\
    InitiatorMSC=yes\r\n\
    [SCSI2]\r\n\
    Type=2\r\n\
    IMG0=cd/a.iso\r\n\
    IMG1=cd/b.iso\r\n\
    Product=\" CD 600\"\r\n\
    Debug=1\r\n\
    [scsi5]\r\n\
    Device=TDC3820\r\n\
    TapeDensity=0x15\r\n\
    TapeEarlyWarningKB=512\r\n\
    MaxSyncSpeed=0\r\n\
    Type=2\r\n\
    Type=5\r\n\
    [SCSI6]\r\n\
    ImgDir=/zip\r\n\
    IMG3=first.zip\r\n\
    EjectButton=2\r\n\
    VendorExtensions=1\r\n\
    [Other]\r\n\
    Key=Value\r\n";

#[test]
fn scf_31_sample_file() {
    assert_same(SAMPLE);
    let (_, notes) = converted(SAMPLE, false);
    assert_eq!(
        notes,
        [
            (12, NoteKind::UnknownKey),
            (21, NoteKind::NotADeviceKey),
            (35, NoteKind::UnknownSection),
        ]
    );
}

#[test]
fn scf_4_comments_carry_the_original_lines() {
    let (text, _) = converted(SAMPLE, true);
    assert!(text.starts_with("# spork.toml converted from bluescsi.ini"));
    assert!(text.contains("# System=MacPlus\nsystem = \"mac-plus\"\n"));
    assert!(text.contains("# Dir=/images\n# Dir3=/more\ndirs = [\"/images\", \"/more\"]\n"));
    assert!(text.contains("# Mystery=1  (unknown key, not converted)\n"));
    assert!(text.contains("# Type=5  (repeated key, the first one is used)\n"));
    assert!(text.contains("# Debug=1  (not a device key, not converted)\n"));
    assert!(text.contains("# Not converted:\n# Key=Value  (unknown section)\n"));
    // The comment above a converted line names its origin.
    let line = text
        .lines()
        .position(|l| l == "tape-density = 21")
        .expect("converted") as u32
        + 1;
    assert_eq!(
        convert::origin(text.as_bytes(), line),
        Some(&b"TapeDensity=0x15"[..])
    );
}

#[test]
fn scf_31_invalid_values_keep_the_defaults() {
    assert_same(
        "[SCSI]\nQuirks=3\nMaxVolume=101\nEnableParity=maybe\nInitiatorID=8\nWiFiSecurity=WPA9\nWiFiMACAddress=xx\n[SCSI1]\nType=42\nBlockSize=7\n",
    );
    let (_, notes) = converted(
        "[SCSI]\nQuirks=3\nEnableParity=maybe\n[SCSI1]\nType=42\n",
        false,
    );
    assert_eq!(
        notes,
        [
            (2, NoteKind::InvalidValue),
            (3, NoteKind::InvalidValue),
            (5, NoteKind::InvalidValue),
        ]
    );
}

#[test]
fn scf_31_device_keys_in_scsi_are_defaults() {
    assert_same(
        "[SCSI]\nVendor=ALL\nDevice=TZ30\nMaxSyncSpeed=5\n[SCSI2]\nVendor=TWO\nDevice=bogus\n",
    );
}

#[test]
fn scf_31_device_images_keep_the_global_slots_they_do_not_set() {
    assert_same("[SCSI]\nIMG1=one.img\nIMG3=three.img\n[SCSI2]\nIMG0=zero.img\nIMG3=own.img\n");
    assert_same("[SCSI]\nIMG0=zero.img\n[SCSI4]\nIMG2=\n");
}

#[test]
fn scf_30_control_characters_in_original_lines_stay_out_of_comments() {
    let ini = "[SCSI]\nBogus\u{1}Key=1\nVendor=A\u{7f}B\r\n[Other\u{0}]\nX=\u{1b}[0m\n";
    let (text, _) = converted(ini, true);
    let mut buf = text.clone().into_bytes();
    let mut errors = Vec::new();
    let _ = Document::parse(&mut buf, |e| errors.push(e));
    assert_eq!(errors, [], "{text}");
    assert!(text.contains("# Bogus?Key=1"), "{text}");
}

#[test]
fn scf_30_overflow_is_reported() {
    let mut out = [0u8; 16];
    assert_eq!(
        convert::convert(
            &Ini::new(b"[SCSI]\nVendor=LONG VENDOR NAME\n"),
            &mut out,
            false,
            |_| {}
        ),
        Err(convert::Overflow)
    );
}

#[test]
fn scf_30_timings_go_to_the_timing_table() {
    let ini = "[settings]\nextends_speed_grade=TurboMax\nboot_with_sync_value=25\n\
               [pll]\nrefdiv=1\nvco_freq_hz=1500000000\n[scsi_20]\ndelay0_cc=3\n\
               total_period_adjust_cc=-2\n[audio]\nclk_for_audio=Yes\n";
    let mut out = vec![0u8; 4096];
    let n = convert::convert_timings(&Ini::new(ini.as_bytes()), &mut out, false).unwrap();
    let text = std::str::from_utf8(&out[..n]).unwrap();
    assert_eq!(
        text,
        "\n[timing]\nextends-speed-grade = \"TurboMax\"\nboot-with-sync-value = 25\n\
         \n[timing.pll]\nrefdiv = 1\nvco-freq-hz = 1500000000\n\
         \n[timing.scsi-20]\ndelay0-cc = 3\ntotal-period-adjust-cc = -2\n\
         \n[timing.audio]\nclk-for-audio = true\n"
    );
    // The reader knows every converted key.
    let buf: &'static mut [u8] = Box::leak(text.as_bytes().to_vec().into_boxed_slice());
    let mut diags = Vec::new();
    let doc = Document::parse(buf, |e| diags.push(format!("{e}")));
    let doc: &'static Document<'static> = Box::leak(Box::new(doc));
    let _ = Settings::from_toml(doc, V2, |d| diags.push(d.to_string()));
    assert_eq!(diags, Vec::<String>::new());
}

#[test]
fn scf_30_the_mapping_table_lists_every_key() {
    let doc = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/manual/src/configuration.md"
    ))
    .expect("docs/manual/src/configuration.md");
    for key in KEYS {
        let grouped = matches!(key.kind, Kind::Dirs | Kind::Images);
        if grouped && !matches!(key.ini, "Dir" | "IMG0") {
            continue;
        }
        let ini = format!("| `{}`", key.ini);
        let toml = format!("| `{}` |", key.toml);
        assert!(
            doc.lines()
                .any(|l| l.starts_with(&ini) && l.contains(&toml)),
            "{} -> {} is missing from docs/manual/src/configuration.md",
            key.ini,
            key.toml
        );
    }
}

#[test]
fn scf_30_toolbox_keys_are_reported_and_not_converted() {
    let (text, notes) = converted(
        "[SCSI]\nEnableToolbox=1\nToolBoxSharedDir=/shared\nDebug=1\n",
        true,
    );
    assert_eq!(
        notes,
        [(2, NoteKind::UnknownKey), (3, NoteKind::UnknownKey)]
    );
    assert!(text.contains("# EnableToolbox=1  (unknown key, not converted)\n"));
    assert!(!text.contains("toolbox"), "{text}");
}
