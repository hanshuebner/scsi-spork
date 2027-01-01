//! Settings from spork.toml (docs/requirements/configuration-files.md,
//! SCF-10 to SCF-25).

use spork_config::quirks::{Quirk, QuirkSet};
use spork_config::settings::{CardMode, DevicePreset, Quirks, SystemPreset, WifiSecurity};
use spork_config::toml::Document;
use spork_config::{Board, DeviceType, Diagnostic, Settings};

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

fn settings_on(text: &str, board: Board) -> (Settings<'static>, Vec<String>) {
    let buf: &'static mut [u8] = Box::leak(text.as_bytes().to_vec().into_boxed_slice());
    let mut diags = Vec::new();
    let doc = Document::parse(buf, |e| diags.push(Diagnostic::Syntax(e).to_string()));
    let doc: &'static Document<'static> = Box::leak(Box::new(doc));
    let s = Settings::from_toml(doc, board, |d| diags.push(d.to_string()));
    (s, diags)
}

fn settings(text: &str) -> (Settings<'static>, Vec<String>) {
    settings_on(text, V2)
}

#[test]
fn scf_2_an_empty_file_gives_the_defaults() {
    let (s, d) = settings("");
    assert_eq!(d, Vec::<String>::new());
    assert_eq!(s, Settings::defaults(V2));
    let (s, _) = settings_on("", WIDE);
    assert_eq!(s, Settings::defaults(WIDE));
}

#[test]
fn scf_11_system_keys() {
    let (s, d) = settings(
        "[system]\n\
         selection-delay = 0\n\
         max-sync-speed = \"fast-10\"\n\
         init-pre-delay = \"2s\"\n\
         init-post-delay = 5\n\
         enable-scsi2 = false\n\
         enable-unit-attention = true\n\
         max-volume = 50\n\
         speed-grade = \"Turbo\"\n\
         phase-change-delay = \"1ms\"\n\
         data-phase-delay = \"auto\"\n\
         bus-free-delay = \"3us\"\n\
         dirs = [\"/images\", \"/more\"]\n\
         debug = true\n\
         debug-ids = [0, 3, 9]\n\
         rom-drive-scsi-id = 5\n\
         phy-mode = 1\n",
    );
    assert_eq!(d, Vec::<String>::new());
    let s = s.system;
    assert_eq!(s.selection_delay, 0);
    assert_eq!(s.max_sync_speed, 10);
    assert_eq!(s.init_pre_delay_ms, 2000);
    assert_eq!(s.init_post_delay_ms, 5);
    assert!(!s.enable_scsi2 && s.enable_unit_attention);
    assert_eq!(s.max_volume, 50);
    assert_eq!(s.speed_grade, b"Turbo");
    assert_eq!(s.phase_change_delay_us, 1000);
    assert_eq!(s.data_phase_delay_us, 0);
    assert_eq!(s.bus_free_delay_us, 3);
    assert_eq!(s.dirs[..3], [Some(&b"/images"[..]), Some(b"/more"), None]);
    assert!(s.debug);
    assert_eq!(s.debug_log_mask, 0b1001, "ID 9 is beyond the board");
    assert_eq!(s.rom_drive_scsi_id, Some(5));
}

#[test]
fn scf_12_value_types() {
    let (s, d) = settings(
        "[system]\n\
         selection-delay = \"auto\"\n\
         max-sync-speed = \"ASYNC\"\n\
         [defaults]\n\
         prefetch = \"16K\"\n\
         block-size = \"2K\"\n\
         tape-capacity = \"650M\"\n\
         tape-early-warning = 2097152\n\
         eject-buttons = [1, 2]\n\
         vendor-extensions = [\"plextor-d8\"]\n\
         eject-blink-period = \"1s\"\n\
         [device.2]\n\
         type = \"CDROM\"\n\
         max-sync-speed = 5\n\
         prefetch = 0\n",
    );
    assert_eq!(d, Vec::<String>::new());
    assert_eq!(s.system.selection_delay, 255);
    assert_eq!(s.system.max_sync_speed, 0);
    let dev = &s.devices[1];
    assert_eq!(dev.prefetch_bytes, 16384);
    assert_eq!(dev.block_size, Some(2048));
    assert_eq!(dev.tape_capacity_mb, 650);
    assert_eq!(dev.tape_early_warning_kb, Some(2048));
    assert_eq!(dev.eject_button, 3);
    assert_eq!(dev.vendor_extensions, 1);
    assert_eq!(dev.eject_blink_period_ms, 1000);
    assert_eq!(s.devices[2].device_type, Some(DeviceType::Optical));
    assert_eq!(s.max_sync_speed(2), 5);
    assert_eq!(s.max_sync_speed(1), 0);
    assert_eq!(s.devices[2].prefetch_bytes, 0);
}

