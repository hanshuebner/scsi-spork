//! Settings from bluescsi.ini (docs/requirements/configuration-files.md,
//! sections 2 to 6 and 13).

use spork_config::quirks::Quirk;
use spork_config::settings::{DevicePreset, Quirks, SystemPreset, WifiSecurity};
use spork_config::{Board, DeviceType, Diagnostic, Ini, Settings};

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

fn settings(text: &'static str) -> (Settings<'static>, Vec<Diagnostic<'static>>) {
    settings_on(text, V2)
}

fn settings_on(text: &'static str, board: Board) -> (Settings<'static>, Vec<Diagnostic<'static>>) {
    let mut diags = Vec::new();
    let s = Settings::from_ini(&Ini::new(text.as_bytes()), board, |d| diags.push(d));
    (s, diags)
}

#[test]
fn cfg_002_cfg_020_defaults_without_a_file() {
    let s = Settings::defaults(V2);
    assert_eq!(s.system.quirks, Quirks::Apple);
    assert_eq!(s.system.selection_delay, 255);
    assert_eq!(s.system.max_sync_speed, 20);
    assert!(s.system.enable_scsi2 && s.system.enable_parity);
    assert!(!s.system.enable_unit_attention);
    assert_eq!(s.system.dirs[0], Some(&b"/"[..]));
    assert_eq!(s.system.debug_log_mask, 0xFF);
    assert_eq!(s.system.initiator.id, 7);
    let d = &s.devices[3];
    assert_eq!(d.prefetch_bytes, 8192);
    assert_eq!(d.cda_volume, 0x3F);
    assert_eq!(d.tape_density, 0x13);
    assert!(d.reinsert_cd_on_inquiry && d.reinsert_after_eject);
    assert_eq!(d.device_type, None);
}

#[test]
fn cfg_020_board_dependent_defaults() {
    let s = Settings::defaults(WIDE);
    assert_eq!(s.system.max_bus_width, 1);
    assert!(s.system.enable_cd_audio);
    assert_eq!(s.system.debug_log_mask, 0xFFFF);
}

#[test]
fn cfg_020_global_keys() {
    let (s, d) = settings(
        "[SCSI]\nQuirks=0\nSelectionDelay=0\nMaxSyncSpeed=10\nEnableSCSI2=No\n\
         PhaseChangeDelay=50\nDataPhaseDelay=0x100\nBusFreeDelay=3\nDir=/images\nDir3=/more\n\
         EnableUnitAttention=yes\nInitiatorUseRead10=No\nInitiatorBusWidth=1\nInitiatorID=6\nDensity=0x10\n\
         WiFiSecurity=wpa3\nWiFiMACAddress=02:00:A1:b2:C3:04\nDebugLogMask=0x1FF\n",
    );
    assert!(d.is_empty(), "{d:?}");
    let s = s.system;
    assert_eq!(s.quirks, Quirks::None);
    assert_eq!(s.selection_delay, 0);
    assert_eq!(s.max_sync_speed, 10);
    assert!(!s.enable_scsi2 && s.enable_unit_attention);
    assert_eq!(
        (
            s.phase_change_delay_us,
            s.data_phase_delay_us,
            s.bus_free_delay_us
        ),
        (50, 256, 3)
    );
    assert_eq!(s.dirs[0], Some(&b"/images"[..]));
    assert_eq!(s.dirs[3], Some(&b"/more"[..]));
    assert_eq!(s.dirs[1], None);
    assert_eq!(s.initiator.use_read10, Some(false));
    assert_eq!(s.initiator.bus_width, Some(1));
    assert_eq!(s.initiator.id, 6);
    // INI-090, CFG-022.
    assert_eq!(s.initiator.density, 0x10);
    assert_eq!(s.wifi_security, WifiSecurity::Wpa3);
    assert_eq!(s.wifi_mac, Some([0x02, 0x00, 0xA1, 0xB2, 0xC3, 0x04]));
    assert_eq!(s.debug_log_mask, 0xFF, "masked to the board's IDs");
}

