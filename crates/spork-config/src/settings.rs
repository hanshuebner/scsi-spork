//! Settings from `bluescsi.ini` after built-in defaults, system preset,
//! `[SCSI]` keys, device preset and `[SCSIn]` keys (CFG-010, CFG-020 to
//! CFG-050, CFG-130).
//!
//! String and path settings borrow from the ini text, which the firmware
//! keeps cached (CFG-006).

use crate::image_name::{BLOCK_SIZES, DeviceType};
use crate::ini::{Ini, parse_bool, parse_int};

/// The board the settings are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Board {
    /// Number of SCSI IDs: 8 narrow, 16 on Ultra Wide.
    pub ids: u8,
    /// Widest bus width exponent: 0 narrow, 1 on Ultra Wide.
    pub max_width: u8,
    /// Default of `EnableCDAudio` (CFG-020).
    pub cd_audio_default: bool,
}

/// Host quirks profile (CFG-130).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Quirks {
    None = 0,
    Apple = 1,
    Omti = 2,
    Xebec = 4,
    Vms = 8,
    X68000 = 16,
    Ewsd = 32,
    Pc9801 = 64,
    As400 = 128,
}

impl Quirks {
    pub fn from_key(v: i64) -> Option<Self> {
        use Quirks::*;
        Some(match v {
            0 => None,
            1 => Apple,
            2 => Omti,
            4 => Xebec,
            8 => Vms,
            16 => X68000,
            32 => Ewsd,
            64 => Pc9801,
            128 => As400,
            _ => return Option::None,
        })
    }
}

/// System presets (CFG-040).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum SystemPreset {
    Mac,
    MacPlus,
    Mpc3000,
    MegaSte,
    X68000,
    X68000Sasi,
    Next,
    Pc9801_55,
    Generic,
    As400,
}

impl SystemPreset {
    /// The preset for a `System` value, case-insensitive.
    pub fn from_name(name: &[u8]) -> Option<Self> {
        use SystemPreset::*;
        const NAMES: &[(&[u8], SystemPreset)] = &[
            (b"Mac", Mac),
            (b"MacPlus", MacPlus),
            (b"MPC3000", Mpc3000),
            (b"MegaSTE", MegaSte),
            (b"X68000", X68000),
            (b"X68000-SCSI", X68000),
            (b"X68000-SASI", X68000Sasi),
            (b"NeXT", Next),
            (b"PC-9801-55", Pc9801_55),
            (b"Generic", Generic),
            (b"AS400", As400),
        ];
        NAMES
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|&(_, p)| p)
    }
}

/// Device presets (CFG-045).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum DevicePreset {
    St32430n,
    /// Tandberg TDC 3820 tape (TAP-100).
    Tdc3820,
    /// DEC TZ30, TK50 cartridges (TAP-97).
    Tz30,
    /// DEC TZK10, QIC (TAP-97).
    Tzk10,
    /// DEC TLZ04, DDS (TAP-97).
    Tlz04,
    /// DEC TZ85, CompacTape III (TAP-97).
    Tz85,
    /// DEC TZ86, CompacTape III (TAP-97).
    Tz86,
    /// DEC TZ87, CompacTape III (TAP-97).
    Tz87,
}

impl DevicePreset {
    pub fn from_name(name: &[u8]) -> Option<Self> {
        const NAMES: &[(&[u8], DevicePreset)] = &[
            (b"ST32430N", DevicePreset::St32430n),
            (b"TDC3820", DevicePreset::Tdc3820),
            (b"TZ30", DevicePreset::Tz30),
            (b"TZK10", DevicePreset::Tzk10),
            (b"TLZ04", DevicePreset::Tlz04),
            (b"TZ85", DevicePreset::Tz85),
            (b"TZ86", DevicePreset::Tz86),
            (b"TZ87", DevicePreset::Tz87),
        ];
        NAMES
            .iter()
            .find(|(n, _)| name.eq_ignore_ascii_case(n))
            .map(|&(_, p)| p)
    }
}

/// `WiFiSecurity` (CFG-020).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum WifiSecurity {
    #[default]
    Wpa2,
    Wpa2Aes,
    Wpa3,
    Wpa3Wpa2,
}