#[test]
fn scf_12_wrong_types_and_ranges_are_reported_and_ignored() {
    let (s, d) = settings(
        "[system]\n\
         max-volume = 101\n\
         enable-parity = \"yes\"\n\
         selection-delay = \"1500us\"\n\
         init-pre-delay = \"5 parsecs\"\n\
         max-sync-speed = \"fast-40\"\n\
         [defaults]\n\
         tape-capacity = \"1500K\"\n\
         type = \"harddisk\"\n\
         block-size = 32\n\
         eject-buttons = [3]\n",
    );
    assert_eq!(
        d,
        [
            "line 2: invalid value for max-volume, ignored",
            "line 3: invalid value for enable-parity, ignored",
            "line 4: invalid value for selection-delay, ignored",
            "line 5: invalid value for init-pre-delay, ignored",
            "line 6: unknown name fast-40 for max-sync-speed, did you mean fast-10?",
            "line 8: invalid value for tape-capacity, ignored",
            "line 9: unknown name harddisk for type",
            "line 10: invalid value for block-size, ignored",
            "line 11: invalid value for eject-buttons, ignored",
        ]
    );
    let def = Settings::defaults(V2);
    assert_eq!(s.system, def.system);
    assert_eq!(s.devices, def.devices);
}

#[test]
fn scf_13_images_image_dir_and_scan() {
    let (s, d) = settings(
        "[system]\n\
         scan = false\n\
         [device.1]\n\
         image = \"HD1.img\"\n\
         [device.2]\n\
         images = [\"a.iso\", \"b.iso\"]\n\
         image-dir = \"/cds\"\n\
         [device.3.lun.0]\n\
         image = \"tape.tap\"\n\
         type = \"tape\"\n",
    );
    assert_eq!(d, Vec::<String>::new());
    assert_eq!(s.system.dirs, [None; 10]);
    assert_eq!(s.devices[1].images[..2], [Some(&b"HD1.img"[..]), None]);
    assert_eq!(
        s.devices[2].images[..3],
        [Some(&b"a.iso"[..]), Some(b"b.iso"), None]
    );
    assert_eq!(s.devices[2].img_dir, Some(&b"/cds"[..]));
    assert_eq!(s.devices[3].images[0], Some(&b"tape.tap"[..]));
    assert_eq!(s.devices[3].device_type, Some(DeviceType::Tape));
}

#[test]
fn scf_14_precedence_of_presets_defaults_and_devices() {
    let (s, d) = settings(
        "[system]\n\
         system = \"pc-9801-55\"\n\
         [defaults]\n\
         sectors-per-track = 30\n\
         vendor = \"GLOBAL\"\n\
         device = \"tz87\"\n\
         [device.4]\n\
         device = \"TDC3820\"\n\
         tape-density = 0x15\n\
         vendor = \"MINE\"\n",
    );
    assert_eq!(d, ["Using system preset \"pc-9801-55\""]);
    assert_eq!(s.system.preset, Some(SystemPreset::Pc9801_55));
    assert_eq!(s.system.quirks, Quirks::Pc9801);
    assert!(!s.system.enable_scsi2);
    let d0 = &s.devices[0];
    assert_eq!(d0.sectors_per_track, Some(30));
    assert_eq!(d0.heads_per_cylinder, Some(8));
    assert_eq!(d0.preset, Some(DevicePreset::Tz87));
    assert_eq!(d0.vendor.resolve(DeviceType::Tape), Some(&b"DEC"[..]));
    let d4 = &s.devices[4];
    assert_eq!(d4.preset, Some(DevicePreset::Tdc3820));
    assert_eq!(d4.tape_density, 0x15);
    assert_eq!(d4.vendor.resolve(DeviceType::Tape), Some(&b"MINE"[..]));
    assert_eq!(d4.vendor.global, Some(&b"GLOBAL"[..]));
}

#[test]
fn scf_14_mac_plus_forces_debug_off() {
    let (s, d) = settings("[system]\nsystem = \"MacPlus\"\ndebug = true\n");
    assert_eq!(
        d,
        [
            "Using system preset \"MacPlus\"",
            "Debug can not be enabled on the MacPlus preset."
        ]
    );
    assert!(!s.system.debug && s.system.enable_sel_latch);
}

