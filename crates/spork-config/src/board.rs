//! The board configuration (BCF-10 to BCF-66): its tables and keys with
//! their factory defaults, reading it from `spork-board.toml` text,
//! the effective values with their sources, the board's part of the card
//! settings (BCF-30 to BCF-34), and the texts of export, import and the
//! console (`:board`).
//!
//! [`BoardConfig`] holds the keys set on the board as owned values, so it
//! outlives the text it was read from; the text itself stays in flash
//! (`board_flash`) and is edited with `toml_edit`.

use core::fmt::{self, Write};

use heapless::Vec;

use crate::image_name::BLOCK_SIZES;
use crate::scf::{closest, parse_ipv4, size_bytes};
use crate::settings::{CardMode, Diagnostic, SystemSettings, WifiSecurity, parse_mac, same_name};
use crate::toml::{self, Document, Value};

/// Facts of the board the configuration is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hw {
    /// Number of SCSI IDs.
    pub ids: u8,
    /// Bytes of the RAM disk buffer (BCF-41).
    pub ramdisk_max: u32,
}

/// Value type of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A SCSI ID of the board.
    Id,
    /// A size (SCF-12) in bytes, from `min` to `max`.
    Size {
        min: u32,
        max: u32,
    },
    /// A whole number from `min` to `max`.
    Count {
        min: u32,
        max: u32,
    },
    /// A block size in the OQ-DSK-1 range.
    BlockSize,
    Bool,
    /// A string of at most `max` bytes; with `hostname`, letters, digits
    /// and `-`, not empty.
    Str {
        max: usize,
        hostname: bool,
    },
    Ipv4,
    Mac,
    /// One of the names, compared with [`same_name`].
    Name(&'static [&'static str]),
    /// A POSIX TZ string (PLT-197).
    Tz,
    /// Exactly this many hexadecimal digits.
    Hex(usize),
    /// Up to [`SERVERS_MAX`] host names or IPv4 addresses: a TOML array
    /// of strings, or one string with the names apart by spaces or
    /// commas (BCF-81a). Kept as written, at most 64 bytes.
    Servers,
}

/// The most servers of a [`Kind::Servers`] key.
pub const SERVERS_MAX: usize = 4;

/// The names of a [`Kind::Servers`] value as kept: the separators of the
/// array or list fall away.
pub fn server_names(s: &[u8]) -> impl Iterator<Item = &[u8]> {
    s.split(|b| matches!(b, b' ' | b',' | b'[' | b']' | b'"' | b'\'' | b'\t'))
        .filter(|n| !n.is_empty())
}

/// A host name or IPv4 address of a server: letters, digits, `-` and `.`,
/// at most 63 bytes.
fn server_name_ok(n: &[u8]) -> bool {
    !n.is_empty()
        && n.len() <= 63
        && n.iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
}

/// A server list `s`, as kept: every name valid, at most [`SERVERS_MAX`].
fn servers_ok(s: &[u8]) -> bool {
    s.len() <= 64 && server_names(s).count() <= SERVERS_MAX && server_names(s).all(server_name_ok)
}

/// One key of the board configuration (BCF-21, BCF-22).
#[derive(Debug)]
pub struct KeyDef {
    pub table: &'static str,
    pub key: &'static str,
    /// `table.key`, for messages and the console.
    pub name: &'static str,
    pub kind: Kind,
    /// Exported only on request (BCF-62), shown as `[set]`.
    pub secret: bool,
}

const RAMDISK_TYPES: &[&str] = &["fixed", "removable"];
const WIFI_SECURITY: &[&str] = &["wpa2", "wpa2-aes", "wpa3", "wpa3-wpa2"];
/// Bus reset sensing modes of the v2 Desktop board (BRD-1a).
pub const RESET_SENSING: &[&str] = &["shared", "gpio17", "off"];

macro_rules! keys {
    ($($v:ident: $t:literal $k:literal $kind:expr, $secret:literal;)*) => {
        /// The keys, in the order of [`KEYS`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Key { $($v),* }

        /// Every key, in table order.
        pub static KEYS: [KeyDef; Key::COUNT] = [
            $(KeyDef { table: $t, key: $k, name: concat!($t, ".", $k), kind: $kind, secret: $secret }),*
        ];

        impl Key {
            pub const ALL: [Key; Key::COUNT] = [$(Key::$v),*];
        }
    };
}

keys! {
    RamdiskId: "ramdisk" "id" Kind::Id, false;
    RamdiskSize: "ramdisk" "size" Kind::Size { min: 1, max: u32::MAX }, false;
    RamdiskType: "ramdisk" "type" Kind::Name(RAMDISK_TYPES), false;
    RamdiskBlockSize: "ramdisk" "block-size" Kind::BlockSize, false;
    PassthroughEnabled: "passthrough" "enabled" Kind::Bool, false;
    PassthroughId: "passthrough" "id" Kind::Id, false;
    PassthroughReadOnly: "passthrough" "read-only" Kind::Bool, false;
    WebEnabled: "web" "enabled" Kind::Bool, false;
    WebUsb: "web" "usb" Kind::Bool, false;
    WebHostname: "web" "hostname" Kind::Str { max: 32, hostname: true }, false;
    WebUsbAddress: "web" "usb-address" Kind::Ipv4, false;
    WebPassword: "web" "password" Kind::Str { max: 64, hostname: false }, true;
    WebWifiAddress: "web" "wifi-address" Kind::Ipv4, false;
    WebWifiNetmask: "web" "wifi-netmask" Kind::Ipv4, false;
    WebWifiGateway: "web" "wifi-gateway" Kind::Ipv4, false;
    WebUpdateCheck: "web" "update-check" Kind::Bool, false;
    WebUpdateFeed: "web" "update-feed" Kind::Str { max: 64, hostname: false }, false;
    WebUpdateId: "web" "update-id" Kind::Hex(16), false;
    WebAllowUnsignedFirmware: "web" "allow-unsigned-firmware" Kind::Bool, false;
    WebHelpUrl: "web" "help-url" Kind::Str { max: 64, hostname: false }, false;
    WifiSsid: "wifi" "ssid" Kind::Str { max: 32, hostname: false }, false;
    WifiPassword: "wifi" "password" Kind::Str { max: 64, hostname: false }, true;
    WifiSecurity: "wifi" "security" Kind::Name(WIFI_SECURITY), false;
    WifiMac: "wifi" "mac-address" Kind::Mac, false;
    ResetSensing: "board" "reset-sensing" Kind::Name(RESET_SENSING), false;
    ExportOnChange: "board" "export-on-change" Kind::Bool, false;
    InvertStatusLed: "system" "invert-status-led" Kind::Bool, false;
    DisableStatusLed: "system" "disable-status-led" Kind::Bool, false;
    ScaModelLedEnable: "system" "sca-model-led-enable" Kind::Bool, false;
    Debug: "system" "debug" Kind::Bool, false;
    SpeedGrade: "system" "speed-grade" Kind::Str { max: 16, hostname: false }, false;
    DisableI2c: "system" "disable-i2c" Kind::Bool, false;
    EnableFrontPanel: "system" "enable-front-panel" Kind::Bool, false;
    EnableUsbMassStorage: "system" "enable-usb-mass-storage" Kind::Bool, false;
    TimeZone: "time" "timezone" Kind::Tz, false;
    TimeFromBrowser: "time" "from-browser" Kind::Bool, false;
    TimeNtpServers: "time" "ntp-servers" Kind::Servers, false;
    InitiatorAutoImage: "initiator" "auto-image" Kind::Bool, false;
    LogTimeOfDay: "log" "time-of-day" Kind::Bool, false;
    LogFileSize: "log" "file-size" Kind::Size { min: 64 << 10, max: 1 << 30 }, false;
    LogKeep: "log" "keep" Kind::Count { min: 1, max: 20 }, false;
}

impl Key {
    pub const COUNT: usize = 41;

    pub fn def(self) -> &'static KeyDef {
        &KEYS[self as usize]
    }

    /// The key `table.key`.
    pub fn find(table: &[u8], key: &[u8]) -> Option<Key> {
        Key::ALL
            .into_iter()
            .find(|k| k.def().table.as_bytes() == table && k.def().key.as_bytes() == key)
    }

    /// The key of a dotted name `table.key`.
    pub fn named(name: &[u8]) -> Option<Key> {
        let dot = name.iter().position(|&b| b == b'.')?;
        Key::find(&name[..dot], &name[dot + 1..])
    }

    /// The slot of a string key in [`BoardConfig`].
    fn str_slot(self) -> Option<usize> {
        Some(match self {
            Key::WebHostname => 0,
            Key::WebPassword => 1,
            Key::WifiSsid => 2,
            Key::WifiPassword => 3,
            Key::SpeedGrade => 4,
            Key::TimeZone => 5,
            Key::WebUpdateFeed => 6,
            Key::WebUpdateId => 7,
            Key::TimeNtpServers => 8,
            Key::WebHelpUrl => 9,
            _ => return None,
        })
    }
}

/// The tables of BCF-11.
pub static TABLES: [&str; 9] = [
    "ramdisk",
    "passthrough",
    "web",
    "wifi",
    "board",
    "system",
    "time",
    "log",
    "initiator",
];

/// A key's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Val<'a> {
    Int(u32),
    Bool(bool),
    Str(&'a [u8]),
    Ip([u8; 4]),
    Mac([u8; 6]),
    /// Index into the key's names.
    Name(u8),
}

/// A value without the string data, which [`BoardConfig`] keeps apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Small {
    Int(u32),
    Bool(bool),
    Str,
    Ip([u8; 4]),
    Mac([u8; 6]),
    Name(u8),
}

/// The keys set on the board. Keys not set take their factory defaults
/// (BCF-20, [`default_value`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardConfig {
    vals: [Option<Small>; Key::COUNT],
    strs: [Vec<u8, 64>; 10],
}

impl Default for BoardConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardConfig {
    /// No key set: the factory defaults (BCF-20).
    pub const fn new() -> Self {
        BoardConfig {
            vals: [None; Key::COUNT],
            strs: [const { Vec::new() }; 10],
        }
    }
}

/// The update feed of the project's releases (PLT-119, OQ-PLT-19).
pub const UPDATE_FEED: &str = "https://updates.netzhansa.com/scsi-spork/releases.json";

/// The support service "Get help" opens (WEB-180).
pub const HELP_URL: &str = "https://scsi-spork.classic-computing.de/";

/// The factory default of `k` (BCF-20, BCF-21); `None` for keys without
/// one (the RAM disk ID, static addresses, the MAC address).
pub fn default_value(k: Key, hw: Hw) -> Option<Val<'static>> {
    use Key::*;
    Some(match k {
        RamdiskId | WebWifiAddress | WebWifiNetmask | WebWifiGateway | WifiMac => return None,
        // Unset until the opt-in question is answered (WEB-172i, WEB-172j).
        WebUpdateCheck | WebUpdateId => return None,
        // The card mode decides (INI-005, `initiator_auto_image`).
        InitiatorAutoImage => return None,
        WebUpdateFeed => Val::Str(UPDATE_FEED.as_bytes()),
        WebHelpUrl => Val::Str(HELP_URL.as_bytes()),
        RamdiskSize => Val::Int(hw.ramdisk_max),
        RamdiskType | WifiSecurity | ResetSensing => Val::Name(0),
        RamdiskBlockSize => Val::Int(512),
        PassthroughEnabled | PassthroughReadOnly => Val::Bool(false),
        PassthroughId => Val::Int(1),
        WebEnabled | WebUsb | ExportOnChange | EnableUsbMassStorage | TimeFromBrowser => {
            Val::Bool(true)
        }
        TimeZone => Val::Str(b"UTC0"),
        TimeNtpServers => Val::Str(b""),
        LogTimeOfDay => Val::Bool(false),
        LogFileSize => Val::Int(16 << 20),
        LogKeep => Val::Int(3),
        WebHostname => Val::Str(b"spork"),
        WebUsbAddress => Val::Ip([10, 83, 0, 1]),
        WebPassword | WifiSsid | WifiPassword => Val::Str(b""),
        SpeedGrade => Val::Str(b"Default"),
        InvertStatusLed
        | DisableStatusLed
        | ScaModelLedEnable
        | Debug
        | DisableI2c
        | EnableFrontPanel
        | WebAllowUnsignedFirmware => Val::Bool(false),
    })
}