/// Something worth a log line found while applying the configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diagnostic<'a> {
    /// CFG-040: `Unknown System preset name <x>, using default settings`.
    UnknownSystemPreset(&'a [u8]),
    /// CFG-041: `Using system preset "<name>"`.
    UsingSystemPreset(&'a [u8]),
    /// CFG-040: `Debug can not be enabled on the MacPlus preset.`
    MacPlusDebugForcedOff,
    /// CFG-045: `Unknown Device preset name <x>, using default settings`.
    UnknownDevicePreset { id: u8, name: &'a [u8] },
    /// A value outside the key's range; the earlier value is kept. `id` is
    /// `None` for `[SCSI]`.
    InvalidValue {
        id: Option<u8>,
        key: &'static str,
        value: &'a [u8],
    },
    /// `MaxBusWidth` above the board maximum, clamped (CFG-020).
    BusWidthClamped { requested: u8, max: u8 },
    /// `WiFiSecurity` unknown; WPA2 is used (CFG-020).
    UnknownWifiSecurity(&'a [u8]),
    /// CFG-020: `Invalid WiFiMACAddress format`.
    InvalidWifiMac(&'a [u8]),
}

/// Initiator mode keys (CFG-020, INI-).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitiatorSettings {
    pub mode: bool,
    pub id: u8,
    pub max_retry: u32,
    /// `None`: auto-detect.
    pub use_read10: Option<bool>,
    pub identify: bool,
    pub vhd: bool,
    /// 0 skip, 1 numbered copy, 2 overwrite.
    pub image_handling: u8,
    pub parity: bool,
    /// Explicitly configured width, which makes it mandatory (INI-034).
    pub bus_width: Option<u8>,
    pub msc: bool,
    pub msc_init_delay_ms: u32,
    pub msc_disable_prefetch: bool,
    pub msc_prefetch_sectors: u32,
    pub msc_status_interval_ms: u32,
    pub msc_read_only: bool,
}

/// Global keys of `[SCSI]` (CFG-020).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemSettings<'a> {
    pub preset: Option<SystemPreset>,
    pub quirks: Quirks,
    /// Milliseconds; 255 = automatic (TGT-13).
    pub selection_delay: u8,
    pub max_sync_speed: u8,
    pub init_pre_delay_ms: u32,
    pub init_post_delay_ms: u32,
    pub enable_unit_attention: bool,
    pub enable_scsi2: bool,
    pub enable_sel_latch: bool,
    pub map_luns_to_ids: bool,
    pub enable_parity: bool,
    pub use_fat_alloc_size: bool,
    pub enable_cd_audio: bool,
    pub max_volume: u8,
    pub enable_usb_mass_storage: bool,
    pub usb_mass_storage_wait_period_ms: u32,
    pub usb_mass_storage_present_images: bool,
    pub invert_status_led: bool,
    pub disable_status_led: bool,
    pub speed_grade: &'a [u8],
    pub max_bus_width: u8,
    /// Microseconds; 0 = automatic (TGT-23).
    pub phase_change_delay_us: u32,
    /// Microseconds; 0 = automatic (TGT-24).
    pub data_phase_delay_us: u32,
    /// Microseconds; 0 = automatic (TGT-8).
    pub bus_free_delay_us: u32,
    /// `Dir`, then `Dir1` to `Dir9`.
    pub dirs: [Option<&'a [u8]>; 10],
    pub debug: bool,
    pub debug_log_mask: u16,
    pub debug_ignore_busy_free: bool,
    pub disable_rom_drive: bool,
    pub rom_drive_scsi_id: Option<u8>,
    pub enable_toolbox: bool,
    pub toolbox_shared_dir: &'a [u8],
    pub wifi_ssid: &'a [u8],
    pub wifi_password: &'a [u8],
    pub wifi_security: WifiSecurity,
    pub wifi_mac: Option<[u8; 6]>,
    pub sca_model_led_enable: bool,
    pub disable_i2c: bool,
    pub initiator: InitiatorSettings,
}

/// One identity string as configured at each layer (CFG-010, CFG-013).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layered<'a> {
    /// `[SCSI]`, or a system preset default (`PC-9801-55` vendor).
    pub global: Option<&'a [u8]>,
    /// The device preset.
    pub preset: Option<&'a [u8]>,
    /// `[SCSIn]`.
    pub device: Option<&'a [u8]>,
}

impl<'a> Layered<'a> {
    /// The configured value for a device of `device_type`; `[SCSI]` values
    /// do not apply to network devices (CFG-013).
    pub fn resolve(&self, device_type: DeviceType) -> Option<&'a [u8]> {
        let network = matches!(device_type, DeviceType::Network | DeviceType::AmigaNetwork);
        self.device
            .or(self.preset)
            .or(if network { None } else { self.global })
    }
}

/// Per-device keys (CFG-030) for one SCSI ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceSettings<'a> {
    /// `Type`; overrides the image name prefix (CFG-011).
    pub device_type: Option<DeviceType>,
    pub type_modifier: u8,
    pub preset: Option<DevicePreset>,
    pub vendor: Layered<'a>,
    pub product: Layered<'a>,
    pub version: Layered<'a>,
    pub serial: Layered<'a>,
    pub right_align_strings: bool,
    pub name_from_image: bool,
    /// `BlockSize` from `[SCSIn]`, else `[SCSI]` (CFG-012).
    pub block_size: Option<u32>,
    pub sectors_per_track: Option<u32>,
    pub heads_per_cylinder: Option<u32>,
    pub prefetch_bytes: u32,
    pub img_dir: Option<&'a [u8]>,
    /// `IMG0` to `IMG9`.
    pub images: [Option<&'a [u8]>; 10],
    pub eject_button: u8,
    pub eject_blink_times: u32,
    pub eject_blink_period_ms: u32,
    pub cda_volume: u8,
    pub reinsert_cd_on_inquiry: bool,
    pub reinsert_after_eject: bool,
    pub start_ejected: bool,
    pub disable_mac_sanity_check: bool,
    pub sector_sd_begin: u64,
    pub sector_sd_end: u64,
    pub vendor_extensions: u32,
    pub tape_capacity_mb: u32,
    /// `TapeEarlyWarningKB`; `None` takes the default of
    /// [`DeviceSettings::tape_early_warning_kb`] (TAP-96, OQ-TAP-7).
    pub tape_early_warning_kb: Option<u32>,
    /// `TapeCreateVolumes`: an unload at the end of a full volume creates
    /// the next volume when none is left (TAP-98, OQ-TAP-9).
    pub tape_create_volumes: bool,
    /// `MaxSyncSpeed` in the device section: overrides the system value
    /// for this ID; below 5 the ID answers SDTR with offset 0.
    pub max_sync_speed: Option<u8>,
    pub tape_density: u8,
    pub initiator_start_sector: u64,
}

impl Default for DeviceSettings<'_> {
    fn default() -> Self {
        DeviceSettings {
            device_type: None,
            type_modifier: 0,
            preset: None,
            vendor: Layered::default(),
            product: Layered::default(),
            version: Layered::default(),
            serial: Layered::default(),
            right_align_strings: false,
            name_from_image: false,
            block_size: None,
            sectors_per_track: None,
            heads_per_cylinder: None,
            prefetch_bytes: 8192,
            img_dir: None,
            images: [None; 10],
            eject_button: 0,
            eject_blink_times: 20,
            eject_blink_period_ms: 50,
            cda_volume: 0x3F,
            reinsert_cd_on_inquiry: true,
            reinsert_after_eject: true,
            start_ejected: false,
            disable_mac_sanity_check: false,
            sector_sd_begin: 0,
            sector_sd_end: 0,
            vendor_extensions: 0,
            tape_capacity_mb: 0,
            tape_early_warning_kb: None,
            tape_create_volumes: true,
            max_sync_speed: None,
            tape_density: 0x13,
            initiator_start_sector: 0,
        }
    }
}