#[test]
fn scf_10_unknown_names_are_reported_with_the_closest_known_name() {
    let (s, d) = settings(
        "[sytem]\n\
         a = 1\n\
         b = 2\n\
         [system]\n\
         selction-delay = 0\n\
         debug = true\n\
         debug = false\n\
         system = \"macplsu\"\n\
         [device.3]\n\
         vendr = \"X\"\n\
         bogus-thing = 1\n\
         [device.9]\n\
         type = \"cdrom\"\n\
         [device.2.lun.1]\n\
         image = \"x\"\n\
         [wifi]\n\
         sid = \"net\"\n\
         [timing]\n\
         clk-hz = 150000000\n\
         [timing.pll]\n\
         refdiv = 1\n\
         [timing.plll]\n\
         x = 1\n\
         [[images]]\n\
         x = 1\n\
         toplevel = 1\n",
    );
    assert_eq!(
        d,
        [
            "Unknown System preset name macplsu, using default settings",
            "line 2: unknown table sytem, did you mean system?",
            "line 5: unknown key selction-delay in [system], did you mean selection-delay?",
            "line 7: debug given again, the first value is used",
            "line 17: unknown key sid in [wifi], did you mean ssid?",
            "line 23: unknown key plll in [timing], did you mean pll?",
            "line 25: unknown table images",
            "line 10: unknown key vendr in [device], did you mean vendor?",
            "line 11: unknown key bogus-thing in [device]",
            "line 13: this board has no SCSI ID 9",
        ]
    );
    assert!(s.system.debug, "the first value is used");
}

#[test]
fn scf_10_syntax_errors_leave_the_rest_of_the_file() {
    let (s, d) = settings("[system]\ndebug = tru\nenable-parity = false\n");
    assert_eq!(
        d,
        [
            "line 2, column 9: not a value; write text in quotes (\"...\"), or true, false or a number; the statement is skipped"
        ]
    );
    assert!(!s.system.debug && !s.system.enable_parity);
}

#[test]
fn scf_11_wifi_initiator_and_web() {
    let (s, d) = settings(
        "[wifi]\n\
         ssid = \"home\"\n\
         password = \"secret12\"\n\
         security = \"WPA3WPA2\"\n\
         mac-address = \"02:00:a1:b2:c3:04\"\n\
         [initiator]\n\
         mode = true\n\
         id = 6\n\
         density = 0x13\n\
         use-read10 = \"auto\"\n\
         image-handling = \"overwrite\"\n\
         bus-width = 0\n\
         msc-status-interval = \"10s\"\n\
         [web]\n\
         hostname = \"lab-spork\"\n\
         usb-address = \"10.99.0.1\"\n\
         password = \"pw\"\n\
         wifi-address = \"192.168.1.20\"\n\
         wifi-netmask = \"255.255.255.0\"\n\
         wifi-gateway = \"192.168.1.1\"\n",
    );
    assert_eq!(d, Vec::<String>::new());
    let s = s.system;
    assert_eq!(s.wifi_ssid, b"home");
    assert_eq!(s.wifi_password, b"secret12");
    assert_eq!(s.wifi_security, WifiSecurity::Wpa3Wpa2);
    assert_eq!(s.wifi_mac, Some([2, 0, 0xA1, 0xB2, 0xC3, 4]));
    assert!(s.initiator.mode);
    assert_eq!(s.initiator.id, 6);
    // INI-090.
    assert_eq!(s.initiator.density, 0x13);
    assert_eq!(s.initiator.use_read10, None);
    assert_eq!(s.initiator.image_handling, 2);
    assert_eq!(s.initiator.bus_width, Some(0));
    assert_eq!(s.initiator.msc_status_interval_ms, 10_000);
    assert_eq!(s.web.hostname, b"lab-spork");
    assert_eq!(s.web.usb_address, [10, 99, 0, 1]);
    assert_eq!(s.web.password, b"pw");
    assert_eq!(
        s.web.wifi_static,
        Some([[192, 168, 1, 20], [255, 255, 255, 0], [192, 168, 1, 1]])
    );
}

#[test]
fn scf_11_web_addresses_need_all_three() {
    let (s, d) = settings(
        "[web]\nwifi-address = \"192.168.1.20\"\nhostname = \"no_underscore\"\nusb-address = \"10.83.0.256\"\n",
    );
    assert_eq!(
        d,
        [
            "line 3: invalid value for hostname, ignored",
            "line 4: invalid value for usb-address, ignored",
            "[web] wifi-address, wifi-netmask and wifi-gateway are needed together, using DHCP"
        ]
    );
    assert_eq!(s.system.web.wifi_static, None);
    assert_eq!(s.system.web.hostname, b"spork");
}