#[test]
fn cfg_020_invalid_values_keep_the_default_and_are_reported() {
    let (s, d) = settings(
        "[SCSI]\nQuirks=3\nMaxVolume=101\nEnableParity=maybe\nInitiatorID=8\n\
         WiFiSecurity=WEP\nWiFiMACAddress=00:11:22\n[SCSI2]\nBlockSize=32\nType=12\n",
    );
    assert_eq!(s.system.quirks, Quirks::Apple);
    assert_eq!(s.system.max_volume, 100);
    assert!(s.system.enable_parity);
    assert_eq!(s.system.initiator.id, 7);
    assert_eq!(s.system.wifi_security, WifiSecurity::Wpa2);
    assert_eq!(s.system.wifi_mac, None);
    assert_eq!(s.devices[2].block_size, None);
    assert_eq!(s.devices[2].device_type, None);
    let invalid: Vec<_> = d
        .iter()
        .filter_map(|d| match d {
            Diagnostic::InvalidValue { id, key, .. } => Some((*id, *key)),
            _ => None,
        })
        .collect();
    assert_eq!(
        invalid,
        [
            (None, "Quirks"),
            (None, "EnableParity"),
            (None, "MaxVolume"),
            (None, "InitiatorID"),
            (Some(2), "Type"),
            (Some(2), "BlockSize"),
        ]
    );
    assert!(d.contains(&Diagnostic::UnknownWifiSecurity(b"WEP")));
    assert!(d.contains(&Diagnostic::InvalidWifiMac(b"00:11:22")));
}

#[test]
fn cfg_020_bus_width_is_clamped_to_the_board() {
    let (s, d) = settings("[SCSI]\nMaxBusWidth=1\n");
    assert_eq!(s.system.max_bus_width, 0);
    assert_eq!(
        d,
        [Diagnostic::BusWidthClamped {
            requested: 1,
            max: 0
        }]
    );
    let (s, d) = settings_on("[SCSI]\nMaxBusWidth=1\n", WIDE);
    assert_eq!(s.system.max_bus_width, 1);
    assert!(d.is_empty());
}

#[test]
fn cfg_040_system_presets() {
    let (s, d) = settings("[SCSI]\nSystem=macplus\n");
    assert_eq!(s.system.preset, Some(SystemPreset::MacPlus));
    assert!(s.system.enable_sel_latch && !s.system.enable_scsi2);
    assert_eq!(s.system.selection_delay, 0);
    assert_eq!(d, [Diagnostic::UsingSystemPreset(b"macplus")]);

    let (s, _) = settings("[SCSI]\nSystem=X68000-SASI\n");
    assert_eq!(s.system.quirks, Quirks::X68000);
    assert_eq!(s.system.max_sync_speed, 5);
    assert!(!s.system.enable_parity);

    let (s, _) = settings("[SCSI]\nSystem=NeXT\n");
    assert_eq!(s.system.quirks, Quirks::None);
    assert_eq!(s.devices[5].sectors_per_track, Some(139));
    assert_eq!(s.devices[5].heads_per_cylinder, Some(4));

    let (s, _) = settings("[SCSI]\nSystem=AS400\n");
    assert_eq!(s.system.quirks, Quirks::As400);
    assert!(s.system.enable_unit_attention && s.system.enable_scsi2);

    let (s, _) = settings("[SCSI]\nSystem=MPC3000\n");
    assert_eq!(s.system.init_pre_delay_ms, 700);

    let (s, _) = settings("[SCSI]\nSystem=MegaSTE\n");
    assert!(s.system.map_luns_to_ids && !s.system.enable_parity);
}

#[test]
fn cfg_040_unknown_system_preset() {
    let (s, d) = settings("[SCSI]\nSystem=Amiga\n");
    assert_eq!(s.system.preset, None);
    assert_eq!(d, [Diagnostic::UnknownSystemPreset(b"Amiga")]);
}

#[test]
fn cfg_010_ini_keys_override_the_system_preset() {
    let (s, _) = settings("[SCSI]\nSystem=MacPlus\nEnableSCSI2=Yes\nSelectionDelay=3\n");
    assert!(s.system.enable_scsi2);
    assert_eq!(s.system.selection_delay, 3);
}