impl DeviceSettings<'_> {
    /// Size of the early-warning zone in KiB (TAP-96): `TapeEarlyWarningKB`,
    /// or by default 1 MiB or 1 % of `TapeCapacityMB`, whichever is larger,
    /// at most half the capacity (OQ-TAP-7). 0 without a capacity limit.
    pub fn tape_early_warning_kb(&self) -> u32 {
        let capacity_kb = u64::from(self.tape_capacity_mb) * 1024;
        let kb = match self.tape_early_warning_kb {
            Some(kb) => u64::from(kb),
            None => (capacity_kb / 100).max(1024).min(capacity_kb / 2),
        };
        kb.min(capacity_kb) as u32
    }
}

/// All settings: global keys and one [`DeviceSettings`] per ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings<'a> {
    pub system: SystemSettings<'a>,
    /// Indexed by SCSI ID; only the board's IDs are filled from the file.
    pub devices: [DeviceSettings<'a>; 16],
}

impl<'a> SystemSettings<'a> {
    /// Built-in defaults (CFG-020).
    pub fn defaults(board: Board) -> Self {
        SystemSettings {
            preset: None,
            quirks: Quirks::Apple,
            selection_delay: 255,
            max_sync_speed: 20,
            init_pre_delay_ms: 0,
            init_post_delay_ms: 0,
            enable_unit_attention: false,
            enable_scsi2: true,
            enable_sel_latch: false,
            map_luns_to_ids: false,
            enable_parity: true,
            use_fat_alloc_size: false,
            enable_cd_audio: board.cd_audio_default,
            max_volume: 100,
            enable_usb_mass_storage: true,
            usb_mass_storage_wait_period_ms: 1000,
            usb_mass_storage_present_images: false,
            invert_status_led: false,
            disable_status_led: false,
            speed_grade: b"Default",
            max_bus_width: board.max_width,
            phase_change_delay_us: 0,
            data_phase_delay_us: 0,
            bus_free_delay_us: 0,
            dirs: [
                Some(b"/"),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ],
            debug: false,
            debug_log_mask: if board.ids >= 16 { 0xFFFF } else { 0xFF },
            debug_ignore_busy_free: false,
            disable_rom_drive: false,
            rom_drive_scsi_id: None,
            enable_toolbox: true,
            toolbox_shared_dir: b"/shared",
            wifi_ssid: b"",
            wifi_password: b"",
            wifi_security: WifiSecurity::Wpa2,
            wifi_mac: None,
            sca_model_led_enable: false,
            disable_i2c: false,
            initiator: InitiatorSettings {
                mode: false,
                id: 7,
                max_retry: 5,
                use_read10: None,
                identify: true,
                vhd: false,
                image_handling: 1,
                parity: true,
                bus_width: None,
                msc: false,
                msc_init_delay_ms: 300,
                msc_disable_prefetch: false,
                msc_prefetch_sectors: 32,
                msc_status_interval_ms: 5000,
                msc_read_only: false,
            },
        }
    }
}