fn set(names: &[&str]) -> QuirkSet {
    names.iter().fold(QuirkSet::EMPTY, |s, n| {
        s.union(QuirkSet::named(n.as_bytes()).unwrap())
    })
}

#[test]
fn scf_21_scf_22_quirk_arrays_per_scope() {
    let (s, d) = settings(
        "[system]\n\
         quirks = [\"apple\", \"-apple-cd-audio\", \"vms\"]\n\
         card-mode = \"native\"\n\
         [device.1]\n\
         quirks = [\"-apple\"]\n\
         [device.2]\n\
         quirks = [\"x68000-tur\", \"-inquiry-254\"]\n",
    );
    assert_eq!(d, Vec::<String>::new());
    let system = set(&[
        "apple-identity",
        "apple-mode-page",
        "apple-image-check",
        "vms",
        "wdtr-keeps-sync",
    ]);
    assert_eq!(s.system.quirk_set, system);
    assert_eq!(s.system.quirks, Quirks::Apple);
    assert_eq!(s.devices[0].quirks, system);
    assert_eq!(s.devices[1].quirks, set(&["vms", "wdtr-keeps-sync"]));
    assert_eq!(s.devices[1].profile(), Quirks::Vms);
    assert_eq!(
        s.devices[2].quirks,
        set(&[
            "apple-identity",
            "apple-mode-page",
            "apple-image-check",
            "x68000",
            "wdtr-keeps-sync"
        ])
    );
    assert_eq!(s.devices[2].profile(), Quirks::X68000);
    assert!(s.devices[0].quirks.contains(Quirk::Inquiry254));
}

#[test]
fn scf_22_bus_quirks_only_in_system() {
    let (s, d) = settings(
        "[system]\n\
         quirks = [\"ewsd\"]\n\
         [defaults]\n\
         quirks = [\"xebec\"]\n",
    );
    assert_eq!(
        d,
        ["line 4: quirk xebec-selection acts on the bus and is only accepted in [system]"]
    );
    assert!(s.system.quirk_set.contains(Quirk::EwsdStatusDelay));
    let q = s.devices[5].quirks;
    assert!(q.contains(Quirk::XebecStatus) && q.contains(Quirk::XebecSense));
    assert!(!q.contains(Quirk::XebecSelection));
    assert!(
        q.contains(Quirk::EwsdStatusDelay),
        "inherited from [system]"
    );
    assert!(
        !q.contains(Quirk::Sense22),
        "replaced by xebec-sense without a report"
    );
}

#[test]
fn scf_23_exclusive_quirks_in_one_scope() {
    let (s, d) = settings(
        "[system]\nquirks = [\"omti\", \"xebec-status\", \"sense-22\"]\ncard-mode = \"native\"\n",
    );
    assert_eq!(
        d,
        [
            "line 2: quirks omti-status-id and xebec-status exclude each other, using xebec-status",
            "line 2: quirks omti-sense and sense-22 exclude each other, using sense-22",
        ]
    );
    assert_eq!(
        s.system.quirk_set,
        set(&[
            "omti-link",
            "omti-commands",
            "xebec-status",
            "sense-22",
            "wdtr-keeps-sync"
        ])
    );
}

#[test]
fn scf_24_without_quirks_the_preset_decides() {
    let native = "[system]\ncard-mode = \"native\"\n";
    // The quirks on by default (QRK-1b) are there in both modes.
    let (s, _) = settings(native);
    assert_eq!(s.system.quirk_set, set(&["wdtr-keeps-sync"]));
    let (s, _) = settings(&format!("{native}system = \"x68000\"\n"));
    assert_eq!(s.system.quirk_set, set(&["x68000", "wdtr-keeps-sync"]));
    assert_eq!(s.devices[0].quirks, set(&["x68000", "wdtr-keeps-sync"]));
    let (s, _) = settings(&format!("{native}system = \"mac\"\n"));
    assert_eq!(s.system.quirk_set, set(&["apple", "wdtr-keeps-sync"]));
    // Compatible mode: the preset's quirk mode on top of
    // original-defaults; Apple without a preset.
    let (s, _) = settings("");
    assert_eq!(
        s.system.quirk_set,
        set(&["original-defaults", "apple", "wdtr-keeps-sync"])
    );
    let (s, _) = settings("[system]\nsystem = \"generic\"\n");
    assert_eq!(
        s.system.quirk_set,
        set(&["original-defaults", "wdtr-keeps-sync"])
    );
    let (s, _) = settings("[system]\nsystem = \"mac\"\nquirks = []\n");
    assert_eq!(
        s.system.quirk_set,
        set(&["original-defaults", "wdtr-keeps-sync"])
    );
    assert_eq!(s.system.quirks, Quirks::None);
}