/// Why a value is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad<'a> {
    /// Wrong type or out of range.
    Value,
    /// A name the key does not know, with the closest one.
    Name(&'a [u8], Option<&'static str>),
}

/// Checks a TOML value for key `k`.
pub fn check<'a>(k: Key, v: Value<'a>, hw: Hw) -> Result<Val<'a>, Bad<'a>> {
    let d = k.def();
    match (d.kind, v) {
        (Kind::Id, Value::Int(n)) if (0..i64::from(hw.ids)).contains(&n) => Ok(Val::Int(n as u32)),
        (Kind::Size { min, max }, v) => match size_bytes(v) {
            Some(n) if (i64::from(min)..=i64::from(max)).contains(&n) => Ok(Val::Int(n as u32)),
            _ => Err(Bad::Value),
        },
        (Kind::Count { min, max }, Value::Int(n))
            if (i64::from(min)..=i64::from(max)).contains(&n) =>
        {
            Ok(Val::Int(n as u32))
        }
        (Kind::BlockSize, Value::Int(n))
            if n > 0 && BLOCK_SIZES.contains(&(n as u32)) && (n as u32).is_power_of_two() =>
        {
            Ok(Val::Int(n as u32))
        }
        (Kind::Bool, Value::Bool(b)) => Ok(Val::Bool(b)),
        (Kind::Str { max, hostname }, Value::Str(s)) => {
            let ok = s.len() <= max
                && (!hostname
                    || (!s.is_empty()
                        && s.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')));
            if ok { Ok(Val::Str(s)) } else { Err(Bad::Value) }
        }
        (Kind::Ipv4, Value::Str(s)) => parse_ipv4(s).map(Val::Ip).ok_or(Bad::Value),
        (Kind::Mac, Value::Str(s)) => parse_mac(s).map(Val::Mac).ok_or(Bad::Value),
        (Kind::Tz, Value::Str(s)) if s.len() <= 64 && spork_time::Tz::parse(s).is_some() => {
            Ok(Val::Str(s))
        }
        (Kind::Hex(n), Value::Str(s)) if s.len() == n && s.iter().all(u8::is_ascii_hexdigit) => {
            Ok(Val::Str(s))
        }
        (Kind::Servers, Value::Str(s)) if servers_ok(s) => Ok(Val::Str(s)),
        (Kind::Servers, Value::Array(a))
            if a.iter()
                .all(|(v, _)| matches!(v, Value::Str(n) if server_name_ok(n)))
                && servers_ok(a.text()) =>
        {
            Ok(Val::Str(a.text()))
        }
        (Kind::Name(names), Value::Str(s)) => {
            match names.iter().position(|n| same_name(n.as_bytes(), s)) {
                Some(i) => Ok(Val::Name(i as u8)),
                None => Err(Bad::Name(s, closest(s, names.iter().copied()))),
            }
        }
        _ => Err(Bad::Value),
    }
}

impl<'a> Bad<'a> {
    /// The diagnostic of a refused value of `k` at `line`.
    pub fn diagnostic(self, k: Key, line: u32) -> Diagnostic<'a> {
        match self {
            Bad::Value => Diagnostic::BadValue {
                line,
                key: k.def().name,
            },
            Bad::Name(name, closest) => Diagnostic::UnknownName {
                line,
                key: k.def().name,
                name,
                closest,
            },
        }
    }
}

/// The value is too long for its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong;

/// Every TOML entry of a board configuration document, checked: the key
/// with its value and line, or a diagnostic. Duplicates are reported and
/// left out (the first value counts).
fn entries<'a>(
    doc: &Document<'a>,
    hw: Hw,
    mut each: impl FnMut(Result<(Key, Val<'a>, u32), Diagnostic<'a>>),
) {
    let mut seen = [false; Key::COUNT];
    let mut last_unknown: Option<&'a [u8]> = None;
    for e in doc.entries() {
        let line = doc.line(e.pos);
        let segs = e.path.segments();
        if e.array_table || segs.len() == 1 {
            each(Err(Diagnostic::UnknownKey {
                line,
                table: "top level",
                key: segs[0],
                closest: closest(segs[0], TABLES.iter().copied()),
            }));
            continue;
        }
        let Some(table) = TABLES.iter().find(|t| t.as_bytes() == segs[0]) else {
            if last_unknown != Some(segs[0]) {
                last_unknown = Some(segs[0]);
                each(Err(Diagnostic::UnknownTable {
                    line,
                    name: segs[0],
                    closest: closest(segs[0], TABLES.iter().copied()),
                }));
            }
            continue;
        };
        let key = (segs.len() == 2)
            .then(|| Key::find(segs[0], segs[1]))
            .flatten();
        let Some(k) = key else {
            each(Err(Diagnostic::UnknownKey {
                line,
                table,
                key: segs[1],
                closest: closest(
                    segs[1],
                    KEYS.iter().filter(|d| d.table == *table).map(|d| d.key),
                ),
            }));
            continue;
        };
        if core::mem::replace(&mut seen[k as usize], true) {
            each(Err(Diagnostic::DuplicateKey {
                line,
                key: k.def().name,
            }));
            continue;
        }
        each(
            check(k, e.value, hw)
                .map(|v| (k, v, line))
                .map_err(|b| b.diagnostic(k, line)),
        );
    }
}

impl BoardConfig {
    /// The board configuration of a `spork-board.toml` document (BCF-10
    /// to BCF-12). Unknown tables and keys and invalid values go to
    /// `diag` and are left out.
    pub fn from_toml<'a>(doc: &Document<'a>, hw: Hw, mut diag: impl FnMut(Diagnostic<'a>)) -> Self {
        let mut c = BoardConfig::default();
        entries(doc, hw, |r| match r {
            Ok((k, v, _)) => {
                if c.set(k, v).is_err() {
                    diag(Diagnostic::BadValue {
                        line: 0,
                        key: k.def().name,
                    });
                }
            }
            Err(d) => diag(d),
        });
        c.check_static_address(&mut diag);
        c
    }

    /// The static WiFi address needs all three keys (WEB-30); otherwise
    /// they are reported and dropped.
    fn check_static_address<'a>(&mut self, diag: &mut impl FnMut(Diagnostic<'a>)) {
        let keys = [
            Key::WebWifiAddress,
            Key::WebWifiNetmask,
            Key::WebWifiGateway,
        ];
        let n = keys.iter().filter(|&&k| self.is_set(k)).count();
        if n != 0 && n != 3 {
            diag(Diagnostic::IncompleteStaticAddress);
            for k in keys {
                self.unset(k);
            }
        }
    }

    /// The value set on the board for `k`.
    pub fn get(&self, k: Key) -> Option<Val<'_>> {
        Some(match self.vals[k as usize]? {
            Small::Int(n) => Val::Int(n),
            Small::Bool(b) => Val::Bool(b),
            Small::Str => Val::Str(&self.strs[k.str_slot()?]),
            Small::Ip(a) => Val::Ip(a),
            Small::Mac(m) => Val::Mac(m),
            Small::Name(i) => Val::Name(i),
        })
    }

    pub fn is_set(&self, k: Key) -> bool {
        self.vals[k as usize].is_some()
    }

    /// What `web.update-id` needs to follow `web.update-check` (WEB-172j):
    /// `Some(true)` a new id (the check is on without one), `Some(false)`
    /// its removal (the check is off with one), `None` nothing.
    pub fn update_id_due(&self) -> Option<bool> {
        let on = self.get(Key::WebUpdateCheck) == Some(Val::Bool(true));
        match (on, self.is_set(Key::WebUpdateId)) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }

    /// The effective value of `k`: set on the board, else its default.
    pub fn value(&self, k: Key, hw: Hw) -> Option<Val<'_>> {
        self.get(k).or_else(|| default_value(k, hw))
    }

    /// Sets `k` to `v`, which [`check`] has accepted for it.
    pub fn set(&mut self, k: Key, v: Val<'_>) -> Result<(), TooLong> {
        let small = match v {
            Val::Int(n) => Small::Int(n),
            Val::Bool(b) => Small::Bool(b),
            Val::Str(s) => {
                let slot = k.str_slot().ok_or(TooLong)?;
                let max = match k.def().kind {
                    Kind::Str { max, .. } => max,
                    Kind::Tz | Kind::Servers => 64,
                    Kind::Hex(n) => n,
                    _ => 0,
                };
                if s.len() > max {
                    return Err(TooLong);
                }
                self.strs[slot] = Vec::from_slice(s).map_err(|_| TooLong)?;
                Small::Str
            }
            Val::Ip(a) => Small::Ip(a),
            Val::Mac(m) => Small::Mac(m),
            Val::Name(i) => Small::Name(i),
        };
        self.vals[k as usize] = Some(small);
        Ok(())
    }

    /// Returns `k` to its default.
    pub fn unset(&mut self, k: Key) {
        self.vals[k as usize] = None;
        if let Some(slot) = k.str_slot() {
            self.strs[slot].clear();
        }
    }

    /// Copies `k` from `other`, set or not.
    pub fn copy_key(&mut self, other: &BoardConfig, k: Key) {
        match other.get(k) {
            Some(v) => {
                let _ = self.set(k, v);
            }
            None => self.unset(k),
        }
    }

    /// Number of keys set (BCF-90).
    pub fn count(&self) -> usize {
        self.vals.iter().flatten().count()
    }

    fn bool(&self, k: Key, hw: Hw) -> bool {
        matches!(self.value(k, hw), Some(Val::Bool(true)))
    }

    fn int(&self, k: Key, hw: Hw) -> Option<u32> {
        match self.value(k, hw)? {
            Val::Int(n) => Some(n),
            _ => None,
        }
    }

    fn name(&self, k: Key, hw: Hw) -> u8 {
        match self.value(k, hw) {
            Some(Val::Name(i)) => i,
            _ => 0,
        }
    }

    fn str(&self, k: Key, hw: Hw) -> &[u8] {
        match self.get(k) {
            Some(Val::Str(s)) => s,
            _ => match default_value(k, hw) {
                Some(Val::Str(s)) => s,
                _ => b"",
            },
        }
    }

    /// The RAM disk (BCF-40, BCF-41), `None` without `[ramdisk] id`.
    pub fn ramdisk(&self, hw: Hw) -> Option<RamDisk> {
        let id = self.int(Key::RamdiskId, hw)? as u8;
        let block_size = self.int(Key::RamdiskBlockSize, hw).unwrap_or(512);
        let want = self.int(Key::RamdiskSize, hw).unwrap_or(hw.ramdisk_max);
        let clamped = want > hw.ramdisk_max;
        let bytes = want.min(hw.ramdisk_max);
        let whole = (bytes / block_size * block_size).max(block_size.min(hw.ramdisk_max));
        Some(RamDisk {
            id,
            bytes: whole,
            block_size,
            removable: self.name(Key::RamdiskType, hw) == 1,
            clamped,
            rounded: whole != bytes,
        })
    }

    /// SD card passthrough (BCF-45, BCF-46).
    pub fn passthrough(&self, hw: Hw) -> Passthrough {
        Passthrough {
            enabled: self.bool(Key::PassthroughEnabled, hw),
            id: self.int(Key::PassthroughId, hw).unwrap_or(1) as u8,
            read_only: self.bool(Key::PassthroughReadOnly, hw),
        }
    }

    /// `[board] export-on-change` (BCF-61).
    pub fn export_on_change(&self, hw: Hw) -> bool {
        self.bool(Key::ExportOnChange, hw)
    }

    /// `[time] timezone` (PLT-197); UTC when unset.
    pub fn time_zone(&self) -> spork_time::Tz {
        match self.get(Key::TimeZone) {
            Some(Val::Str(s)) => spork_time::Tz::parse(s).unwrap_or(spork_time::Tz::UTC),
            _ => spork_time::Tz::UTC,
        }
    }

    /// `[time] ntp-servers` (PLT-192): the configured servers, none when
    /// the list is empty.
    pub fn ntp_servers(&self) -> impl Iterator<Item = &[u8]> {
        let s: &[u8] = match self.get(Key::TimeNtpServers) {
            Some(Val::Str(s)) => s,
            _ => b"",
        };
        server_names(s)
    }

    /// `[time] from-browser` (PLT-191a).
    pub fn time_from_browser(&self, hw: Hw) -> bool {
        self.bool(Key::TimeFromBrowser, hw)
    }

    /// Initiator mode images every device without being asked (INI-005):
    /// `[initiator] auto-image`, and while it is unset, with a card in
    /// compatible mode.
    pub fn initiator_auto_image(&self, mode: CardMode) -> bool {
        match self.get(Key::InitiatorAutoImage) {
            Some(Val::Bool(on)) => on,
            _ => !mode.is_native(),
        }
    }

    /// `[log] time-of-day` (PLT-071).
    pub fn log_time_of_day(&self, hw: Hw) -> bool {
        self.bool(Key::LogTimeOfDay, hw)
    }

    /// `[log] file-size` in bytes (PLT-072).
    pub fn log_file_size(&self, hw: Hw) -> u32 {
        self.int(Key::LogFileSize, hw).unwrap_or(16 << 20)
    }

    /// `[log] keep`: the older logs kept (PLT-072).
    pub fn log_keep(&self, hw: Hw) -> u32 {
        self.int(Key::LogKeep, hw).unwrap_or(3)
    }

    /// `[board] reset-sensing`: an index into [`RESET_SENSING`].
    pub fn reset_sensing(&self, hw: Hw) -> u8 {
        self.name(Key::ResetSensing, hw)
    }

    /// `[web] enabled` and `[web] usb` (WEB-1, WEB-20).
    pub fn web_enabled(&self, hw: Hw) -> (bool, bool) {
        (self.bool(Key::WebEnabled, hw), self.bool(Key::WebUsb, hw))
    }

    /// The board has a WiFi network (BCF-32).
    pub fn has_wifi(&self) -> bool {
        matches!(self.get(Key::WifiSsid), Some(Val::Str(s)) if !s.is_empty())
    }

    /// The key this configuration must not take over `current` because
    /// the RAM disk and WiFi share one buffer (BCF-48, BCF-49): with both
    /// `[ramdisk] id` and `[wifi] ssid` set, the one `current` lacks, or
    /// `[ramdisk] id` when `current` has neither or both.
    pub fn shared_buffer_conflict(&self, current: &BoardConfig) -> Option<Key> {
        if !self.is_set(Key::RamdiskId) || !self.has_wifi() {
            return None;
        }
        Some(if current.is_set(Key::RamdiskId) && !current.has_wifi() {
            Key::WifiSsid
        } else {
            Key::RamdiskId
        })
    }

    /// The WiFi network in effect (BCF-32): the board's, else the card's
    /// WiFi keys with the board's web interface settings; `None` without
    /// an SSID on either.
    pub fn wifi_or_card<'a>(&'a self, card: Option<&'a CardWifi>, hw: Hw) -> Option<WifiLink<'a>> {
        if let Some(l) = self.wifi(hw) {
            return Some(l);
        }
        let card = card.filter(|c| !c.ssid.is_empty())?;
        Some(WifiLink {
            ssid: &card.ssid,
            passphrase: &card.password,
            security: card
                .security
                .and_then(|i| WifiSecurity::TOML_NAMES.get(usize::from(i)))
                .map_or(WifiSecurity::Wpa2, |n| n.1),
            mac: card.mac,
            hostname: self.str(Key::WebHostname, hw),
            web_password: self.str(Key::WebPassword, hw),
            web_enabled: self.bool(Key::WebEnabled, hw),
            static_address: match (
                self.get(Key::WebWifiAddress),
                self.get(Key::WebWifiNetmask),
                self.get(Key::WebWifiGateway),
            ) {
                (Some(Val::Ip(a)), Some(Val::Ip(m)), Some(Val::Ip(g))) => Some([a, m, g]),
                _ => None,
            },
        })
    }

    /// The board's WiFi network and the web interface's settings on it
    /// (BCF-50, BCF-52, WEB-30, WEB-32), `None` without `[wifi] ssid`.
    pub fn wifi(&self, hw: Hw) -> Option<WifiLink<'_>> {
        if !self.has_wifi() {
            return None;
        }
        Some(WifiLink {
            ssid: self.str(Key::WifiSsid, hw),
            passphrase: self.str(Key::WifiPassword, hw),
            security: WifiSecurity::TOML_NAMES[usize::from(self.name(Key::WifiSecurity, hw))].1,
            mac: match self.get(Key::WifiMac) {
                Some(Val::Mac(m)) => Some(m),
                _ => None,
            },
            hostname: self.str(Key::WebHostname, hw),
            web_password: self.str(Key::WebPassword, hw),
            web_enabled: self.bool(Key::WebEnabled, hw),
            static_address: match (
                self.get(Key::WebWifiAddress),
                self.get(Key::WebWifiNetmask),
                self.get(Key::WebWifiGateway),
            ) {
                (Some(Val::Ip(a)), Some(Val::Ip(m)), Some(Val::Ip(g))) => Some([a, m, g]),
                _ => None,
            },
        })
    }

    /// Sets the board's values in the card settings `s`, right after the
    /// built-in defaults (CFG-010 step 1, BCF-31): the defaults of BCF-22,
    /// the network (BCF-50) and, when the board has one, the WiFi network
    /// (BCF-32).
    pub fn apply<'a>(&'a self, s: &mut SystemSettings<'a>, hw: Hw) {
        let b = |k: Key, out: &mut bool| {
            if let Some(Val::Bool(v)) = self.get(k) {
                *out = v;
            }
        };
        b(Key::InvertStatusLed, &mut s.invert_status_led);
        b(Key::DisableStatusLed, &mut s.disable_status_led);
        b(Key::ScaModelLedEnable, &mut s.sca_model_led_enable);
        b(Key::Debug, &mut s.debug);
        b(Key::DisableI2c, &mut s.disable_i2c);
        b(Key::EnableUsbMassStorage, &mut s.enable_usb_mass_storage);
        if let Some(Val::Str(g)) = self.get(Key::SpeedGrade) {
            s.speed_grade = g;
        }
        s.web.hostname = self.str(Key::WebHostname, hw);
        s.web.password = self.str(Key::WebPassword, hw);
        if let Some(Val::Ip(a)) = self.value(Key::WebUsbAddress, hw) {
            s.web.usb_address = a;
        }
        s.web.wifi_static = match (
            self.get(Key::WebWifiAddress),
            self.get(Key::WebWifiNetmask),
            self.get(Key::WebWifiGateway),
        ) {
            (Some(Val::Ip(a)), Some(Val::Ip(m)), Some(Val::Ip(g))) => Some([a, m, g]),
            _ => None,
        };
        if self.has_wifi() {
            s.wifi_ssid = self.str(Key::WifiSsid, hw);
            s.wifi_password = self.str(Key::WifiPassword, hw);
            s.wifi_security =
                WifiSecurity::TOML_NAMES[usize::from(self.name(Key::WifiSecurity, hw))].1;
            s.wifi_mac = match self.get(Key::WifiMac) {
                Some(Val::Mac(m)) => Some(m),
                _ => None,
            };
        }
    }

    /// Copies the card's WiFi keys into the board configuration
    /// (`:wifi-from-card`, BCF-82); false when the card has no SSID.
    pub fn wifi_from_card(&mut self, card: &CardWifi) -> bool {
        if card.ssid.is_empty() {
            return false;
        }
        let _ = self.set(Key::WifiSsid, Val::Str(&card.ssid));
        let _ = self.set(Key::WifiPassword, Val::Str(&card.password));
        match card.security {
            Some(i) => {
                let _ = self.set(Key::WifiSecurity, Val::Name(i));
            }
            None => self.unset(Key::WifiSecurity),
        }
        match card.mac {
            Some(m) => {
                let _ = self.set(Key::WifiMac, Val::Mac(m));
            }
            None => self.unset(Key::WifiMac),
        }
        true
    }
}