/// Typed reads of one section, reporting invalid values.
struct Reader<'i, 'a, F> {
    ini: &'i Ini<'a>,
    section: &'i str,
    /// `None` for `[SCSI]`.
    id: Option<u8>,
    diag: &'i mut F,
}

impl<'a, F: FnMut(Diagnostic<'a>)> Reader<'_, 'a, F> {
    fn raw(&self, key: &str) -> Option<&'a [u8]> {
        self.ini.get(self.section, key)
    }

    fn invalid(&mut self, key: &'static str, value: &'a [u8]) {
        (self.diag)(Diagnostic::InvalidValue {
            id: self.id,
            key,
            value,
        });
    }

    fn bool(&mut self, key: &'static str, out: &mut bool) {
        if let Some(v) = self.raw(key) {
            match parse_bool(v) {
                Some(b) => *out = b,
                None => self.invalid(key, v),
            }
        }
    }

    /// An integer within `range`.
    fn int<T: TryFrom<i64>>(
        &mut self,
        key: &'static str,
        range: core::ops::RangeInclusive<i64>,
    ) -> Option<T> {
        let v = self.raw(key)?;
        match parse_int(v)
            .filter(|n| range.contains(n))
            .and_then(|n| T::try_from(n).ok())
        {
            Some(n) => Some(n),
            None => {
                self.invalid(key, v);
                None
            }
        }
    }

    fn set_int<T: TryFrom<i64>>(
        &mut self,
        key: &'static str,
        range: core::ops::RangeInclusive<i64>,
        out: &mut T,
    ) {
        if let Some(n) = self.int(key, range) {
            *out = n;
        }
    }

    fn str(&self, key: &str) -> Option<&'a [u8]> {
        self.raw(key)
    }
}

const U32: core::ops::RangeInclusive<i64> = 0..=u32::MAX as i64;