#[test]
fn qrk_1_qrk_1a_card_mode_sets_the_starting_quirks() {
    // Native mode: no quirk but the ones on by default (QRK-1b), unit
    // attention reported.
    let (s, d) = settings("[system]\ncard-mode = \"native\"\n");
    assert_eq!(d, Vec::<String>::new());
    assert_eq!(s.system.quirk_set, set(&["wdtr-keeps-sync"]));
    assert!(s.system.enable_unit_attention);
    assert_eq!(s.system.card_mode, CardMode::Native);
    // Compatible mode, by default and by name.
    for text in ["", "[system]\ncard-mode = \"compatible\"\n"] {
        let (s, _) = settings(text);
        assert_eq!(s.system.card_mode, CardMode::Compatible);
        assert_eq!(
            s.system.quirk_set,
            set(&["original-defaults", "apple", "wdtr-keeps-sync"])
        );
        assert!(!s.system.enable_unit_attention);
        assert_eq!(s.devices[3].quirks, s.system.quirk_set);
    }
    // An unknown mode is reported and read as compatible (SCF-51).
    let (s, d) = settings("[system]\ncard-mode = \"nativ\"\n");
    assert_eq!(s.system.card_mode, CardMode::Compatible);
    assert_eq!(d.len(), 1);
    // Native mode takes the whole set by name.
    let (s, _) = settings("[system]\ncard-mode = \"native\"\nquirks = [\"original-defaults\"]\n");
    assert_eq!(
        s.system.quirk_set,
        set(&["original-defaults", "wdtr-keeps-sync"])
    );
}

#[test]
fn qrk_1b_qrk_204_wdtr_keeps_sync_is_on_by_default_in_both_modes() {
    let on = |s: &Settings<'_>, id: usize| s.devices[id].quirks.contains(Quirk::WdtrKeepsSync);
    for mode in ["compatible", "native"] {
        let head = format!("[system]\ncard-mode = \"{mode}\"\n");
        // On without a key, a preset or a quirk mode.
        let (s, d) = settings(&head);
        assert_eq!(d, Vec::<String>::new());
        assert!(s.system.quirk_set.contains(Quirk::WdtrKeepsSync), "{mode}");
        assert!(on(&s, 0) && on(&s, 6), "{mode}");
        // A system preset and a quirk mode leave it on.
        let (s, _) = settings(&format!("{head}system = \"mac\"\nquirks = [\"omti\"]\n"));
        assert!(on(&s, 1), "{mode}");
        // `-original-defaults` leaves it on; it is no member.
        let (s, _) = settings(&format!("{head}quirks = [\"-original-defaults\"]\n"));
        assert!(!s.system.quirk_set.contains(Quirk::LenientModeSelect));
        assert!(on(&s, 1), "{mode}");
        // Removed by name in [system]...
        let (s, d) = settings(&format!("{head}quirks = [\"-wdtr-keeps-sync\"]\n"));
        assert_eq!(d, Vec::<String>::new());
        assert!(!s.system.quirk_set.contains(Quirk::WdtrKeepsSync), "{mode}");
        assert!(!on(&s, 0) && !on(&s, 6), "{mode}");
        // ...in [defaults] (compatible mode only, SCF-62)...
        if mode == "compatible" {
            let (s, _) = settings(&format!(
                "{head}[defaults]\nquirks = [\"-wdtr-keeps-sync\"]\n"
            ));
            assert!(s.system.quirk_set.contains(Quirk::WdtrKeepsSync));
            assert!(!on(&s, 0) && !on(&s, 6));
        }
        // ...and per device, where [system] may add it back.
        let (s, _) = settings(&format!(
            "{head}[device.2]\nquirks = [\"-wdtr-keeps-sync\"]\n"
        ));
        assert!(!on(&s, 2) && on(&s, 1), "{mode}");
        let (s, _) = settings(&format!(
            "{head}quirks = [\"-wdtr-keeps-sync\"]\n[device.3]\nquirks = [\"wdtr-keeps-sync\"]\n"
        ));
        assert!(on(&s, 3) && !on(&s, 2), "{mode}");
    }
}