/// The RAM disk the board presents (BCF-40, BCF-41).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RamDisk {
    pub id: u8,
    /// Capacity, a whole number of blocks.
    pub bytes: u32,
    pub block_size: u32,
    pub removable: bool,
    /// `size` was larger than the buffer, which is used instead.
    pub clamped: bool,
    /// `size` was rounded down to whole blocks.
    pub rounded: bool,
}

impl RamDisk {
    /// ID, size, type and block size: a change of one of them starts a
    /// new disk (BCF-42).
    pub fn shape(&self) -> (u8, u32, u32, bool) {
        (self.id, self.bytes, self.block_size, self.removable)
    }
}

/// The board's WiFi network with the web interface's keys for it
/// (BCF-21, BCF-52).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WifiLink<'a> {
    pub ssid: &'a [u8],
    /// Empty for an open network (NET-6).
    pub passphrase: &'a [u8],
    pub security: WifiSecurity,
    /// `[wifi] mac-address`; `None` keeps the module's own address.
    pub mac: Option<[u8; 6]>,
    /// DHCP and mDNS host name (WEB-30, WEB-40).
    pub hostname: &'a [u8],
    /// Empty turns the web server over WiFi off (WEB-32).
    pub web_password: &'a [u8],
    /// `[web] enabled` (WEB-1).
    pub web_enabled: bool,
    /// Address, netmask and gateway; `None` for DHCP (WEB-30).
    pub static_address: Option<[[u8; 4]; 3]>,
}

impl WifiLink<'_> {
    /// The web server listens on WiFi (WEB-32).
    pub fn serves_web(&self) -> bool {
        self.web_enabled && !self.web_password.is_empty()
    }
}

/// SD card passthrough (BCF-45, BCF-46).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Passthrough {
    pub enabled: bool,
    pub id: u8,
    pub read_only: bool,
}

/// The WiFi keys of the card configuration, kept for `:wifi-from-card`
/// (BCF-32, BCF-82).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardWifi {
    pub ssid: Vec<u8, 32>,
    pub password: Vec<u8, 64>,
    /// Index into the `[wifi] security` names.
    pub security: Option<u8>,
    pub mac: Option<[u8; 6]>,
}