impl<'a> Settings<'a> {
    /// Applies `ini` on top of the defaults for `board` (CFG-010). Messages
    /// for the log go to `diag`.
    pub fn from_ini(ini: &Ini<'a>, board: Board, mut diag: impl FnMut(Diagnostic<'a>)) -> Self {
        let mut s = SystemSettings::defaults(board);
        let mut defaults = DeviceSettings::default();

        // Step 2: system preset.
        if let Some(name) = ini.get("SCSI", "System") {
            match SystemPreset::from_name(name) {
                Some(p) => {
                    apply_system_preset(p, &mut s, &mut defaults);
                    diag(Diagnostic::UsingSystemPreset(name));
                }
                None => diag(Diagnostic::UnknownSystemPreset(name)),
            }
        }

        // Step 3: [SCSI] keys, including device defaults (CFG-021).
        let mut r = Reader {
            ini,
            section: "SCSI",
            id: None,
            diag: &mut diag,
        };
        read_system(&mut r, &mut s, board);
        read_device(&mut r, &mut defaults, true);
        if s.preset == Some(SystemPreset::MacPlus) && s.debug {
            s.debug = false;
            diag(Diagnostic::MacPlusDebugForcedOff);
        }

        // Steps 4 to 6 per ID.
        let mut devices = [defaults; 16];
        for (id, d) in devices.iter_mut().enumerate().take(usize::from(board.ids)) {
            let mut section = heapless::String::<8>::new();
            let _ = core::fmt::write(&mut section, format_args!("SCSI{id}"));
            let preset_name = ini.get(&section, "Device").or(ini.get("SCSI", "Device"));
            d.preset = None;
            if let Some(name) = preset_name {
                match DevicePreset::from_name(name) {
                    Some(p) => apply_device_preset(p, d),
                    None => diag(Diagnostic::UnknownDevicePreset { id: id as u8, name }),
                }
            }
            let mut r = Reader {
                ini,
                section: &section,
                id: Some(id as u8),
                diag: &mut diag,
            };
            read_device(&mut r, d, false);
        }

        Settings { system: s, devices }
    }

    /// The highest synchronous rate ID `id` offers, MB/s: its device
    /// section's `MaxSyncSpeed`, else the system's.
    pub fn max_sync_speed(&self, id: u8) -> u8 {
        self.devices
            .get(usize::from(id))
            .and_then(|d| d.max_sync_speed)
            .unwrap_or(self.system.max_sync_speed)
    }

    /// Settings when `bluescsi.ini` is missing (CFG-002).
    pub fn defaults(board: Board) -> Self {
        Self::from_ini(&Ini::new(b""), board, |_| {})
    }
}

fn apply_system_preset(p: SystemPreset, s: &mut SystemSettings<'_>, d: &mut DeviceSettings<'_>) {
    use SystemPreset::*;
    s.preset = Some(p);
    match p {
        Mac => s.quirks = Quirks::Apple,
        MacPlus => {
            s.quirks = Quirks::Apple;
            s.enable_sel_latch = true;
            s.enable_scsi2 = false;
            s.selection_delay = 0;
        }
        Mpc3000 => s.init_pre_delay_ms = 700,
        MegaSte => {
            s.quirks = Quirks::None;
            s.map_luns_to_ids = true;
            s.enable_parity = false;
        }
        X68000 | X68000Sasi => {
            s.selection_delay = 0;
            s.quirks = Quirks::X68000;
            s.enable_scsi2 = false;
            s.max_sync_speed = 5;
            if p == X68000Sasi {
                s.enable_parity = false;
            }
        }
        Next => {
            s.quirks = Quirks::None;
            d.sectors_per_track = Some(139);
            d.heads_per_cylinder = Some(4);
        }
        Pc9801_55 => {
            s.quirks = Quirks::Pc9801;
            s.enable_scsi2 = false;
            d.sectors_per_track = Some(25);
            d.heads_per_cylinder = Some(8);
            d.vendor.global = Some(b"NECBLUE");
        }
        Generic => s.quirks = Quirks::None,
        As400 => {
            s.quirks = Quirks::As400;
            s.enable_unit_attention = true;
            s.enable_scsi2 = true;
            s.enable_toolbox = false;
        }
    }
}