#[test]
fn qrk_1a_a_key_switches_a_member_off() {
    // `enable-unit-attention = true` removes no-unit-attention.
    let (s, _) = settings("[system]\nenable-unit-attention = true\n");
    assert!(!s.system.quirk_set.contains(Quirk::NoUnitAttention));
    assert!(s.system.enable_unit_attention);
    assert!(s.system.quirk_set.contains(Quirk::LenientModeSelect));
    // A removal in `quirks` does it too, for every member.
    let (s, _) = settings("[system]\nquirks = [\"-no-unit-attention\", \"-late-selection\"]\n");
    assert!(s.system.enable_unit_attention);
    assert!(!s.system.quirk_set.contains(Quirk::LateSelection));
    assert!(s.system.quirk_set.contains(Quirk::ResetAscq));
    // In native mode the keys add them.
    let (s, _) = settings(
        "[system]\ncard-mode = \"native\"\nenable-unit-attention = false\nenable-sel-latch = true\n",
    );
    assert_eq!(
        s.system.quirk_set,
        set(&["no-unit-attention", "late-selection", "wdtr-keeps-sync"])
    );
    // Per device.
    let (s, _) = settings("[device.2]\nquirks = [\"-lenient-mode-select\"]\n");
    assert!(!s.devices[2].quirks.contains(Quirk::LenientModeSelect));
    assert!(s.devices[1].quirks.contains(Quirk::LenientModeSelect));
}

#[test]
fn qrk_301_qrk_801_presets_select_quirks_in_native_mode() {
    let native = "[system]\ncard-mode = \"native\"\n";
    let (s, _) = settings(&format!("{native}system = \"mac-plus\"\n"));
    assert!(s.system.quirk_set.contains(Quirk::NoUnitAttention));
    assert!(s.system.quirk_set.contains(Quirk::LateSelection));
    let (s, _) = settings(&format!("{native}system = \"mega-ste\"\n"));
    assert_eq!(s.system.quirk_set, set(&["icd-prefix", "wdtr-keeps-sync"]));
    let (s, _) = settings(&format!("{native}system = \"as400\"\n"));
    assert!(s.system.enable_unit_attention);
    // In compatible mode the AS/400 preset turns unit attention on.
    let (s, _) = settings("[system]\nsystem = \"as400\"\n");
    assert!(s.system.enable_unit_attention);
}

#[test]
fn scf_21_unknown_quirk_names() {
    let (_, d) = settings("[system]\nquirks = [\"aple\", \"-omti-statusid\", 3]\n");
    assert_eq!(
        d,
        [
            "line 2: unknown name aple for quirks, did you mean apple?",
            "line 2: unknown name -omti-statusid for quirks, did you mean omti-status-id?",
            "line 2: invalid value for quirks, ignored",
        ]
    );
}

#[test]
fn scf_25_effective_quirks_display() {
    let (s, _) = settings(
        "[system]\nquirks = [\"apple\", \"vms\"]\ncard-mode = \"native\"\n[device.1]\nquirks = [\"-apple-cd-audio\"]\n",
    );
    assert_eq!(
        s.devices[0].quirks.to_string(),
        "apple, vms, wdtr-keeps-sync"
    );
    assert_eq!(
        s.devices[1].quirks.to_string(),
        "vms, apple-identity, apple-mode-page, apple-image-check, wdtr-keeps-sync"
    );
}

mod board {
    use super::*;
    use spork_config::board::{BoardConfig, Hw};

    const HW: Hw = Hw {
        ids: 8,
        ramdisk_max: 128 * 1024,
    };