impl CardWifi {
    /// The `[wifi]` keys of a card document (a `spork.toml` or a
    /// converted `bluescsi.ini`); values that do not check out are left
    /// out, the card settings report them.
    pub fn from_doc(doc: &Document<'_>, hw: Hw) -> Self {
        let mut w = CardWifi::default();
        let get = |k: Key| {
            let d = k.def();
            doc.get(&[d.table, d.key])
                .and_then(|e| check(k, e.value, hw).ok())
        };
        if let Some(Val::Str(s)) = get(Key::WifiSsid) {
            w.ssid = Vec::from_slice(s).unwrap_or_default();
        }
        if let Some(Val::Str(s)) = get(Key::WifiPassword) {
            w.password = Vec::from_slice(s).unwrap_or_default();
        }
        if let Some(Val::Name(i)) = get(Key::WifiSecurity) {
            w.security = Some(i);
        }
        if let Some(Val::Mac(m)) = get(Key::WifiMac) {
            w.mac = Some(m);
        }
        w
    }
}

/// The lines of the card configuration that set board-default keys
/// (BCF-22) and WiFi keys, for the sources of effective values (BCF-34).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardLines {
    /// Per key of [`KEYS`]; only `[system]` and `[wifi]` keys are filled.
    lines: [Option<u16>; Key::COUNT],
}

impl Default for CardLines {
    fn default() -> Self {
        CardLines {
            lines: [None; Key::COUNT],
        }
    }
}

impl CardLines {
    pub fn from_doc(doc: &Document<'_>) -> Self {
        let mut c = CardLines::default();
        for k in Key::ALL {
            let d = k.def();
            if d.table == "system" || d.table == "wifi" {
                c.lines[k as usize] = doc
                    .get(&[d.table, d.key])
                    .map(|e| doc.line(e.pos).min(u32::from(u16::MAX)) as u16);
            }
        }
        c
    }

    pub fn line(&self, k: Key) -> Option<u32> {
        self.lines[k as usize].map(u32::from)
    }

    fn any_wifi(&self) -> bool {
        Key::ALL
            .iter()
            .any(|&k| k.def().table == "wifi" && self.line(k).is_some())
    }
}

/// Where an effective value comes from (BCF-34).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Default,
    Board,
    /// The card configuration file, at this line.
    Card(u32),
}

/// The source of the effective value of `k` (BCF-31, BCF-32, BCF-34).
pub fn source(k: Key, board: &BoardConfig, card: Option<&CardLines>) -> Source {
    let d = k.def();
    let card_line = card.and_then(|c| c.line(k));
    match d.table {
        "system" => match (card_line, board.is_set(k)) {
            (Some(l), _) => Source::Card(l),
            (None, true) => Source::Board,
            _ => Source::Default,
        },
        "wifi" if !board.has_wifi() && card.is_some_and(CardLines::any_wifi) => {
            card_line.map_or(Source::Default, Source::Card)
        }
        _ if board.is_set(k) => Source::Board,
        _ => Source::Default,
    }
}

/// A value in TOML syntax.
pub struct Toml<'v>(pub Key, pub Val<'v>);

impl fmt::Display for Toml<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.0.def().kind, self.1) {
            (Kind::Size { .. }, Val::Int(n)) if n % (1 << 20) == 0 => write!(f, "\"{}M\"", n >> 20),
            (Kind::Size { .. }, Val::Int(n)) if n % (1 << 10) == 0 => write!(f, "\"{}K\"", n >> 10),
            (_, Val::Int(n)) => write!(f, "{n}"),
            (_, Val::Bool(b)) => write!(f, "{b}"),
            (Kind::Servers, Val::Str(s)) => {
                f.write_char('[')?;
                for (i, n) in server_names(s).enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    f.write_char('"')?;
                    for &b in n {
                        f.write_char(char::from(b))?;
                    }
                    f.write_char('"')?;
                }
                f.write_char(']')
            }
            (_, Val::Str(s)) => {
                f.write_char('"')?;
                for &b in s {
                    match b {
                        b'"' => f.write_str("\\\"")?,
                        b'\\' => f.write_str("\\\\")?,
                        0x20..=0x7E => f.write_char(char::from(b))?,
                        _ => write!(f, "\\u{:04X}", b)?,
                    }
                }
                f.write_char('"')
            }
            (_, Val::Ip(a)) => write!(f, "\"{}.{}.{}.{}\"", a[0], a[1], a[2], a[3]),
            (_, Val::Mac(m)) => write!(
                f,
                "\"{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}\"",
                m[0], m[1], m[2], m[3], m[4], m[5]
            ),
            (Kind::Name(names), Val::Name(i)) => {
                write!(
                    f,
                    "\"{}\"",
                    names.get(usize::from(i)).copied().unwrap_or("")
                )
            }
            (_, Val::Name(i)) => write!(f, "{i}"),
        }
    }
}

/// Writes the keys set on the board as `spork-board.toml` text without
/// comments: the form saved after an import or a reset (BCF-64, BCF-71).
pub fn write_compact(out: &mut impl Write, c: &BoardConfig) -> fmt::Result {
    let mut table = "";
    for k in Key::ALL {
        let Some(v) = c.get(k) else { continue };
        let d = k.def();
        if d.table != table {
            if !table.is_empty() {
                out.write_char('\n')?;
            }
            table = d.table;
            writeln!(out, "[{table}]")?;
        }
        writeln!(out, "{} = {}", d.key, Toml(k, v))?;
    }
    Ok(())
}

/// What the export heading names (BCF-60).
pub struct ExportInfo<'a> {
    pub firmware: &'a str,
    pub unique_name: &'a str,
    pub saves: u32,
}

/// Writes the export text (BCF-60, BCF-62): every key, set ones as keys,
/// the others as comments with their defaults; secrets only with
/// `secrets`.
pub fn write_export(
    out: &mut impl Write,
    c: &BoardConfig,
    hw: Hw,
    info: &ExportInfo<'_>,
    secrets: bool,
) -> fmt::Result {
    writeln!(
        out,
        "# spork-board.toml: board configuration of {}",
        info.unique_name
    )?;
    writeln!(out, "# firmware {}, save {}", info.firmware, info.saves)?;
    writeln!(
        out,
        "# Copy to spork-board-import.toml to load it into a board."
    )?;
    let mut table = "";
    for k in Key::ALL {
        let d = k.def();
        if d.table != table {
            table = d.table;
            writeln!(out, "\n[{table}]")?;
        }
        if k == Key::WebUpdateId {
            // The board's own number (BCF-62a).
            continue;
        }
        match (c.get(k), d.secret && !secrets) {
            (Some(_), true) => writeln!(out, "# {} = (set, not exported)", d.key)?,
            (Some(v), false) => writeln!(out, "{} = {}", d.key, Toml(k, v))?,
            (None, _) => match default_value(k, hw) {
                Some(v) => writeln!(out, "# {} = {}", d.key, Toml(k, v))?,
                None => writeln!(out, "# {} = (not set)", d.key)?,
            },
        }
    }
    Ok(())
}

/// Writes the effective board configuration for `:board` (BCF-80): every
/// key with its value and source; secrets as `[set]`. `card` names the
/// card configuration file and its lines.
pub fn write_effective(
    out: &mut impl Write,
    c: &BoardConfig,
    hw: Hw,
    card: Option<(&str, &CardLines)>,
    card_wifi: Option<&CardWifi>,
) -> fmt::Result {
    let mut table = "";
    for k in Key::ALL {
        let d = k.def();
        if d.table != table {
            if !table.is_empty() {
                out.write_str("\r\n")?;
            }
            table = d.table;
            write!(out, "[{table}]\r\n")?;
        }
        let src = source(k, c, card.map(|(_, l)| l));
        write!(out, "{} = ", d.key)?;
        let card_value = match (src, k, card_wifi) {
            (Source::Card(_), Key::WifiSsid, Some(w)) => Some(Val::Str(&w.ssid)),
            (Source::Card(_), Key::WifiPassword, Some(w)) => Some(Val::Str(&w.password)),
            (Source::Card(_), Key::WifiSecurity, Some(w)) => w.security.map(Val::Name),
            (Source::Card(_), Key::WifiMac, Some(w)) => w.mac.map(Val::Mac),
            _ => None,
        };
        let value = card_value.or_else(|| c.value(k, hw));
        match value {
            Some(Val::Str(s)) if d.secret => {
                out.write_str(if s.is_empty() { "(not set)" } else { "(set)" })?
            }
            Some(v) if !matches!(src, Source::Card(_)) || card_value.is_some() => {
                write!(out, "{}", Toml(k, v))?
            }
            Some(_) => out.write_str("(card)")?,
            None => out.write_str("(not set)")?,
        }
        match src {
            Source::Default => out.write_str("  # default\r\n")?,
            Source::Board => out.write_str("  # board\r\n")?,
            Source::Card(line) => write!(
                out,
                "  # card, {} line {}\r\n",
                card.map_or("", |(f, _)| f),
                line
            )?,
        }
    }
    Ok(())
}

/// What an import did with one entry (BCF-64, BCF-65).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportEvent<'a> {
    /// The key took the file's value.
    Applied { line: u32, key: Key },
    /// The entry was rejected; a known key keeps its board value.
    Rejected(Diagnostic<'a>),
    /// A table header with a syntax error: the keys of that table keep
    /// their board values.
    TableRejected { line: u32, table: &'static str },
}

/// The counts of an import (BCF-65).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportCounts {
    pub applied: u32,
    pub rejected: u32,
}