fn apply_device_preset(p: DevicePreset, d: &mut DeviceSettings<'_>) {
    d.preset = Some(p);
    match p {
        DevicePreset::St32430n => {
            d.vendor.preset = Some(b"SEAGATE");
            d.product.preset = Some(b"ST32430N");
            // Version: the platform revision, which is the default identity
            // revision (CFG-050), so no preset value.
            d.device_type = Some(DeviceType::Fixed);
            d.sector_sd_begin = 0;
            d.sector_sd_end = 4_397_055;
        }
        DevicePreset::Tdc3820 => {
            // TAP-100, TAP-101: tape, QIC-525, the Tandberg identity.
            d.device_type = Some(DeviceType::Tape);
            d.tape_density = 0x11;
            d.vendor.preset = Some(b"TANDBERG");
            d.product.preset = Some(b" TDC 3820");
            d.version.preset = Some(b"=00:");
        }
        // TAP-97, OQ-TAP-8: the formatted capacity of the drive's cartridge
        // in MiB, rounded down, and its density code. The TZ30 identifies
        // itself by device type qualifier 30h; the others report vendor
        // `DEC` and the model in DEC's product field layout.
        DevicePreset::Tz30 => {
            dec_tape(d, None, 90, 0x0A);
            d.type_modifier = 0x30;
        }
        DevicePreset::Tzk10 => dec_tape(d, Some(b"TZK10    (C) DEC"), 500, 0x11),
        DevicePreset::Tlz04 => dec_tape(d, Some(b"TLZ04    (C) DEC"), 1144, 0x13),
        DevicePreset::Tz85 => dec_tape(d, Some(b"TZ85     (C) DEC"), 2479, 0x17),
        DevicePreset::Tz86 => dec_tape(d, Some(b"TZ86     (C) DEC"), 5722, 0x18),
        DevicePreset::Tz87 => dec_tape(d, Some(b"TZ87     (C) DEC"), 9536, 0x19),
    }
}

/// A DEC tape drive preset (TAP-97): tape type, vendor `DEC` with
/// `product`, `TapeCapacityMB` and `TapeDensity`. The early-warning zone
/// keeps its default (OQ-TAP-7).
fn dec_tape(
    d: &mut DeviceSettings<'_>,
    product: Option<&'static [u8]>,
    capacity_mb: u32,
    density: u8,
) {
    d.device_type = Some(DeviceType::Tape);
    if product.is_some() {
        d.vendor.preset = Some(b"DEC");
        d.product.preset = product;
    }
    d.tape_capacity_mb = capacity_mb;
    d.tape_density = density;
}