    fn board(text: &str) -> &'static BoardConfig {
        let mut buf = text.as_bytes().to_vec();
        let doc = Document::parse(&mut buf, |e| panic!("{e}"));
        let c = BoardConfig::from_toml(&doc, HW, |d| panic!("{d}"));
        Box::leak(Box::new(c))
    }

    fn with(text: &str, b: &'static BoardConfig) -> (Settings<'static>, Vec<String>) {
        let buf: &'static mut [u8] = Box::leak(text.as_bytes().to_vec().into_boxed_slice());
        let mut diags = Vec::new();
        let doc = Document::parse(buf, |e| diags.push(Diagnostic::Syntax(e).to_string()));
        let doc: &'static Document<'static> = Box::leak(Box::new(doc));
        let s = Settings::from_toml_with(doc, V2, b, HW, |d| diags.push(d.to_string()));
        (s, diags)
    }

    #[test]
    fn bcf_31_card_overrides_board_overrides_default() {
        let b = board("[system]\ndebug = true\ndisable-i2c = true\nspeed-grade = \"Turbo\"\n");
        let (s, d) = with("[system]\ndisable-i2c = false\n", b);
        assert!(d.is_empty(), "{d:?}");
        assert!(s.system.debug, "board value");
        assert!(!s.system.disable_i2c, "card value");
        assert_eq!(s.system.speed_grade, b"Turbo");
        assert!(!s.system.invert_status_led, "default");
        // The MacPlus preset comes after the board's values (CFG-010).
        let (s, _) = with("[system]\nsystem = \"mac-plus\"\n", b);
        assert!(!s.system.debug);
    }

    #[test]
    fn bcf_30_board_tables_on_the_card_are_ignored() {
        let b = board("[web]\nhostname = \"board\"\n");
        let (s, d) = with(
            "[ramdisk]\nid = 3\n[web]\nhostname = \"card\"\n[passthrough]\nenabled = true\n[board]\nexport-on-change = false\n",
            b,
        );
        assert_eq!(
            d,
            [
                "line 2: ramdisk.id: board setting, ignored on the card",
                "line 4: web.hostname: board setting, ignored on the card",
                "line 6: passthrough.enabled: board setting, ignored on the card",
                "line 8: board.export-on-change: board setting, ignored on the card",
            ]
        );
        assert_eq!(s.system.web.hostname, b"board");
    }

    #[test]
    fn ini_005_initiator_table_is_the_cards_but_for_auto_image() {
        let b = board("[initiator]\nauto-image = false\n");
        let (s, d) = with("[initiator]\nmode = true\nauto-image = true\n", b);
        assert_eq!(
            d,
            ["line 3: initiator.auto-image: board setting, ignored on the card"]
        );
        assert!(s.system.initiator.mode);
    }

    #[test]
    fn bcf_32_card_wifi_until_the_board_has_a_network() {
        let card = "[wifi]\nssid = \"card\"\npassword = \"cardpw\"\n";
        let (s, d) = with(card, board(""));
        assert!(d.is_empty());
        assert_eq!(s.system.wifi_ssid, b"card");
        let (s, d) = with(card, board("[wifi]\nssid = \"board\"\n"));
        assert_eq!(
            d,
            [
                "line 2: wifi.ssid: board setting, ignored on the card",
                "line 3: wifi.password: board setting, ignored on the card",
            ]
        );
        assert_eq!(s.system.wifi_ssid, b"board");
        assert_eq!(s.system.wifi_password, b"");
    }
}

#[test]
fn sas_8_sasi_personalities_are_device_presets() {
    use spork_config::settings::SasiController;
    let (s, d) = settings(
        "[system]\ncard-mode = \"native\"\n\
         [device.0]\ndevice = \"xebec-s1410\"\n\
         [device.1]\ndevice = \"OMTI-5000\"\n\
         [device.2]\ndevice = \"sasi\"\n",
    );
    assert!(d.is_empty(), "{d:?}");
    let sasi = |id: usize| s.devices[id].preset.and_then(DevicePreset::sasi);
    assert_eq!(sasi(0), Some(SasiController::XebecS1410));
    assert_eq!(sasi(1), Some(SasiController::Omti5000));
    assert_eq!(sasi(2), Some(SasiController::Generic));
    assert_eq!(s.devices[0].device_type, Some(DeviceType::Fixed));
    assert_eq!(sasi(3), None);
    // bluescsi.ini has no SASI device preset.
    assert_eq!(DevicePreset::from_name(b"xebec-s1410"), None);
}

#[test]
fn dsk_100_the_overlay_key_and_its_device_types() {
    let (s, d) = settings(
        "[defaults]\n\
         overlay = true\n\
         [device.1]\n\
         type = \"cdrom\"\n\
         overlay = true\n\
         [device.2]\n\
         type = \"mo\"\n\
         [device.3]\n\
         overlay = false\n",
    );
    assert_eq!(
        d,
        [
            "line 5: [device.1] overlay: only fixed, removable and magneto-optical disks have an overlay"
        ]
    );
    assert!(s.devices[0].overlay && s.devices[2].overlay);
    assert!(!s.devices[3].overlay);
}

#[test]
fn dsk_113_the_kiosk_key_and_its_device_types() {
    let (s, d) = settings(
        "[device.0]\n\
         kiosk = true\n\
         [device.1]\n\
         type = \"cdrom\"\n\
         kiosk = true\n\
         [device.2]\n\
         type = \"removable\"\n",
    );
    assert_eq!(
        d,
        [
            "line 5: [device.1] kiosk: only fixed, removable and magneto-optical disks have an overlay to empty"
        ]
    );
    assert!(s.devices[0].kiosk && !s.devices[0].overlay);
    assert!(!s.devices[2].kiosk);
}

#[test]
fn dsk_120_image_switch_keys() {
    let (s, d) = settings(
        "[system]\ncard-mode = \"native\"\n[device.0]\ntype = \"fixed\"\nimage = \"a.img\"\nswitch-image = \"b.img\"\nswitch-on-reset = true\n",
    );
    assert_eq!(d, Vec::<String>::new());
    assert_eq!(s.switch_pair(0), Some([&b"a.img"[..], &b"b.img"[..]]));
    assert!(s.devices[0].switch_on_reset);
    assert!(!s.devices[1].switch_on_reset);
}