/// Imports the text in `buf` (BCF-64): keys it sets take its values, keys
/// it leaves out take their defaults, secrets it leaves out and keys it
/// rejects keep their values in `current`. A table whose header has a
/// syntax error keeps its board values. `buf` is parsed in place.
pub fn import(
    buf: &mut [u8],
    current: &BoardConfig,
    hw: Hw,
    mut event: impl FnMut(ImportEvent<'_>),
) -> (BoardConfig, ImportCounts) {
    // Header lines before parsing, so a broken one still names its table.
    let mut headers: [(u32, Option<&'static str>); 8] = [(0, None); 8];
    let mut n = 0;
    for (i, line) in buf.split(|&b| b == b'\n').enumerate() {
        let t = line.trim_ascii();
        if t.first() == Some(&b'[') && t.get(1) != Some(&b'[') && n < headers.len() {
            let name = t[1..]
                .split(|&b| b == b']' || b == b'#')
                .next()
                .unwrap_or(b"")
                .trim_ascii();
            let table = TABLES
                .iter()
                .copied()
                .find(|t| t.as_bytes() == name)
                .or_else(|| closest(name, TABLES.iter().copied()));
            headers[n] = (i as u32 + 1, table);
            n += 1;
        }
    }
    let mut counts = ImportCounts::default();
    let mut rejected_tables: [Option<&'static str>; 8] = [None; 8];
    let mut nr = 0;
    let mut errors: [Option<toml::Error>; 8] = [None; 8];
    let mut ne = 0;
    let doc = Document::parse(buf, |e| {
        if ne < errors.len() {
            errors[ne] = Some(e);
        }
        ne += 1;
    });
    for e in errors.iter().flatten() {
        match headers[..n].iter().find(|(l, _)| *l == e.line) {
            Some(&(line, Some(table))) => {
                counts.rejected += 1;
                if nr < rejected_tables.len() {
                    rejected_tables[nr] = Some(table);
                    nr += 1;
                }
                event(ImportEvent::Rejected(Diagnostic::Syntax(*e)));
                event(ImportEvent::TableRejected { line, table });
            }
            _ => {
                counts.rejected += 1;
                event(ImportEvent::Rejected(Diagnostic::Syntax(*e)));
            }
        }
    }
    let mut new = BoardConfig::default();
    let mut given = [false; Key::COUNT];
    entries(&doc, hw, |r| match r {
        // The board keeps its own number (BCF-62a).
        Ok((Key::WebUpdateId, _, _)) => {}
        Ok((k, v, line)) => {
            given[k as usize] = true;
            if new.set(k, v).is_ok() {
                counts.applied += 1;
                event(ImportEvent::Applied { line, key: k });
            }
        }
        Err(d) => {
            counts.rejected += 1;
            if let Diagnostic::BadValue { key, .. } | Diagnostic::UnknownName { key, .. } = d
                && let Some(k) = Key::named(key.as_bytes())
            {
                given[k as usize] = true;
                new.copy_key(current, k);
            }
            event(ImportEvent::Rejected(d));
        }
    });
    for k in Key::ALL {
        let d = k.def();
        if rejected_tables.contains(&Some(d.table))
            || (d.secret && !given[k as usize])
            || k == Key::WebUpdateId
        {
            new.copy_key(current, k);
        }
    }
    let mut incomplete = false;
    new.check_static_address(&mut |_| incomplete = true);
    if incomplete {
        counts.rejected += 1;
        event(ImportEvent::Rejected(Diagnostic::IncompleteStaticAddress));
        for k in [
            Key::WebWifiAddress,
            Key::WebWifiNetmask,
            Key::WebWifiGateway,
        ] {
            new.copy_key(current, k);
        }
    }
    (new, counts)
}

/// A console line command (BCF-80 to BCF-83).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command<'a> {
    Board,
    Set {
        key: Key,
        value: &'a [u8],
    },
    Unset(Key),
    Export {
        secrets: bool,
    },
    Import,
    ResetBoard,
    WifiFromCard,
    Help,
    /// `:mode`: the card mode and the configuration source (SCF-90).
    Mode,
    /// `:convert native|compatible`; `confirmed` once `y` answered the
    /// plan (SCF-90).
    Convert {
        target: crate::settings::CardMode,
        confirmed: bool,
    },
    /// `:convert-ini`, also the console key `c`: writes `spork.toml`
    /// converted from `bluescsi.ini` (SCF-4).
    ConvertIni,
    /// `:rom <path>`; `confirmed` once `y` answered (SCF-63, SCF-90).
    Rom {
        path: &'a [u8],
        confirmed: bool,
    },
    /// `:profile` or `:profile cache`: the bus path's profile into the
    /// log; `cache` counts the flash cache in the next one (BCF-84).
    Profile {
        cache: bool,
    },
}

/// Why a line command is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandError<'a> {
    Unknown(&'a [u8]),
    /// `:set` or `:unset` without a known `table.key`, with the closest.
    NoSuchKey(&'a [u8], Option<&'static str>),
    MissingValue,
    /// The command's usage.
    Usage(&'static str),
}

impl fmt::Display for CommandError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            CommandError::Unknown(c) => {
                write!(
                    f,
                    "unknown command :{}, :help lists the commands",
                    toml::Bytes(c)
                )
            }
            CommandError::NoSuchKey(k, Some(c)) => {
                write!(f, "no board key {}, did you mean {c}?", toml::Bytes(k))
            }
            CommandError::NoSuchKey(k, None) => write!(f, "no board key {}", toml::Bytes(k)),
            CommandError::MissingValue => f.write_str("usage: :set <table>.<key> <value>"),
            CommandError::Usage(u) => f.write_str(u),
        }
    }
}

/// The help text of the line commands (BCF-83).
pub const HELP: &str = "line commands (end with Enter, Esc cancels):\r\n\
    \x20 :board              board configuration with sources\r\n\
    \x20 :set <t>.<k> <v>    set a board key (TOML value)\r\n\
    \x20 :unset <t>.<k>      return a board key to its default\r\n\
    \x20 :export [secrets]   write spork-board.toml to the SD card\r\n\
    \x20 :import             read spork-board-import.toml or spork-board.toml\r\n\
    \x20 :reset-board        factory defaults (y confirms), then restart\r\n\
    \x20 :wifi-from-card     store the card's WiFi settings on the board\r\n\
    \x20 :mode               card mode and configuration source\r\n\
    \x20 :convert native     plan the conversion to native mode (restarts)\r\n\
    \x20 :convert compatible plan the conversion to compatible mode (restarts)\r\n\
    \x20 :convert <mode> y   run the plan the log shows (restarts)\r\n\
    \x20 :convert-ini        write spork.toml from bluescsi.ini (key c)\r\n\
    \x20 :rom <path>         program a file into the ROM drive (y confirms)\r\n\
    \x20 :profile [cache]   bus path time per stage into the log\r\n\
    \x20 :help               this list\r\n";

/// Parses a line command, the text after `:` (BCF-80 to BCF-83).
pub fn parse_command<'a>(line: &'a [u8]) -> Result<Command<'a>, CommandError<'a>> {
    let line = line.trim_ascii();
    let (word, rest) = match line.iter().position(|b| b.is_ascii_whitespace()) {
        Some(i) => (&line[..i], line[i..].trim_ascii()),
        None => (line, &b""[..]),
    };
    let key = |name: &'a [u8]| -> Result<Key, CommandError<'a>> {
        Key::named(name).ok_or(CommandError::NoSuchKey(
            name,
            closest(name, KEYS.iter().map(|d| d.name)),
        ))
    };
    Ok(match word {
        b"board" if rest.is_empty() => Command::Board,
        b"set" => {
            let (name, value) = match rest.iter().position(|b| b.is_ascii_whitespace()) {
                Some(i) => (&rest[..i], rest[i..].trim_ascii()),
                None => (rest, &b""[..]),
            };
            let k = key(name)?;
            if value.is_empty() {
                return Err(CommandError::MissingValue);
            }
            Command::Set { key: k, value }
        }
        b"unset" => Command::Unset(key(rest)?),
        b"export" if rest.is_empty() => Command::Export { secrets: false },
        b"export" if rest == b"secrets" => Command::Export { secrets: true },
        b"import" if rest.is_empty() => Command::Import,
        b"reset-board" if rest.is_empty() => Command::ResetBoard,
        b"wifi-from-card" if rest.is_empty() => Command::WifiFromCard,
        b"mode" if rest.is_empty() => Command::Mode,
        b"convert-ini" if rest.is_empty() => Command::ConvertIni,
        b"profile" if rest.is_empty() => Command::Profile { cache: false },
        b"profile" if rest == b"cache" => Command::Profile { cache: true },
        b"convert" => {
            let (target, confirmed) = match rest.strip_suffix(b" y") {
                Some(t) => (t.trim_ascii(), true),
                None => (rest, false),
            };
            let target = match target {
                b"native" => crate::settings::CardMode::Native,
                b"compatible" => crate::settings::CardMode::Compatible,
                _ => return Err(CommandError::Usage("usage: :convert native|compatible")),
            };
            Command::Convert { target, confirmed }
        }
        b"rom" if !rest.is_empty() => {
            let (path, confirmed) = match rest.strip_suffix(b" y") {
                Some(p) => (p.trim_ascii(), true),
                None => (rest, false),
            };
            Command::Rom { path, confirmed }
        }
        b"help" | b"" => Command::Help,
        _ => return Err(CommandError::Unknown(line)),
    })
}

/// Checks the TOML value text of `:set` for `k`, using `scratch` to parse
/// `k = <value>`; the value, which borrows `scratch`.
pub fn check_text<'s>(
    k: Key,
    value: &[u8],
    scratch: &'s mut [u8],
    hw: Hw,
) -> Result<Val<'s>, Diagnostic<'s>> {
    let prefix = b"v = ";
    // BCF-81a: a text, name or address value may come without quotes;
    // it is then the literal text of the rest of the line.
    let value = value.trim_ascii();
    let bare = matches!(
        k.def().kind,
        Kind::Str { .. } | Kind::Ipv4 | Kind::Mac | Kind::Name(_) | Kind::Tz | Kind::Servers
    ) && !value.is_empty()
        && !value.starts_with(b"[")
        && !value.starts_with(b"\"")
        && !value.starts_with(b"'");
    let quoted = if bare {
        2 + value.len() + value.iter().filter(|&&b| b == b'"' || b == b'\\').count()
    } else {
        value.len()
    };
    let n = prefix.len() + quoted;
    if n > scratch.len() {
        return Err(Diagnostic::BadValue {
            line: 1,
            key: k.def().name,
        });
    }
    scratch[..prefix.len()].copy_from_slice(prefix);
    if bare {
        let mut i = prefix.len();
        scratch[i] = b'"';
        i += 1;
        for &b in value {
            if b == b'"' || b == b'\\' {
                scratch[i] = b'\\';
                i += 1;
            }
            scratch[i] = b;
            i += 1;
        }
        scratch[i] = b'"';
    } else {
        scratch[prefix.len()..n].copy_from_slice(value);
    }
    let mut syntax = None;
    let doc = Document::parse(&mut scratch[..n], |e| syntax = syntax.or(Some(e)));
    if let Some(e) = syntax {
        return Err(Diagnostic::Syntax(e));
    }
    let Some(e) = doc.get(&["v"]) else {
        return Err(Diagnostic::BadValue {
            line: 1,
            key: k.def().name,
        });
    };
    check(k, e.value, hw).map_err(|b| b.diagnostic(k, 1))
}

/// What `k` takes, in words, for messages (WEB-128a).
pub fn expected(k: Key, hw: Hw) -> Expected {
    Expected(k, hw)
}

/// The description of [`expected`].
pub struct Expected(Key, Hw);

impl fmt::Display for Expected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0.def().kind {
            Kind::Id => write!(f, "a SCSI ID from 0 to {}", self.1.ids.saturating_sub(1)),
            Kind::Size {
                min: 1,
                max: u32::MAX,
            } => f.write_str("a size in bytes or a string like \"64K\""),
            Kind::Size { min, max } => write!(
                f,
                "a size from {}K to {}M, in bytes or a string like \"16M\"",
                min >> 10,
                max >> 20
            ),
            Kind::Count { min, max } => write!(f, "a number from {min} to {max}"),
            Kind::BlockSize => {
                f.write_str("a block size of 64, 128, 256, 512, 1024, 2048, 4096 or 8192")
            }
            Kind::Bool => f.write_str("true or false"),
            Kind::Str {
                max,
                hostname: true,
            } => write!(
                f,
                "a name in double quotes of 1 to {max} letters, digits and -"
            ),
            Kind::Str { max, .. } => write!(f, "a string in double quotes of at most {max} bytes"),
            Kind::Ipv4 => f.write_str("an IPv4 address in double quotes, like \"10.83.0.1\""),
            Kind::Mac => f.write_str("a MAC address in double quotes, like \"02:00:00:00:00:01\""),
            Kind::Tz => f.write_str(
                "a POSIX time zone in double quotes, like \"CET-1CEST,M3.5.0,M10.5.0/3\"",
            ),
            Kind::Hex(n) => write!(f, "{n} hexadecimal digits in double quotes"),
            Kind::Servers => write!(
                f,
                "up to {SERVERS_MAX} host names or IPv4 addresses, like [\"ntp.example.org\", \"10.0.0.1\"]"
            ),
            Kind::Name(names) => {
                f.write_str("one of ")?;
                for (i, n) in names.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "\"{n}\"")?;
                }
                Ok(())
            }
        }
    }
}

/// The answer to a refused `:set` (BCF-81, WEB-128a): the key, the value
/// as typed, what is wrong and what the key takes.
pub struct SetError<'a> {
    pub key: Key,
    pub value: &'a [u8],
    pub diagnostic: Diagnostic<'a>,
    pub hw: Hw,
}

impl fmt::Display for SetError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} = {}: ", self.key.def().name, toml::Bytes(self.value))?;
        match self.diagnostic {
            Diagnostic::Syntax(e) => write!(f, "{}", e.kind)?,
            Diagnostic::UnknownName { name, closest, .. } => {
                write!(f, "unknown name \"{}\"", toml::Bytes(name))?;
                if let Some(c) = closest {
                    write!(f, " (did you mean \"{c}\"?)")?;
                }
            }
            _ => f.write_str("not accepted")?,
        }
        write!(f, "; expected {}", expected(self.key, self.hw))
    }
}