#[test]
fn cfg_040_macplus_forces_debug_off() {
    let (s, d) = settings("[SCSI]\nSystem=MacPlus\nDebug=1\n");
    assert!(!s.system.debug);
    assert!(d.contains(&Diagnostic::MacPlusDebugForcedOff));
}

#[test]
fn cfg_021_device_keys_in_scsi_are_defaults_for_every_id() {
    let (s, _) = settings("[SCSI]\nBlockSize=1024\nPrefetchBytes=0\n[SCSI4]\nBlockSize=2048\n");
    assert_eq!(s.devices[0].block_size, Some(1024));
    assert_eq!(s.devices[7].prefetch_bytes, 0);
    assert_eq!(s.devices[4].block_size, Some(2048));
}

#[test]
fn cfg_030_per_device_keys() {
    let (s, d) = settings(
        "[SCSI1]\nType=2\nTypeModifier=3\nImgDir=/cds\nIMG0=a.iso\nIMG2=c.iso\n\
         EjectButton=3\nStartEjected=1\nSectorSDBegin=0x800\nSectorSDEnd=100000\n",
    );
    assert!(d.is_empty(), "{d:?}");
    let dev = &s.devices[1];
    assert_eq!(dev.device_type, Some(DeviceType::Optical));
    assert_eq!(dev.type_modifier, 3);
    assert_eq!(dev.img_dir, Some(&b"/cds"[..]));
    assert_eq!(dev.images[0], Some(&b"a.iso"[..]));
    assert_eq!(dev.images[1], None);
    assert_eq!(dev.images[2], Some(&b"c.iso"[..]));
    assert_eq!(dev.eject_button, 3);
    assert!(dev.start_ejected);
    assert_eq!((dev.sector_sd_begin, dev.sector_sd_end), (0x800, 100_000));
    assert_eq!(s.devices[2].img_dir, None);
}

#[test]
fn cfg_030_sections_beyond_the_board_ids_are_ignored() {
    let (s, _) = settings("[SCSI9]\nType=2\n");
    assert_eq!(s.devices[9].device_type, None);
    let (s, _) = settings_on("[SCSI9]\nType=2\n", WIDE);
    assert_eq!(s.devices[9].device_type, Some(DeviceType::Optical));
}

#[test]
fn cfg_010_cfg_013_identity_layers() {
    let (s, _) = settings(
        "[SCSI]\nVendor=GLOBAL\nProduct=GPROD\n\
         [SCSI1]\nDevice=st32430n\n\
         [SCSI2]\nDevice=ST32430N\nVendor=MINE\n\
         [SCSI3]\nProduct=OWN\n",
    );
    let fixed = DeviceType::Fixed;
    assert_eq!(s.devices[0].vendor.resolve(fixed), Some(&b"GLOBAL"[..]));
    // The device preset overrides [SCSI]; [SCSIn] overrides the preset.
    assert_eq!(s.devices[1].vendor.resolve(fixed), Some(&b"SEAGATE"[..]));
    assert_eq!(s.devices[1].product.resolve(fixed), Some(&b"ST32430N"[..]));
    assert_eq!(s.devices[2].vendor.resolve(fixed), Some(&b"MINE"[..]));
    assert_eq!(s.devices[3].product.resolve(fixed), Some(&b"OWN"[..]));
    assert_eq!(s.devices[3].vendor.resolve(fixed), Some(&b"GLOBAL"[..]));
    // Network devices ignore [SCSI] strings.
    assert_eq!(s.devices[0].vendor.resolve(DeviceType::Network), None);
    assert_eq!(
        s.devices[3].product.resolve(DeviceType::Network),
        Some(&b"OWN"[..])
    );
}

#[test]
fn cfg_045_device_preset() {
    let (s, d) = settings("[SCSI1]\nDevice=ST32430N\n[SCSI2]\nDevice=Bogus\n");
    let dev = &s.devices[1];
    assert_eq!(dev.preset, Some(DevicePreset::St32430n));
    assert_eq!(dev.device_type, Some(DeviceType::Fixed));
    assert_eq!((dev.sector_sd_begin, dev.sector_sd_end), (0, 4_397_055));
    assert_eq!(
        d,
        [Diagnostic::UnknownDevicePreset {
            id: 2,
            name: b"Bogus"
        }]
    );
}