fn read_system<'a, F: FnMut(Diagnostic<'a>)>(
    r: &mut Reader<'_, 'a, F>,
    s: &mut SystemSettings<'a>,
    board: Board,
) {
    if let Some(v) = r.raw("Quirks") {
        match parse_int(v).and_then(Quirks::from_key) {
            Some(q) => s.quirks = q,
            None => r.invalid("Quirks", v),
        }
    }
    r.set_int("SelectionDelay", 0..=255, &mut s.selection_delay);
    r.set_int("MaxSyncSpeed", 0..=255, &mut s.max_sync_speed);
    r.set_int("InitPreDelay", U32, &mut s.init_pre_delay_ms);
    r.set_int("InitPostDelay", U32, &mut s.init_post_delay_ms);
    r.bool("EnableUnitAttention", &mut s.enable_unit_attention);
    r.bool("EnableSCSI2", &mut s.enable_scsi2);
    r.bool("EnableSelLatch", &mut s.enable_sel_latch);
    r.bool("MapLunsToIDs", &mut s.map_luns_to_ids);
    r.bool("EnableParity", &mut s.enable_parity);
    r.bool("UseFATAllocSize", &mut s.use_fat_alloc_size);
    r.bool("EnableCDAudio", &mut s.enable_cd_audio);
    r.set_int("MaxVolume", 0..=100, &mut s.max_volume);
    r.bool("EnableUSBMassStorage", &mut s.enable_usb_mass_storage);
    r.set_int(
        "USBMassStorageWaitPeriod",
        U32,
        &mut s.usb_mass_storage_wait_period_ms,
    );
    r.bool(
        "USBMassStoragePresentImages",
        &mut s.usb_mass_storage_present_images,
    );
    r.bool("InvertStatusLED", &mut s.invert_status_led);
    r.bool("DisableStatusLED", &mut s.disable_status_led);
    if let Some(v) = r.str("SpeedGrade") {
        s.speed_grade = v;
    }
    if let Some(w) = r.int::<u8>("MaxBusWidth", 0..=255) {
        if w > board.max_width {
            (r.diag)(Diagnostic::BusWidthClamped {
                requested: w,
                max: board.max_width,
            });
        }
        s.max_bus_width = w.min(board.max_width);
    }
    r.set_int("PhaseChangeDelay", U32, &mut s.phase_change_delay_us);
    r.set_int("DataPhaseDelay", U32, &mut s.data_phase_delay_us);
    r.set_int("BusFreeDelay", U32, &mut s.bus_free_delay_us);
    const DIRS: [&str; 10] = [
        "Dir", "Dir1", "Dir2", "Dir3", "Dir4", "Dir5", "Dir6", "Dir7", "Dir8", "Dir9",
    ];
    for (slot, key) in s.dirs.iter_mut().zip(DIRS) {
        if let Some(v) = r.str(key) {
            *slot = Some(v);
        }
    }
    r.bool("Debug", &mut s.debug);
    let id_mask = if board.ids >= 16 { 0xFFFF } else { 0xFF };
    if let Some(m) = r.int::<i64>("DebugLogMask", 0..=i64::from(u32::MAX)) {
        s.debug_log_mask = (m & id_mask) as u16;
    }
    r.bool("DebugIgnoreBusyFree", &mut s.debug_ignore_busy_free);
    r.bool("DisableROMDrive", &mut s.disable_rom_drive);
    if let Some(id) = r.int("ROMDriveSCSIID", 0..=i64::from(board.ids) - 1) {
        s.rom_drive_scsi_id = Some(id);
    }
    r.bool("EnableToolbox", &mut s.enable_toolbox);
    if let Some(v) = r.str("ToolBoxSharedDir") {
        s.toolbox_shared_dir = v;
    }
    if let Some(v) = r.str("WiFiSSID") {
        if v.len() <= 32 {
            s.wifi_ssid = v;
        } else {
            r.invalid("WiFiSSID", v);
        }
    }
    if let Some(v) = r.str("WiFiPassword") {
        if v.len() <= 64 {
            s.wifi_password = v;
        } else {
            r.invalid("WiFiPassword", v);
        }
    }
    if let Some(v) = r.str("WiFiSecurity") {
        const MODES: [(&[u8], WifiSecurity); 4] = [
            (b"WPA2", WifiSecurity::Wpa2),
            (b"WPA2AES", WifiSecurity::Wpa2Aes),
            (b"WPA3", WifiSecurity::Wpa3),
            (b"WPA3WPA2", WifiSecurity::Wpa3Wpa2),
        ];
        s.wifi_security = match MODES.iter().find(|(n, _)| n.eq_ignore_ascii_case(v)) {
            Some(&(_, m)) => m,
            None => {
                (r.diag)(Diagnostic::UnknownWifiSecurity(v));
                WifiSecurity::Wpa2
            }
        };
    }
    if let Some(v) = r.str("WiFiMACAddress") {
        match parse_mac(v) {
            Some(m) => s.wifi_mac = Some(m),
            None => (r.diag)(Diagnostic::InvalidWifiMac(v)),
        }
    }
    r.bool("SCAModelLEDEnable", &mut s.sca_model_led_enable);
    r.bool("DisableI2C", &mut s.disable_i2c);

    let i = &mut s.initiator;
    r.bool("InitiatorMode", &mut i.mode);
    r.set_int("InitiatorID", 0..=i64::from(board.ids) - 1, &mut i.id);
    r.set_int("InitiatorMaxRetry", U32, &mut i.max_retry);
    if let Some(v) = r.raw("InitiatorUseRead10") {
        match parse_bool(v) {
            Some(b) => i.use_read10 = Some(b),
            None => r.invalid("InitiatorUseRead10", v),
        }
    }
    r.bool("InitiatorIdentify", &mut i.identify);
    r.bool("InitiatorVHD", &mut i.vhd);
    r.set_int("InitiatorImageHandling", 0..=2, &mut i.image_handling);
    r.bool("InitiatorParity", &mut i.parity);
    if let Some(w) = r.int("InitiatorBusWidth", 0..=1) {
        i.bus_width = Some(w);
    }
    r.bool("InitiatorMSC", &mut i.msc);
    r.set_int("InitiatorMSCInitDelay", U32, &mut i.msc_init_delay_ms);
    r.bool("InitiatorMSCDisablePrefetch", &mut i.msc_disable_prefetch);
    r.set_int(
        "InitiatorMSCPrefetchSectors",
        U32,
        &mut i.msc_prefetch_sectors,
    );
    r.set_int(
        "InitiatorMSCStatusInterval",
        U32,
        &mut i.msc_status_interval_ms,
    );
    r.bool("InitiatorMSCReadOnly", &mut i.msc_read_only);
}