#[test]
fn dsk_120_a_switch_needs_a_disk_with_one_image_file() {
    for rest in [
        "",
        "images = [\"a.img\", \"c.img\"]\n",
        "image = \"a.img\"\nimage-dir = \"dir\"\n",
        "image = \"RAW:0:99\"\n",
        "image = \"ROM:\"\n",
        "image = \"a.iso\"\ntype = \"cdrom\"\n",
    ] {
        let t = if rest.contains("type") {
            ""
        } else {
            "type = \"fixed\"\n"
        };
        let (s, d) = settings(&format!(
            "[system]\ncard-mode = \"native\"\n[device.0]\n{t}switch-image = \"b.img\"\n{rest}"
        ));
        assert_eq!(s.switch_pair(0), None, "{rest}");
        assert_eq!(d.len(), 1, "{rest}: {d:?}");
        assert!(d[0].contains("needs a disk with one image file"), "{d:?}");
    }
}

#[test]
fn dsk_124_the_switch_takes_the_pin_of_eject_button_2() {
    let text = |system: &str| {
        format!(
            "[system]\ncard-mode = \"native\"\n{system}[device.0]\ntype = \"fixed\"\nimage = \"a.img\"\nswitch-image = \"b.img\"\n\
             [device.1]\ntype = \"removable\"\nimage = \"c.img\"\neject-buttons = [2]\n"
        )
    };
    let (_, d) = settings(&text("disable-i2c = true\n"));
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(
        d[0].contains("shares its pin with the image switch"),
        "{d:?}"
    );
    // Without disable-i2c the buttons are off anyway (PLT-090b).
    let (_, d) = settings(&text(""));
    assert_eq!(d, Vec::<String>::new());
}

#[test]
fn dsk_120a_a_switch_needs_native_card_mode() {
    let (s, d) = settings(
        "[system]\ndisable-i2c = true\n[device.0]\nimage = \"a.img\"\nswitch-image = \"b.img\"\n\
         [device.1]\ntype = \"removable\"\nimage = \"c.img\"\neject-buttons = [2]\n",
    );
    assert_eq!(s.switch_pair(0), None);
    // The pin stays eject button 2's.
    assert_eq!(
        d,
        [
            "line 5: [device.0] switch-image: needs native card mode; ignored, convert the card to use it"
        ]
    );
}

#[test]
fn scf_61a_a_block_size_in_the_name_that_is_not_used() {
    let native = "[system]\ncard-mode = \"native\"\n";
    let dev = |mode: &str, keys: &str| {
        let t = if keys.contains("type") {
            ""
        } else {
            "type = \"fixed\"\n"
        };
        settings(&format!("{mode}[device.0]\n{t}{keys}")).1
    };
    for mode in ["", native] {
        let d = dev(mode, "image = \"CPM_HD0_256.hda\"\n");
        assert_eq!(d.len(), 1, "{mode}: {d:?}");
        assert!(
            d[0].contains(
                "CPM_HD0_256.hda: the name looks like 256-byte blocks, 512 is used; set block-size"
            ),
            "{d:?}"
        );
        for quiet in [
            "image = \"CPM_HD0_256.hda\"\nblock-size = 512\n",
            "image = \"CPM_HD0_256.hda\"\nblock-size = 256\n",
            "image = \"disk_512.hda\"\n",
            "image = \"disk_300.hda\"\n",
            "image = \"disk_256k.hda\"\n",
            "type = \"cdrom\"\nimage = \"disc_2048.iso\"\n",
            "images = [{ path = \"a_256.hda\", block-size = 512 }, \"b.hda\"]\n",
        ] {
            assert_eq!(dev(mode, quiet), Vec::<String>::new(), "{mode}{quiet}");
        }
    }
    // In compatible mode the name gives the size, in native mode not.
    assert_eq!(dev("", "image = \"HD0_256.hda\"\n"), Vec::<String>::new());
    assert_eq!(dev(native, "image = \"HD0_256.hda\"\n").len(), 1);
    // The image of the closed switch, one message for a device.
    let d = dev(native, "image = \"a.hda\"\nswitch-image = \"b_256.hda\"\n");
    assert!(d.len() == 1 && d[0].contains("b_256.hda"), "{d:?}");
    let d = dev(
        native,
        "image = \"a_256.hda\"\nswitch-image = \"b_256.hda\"\n",
    );
    assert_eq!(d.len(), 1, "{d:?}");
}