#[test]
fn tap_100_tdc3820_preset() {
    let (s, d) =
        settings("[SCSI4]\nDevice=tdc3820\n[SCSI5]\nDevice=TDC3820\nTapeDensity=0x10\nProduct=X\n");
    assert!(d.is_empty());
    let tape = DeviceType::Tape;
    let dev = &s.devices[4];
    assert_eq!(dev.preset, Some(DevicePreset::Tdc3820));
    assert_eq!(dev.device_type, Some(tape));
    assert_eq!(dev.tape_density, 0x11);
    assert_eq!(dev.vendor.resolve(tape), Some(&b"TANDBERG"[..]));
    assert_eq!(dev.product.resolve(tape), Some(&b" TDC 3820"[..]));
    assert_eq!(dev.version.resolve(tape), Some(&b"=00:"[..]));
    // Explicit keys override the preset.
    assert_eq!(s.devices[5].tape_density, 0x10);
    assert_eq!(s.devices[5].product.resolve(tape), Some(&b"X"[..]));
}

#[test]
fn cfg_040_pc9801_vendor_default_yields_to_keys() {
    let (s, _) = settings("[SCSI]\nSystem=PC-9801-55\n");
    assert_eq!(
        s.devices[0].vendor.resolve(DeviceType::Fixed),
        Some(&b"NECBLUE"[..])
    );
    assert_eq!(s.devices[0].sectors_per_track, Some(25));
    let (s, _) = settings("[SCSI]\nSystem=PC-9801-55\nVendor=NECX\n");
    assert_eq!(
        s.devices[0].vendor.resolve(DeviceType::Fixed),
        Some(&b"NECX"[..])
    );
}

#[test]
fn cfg_device_max_sync_speed_overrides_the_system_value() {
    let (s, _) =
        settings("[SCSI]\nMaxSyncSpeed=10\n[SCSI2]\nMaxSyncSpeed=0\n[SCSI4]\nMaxSyncSpeed=20\n");
    assert_eq!(s.max_sync_speed(0), 10);
    assert_eq!(s.max_sync_speed(2), 0);
    assert_eq!(s.max_sync_speed(4), 20);
    assert_eq!(s.devices[2].max_sync_speed, Some(0));
    // A device without its own value takes the [SCSI] one, like other
    // device keys there.
    assert_eq!(s.devices[0].max_sync_speed, Some(10));
    let (d, _) = settings("[SCSI3]\nMaxSyncSpeed=0\n");
    assert_eq!((d.max_sync_speed(3), d.max_sync_speed(4)), (0, 20));
}

#[test]
fn tap_8_tap_96_early_warning_zone() {
    let (s, d) = settings(
        "[SCSI1]\nTapeCapacityMB=95\n\
         [SCSI2]\nTapeCapacityMB=4000\n\
         [SCSI3]\nTapeCapacityMB=1\n\
         [SCSI4]\nTapeCapacityMB=2\nTapeEarlyWarningKB=0x100\n\
         [SCSI5]\nTapeCapacityMB=2\nTapeEarlyWarningKB=5000\n\
         [SCSI6]\nTapeEarlyWarningKB=-1\n",
    );
    // Default (OQ-TAP-7): 1 MiB or 1 % of the capacity, whichever is
    // larger, at most half the capacity; 0 without a capacity.
    assert_eq!(s.devices[0].tape_early_warning_kb, None);
    assert_eq!(s.devices[0].tape_early_warning_kb(), 0);
    assert_eq!(s.devices[1].tape_early_warning_kb(), 1024);
    assert_eq!(s.devices[2].tape_early_warning_kb(), 4000 * 1024 / 100);
    assert_eq!(s.devices[3].tape_early_warning_kb(), 512);
    // The key, decimal or hex, limited to the capacity.
    assert_eq!(s.devices[4].tape_early_warning_kb, Some(256));
    assert_eq!(s.devices[4].tape_early_warning_kb(), 256);
    assert_eq!(s.devices[5].tape_early_warning_kb(), 2048);
    let invalid: Vec<_> = d
        .iter()
        .filter_map(|d| match d {
            Diagnostic::InvalidValue { id, key, .. } => Some((*id, *key)),
            _ => None,
        })
        .collect();
    assert_eq!(invalid, [(Some(6), "TapeEarlyWarningKB")]);
}