/// The value of `k` as TOML text, for writing into the board text with
/// `toml_edit::set`.
pub fn value_text<const N: usize>(k: Key, v: Val<'_>) -> heapless::String<N> {
    let mut s = heapless::String::new();
    let _ = write!(s, "{}", Toml(k, v));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const HW: Hw = Hw {
        ids: 8,
        ramdisk_max: 128 * 1024,
    };

    fn parse(text: &str) -> (BoardConfig, std::vec::Vec<String>) {
        let mut buf = text.as_bytes().to_vec();
        let mut diags = std::vec::Vec::new();
        let doc = Document::parse(&mut buf, |e| diags.push(Diagnostic::Syntax(e).to_string()));
        let c = BoardConfig::from_toml(&doc, HW, |d| diags.push(d.to_string()));
        (c, diags)
    }

    #[test]
    fn bcf_20_factory_defaults() {
        let c = BoardConfig::default();
        assert_eq!(c.count(), 0);
        assert_eq!(c.ramdisk(HW), None);
        assert_eq!(
            c.passthrough(HW),
            Passthrough {
                enabled: false,
                id: 1,
                read_only: false
            }
        );
        assert_eq!(c.web_enabled(HW), (true, true));
        assert!(!c.has_wifi());
        assert!(c.export_on_change(HW));
        assert_eq!(c.reset_sensing(HW), 0);
    }

    #[test]
    fn plt_072_log_size_and_keep_ranges() {
        let (c, d) = parse("");
        assert!(d.is_empty());
        assert_eq!((c.log_file_size(HW), c.log_keep(HW)), (16 << 20, 3));
        for bad in [
            "file-size = \"32K\"",
            "file-size = \"2G\"",
            "keep = 0",
            "keep = 21",
            "keep = \"3\"",
        ] {
            let (_, d) = parse(&format!("[log]\n{bad}\n"));
            assert_eq!(d.len(), 1, "{bad}: {d:?}");
        }
        let (c, d) = parse("[log]\nfile-size = 65536\nkeep = 20\n");
        assert!(d.is_empty(), "{d:?}");
        assert_eq!((c.log_file_size(HW), c.log_keep(HW)), (64 << 10, 20));
    }

    #[test]
    fn ini_005_the_card_mode_decides_automatic_imaging_until_the_board_sets_it() {
        let auto = |text: &str| {
            let (c, d) = parse(text);
            assert!(d.is_empty());
            [CardMode::Compatible, CardMode::Native].map(|m| c.initiator_auto_image(m))
        };
        assert_eq!(auto(""), [true, false]);
        assert_eq!(auto("[initiator]\nauto-image = true\n"), [true, true]);
        assert_eq!(auto("[initiator]\nauto-image = false\n"), [false, false]);
    }

    #[test]
    fn bcf_21_all_keys_parse() {
        let (c, d) = parse(
            "[ramdisk]\nid = 3\nsize = \"64K\"\ntype = \"removable\"\nblock-size = 1024\n\
             [passthrough]\nenabled = true\nid = 2\nread-only = true\n\
             [web]\nenabled = false\nusb = false\nhostname = \"lab-1\"\nusb-address = \"10.9.0.1\"\n\
             password = \"pw\"\nwifi-address = \"192.168.1.2\"\nwifi-netmask = \"255.255.255.0\"\n\
             wifi-gateway = \"192.168.1.1\"\nupdate-check = true\n\
             update-feed = \"https://example.org/releases.json\"\nupdate-id = \"0123456789abcdef\"\n\
             allow-unsigned-firmware = true\nhelp-url = \"https://example.org/help\"\n\
             [wifi]\nssid = \"lab\"\npassword = \"secret\"\nsecurity = \"WPA3\"\nmac-address = \"02:00:00:00:00:01\"\n\
             [board]\nreset-sensing = \"gpio17\"\nexport-on-change = false\n\
             [system]\ninvert-status-led = true\ndisable-status-led = true\nsca-model-led-enable = true\n\
             debug = true\nspeed-grade = \"Turbo\"\ndisable-i2c = true\nenable-front-panel = true\n\
             enable-usb-mass-storage = false\n\
             [time]\ntimezone = \"CET-1CEST,M3.5.0,M10.5.0/3\"\nfrom-browser = false\nntp-servers = [\"ntp.lan\"]\n\
             [log]\ntime-of-day = true\nfile-size = \"4M\"\nkeep = 7\n\
             [initiator]\nauto-image = false\n",
        );
        assert_eq!(d, std::vec::Vec::<String>::new());
        assert_eq!(c.count(), Key::COUNT);
        assert_eq!(c.log_file_size(HW), 4 << 20);
        assert_eq!(c.log_keep(HW), 7);
        assert_eq!(
            c.ramdisk(HW),
            Some(RamDisk {
                id: 3,
                bytes: 65536,
                block_size: 1024,
                removable: true,
                clamped: false,
                rounded: false
            })
        );
        assert_eq!(c.reset_sensing(HW), 1);
        assert_eq!(c.get(Key::WifiSecurity), Some(Val::Name(2)));
        assert_eq!(c.get(Key::WebHostname), Some(Val::Str(b"lab-1")));
    }

    #[test]
    fn bcf_55_plt_192_ntp_servers_from_an_array_or_a_list() {
        let (c, d) = parse("[time]\nntp-servers = [\"ntp.lan\", \"10.0.0.1\"]\n");
        assert!(d.is_empty(), "{d:?}");
        let names: std::vec::Vec<&[u8]> = c.ntp_servers().collect();
        assert_eq!(names, [&b"ntp.lan"[..], b"10.0.0.1"]);
        let v = c.get(Key::TimeNtpServers).unwrap();
        assert_eq!(
            Toml(Key::TimeNtpServers, v).to_string(),
            "[\"ntp.lan\", \"10.0.0.1\"]"
        );
        // Unset: none, and DHCP or pool.ntp.org take over.
        assert_eq!(BoardConfig::new().ntp_servers().count(), 0);
        // The console's bare text: names apart by spaces or commas.
        let mut s = [0u8; 128];
        let v = check_text(Key::TimeNtpServers, b"a.lan, b.lan", &mut s, HW).unwrap();
        let mut c = BoardConfig::new();
        c.set(Key::TimeNtpServers, v).unwrap();
        assert_eq!(c.ntp_servers().count(), 2);
        let mut s = [0u8; 128];
        let v = check_text(Key::TimeNtpServers, b"[]", &mut s, HW).unwrap();
        c.set(Key::TimeNtpServers, v).unwrap();
        assert_eq!(c.ntp_servers().count(), 0);
    }

    #[test]
    fn bcf_55_bad_ntp_servers_are_refused() {
        for bad in [
            "[\"a b\"]",
            "[1, 2]",
            "[\"a\", \"b\", \"c\", \"d\", \"e\"]",
            "\"under_score\"",
        ] {
            let (c, d) = parse(&format!("[time]\nntp-servers = {bad}\n"));
            assert_eq!(
                d,
                ["line 2: invalid value for time.ntp-servers, ignored"],
                "{bad}"
            );
            assert_eq!(c.ntp_servers().count(), 0);
        }
    }

    #[test]
    fn bcf_12_unknown_and_invalid_are_reported_and_left_out() {
        let (c, d) = parse(
            "[ramdisk]\nid = 9\nsiez = 4\n[ramdsk]\nid = 1\n[web]\nhostname = \"a_b\"\n\
             [wifi]\nsecurity = \"wpa4\"\n[board]\nreset-sensing = \"gpio18\"\n[ramdisk]\nid = 2\nid = 3\n",
        );
        assert_eq!(
            d,
            [
                "line 2: invalid value for ramdisk.id, ignored",
                "line 3: unknown key siez in [ramdisk], did you mean size?",
                "line 5: unknown table ramdsk, did you mean ramdisk?",
                "line 7: invalid value for web.hostname, ignored",
                "line 9: unknown name wpa4 for wifi.security, did you mean wpa2?",
                "line 11: unknown name gpio18 for board.reset-sensing, did you mean gpio17?",
                "line 13: ramdisk.id given again, the first value is used",
                "line 14: ramdisk.id given again, the first value is used",
            ]
        );
        // The first `id` counts, as SCF-10 duplicates; it was invalid.
        assert_eq!(c.get(Key::RamdiskId), None);
        assert_eq!(c.count(), 0);
    }

    #[test]
    fn plt_197_plt_197a_time_zone_from_the_file() {
        let (c, d) = parse("[time]\ntimezone = \"EST5EDT,M3.2.0,M11.1.0\"\n");
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(
            c.time_zone(),
            spork_time::Tz::parse(b"EST5EDT,M3.2.0,M11.1.0").unwrap()
        );
        // Unset: UTC0.
        assert_eq!(BoardConfig::new().time_zone(), spork_time::Tz::UTC);
        // An IANA name, a broken rule and an overlong string are refused
        // and UTC applies.
        for bad in [
            "Europe/Berlin",
            "CET-1CEST,M3.5.0",
            "<+0000000000000000000000000000000000000000000000000000000000000>0",
        ] {
            let (c, d) = parse(&format!("[time]\ntimezone = \"{bad}\"\n"));
            assert_eq!(
                d,
                ["line 2: invalid value for time.timezone, ignored"],
                "{bad}"
            );
            assert_eq!(c.get(Key::TimeZone), None);
            assert_eq!(c.time_zone(), spork_time::Tz::UTC);
        }
    }

    #[test]
    fn bcf_3_unknown_keys_of_a_newer_version_are_reported() {
        let (c, d) = parse("[ramdisk]\nid = 1\nfuture = true\n[future]\nx = 1\n");
        assert_eq!(c.count(), 1);
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn bcf_41_size_clamped_and_rounded() {
        let (c, _) = parse("[ramdisk]\nid = 0\nsize = \"1M\"\n");
        let r = c.ramdisk(HW).unwrap();
        assert_eq!((r.bytes, r.clamped, r.rounded), (128 * 1024, true, false));
        let (c, _) = parse("[ramdisk]\nid = 0\nsize = 5000\nblock-size = 1024\n");
        let r = c.ramdisk(HW).unwrap();
        assert_eq!((r.bytes, r.clamped, r.rounded), (4096, false, true));
        let (c, _) = parse("[ramdisk]\nid = 0\nsize = 100\n");
        assert_eq!(c.ramdisk(HW).unwrap().bytes, 512);
        let (_, d) = parse("[ramdisk]\nblock-size = 1000\n");
        assert_eq!(d, ["line 2: invalid value for ramdisk.block-size, ignored"]);
    }

    #[test]
    fn bcf_40_without_id_no_ramdisk() {
        let (c, _) = parse("[ramdisk]\nsize = \"64K\"\n");
        assert_eq!(c.ramdisk(HW), None);
    }

    #[test]
    fn bcf_12_incomplete_static_address() {
        let (c, d) = parse("[web]\nwifi-address = \"192.168.1.2\"\n");
        assert_eq!(
            d,
            ["[web] wifi-address, wifi-netmask and wifi-gateway are needed together, using DHCP"]
        );
        assert_eq!(c.count(), 0);
    }

    #[test]
    fn bcf_31_board_defaults_apply_after_built_in_defaults() {
        let (c, _) =
            parse("[system]\ndebug = true\nspeed-grade = \"Turbo\"\n[web]\nhostname = \"x\"\n");
        let mut s = SystemSettings::defaults(crate::Board {
            ids: 8,
            max_width: 0,
            cd_audio_default: true,
        });
        c.apply(&mut s, HW);
        assert!(s.debug);
        assert_eq!(s.speed_grade, b"Turbo");
        assert_eq!(s.web.hostname, b"x");
        assert_eq!(s.web.usb_address, [10, 83, 0, 1]);
        assert_eq!(s.wifi_ssid, b"");
    }

    #[test]
    fn bcf_34_sources() {
        let (c, _) = parse("[system]\ndebug = true\ndisable-i2c = true\n");
        let mut card =
            b"[system]\nenable-parity = false\ndebug = false\n[wifi]\nssid = \"c\"\n".to_vec();
        let doc = Document::parse(&mut card, |_| {});
        let lines = CardLines::from_doc(&doc);
        assert_eq!(source(Key::Debug, &c, Some(&lines)), Source::Card(3));
        assert_eq!(source(Key::DisableI2c, &c, Some(&lines)), Source::Board);
        assert_eq!(
            source(Key::InvertStatusLed, &c, Some(&lines)),
            Source::Default
        );
        assert_eq!(source(Key::WifiSsid, &c, Some(&lines)), Source::Card(5));
        assert_eq!(source(Key::WifiPassword, &c, Some(&lines)), Source::Default);
        assert_eq!(source(Key::RamdiskId, &c, Some(&lines)), Source::Default);
        let (b, _) = parse("[wifi]\nssid = \"board\"\n");
        assert_eq!(source(Key::WifiSsid, &b, Some(&lines)), Source::Board);
    }

    #[test]
    fn bcf_32_wifi_from_card() {
        let mut card =
            b"[wifi]\nssid = \"home\"\npassword = \"pw123456\"\nsecurity = \"wpa3\"\n".to_vec();
        let doc = Document::parse(&mut card, |_| {});
        let w = CardWifi::from_doc(&doc, HW);
        let mut c = BoardConfig::default();
        assert!(c.wifi_from_card(&w));
        assert!(c.has_wifi());
        assert_eq!(c.get(Key::WifiPassword), Some(Val::Str(b"pw123456")));
        assert_eq!(c.get(Key::WifiSecurity), Some(Val::Name(2)));
        assert!(!c.wifi_from_card(&CardWifi::default()));
    }

    #[test]
    fn bcf_52_web_30_web_32_wifi_link() {
        assert_eq!(BoardConfig::default().wifi(HW), None);
        let (c, d) = parse("[wifi]\nssid = \"\"\n");
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(c.wifi(HW), None);

        let (c, d) = parse("[wifi]\nssid = \"home\"\n");
        assert!(d.is_empty(), "{d:?}");
        let w = c.wifi(HW).unwrap();
        assert_eq!(w.ssid, b"home");
        assert_eq!(w.passphrase, b"");
        assert_eq!(w.security, WifiSecurity::Wpa2);
        assert_eq!(w.mac, None);
        assert_eq!(w.hostname, b"spork");
        assert_eq!(w.static_address, None);
        assert!(w.web_enabled);
        assert!(!w.serves_web(), "no web password, no server over WiFi");

        let (c, d) = parse(
            "[wifi]\nssid = \"lab\"\npassword = \"secret12\"\nsecurity = \"wpa3-wpa2\"\n\
             mac-address = \"02:00:00:00:00:01\"\n\
             [web]\nhostname = \"lab-1\"\npassword = \"pw\"\nwifi-address = \"192.168.1.9\"\n\
             wifi-netmask = \"255.255.255.0\"\nwifi-gateway = \"192.168.1.1\"\n",
        );
        assert!(d.is_empty(), "{d:?}");
        let w = c.wifi(HW).unwrap();
        assert_eq!(w.passphrase, b"secret12");
        assert_eq!(w.security, WifiSecurity::Wpa3Wpa2);
        assert_eq!(w.mac, Some([2, 0, 0, 0, 0, 1]));
        assert_eq!(w.hostname, b"lab-1");
        assert_eq!(
            w.static_address,
            Some([[192, 168, 1, 9], [255, 255, 255, 0], [192, 168, 1, 1]])
        );
        assert!(w.serves_web());

        let (c, _) = parse("[wifi]\nssid = \"lab\"\n[web]\nenabled = false\npassword = \"pw\"\n");
        assert!(!c.wifi(HW).unwrap().serves_web());
    }

    #[test]
    fn bcf_49_ramdisk_and_wifi_exclude_each_other() {
        let (none, _) = parse("");
        let (ram, _) = parse("[ramdisk]\nid = 3\n");
        let (wifi, _) = parse("[wifi]\nssid = \"lab\"\n");
        let (both, _) = parse("[ramdisk]\nid = 3\n[wifi]\nssid = \"lab\"\n");
        // Setting the other key is rejected; the board keeps its value.
        assert_eq!(both.shared_buffer_conflict(&ram), Some(Key::WifiSsid));
        assert_eq!(both.shared_buffer_conflict(&wifi), Some(Key::RamdiskId));
        // An import setting both on a board with neither applies the SSID.
        assert_eq!(both.shared_buffer_conflict(&none), Some(Key::RamdiskId));
        assert_eq!(ram.shared_buffer_conflict(&wifi), None);
        assert_eq!(wifi.shared_buffer_conflict(&ram), None);
        // An empty SSID is no network.
        let (empty, _) = parse("[ramdisk]\nid = 3\n[wifi]\nssid = \"\"\n");
        assert_eq!(empty.shared_buffer_conflict(&ram), None);
    }

    #[test]
    fn bcf_32_card_wifi_while_the_board_has_none() {
        let mut card =
            b"[wifi]\nssid = \"card-net\"\npassword = \"cardpass\"\nsecurity = \"wpa3\"\n".to_vec();
        let doc = Document::parse(&mut card, |_| {});
        let w = CardWifi::from_doc(&doc, HW);
        let (c, _) = parse("[web]\nhostname = \"lab-2\"\npassword = \"pw\"\n");
        let l = c.wifi_or_card(Some(&w), HW).unwrap();
        assert_eq!(l.ssid, b"card-net");
        assert_eq!(l.passphrase, b"cardpass");
        assert_eq!(l.security, WifiSecurity::Wpa3);
        assert_eq!(l.hostname, b"lab-2");
        assert!(l.serves_web());
        assert_eq!(c.wifi_or_card(None, HW), None);
        assert_eq!(c.wifi_or_card(Some(&CardWifi::default()), HW), None);

        // Once the board has a network, the card's keys are ignored.
        let (c, _) = parse("[wifi]\nssid = \"board-net\"\n");
        assert_eq!(c.wifi_or_card(Some(&w), HW).unwrap().ssid, b"board-net");
    }

    #[test]
    fn bcf_64_compact_round_trip() {
        let (c, _) = parse(
            "[ramdisk]\nid = 3\nsize = 65536\n[wifi]\nssid = \"a\\\"b\"\nmac-address = \"02:00:00:00:00:0a\"\n[web]\nusb-address = \"10.1.2.3\"\n",
        );
        let mut s = String::new();
        write_compact(&mut s, &c).unwrap();
        assert_eq!(
            s,
            "[ramdisk]\nid = 3\nsize = \"64K\"\n\n[web]\nusb-address = \"10.1.2.3\"\n\n\
             [wifi]\nssid = \"a\\\"b\"\nmac-address = \"02:00:00:00:00:0a\"\n"
        );
        let (again, d) = parse(&s);
        assert!(d.is_empty());
        assert_eq!(again, c);
    }

    #[test]
    fn bcf_60_bcf_62_export() {
        let (c, _) = parse("[ramdisk]\nid = 3\n[wifi]\nssid = \"lab\"\npassword = \"secret\"\n");
        let info = ExportInfo {
            firmware: "0.1.0",
            unique_name: "spork-1234",
            saves: 7,
        };
        let mut s = String::new();
        write_export(&mut s, &c, HW, &info, false).unwrap();
        assert!(s.starts_with(
            "# spork-board.toml: board configuration of spork-1234\n# firmware 0.1.0, save 7\n"
        ));
        assert!(s.contains(
            "\n[ramdisk]\nid = 3\n# size = \"128K\"\n# type = \"fixed\"\n# block-size = 512\n"
        ));
        assert!(s.contains("ssid = \"lab\"\n# password = (set, not exported)\n# security = \"wpa2\"\n# mac-address = (not set)\n"));
        assert!(
            s.contains("# password = \"\"\n"),
            "unset web password as default"
        );
        assert!(!s.contains("secret"));
        for d in KEYS.iter() {
            if d.name == "web.update-id" {
                continue;
            }
            assert!(
                s.contains(&format!(" {} = ", d.key)) || s.contains(&format!("\n{} = ", d.key)),
                "{}",
                d.name
            );
        }
        let mut with = String::new();
        write_export(&mut with, &c, HW, &info, true).unwrap();
        assert!(with.contains("password = \"secret\"\n"));
        // The export reads back as the same configuration.
        let (again, d) = parse(&with);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(again, c);
    }

    #[test]
    fn bcf_80_effective_with_sources() {
        let (c, _) = parse("[ramdisk]\nid = 3\n[web]\npassword = \"x\"\n[system]\ndebug = true\n");
        let mut card = b"\n[system]\ndebug = false\n".to_vec();
        let doc = Document::parse(&mut card, |_| {});
        let lines = CardLines::from_doc(&doc);
        let mut s = String::new();
        write_effective(&mut s, &c, HW, Some(("spork.toml", &lines)), None).unwrap();
        assert!(s.contains("[ramdisk]\r\nid = 3  # board\r\nsize = \"128K\"  # default\r\n"));
        assert!(s.contains("password = (set)  # board\r\n"));
        assert!(s.contains("debug = (card)  # card, spork.toml line 3\r\n"));
        assert!(s.contains("mac-address = (not set)  # default\r\n"));
    }

    fn import_text(
        text: &str,
        current: &BoardConfig,
    ) -> (BoardConfig, ImportCounts, std::vec::Vec<String>) {
        let mut buf = text.as_bytes().to_vec();
        let mut ev = std::vec::Vec::new();
        let (c, n) = import(&mut buf, current, HW, |e| {
            ev.push(match e {
                ImportEvent::Applied { line, key } => {
                    format!("applied line {line}: {}", key.def().name)
                }
                ImportEvent::Rejected(d) => format!("rejected {d}"),
                ImportEvent::TableRejected { line, table } => {
                    format!("table [{table}] line {line} rejected")
                }
            })
        });
        (c, n, ev)
    }

    #[test]
    fn web_172j_update_id_follows_the_check() {
        let (on, _) = parse("[web]\nupdate-check = true\n");
        assert_eq!(on.update_id_due(), Some(true));
        let (with, _) = parse("[web]\nupdate-check = true\nupdate-id = \"0123456789abcdef\"\n");
        assert_eq!(with.update_id_due(), None);
        let (off, _) = parse("[web]\nupdate-check = false\nupdate-id = \"0123456789abcdef\"\n");
        assert_eq!(off.update_id_due(), Some(false));
        let (unset, _) = parse("[web]\nupdate-id = \"0123456789abcdef\"\n");
        assert_eq!(unset.update_id_due(), Some(false));
        let (none, _) = parse("");
        assert_eq!(none.update_id_due(), None);
    }

    #[test]
    fn bcf_62a_update_id_is_neither_exported_nor_imported() {
        let (board, d) = parse("[web]\nupdate-check = true\nupdate-id = \"0123456789abcdef\"\n");
        assert!(d.is_empty());
        // The board's own saves keep it.
        let mut compact = String::new();
        write_compact(&mut compact, &board).unwrap();
        assert!(compact.contains("update-id = \"0123456789abcdef\""));
        let info = ExportInfo {
            firmware: "0.1.5",
            unique_name: "spork-1",
            saves: 1,
        };
        for secrets in [false, true] {
            let mut s = String::new();
            write_export(&mut s, &board, HW, &info, secrets).unwrap();
            assert!(!s.contains("update-id"), "{s}");
            assert!(s.contains("update-check = true"));
        }
        // An import keeps the board's number, whatever the file says.
        let (c, n, _) = import_text(
            "[web]\nupdate-check = true\nupdate-id = \"fedcba9876543210\"\n",
            &board,
        );
        assert_eq!(c.get(Key::WebUpdateId), Some(Val::Str(b"0123456789abcdef")));
        assert_eq!(n.applied, 1);
        let (none, _) = parse("");
        let (c, _, _) = import_text("[web]\nupdate-id = \"fedcba9876543210\"\n", &none);
        assert_eq!(c.get(Key::WebUpdateId), None);
        // Only 16 hex digits.
        let (_, d) = parse("[web]\nupdate-id = \"0123\"\n");
        assert_eq!(d.len(), 1);
        let (_, d) = parse("[web]\nupdate-id = \"0123456789abcdeg\"\n");
        assert_eq!(d.len(), 1);
    }

    #[test]
    fn bcf_64_import_replaces_keeps_secrets_and_rejected() {
        let (current, _) = parse(
            "[ramdisk]\nid = 3\ntype = \"removable\"\n[wifi]\nssid = \"old\"\npassword = \"oldpw\"\n[web]\nhostname = \"keep\"\n",
        );
        let (c, n, ev) = import_text(
            "[ramdisk]\nid = 5\n[wifi]\nssid = \"new\"\n[web]\nhostname = \"bad_name\"\n[bogus]\nx = 1\n",
            &current,
        );
        assert_eq!(c.get(Key::RamdiskId), Some(Val::Int(5)));
        assert_eq!(c.get(Key::RamdiskType), None, "left out: default");
        assert_eq!(c.get(Key::WifiSsid), Some(Val::Str(b"new")));
        assert_eq!(
            c.get(Key::WifiPassword),
            Some(Val::Str(b"oldpw")),
            "secret kept"
        );
        assert_eq!(
            c.get(Key::WebHostname),
            Some(Val::Str(b"keep")),
            "rejected keeps"
        );
        assert_eq!(
            n,
            ImportCounts {
                applied: 2,
                rejected: 2
            }
        );
        assert_eq!(
            ev,
            [
                "applied line 2: ramdisk.id",
                "applied line 4: wifi.ssid",
                "rejected line 6: invalid value for web.hostname, ignored",
                "rejected line 8: unknown table bogus",
            ]
        );
    }

    #[test]
    fn bcf_64_import_broken_header_rejects_table() {
        let (current, _) =
            parse("[ramdisk]\nid = 3\nsize = \"64K\"\n[passthrough]\nenabled = true\n");
        let (c, n, ev) = import_text("[ramdisk\nid = 4\n[passthrough]\nid = 2\n", &current);
        assert_eq!(c.get(Key::RamdiskId), Some(Val::Int(3)));
        assert_eq!(c.get(Key::RamdiskSize), Some(Val::Int(65536)));
        assert_eq!(c.get(Key::PassthroughId), Some(Val::Int(2)));
        assert_eq!(c.get(Key::PassthroughEnabled), None);
        assert_eq!(
            n,
            ImportCounts {
                applied: 1,
                rejected: 1
            }
        );
        assert_eq!(ev[1], "table [ramdisk] line 1 rejected");
    }

    #[test]
    fn bcf_64_import_of_an_export_gives_the_same_configuration() {
        let (current, _) = parse(
            "[ramdisk]\nid = 3\n[wifi]\nssid = \"lab\"\npassword = \"pw\"\n[board]\nexport-on-change = false\n",
        );
        let mut s = String::new();
        let info = ExportInfo {
            firmware: "x",
            unique_name: "y",
            saves: 1,
        };
        write_export(&mut s, &current, HW, &info, false).unwrap();
        let (c, n, _) = import_text(&s, &current);
        assert_eq!(c, current);
        assert_eq!(n.rejected, 0);
        assert_eq!(n.applied, 3);
    }

    #[test]
    fn bcf_81_commands() {
        assert_eq!(parse_command(b"board"), Ok(Command::Board));
        assert_eq!(
            parse_command(b"set ramdisk.id 3"),
            Ok(Command::Set {
                key: Key::RamdiskId,
                value: b"3"
            })
        );
        assert_eq!(
            parse_command(b"set  wifi.ssid  \"my lab\" "),
            Ok(Command::Set {
                key: Key::WifiSsid,
                value: b"\"my lab\""
            })
        );
        assert_eq!(
            parse_command(b"unset ramdisk.id"),
            Ok(Command::Unset(Key::RamdiskId))
        );
        assert_eq!(
            parse_command(b"set ramdisk.idd 3"),
            Err(CommandError::NoSuchKey(b"ramdisk.idd", Some("ramdisk.id")))
        );
        assert_eq!(
            parse_command(b"set ramdisk.id"),
            Err(CommandError::MissingValue)
        );
        assert_eq!(
            parse_command(b"export"),
            Ok(Command::Export { secrets: false })
        );
        assert_eq!(
            parse_command(b"export secrets"),
            Ok(Command::Export { secrets: true })
        );
        assert_eq!(parse_command(b"import"), Ok(Command::Import));
        assert_eq!(parse_command(b"reset-board"), Ok(Command::ResetBoard));
        assert_eq!(parse_command(b"wifi-from-card"), Ok(Command::WifiFromCard));
        assert_eq!(parse_command(b"help"), Ok(Command::Help));
        assert_eq!(parse_command(b"frob"), Err(CommandError::Unknown(b"frob")));
    }

    #[test]
    fn bcf_84_profile_command() {
        assert_eq!(
            parse_command(b"profile"),
            Ok(Command::Profile { cache: false })
        );
        assert_eq!(
            parse_command(b"profile cache"),
            Ok(Command::Profile { cache: true })
        );
        assert!(HELP.contains(":profile"));
    }

    #[test]
    fn scf_4_convert_ini_command() {
        assert_eq!(parse_command(b"convert-ini"), Ok(Command::ConvertIni));
        assert!(HELP.contains(":convert-ini"));
    }

    #[test]
    fn scf_90_card_mode_commands() {
        use crate::settings::CardMode;
        assert_eq!(parse_command(b"mode"), Ok(Command::Mode));
        assert_eq!(
            parse_command(b"convert native"),
            Ok(Command::Convert {
                target: CardMode::Native,
                confirmed: false
            })
        );
        assert_eq!(
            parse_command(b"convert compatible y"),
            Ok(Command::Convert {
                target: CardMode::Compatible,
                confirmed: true
            })
        );
        assert!(matches!(
            parse_command(b"convert nativ"),
            Err(CommandError::Usage(_))
        ));
        assert_eq!(
            parse_command(b"rom /roms/a b.rom y"),
            Ok(Command::Rom {
                path: b"/roms/a b.rom",
                confirmed: true
            })
        );
        assert!(HELP.contains(":convert native"));
    }

    #[test]
    fn bcf_81_value_check() {
        let mut scratch = [0u8; 128];
        assert_eq!(
            check_text(Key::RamdiskId, b"3", &mut scratch, HW),
            Ok(Val::Int(3))
        );
        assert_eq!(
            check_text(Key::RamdiskId, b"8", &mut scratch, HW)
                .unwrap_err()
                .to_string(),
            "line 1: invalid value for ramdisk.id, ignored"
        );
        assert_eq!(
            check_text(Key::WifiSsid, b"\"lab\"", &mut scratch, HW),
            Ok(Val::Str(b"lab"))
        );
        // BCF-81a: bare text is the text.
        assert_eq!(
            check_text(Key::WifiSsid, b"lab", &mut scratch, HW),
            Ok(Val::Str(b"lab"))
        );
        assert_eq!(
            check_text(Key::RamdiskSize, b"\"64K\"", &mut scratch, HW),
            Ok(Val::Int(65536))
        );
        let v = check_text(Key::RamdiskType, b"\"Removable\"", &mut scratch, HW).unwrap();
        assert_eq!(
            value_text::<32>(Key::RamdiskType, v).as_str(),
            "\"removable\""
        );
    }

    #[test]
    fn bcf_81_set_errors_say_what_is_expected() {
        let mut scratch = [0u8; 128];
        let msg = |k: Key, v: &[u8]| {
            let mut sc = [0u8; 128];
            let d = check_text(k, v, &mut sc, HW).unwrap_err();
            SetError {
                key: k,
                value: v,
                diagnostic: d,
                hw: HW,
            }
            .to_string()
        };
        let _ = &mut scratch;
        assert_eq!(
            msg(Key::RamdiskId, b"three"),
            "ramdisk.id = three: not a value; write text in quotes (\"...\"), or true, false or a number; expected a SCSI ID from 0 to 7"
        );
        assert_eq!(
            msg(Key::RamdiskId, b"9"),
            "ramdisk.id = 9: not accepted; expected a SCSI ID from 0 to 7"
        );
        assert_eq!(
            msg(Key::WifiSecurity, b"\"wpa4\""),
            "wifi.security = \"wpa4\": unknown name \"wpa4\" (did you mean \"wpa2\"?); expected one of \"wpa2\", \"wpa2-aes\", \"wpa3\", \"wpa3-wpa2\""
        );
    }

    #[test]
    fn bcf_81a_text_names_and_addresses_need_no_quotes() {
        let mut sc = [0u8; 128];
        let text = |k: Key, v: &[u8]| {
            let mut sc = [0u8; 128];
            let v = check_text(k, v, &mut sc, HW).map_err(|_| ()).unwrap();
            value_text::<80>(k, v).as_str().to_owned()
        };
        assert_eq!(text(Key::WifiSecurity, b"wpa3"), "\"wpa3\"");
        assert_eq!(text(Key::WifiSecurity, b"WPA3-WPA2"), "\"wpa3-wpa2\"");
        assert_eq!(text(Key::WebWifiAddress, b"10.99.0.50"), "\"10.99.0.50\"");
        assert_eq!(
            text(Key::WifiMac, b"02:00:00:00:00:01 "),
            "\"02:00:00:00:00:01\""
        );
        // The rest of the line, spaces and quotes included, is the text.
        assert_eq!(
            text(Key::WifiSsid, b"my \"lab\" net"),
            "\"my \\\"lab\\\" net\""
        );
        assert_eq!(text(Key::WifiSsid, b"1234"), "\"1234\"");
        // Quoted values work as before; numbers and booleans need no change.
        assert_eq!(text(Key::WifiSsid, b"\"lab\""), "\"lab\"");
        assert_eq!(text(Key::RamdiskId, b"3"), "3");
        assert!(check_text(Key::WebWifiAddress, b"10.99.0", &mut sc, HW).is_err());
        assert!(check_text(Key::WifiSecurity, b"wpa4", &mut sc, HW).is_err());
    }

    #[test]
    fn bcf_80_secrets_show_set_or_not_set() {
        let (c, _) = parse("[wifi]\npassword = \"hunter22\"\n");
        let mut s = String::new();
        write_effective(&mut s, &c, HW, None, None).unwrap();
        assert!(
            s.contains("[wifi]\r\nssid = \"\"  # default\r\npassword = (set)  # board\r\n"),
            "{s}"
        );
        assert!(s.contains("[web]\r\n"));
        assert!(s.contains("\r\npassword = (not set)  # default\r\n"));
        assert!(!s.contains("hunter22"));
    }
}