/// Per-device keys of one section. `global` marks `[SCSI]`, whose identity
/// strings form the global layer.
fn read_device<'a, F: FnMut(Diagnostic<'a>)>(
    r: &mut Reader<'_, 'a, F>,
    d: &mut DeviceSettings<'a>,
    global: bool,
) {
    if let Some(v) = r.raw("Type") {
        match parse_int(v).and_then(DeviceType::from_key) {
            Some(t) => d.device_type = Some(t),
            None => r.invalid("Type", v),
        }
    }
    r.set_int("TypeModifier", 0..=0x7F, &mut d.type_modifier);
    for (key, field) in [
        ("Vendor", &mut d.vendor),
        ("Product", &mut d.product),
        ("Version", &mut d.version),
        ("Serial", &mut d.serial),
    ] {
        if let Some(v) = r.str(key) {
            if global {
                field.global = Some(v);
            } else {
                field.device = Some(v);
            }
        }
    }
    r.bool("RightAlignStrings", &mut d.right_align_strings);
    r.bool("NameFromImage", &mut d.name_from_image);
    let block_sizes = i64::from(*BLOCK_SIZES.start())..=i64::from(*BLOCK_SIZES.end());
    if let Some(b) = r.int("BlockSize", block_sizes) {
        d.block_size = Some(b);
    }
    if let Some(n) = r.int("SectorsPerTrack", 1..=255) {
        d.sectors_per_track = Some(n);
    }
    if let Some(n) = r.int("HeadsPerCylinder", 1..=255) {
        d.heads_per_cylinder = Some(n);
    }
    r.set_int("PrefetchBytes", U32, &mut d.prefetch_bytes);
    if let Some(v) = r.str("ImgDir") {
        d.img_dir = Some(v);
    }
    const IMGS: [&str; 10] = [
        "IMG0", "IMG1", "IMG2", "IMG3", "IMG4", "IMG5", "IMG6", "IMG7", "IMG8", "IMG9",
    ];
    for (slot, key) in d.images.iter_mut().zip(IMGS) {
        if let Some(v) = r.str(key) {
            *slot = Some(v);
        }
    }
    r.set_int("EjectButton", 0..=3, &mut d.eject_button);
    r.set_int("EjectBlinkTimes", U32, &mut d.eject_blink_times);
    r.set_int("EjectBlinkPeriod", U32, &mut d.eject_blink_period_ms);
    r.set_int("CDAVolume", 0..=255, &mut d.cda_volume);
    r.bool("ReinsertCDOnInquiry", &mut d.reinsert_cd_on_inquiry);
    r.bool("ReinsertAfterEject", &mut d.reinsert_after_eject);
    r.bool("StartEjected", &mut d.start_ejected);
    r.bool("DisableMacSanityCheck", &mut d.disable_mac_sanity_check);
    r.set_int("SectorSDBegin", 0..=i64::MAX, &mut d.sector_sd_begin);
    r.set_int("SectorSDEnd", 0..=i64::MAX, &mut d.sector_sd_end);
    r.set_int("VendorExtensions", U32, &mut d.vendor_extensions);
    r.set_int("TapeCapacityMB", U32, &mut d.tape_capacity_mb);
    if let Some(kb) = r.int("TapeEarlyWarningKB", U32) {
        d.tape_early_warning_kb = Some(kb);
    }
    r.bool("TapeCreateVolumes", &mut d.tape_create_volumes);
    if let Some(n) = r.int::<u8>("MaxSyncSpeed", 0..=255) {
        d.max_sync_speed = Some(n);
    }
    r.set_int("TapeDensity", 0..=255, &mut d.tape_density);
    r.set_int(
        "InitiatorStartSector",
        0..=i64::MAX,
        &mut d.initiator_start_sector,
    );
}

/// `xx:xx:xx:xx:xx:xx` (CFG-020).
fn parse_mac(v: &[u8]) -> Option<[u8; 6]> {
    let mut mac = [0u8; 6];
    let mut parts = v.split(|&b| b == b':');
    for byte in &mut mac {
        let p = parts.next()?;
        if p.len() != 2 {
            return None;
        }
        let s = core::str::from_utf8(p).ok()?;
        *byte = u8::from_str_radix(s, 16).ok()?;
    }
    parts.next().is_none().then_some(mac)
}