#[test]
fn tap_98_create_volumes_key() {
    let (s, d) = settings("[SCSI2]\nTapeCreateVolumes=No\n");
    assert!(d.is_empty());
    assert!(s.devices[1].tape_create_volumes);
    assert!(!s.devices[2].tape_create_volumes);
}

#[test]
fn tap_97_dec_tape_presets() {
    let (s, d) = settings(
        "[SCSI0]\nDevice=TZ30\n[SCSI1]\nDevice=tzk10\n[SCSI2]\nDevice=TLZ04\n\
         [SCSI3]\nDevice=TZ85\n[SCSI4]\nDevice=TZ86\n[SCSI5]\nDevice=TZ87\n\
         [SCSI6]\nDevice=TZ87\nTapeCapacityMB=20000\nTapeEarlyWarningKB=4096\nProduct=X\n",
    );
    assert!(d.is_empty());
    let tape = DeviceType::Tape;
    let expect: [(DevicePreset, Option<&[u8]>, u32, u8); 6] = [
        (DevicePreset::Tz30, None, 90, 0x0A),
        (DevicePreset::Tzk10, Some(b"TZK10    (C) DEC"), 500, 0x11),
        (DevicePreset::Tlz04, Some(b"TLZ04    (C) DEC"), 1144, 0x13),
        (DevicePreset::Tz85, Some(b"TZ85     (C) DEC"), 2479, 0x17),
        (DevicePreset::Tz86, Some(b"TZ86     (C) DEC"), 5722, 0x18),
        (DevicePreset::Tz87, Some(b"TZ87     (C) DEC"), 9536, 0x19),
    ];
    for (dev, (preset, product, mb, density)) in s.devices.iter().zip(expect) {
        assert_eq!(dev.preset, Some(preset));
        assert_eq!(dev.device_type, Some(tape));
        assert_eq!(dev.product.resolve(tape), product);
        assert_eq!(
            dev.vendor.resolve(tape),
            product.map(|_| &b"DEC"[..]),
            "{preset:?}"
        );
        assert_eq!((dev.tape_capacity_mb, dev.tape_density), (mb, density));
        // The default zone (OQ-TAP-7).
        assert_eq!(dev.tape_early_warning_kb(), (mb * 1024 / 100).max(1024));
    }
    // The TZ30 reports device type qualifier 30h.
    assert_eq!(s.devices[0].type_modifier, 0x30);
    assert_eq!(s.devices[1].type_modifier, 0);
    // Explicit keys override the preset.
    let dev = &s.devices[6];
    assert_eq!(dev.tape_capacity_mb, 20000);
    assert_eq!(dev.tape_early_warning_kb(), 4096);
    assert_eq!(dev.product.resolve(tape), Some(&b"X"[..]));
}

#[test]
fn scf_10_the_selected_preset_is_a_notice_and_ignored_values_are_problems() {
    let (_, d) = settings("[SCSI]\nSystem=macplus\nDebug=1\n");
    assert!(!Diagnostic::UsingSystemPreset(b"macplus").is_problem());
    assert!(d.contains(&Diagnostic::MacPlusDebugForcedOff));
    let problems: Vec<_> = d.iter().filter(|d| d.is_problem()).collect();
    assert_eq!(problems, [&Diagnostic::MacPlusDebugForcedOff]);
    let (_, d) = settings("[SCSI]\nSystem=Amiga\n");
    assert!(d.iter().all(|d| d.is_problem()));
}

#[test]
fn qrk_1b_qrk_204_bluescsi_ini_cards_have_wdtr_keeps_sync() {
    // No bluescsi.ini key switches it; compatible mode has it on.
    for text in ["", "[SCSI]\nQuirks = 0\n", "[SCSI]\nSystem = \"Generic\"\n"] {
        let (s, _) = settings(text);
        assert!(s.system.quirk_set.contains(Quirk::WdtrKeepsSync), "{text}");
        assert!(s.devices[0].quirks.contains(Quirk::WdtrKeepsSync), "{text}");
    }
}
