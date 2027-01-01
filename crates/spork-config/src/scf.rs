//! Settings from `spork.toml` (SCF-10 to SCF-25): the tables and keys,
//! their value types, host quirks per scope and the precedence of
//! CFG-010 with `[system]`, `[defaults]` and `[device.<id>]` (SCF-14).
//!
//! The keys mean what their `bluescsi.ini` equivalents mean (SCF-30); the
//! [`crate::convert`] module holds the mapping.

use crate::board::{BoardConfig, Hw};
use crate::image_name::{BLOCK_SIZES, DeviceType};
use crate::quirks::{BUS, EXCLUSIVE, QuirkSet};
use crate::settings::{
    Board, CardMode, DevicePreset, DeviceSettings, Diagnostic, LUN_POOL, LunSettings, Settings,
    SystemPreset, SystemSettings, WifiSecurity, apply_device_preset, apply_system_preset,
    parse_mac, same_name,
};
use crate::toml::{Array, Document, Entry, Value};

/// Keys of `[system]`.
pub static SYSTEM_KEYS: [&str; 36] = [
    "card-mode",
    "system",
    "quirks",
    "selection-delay",
    "max-sync-speed",
    "phy-mode",
    "init-pre-delay",
    "init-post-delay",
    "enable-unit-attention",
    "enable-scsi2",
    "enable-sel-latch",
    "map-luns-to-ids",
    "enable-parity",
    "use-fat-alloc-size",
    "enable-cd-audio",
    "max-volume",
    "enable-usb-mass-storage",
    "usb-mass-storage-wait-period",
    "usb-mass-storage-present-images",
    "invert-status-led",
    "disable-status-led",
    "speed-grade",
    "max-bus-width",
    "phase-change-delay",
    "data-phase-delay",
    "bus-free-delay",
    "dirs",
    "scan",
    "debug",
    "debug-ids",
    "debug-ignore-busy-free",
    "disable-rom-drive",
    "rom-drive-scsi-id",
    "sca-model-led-enable",
    "disable-i2c",
    "enable-front-panel",
];

/// Keys of `[defaults]` and `[device.<id>]`. `image` counts as `images`.
pub static DEVICE_KEYS: [&str; 39] = [
    "enabled",
    "type",
    "quirks",
    "type-modifier",
    "device",
    "vendor",
    "product",
    "version",
    "serial",
    "right-align-strings",
    "name-from-image",
    "block-size",
    "sectors-per-track",
    "heads-per-cylinder",
    "prefetch",
    "image-dir",
    "images",
    "eject-buttons",
    "eject-blink-times",
    "eject-blink-period",
    "cda-volume",
    "reinsert-cd-on-inquiry",
    "reinsert-after-eject",
    "start-ejected",
    "disable-mac-sanity-check",
    "overlay",
    "kiosk",
    "sector-sd-begin",
    "sector-sd-end",
    "vendor-extensions",
    "tape-capacity",
    "tape-early-warning",
    "tape-create-volumes",
    "max-sync-speed",
    "tape-density",
    "initiator-start-sector",
    "switch-image",
    "switch-on-reset",
    "image",
];

/// Keys of `[wifi]`.
pub static WIFI_KEYS: [&str; 4] = ["ssid", "password", "security", "mac-address"];

/// Keys of `[initiator]`.
pub static INITIATOR_KEYS: [&str; 16] = [
    "mode",
    "id",
    "max-retry",
    "density",
    "use-read10",
    "identify",
    "vhd",
    "image-handling",
    "parity",
    "bus-width",
    "msc",
    "msc-init-delay",
    "msc-disable-prefetch",
    "msc-prefetch-sectors",
    "msc-status-interval",
    "msc-read-only",
];

/// Keys of `[web]` (WEB- configuration keys).
pub static WEB_KEYS: [&str; 6] = [
    "hostname",
    "usb-address",
    "password",
    "wifi-address",
    "wifi-netmask",
    "wifi-gateway",
];

/// Keys of `[timing]`, from the `[settings]` section of
/// `bluescsi_timings.ini` (CFG-141).
pub static TIMING_KEYS: [&str; 5] = [
    "extends-speed-grade",
    "boot-with-sync-value",
    "boot-with-offset-value",
    "clk-hz",
    "disable",
];

static SCSI_SPEED_KEYS: [&str; 6] = [
    "delay0-cc",
    "delay1-cc",
    "total-period-adjust-cc",
    "max-sync",
    "read-delay1-cc",
    "read-total-period-adjust-cc",
];

/// Subtables of `[timing]` with their keys, from the other sections of
/// `bluescsi_timings.ini` (CFG-141).
pub static TIMING_TABLES: [(&str, &[&str]); 7] = [
    ("pll", &["refdiv", "vco-freq-hz", "pd1", "pd2"]),
    (
        "scsi",
        &["clk-period-ps", "req-delay-cc", "delay-100ns-cycles"],
    ),
    ("scsi-20", &SCSI_SPEED_KEYS),
    ("scsi-10", &SCSI_SPEED_KEYS),
    ("scsi-5", &SCSI_SPEED_KEYS),
    ("sdio", &["clk-div-pio", "clk-div-1mhz", "delay0", "delay1"]),
    ("audio", &["clk-div-pio", "clk-for-audio"]),
];

/// The tables of SCF-11.
pub static TABLES: [&str; 7] = [
    "system",
    "defaults",
    "device",
    "wifi",
    "web",
    "initiator",
    "timing",
];

/// Device type names (SCF-12); the first name of each type is the one
/// conversion writes.
pub static DEVICE_TYPES: [(&str, DeviceType); 15] = [
    ("fixed", DeviceType::Fixed),
    ("removable", DeviceType::Removable),
    ("cdrom", DeviceType::Optical),
    ("floppy", DeviceType::Floppy),
    ("mo", DeviceType::MagnetoOptical),
    ("tape", DeviceType::Tape),
    ("network", DeviceType::Network),
    ("zip100", DeviceType::Zip100),
    ("amiga-network", DeviceType::AmigaNetwork),
    ("printer", DeviceType::Printer),
    ("disk", DeviceType::Fixed),
    ("optical", DeviceType::Optical),
    ("magneto-optical", DeviceType::MagnetoOptical),
    ("daynaport", DeviceType::Network),
    ("zip", DeviceType::Zip100),
];

/// `[initiator] image-handling` names for the `InitiatorImageHandling`
/// values 0 to 2.
pub static IMAGE_HANDLING: [(&str, u8); 3] = [("skip", 0), ("copy", 1), ("overwrite", 2)];

/// `max-sync-speed` names (SCF-12).
pub static SYNC_NAMES: [(&str, u8); 4] = [
    ("async", 0),
    ("fast-5", 5),
    ("fast-10", 10),
    ("fast-20", 20),
];

/// Keys of a device table that act on the target as a whole; a LUN table
/// does not take them (SCF-70).
pub static TARGET_KEYS: [&str; 4] = [
    "max-sync-speed",
    "enabled",
    "switch-image",
    "switch-on-reset",
];

/// `vendor-extensions` names with their `VendorExtensions` bit.
pub static VENDOR_EXTENSIONS: [(&str, u8); 1] = [("plextor-d8", 0)];

/// The closest of `candidates` to `name`, if one is close enough to be a
/// typing error: an edit distance of at most a third of its length, and
/// at least 2.
pub fn closest(
    name: &[u8],
    candidates: impl Iterator<Item = &'static str>,
) -> Option<&'static str> {
    const MAX: usize = 40;
    if name.len() >= MAX {
        return None;
    }
    let mut best: Option<(usize, &'static str)> = None;
    for c in candidates {
        let cb = c.as_bytes();
        if cb.len() >= MAX {
            continue;
        }
        let mut row = [0usize; MAX];
        for (j, r) in row.iter_mut().enumerate().take(cb.len() + 1) {
            *r = j;
        }
        for (i, &a) in name.iter().enumerate() {
            let mut diag = row[0];
            row[0] = i + 1;
            for j in 0..cb.len() {
                let cost = usize::from(!a.eq_ignore_ascii_case(&cb[j]));
                let next = (row[j + 1] + 1).min(row[j] + 1).min(diag + cost);
                diag = row[j + 1];
                row[j + 1] = next;
            }
        }
        let d = row[cb.len()];
        if d <= (cb.len() / 3).max(2) && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, c));
        }
    }
    best.map(|(_, c)| c)
}

/// A size (SCF-12) in bytes: an integer, or a string of digits with
/// `K`, `M` or `G`.
pub fn size_bytes(v: Value<'_>) -> Option<i64> {
    match v {
        Value::Int(n) => Some(n),
        Value::Str(s) => {
            let digits = s.iter().take_while(|b| b.is_ascii_digit()).count();
            let scale = match s[digits..].trim_ascii() {
                b"" => Some(1),
                b"K" | b"k" => Some(1 << 10),
                b"M" | b"m" => Some(1 << 20),
                b"G" | b"g" => Some(1 << 30),
                _ => None,
            };
            match (
                crate::ini::parse_int(&s[..digits]).filter(|_| digits > 0),
                scale,
            ) {
                (Some(n), Some(scale)) => n.checked_mul(scale),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A dotted IPv4 address: four decimal numbers 0 to 255.
pub fn parse_ipv4(s: &[u8]) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut parts = s.split(|&b| b == b'.');
    for o in &mut out {
        let p = parts.next().unwrap_or(&[]);
        match crate::ini::parse_int(p) {
            Some(n)
                if (1..=3).contains(&p.len())
                    && p.iter().all(u8::is_ascii_digit)
                    && (0..=255).contains(&n) =>
            {
                *o = n as u8
            }
            _ => return None,
        }
    }
    parts.next().is_none().then_some(out)
}

/// Where a key is: for its diagnostics.
struct Cx<'d, 'a> {
    doc: &'d Document<'a>,
    diag: &'d mut dyn FnMut(Diagnostic<'a>),
    pos: usize,
    key: &'static str,
}

impl<'a> Cx<'_, 'a> {
    fn line(&self) -> u32 {
        self.doc.line(self.pos)
    }

    fn report(&mut self, d: Diagnostic<'a>) {
        (self.diag)(d);
    }

    fn bad<T>(&mut self) -> Option<T> {
        let d = Diagnostic::BadValue {
            line: self.line(),
            key: self.key,
        };
        self.report(d);
        None
    }

    fn bool(&mut self, v: Value<'a>) -> Option<bool> {
        match v {
            Value::Bool(b) => Some(b),
            _ => self.bad(),
        }
    }

    fn set_bool(&mut self, v: Value<'a>, out: &mut bool) {
        if let Some(b) = self.bool(v) {
            *out = b;
        }
    }

    fn int<T: TryFrom<i64>>(
        &mut self,
        v: Value<'a>,
        range: core::ops::RangeInclusive<i64>,
    ) -> Option<T> {
        match v {
            Value::Int(n) if range.contains(&n) => T::try_from(n).ok().or_else(|| self.bad()),
            _ => self.bad(),
        }
    }

    fn set_int<T: TryFrom<i64>>(
        &mut self,
        v: Value<'a>,
        range: core::ops::RangeInclusive<i64>,
        out: &mut T,
    ) {
        if let Some(n) = self.int(v, range) {
            *out = n;
        }
    }

    /// A string; an empty one means the key is not set.
    fn str(&mut self, v: Value<'a>) -> Option<Option<&'a [u8]>> {
        match v {
            Value::Str(s) => Some((!s.is_empty()).then_some(s)),
            _ => self.bad(),
        }
    }

    /// A name from `names`, compared with [`same_name`].
    fn name<T: Copy>(&mut self, v: Value<'a>, names: &[(&'static str, T)]) -> Option<T> {
        let Value::Str(s) = v else { return self.bad() };
        if let Some(&(_, t)) = names.iter().find(|(n, _)| same_name(n.as_bytes(), s)) {
            return Some(t);
        }
        let d = Diagnostic::UnknownName {
            line: self.line(),
            key: self.key,
            name: s,
            closest: closest(s, names.iter().map(|n| n.0)),
        };
        self.report(d);
        None
    }

    /// A duration (SCF-12) in units of `unit_us` microseconds: an integer
    /// in that unit, or a string with `us`, `ms` or `s` that is a whole
    /// number of units; `"auto"` gives `auto` where the key has one.
    fn duration(
        &mut self,
        v: Value<'a>,
        unit_us: i64,
        auto: Option<i64>,
        range: core::ops::RangeInclusive<i64>,
    ) -> Option<i64> {
        let n = match v {
            Value::Int(n) => Some(n),
            Value::Str(s) if s.eq_ignore_ascii_case(b"auto") => auto,
            Value::Str(s) => {
                let digits = s.iter().take_while(|b| b.is_ascii_digit()).count();
                let scale = match s[digits..].trim_ascii() {
                    b"us" | [0xC2, 0xB5, b's'] => Some(1),
                    b"ms" => Some(1000),
                    b"s" => Some(1_000_000),
                    _ => None,
                };
                let n = crate::ini::parse_int(&s[..digits]).filter(|_| digits > 0);
                match (n, scale) {
                    (Some(n), Some(scale)) => n
                        .checked_mul(scale)
                        .filter(|us| us % unit_us == 0)
                        .map(|us| us / unit_us),
                    _ => None,
                }
            }
            _ => None,
        };
        match n.filter(|n| range.contains(n)) {
            Some(n) => Some(n),
            None => self.bad(),
        }
    }

    /// A size (SCF-12) in units of `unit` bytes: an integer in bytes or a
    /// string with `K`, `M` or `G`, a whole number of units.
    fn size(
        &mut self,
        v: Value<'a>,
        unit: i64,
        range: core::ops::RangeInclusive<i64>,
    ) -> Option<i64> {
        match size_bytes(v)
            .filter(|b| *b >= 0 && b % unit == 0)
            .map(|b| b / unit)
            .filter(|n| range.contains(n))
        {
            Some(n) => Some(n),
            None => self.bad(),
        }
    }

    /// A sync rate (SCF-12): MB/s or a name of [`SYNC_NAMES`].
    fn sync(&mut self, v: Value<'a>) -> Option<u8> {
        match v {
            Value::Str(_) => self.name(v, &SYNC_NAMES),
            _ => self.int(v, 0..=255),
        }
    }

    /// An array of numbers in `range` as a bit mask (SCF-12).
    fn mask(&mut self, v: Value<'a>, range: core::ops::RangeInclusive<i64>) -> Option<u32> {
        let Value::Array(a) = v else {
            return self.bad();
        };
        let mut m = 0u32;
        for (item, _) in a.iter() {
            match item {
                Value::Int(n) if range.contains(&n) && (0..32).contains(&n) => m |= 1 << n,
                _ => return self.bad(),
            }
        }
        Some(m)
    }

    /// An array of up to 10 strings; empty strings leave their slot empty.
    fn paths(&mut self, v: Value<'a>) -> Option<[Option<&'a [u8]>; 10]> {
        let Value::Array(a) = v else {
            return self.bad();
        };
        let mut out = [None; 10];
        for (i, (item, _)) in a.iter().enumerate() {
            match (item, out.get_mut(i)) {
                (Value::Str(s), Some(slot)) => *slot = (!s.is_empty()).then_some(s),
                _ => return self.bad(),
            }
        }
        Some(out)
    }

    fn ipv4(&mut self, v: Value<'a>) -> Option<[u8; 4]> {
        match v {
            Value::Str(s) => parse_ipv4(s).or_else(|| self.bad()),
            _ => self.bad(),
        }
    }

    /// Applies a `quirks` array to `set` (SCF-21 to SCF-23). In a device
    /// scope, bus quirks are reported and left out. Within the array a
    /// quirk replaces an earlier one that excludes it, with a report; a
    /// quirk added in a device scope replaces an inherited one silently.
    fn quirks(&mut self, v: Value<'a>, mut set: QuirkSet, device: bool) -> QuirkSet {
        let Value::Array(a) = v else {
            self.bad::<()>();
            return set;
        };
        let mut here = QuirkSet::EMPTY;
        for (item, pos) in a.iter() {
            self.pos = pos;
            let Value::Str(name) = item else {
                self.bad::<()>();
                continue;
            };
            let (remove, bare) = match name {
                [b'-', rest @ ..] => (true, rest),
                _ => (false, name),
            };
            let Some(mut bits) = QuirkSet::named(bare) else {
                let d = Diagnostic::UnknownName {
                    line: self.line(),
                    key: "quirks",
                    name,
                    closest: closest(bare, QuirkSet::names()),
                };
                self.report(d);
                continue;
            };
            if remove {
                set = set.minus(bits);
                here = here.minus(bits);
                continue;
            }
            if device && bits.intersects(BUS) {
                let d = Diagnostic::BusQuirkInDevice {
                    line: self.line(),
                    quirk: bits.and(BUS).first_name(),
                };
                self.report(d);
                bits = bits.minus(BUS);
            }
            for group in EXCLUSIVE {
                if !bits.intersects(group) {
                    continue;
                }
                let others = group.minus(bits);
                if here.intersects(others) {
                    let d = Diagnostic::QuirkConflict {
                        line: self.line(),
                        dropped: here.and(others).first_name(),
                        kept: bits.and(group).first_name(),
                    };
                    self.report(d);
                }
                set = set.minus(others);
                here = here.minus(others);
            }
            set = set.union(bits);
            here = here.union(bits);
        }
        set
    }
}

/// Keys already given per table, for [`Diagnostic::DuplicateKey`].
#[derive(Default)]
struct Seen {
    system: u64,
    wifi: u64,
    initiator: u64,
    web: u64,
    defaults: u64,
    devices: [u64; 16],
}

/// The index of `key` in `keys`, with `image` counted as `images`.
fn index(keys: &[&'static str], key: &[u8]) -> Option<usize> {
    let key = if key == b"image" { b"images" } else { key };
    keys.iter().position(|k| k.as_bytes() == key)
}

/// Marks key `i` as given; false if it was given before.
fn first(seen: &mut u64, i: usize) -> bool {
    let fresh = *seen & 1 << i == 0;
    *seen |= 1 << i;
    fresh
}

/// A device table: `[defaults]` or one ID.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Defaults,
    Id(u8),
}

impl<'a> Settings<'a> {
    /// Settings from a `spork.toml` document (SCF-14): built-in defaults,
    /// the system preset, `[system]` and the other global tables,
    /// `[defaults]`, per ID the device preset and `[device.<id>]`.
    /// Messages for the log go to `diag`.
    pub fn from_toml(
        doc: &Document<'a>,
        board: Board,
        mut diag: impl FnMut(Diagnostic<'a>),
    ) -> Self {
        Self::from_toml_dyn(doc, board, None, &mut diag)
    }

    /// Settings from a card's `spork.toml` document on a board with the
    /// board configuration `bcf` (BCF-30 to BCF-32): the board's values
    /// follow the built-in defaults, the card's board tables are reported
    /// and ignored, and the card's `[wifi]` applies only while the board
    /// has no WiFi network.
    pub fn from_toml_with(
        doc: &Document<'a>,
        board: Board,
        bcf: &'a BoardConfig,
        hw: Hw,
        mut diag: impl FnMut(Diagnostic<'a>),
    ) -> Self {
        Self::from_toml_dyn(doc, board, Some((bcf, hw)), &mut diag)
    }

    /// [`Settings::from_toml_with`] when `bcf` is given, else
    /// [`Settings::from_toml`].
    pub fn from_toml_for(
        doc: &Document<'a>,
        board: Board,
        bcf: Option<(&'a BoardConfig, Hw)>,
        mut diag: impl FnMut(Diagnostic<'a>),
    ) -> Self {
        Self::from_toml_dyn(doc, board, bcf, &mut diag)
    }

    fn from_toml_dyn(
        doc: &Document<'a>,
        board: Board,
        bcf: Option<(&'a BoardConfig, Hw)>,
        diag: &mut dyn FnMut(Diagnostic<'a>),
    ) -> Self {
        let mut s = SystemSettings::defaults(board);
        if let Some((b, hw)) = bcf {
            b.apply(&mut s, hw);
        }
        let board_wifi = bcf.is_some_and(|(b, _)| b.has_wifi());
        let mut defaults = DeviceSettings::default();
        let mut cx = Cx {
            doc,
            diag,
            pos: 0,
            key: "system",
        };

        // The card mode sets the defaults the rest builds on (SCF-51,
        // SCF-54): native mode starts without quirks and with unit
        // attention reported.
        if let Some(e) = doc.get(&["system", "card-mode"]) {
            cx.pos = e.pos;
            cx.key = "card-mode";
            if let Some(m) = cx.name(e.value, &CardMode::TOML_NAMES) {
                s.card_mode = m;
            }
            cx.key = "system";
        }
        if s.card_mode == CardMode::Native {
            s.quirks = crate::settings::Quirks::None;
        }
        let native = s.card_mode.is_native();

        // Step 2: system preset.
        if let Some(e) = doc.get(&["system", "system"]) {
            cx.pos = e.pos;
            match e.value {
                Value::Str(name) => match SystemPreset::from_toml_name(name) {
                    Some(p) => {
                        apply_system_preset(p, &mut s, &mut defaults);
                        cx.report(Diagnostic::UsingSystemPreset(name));
                    }
                    None => cx.report(Diagnostic::UnknownSystemPreset(name)),
                },
                _ => {
                    cx.bad::<()>();
                }
            }
        }

        // Step 3: global tables and [defaults].
        let mut seen = Seen::default();
        let mut later = Later::default();
        let mut last_unknown: Option<&'a [u8]> = None;
        let mut defaults_reported = false;
        for e in doc.entries() {
            let segs = e.path.segments();
            cx.pos = e.pos;
            if e.array_table {
                if last_unknown != Some(segs[0]) {
                    last_unknown = Some(segs[0]);
                    let d = Diagnostic::UnknownTable {
                        line: cx.line(),
                        name: segs[0],
                        closest: None,
                    };
                    cx.report(d);
                }
                continue;
            }
            let table = segs[0];
            if bcf.is_some()
                && segs.len() > 1
                && let Some(&t) = crate::board::TABLES.iter().find(|t| t.as_bytes() == table)
                && t != "system"
                && (t != "wifi" || board_wifi)
                // `[initiator]` is the card's but for its board key
                // (INI-005).
                && (t != "initiator" || crate::board::Key::find(table, segs[1]).is_some())
            {
                let d = Diagnostic::BoardSetting {
                    line: cx.line(),
                    table: t,
                    key: segs[1],
                };
                cx.report(d);
                continue;
            }
            if segs.len() == 1 {
                let d = Diagnostic::UnknownKey {
                    line: cx.line(),
                    table: "top level",
                    key: table,
                    closest: closest(table, TABLES.iter().copied()),
                };
                cx.report(d);
                continue;
            }
            match table {
                b"system" => {
                    if let Some(i) = known(&mut cx, &e, 1, "system", &SYSTEM_KEYS)
                        && dup_free(&mut cx, &mut seen.system, i, SYSTEM_KEYS[i])
                    {
                        if native && matches!(SYSTEM_KEYS[i], "scan" | "dirs") {
                            let d = Diagnostic::NativeIgnored {
                                line: cx.line(),
                                table: "system",
                                key: segs[1],
                            };
                            cx.report(d);
                            continue;
                        }
                        system_key(&mut cx, SYSTEM_KEYS[i], e.value, &mut s, board, &mut later);
                    }
                }
                b"defaults" if native => {
                    if !defaults_reported {
                        defaults_reported = true;
                        let d = Diagnostic::NativeIgnored {
                            line: cx.line(),
                            table: "defaults",
                            key: b"",
                        };
                        cx.report(d);
                    }
                }
                b"defaults" => {
                    if let Some(i) = known(&mut cx, &e, 1, "defaults", &DEVICE_KEYS)
                        && dup_free(&mut cx, &mut seen.defaults, i, DEVICE_KEYS[i])
                    {
                        match DEVICE_KEYS[i] {
                            "quirks" => later.defaults_quirks = Some((e.value, e.pos)),
                            "device" => later.defaults_device = Some((e.value, e.pos)),
                            key => {
                                device_key(&mut cx, key, e.value, &mut defaults, Scope::Defaults)
                            }
                        }
                    }
                }
                b"wifi" => {
                    if let Some(i) = known(&mut cx, &e, 1, "wifi", &WIFI_KEYS)
                        && dup_free(&mut cx, &mut seen.wifi, i, WIFI_KEYS[i])
                    {
                        wifi_key(&mut cx, WIFI_KEYS[i], e.value, &mut s);
                    }
                }
                b"initiator" => {
                    if let Some(i) = known(&mut cx, &e, 1, "initiator", &INITIATOR_KEYS)
                        && dup_free(&mut cx, &mut seen.initiator, i, INITIATOR_KEYS[i])
                    {
                        initiator_key(&mut cx, INITIATOR_KEYS[i], e.value, &mut s, board);
                    }
                }
                b"web" => {
                    if let Some(i) = known(&mut cx, &e, 1, "web", &WEB_KEYS)
                        && dup_free(&mut cx, &mut seen.web, i, WEB_KEYS[i])
                    {
                        web_key(&mut cx, WEB_KEYS[i], e.value, &mut s, &mut later);
                    }
                }
                b"timing" => timing_key(&mut cx, &e),
                b"device" => {}
                _ => {
                    if last_unknown != Some(table) {
                        last_unknown = Some(table);
                        let d = Diagnostic::UnknownTable {
                            line: cx.line(),
                            name: table,
                            closest: closest(table, TABLES.iter().copied()),
                        };
                        cx.report(d);
                    }
                }
            }
        }
        if s.preset == Some(SystemPreset::MacPlus) && s.debug {
            s.debug = false;
            cx.report(Diagnostic::MacPlusDebugForcedOff);
        }
        // Native mode assigns no image by name (SCF-62).
        if !later.scan || native {
            s.dirs = [None; 10];
        }
        match later.wifi_static {
            [None, None, None] => {}
            [Some(a), Some(m), Some(g)] => s.web.wifi_static = Some([a, m, g]),
            _ => cx.report(Diagnostic::IncompleteStaticAddress),
        }

        // Quirks: [system] or the preset (SCF-24), then [defaults].
        let base = s.card_mode.base_quirks();
        s.quirk_set = match later.system_quirks {
            Some((v, pos)) => {
                cx.pos = pos;
                cx.key = "quirks";
                cx.quirks(v, base, false)
            }
            None => base.union(QuirkSet::of(s.quirks)),
        };
        s.apply_quirk_keys();
        s.quirks = s.quirk_set.profile();
        defaults.quirks = s.quirk_set;
        if let Some((v, pos)) = later.defaults_quirks {
            cx.pos = pos;
            cx.key = "quirks";
            defaults.quirks = cx.quirks(v, defaults.quirks, true);
        }

        // Steps 4 and 5: device defaults and presets per ID.
        let mut devices = [defaults; 16];
        let mut presets: [Option<(Value<'a>, usize)>; 16] = [None; 16];
        for e in doc.entries() {
            if let Some((id, key)) = device_entry(&e, board)
                && key == b"device"
                && presets[usize::from(id)].is_none()
            {
                presets[usize::from(id)] = Some((e.value, e.pos));
            }
        }
        cx.key = "device";
        for (id, d) in devices.iter_mut().enumerate().take(usize::from(board.ids)) {
            d.preset = None;
            let Some((v, pos)) = presets[id].or(later.defaults_device) else {
                continue;
            };
            cx.pos = pos;
            let Value::Str(name) = v else {
                cx.bad::<()>();
                continue;
            };
            match DevicePreset::TOML_NAMES
                .iter()
                .find(|(n, _)| n.as_bytes().eq_ignore_ascii_case(name))
            {
                Some(&(_, p)) => apply_device_preset(p, d),
                None => cx.report(Diagnostic::UnknownDevicePreset { id: id as u8, name }),
            }
        }

        // Step 6: [device.<id>]; the tables of LUNs 1 to 7 and of the
        // SCA drive are read into `scratch` for their messages (SCF-63,
        // SCF-70, SCF-71).
        let mut reported_ids = 0u32;
        let mut reported_luns = [0u8; 16];
        let mut reported_sca = false;
        let mut seen_luns = [[0u64; 8]; 16];
        let mut seen_sca = 0u64;
        for e in doc.entries() {
            let segs = e.path.segments();
            if segs[0] != b"device" || e.array_table {
                continue;
            }
            cx.pos = e.pos;
            if segs.get(1) == Some(&&b"sca"[..]) && segs.len() >= 3 {
                if !reported_sca {
                    reported_sca = true;
                    let d = Diagnostic::NoScaConnector { line: cx.line() };
                    cx.report(d);
                }
                if let Some(i) = known(&mut cx, &e, 2, "device", &DEVICE_KEYS)
                    && dup_free(&mut cx, &mut seen_sca, i, DEVICE_KEYS[i])
                {
                    let mut scratch = defaults;
                    side_key(&mut cx, DEVICE_KEYS[i], e.value, &mut scratch, id_scope(0));
                }
                continue;
            }
            let id = segs
                .get(1)
                .filter(|s| !s.is_empty() && s.len() <= 3 && s.iter().all(u8::is_ascii_digit))
                .and_then(|s| crate::ini::parse_int(s));
            let (Some(id), true) = (id, segs.len() >= 3) else {
                let d = Diagnostic::UnknownKey {
                    line: cx.line(),
                    table: "device",
                    key: segs.get(1).copied().unwrap_or(b""),
                    closest: None,
                };
                cx.report(d);
                continue;
            };
            if id >= i64::from(board.ids) {
                if reported_ids & 1 << id.min(31) == 0 {
                    reported_ids |= 1 << id.min(31);
                    let d = Diagnostic::NoSuchId {
                        line: cx.line(),
                        id: id as u32,
                    };
                    cx.report(d);
                }
                continue;
            }
            let id = id as u8;
            let key_at = match segs {
                [_, _, b"lun", lun, _, ..] => {
                    let lun_n = crate::ini::parse_int(lun)
                        .filter(|n| lun.iter().all(u8::is_ascii_digit) && (0..8).contains(n));
                    let Some(lun_n) = lun_n else {
                        let d = Diagnostic::UnknownKey {
                            line: cx.line(),
                            table: "device",
                            key: lun,
                            closest: None,
                        };
                        cx.report(d);
                        continue;
                    };
                    if lun_n != 0 {
                        let lun_n = lun_n as u8;
                        devices[usize::from(id)].luns |= 1 << lun_n;
                        if let Some(i) = known(&mut cx, &e, 4, "device", &DEVICE_KEYS) {
                            let key = DEVICE_KEYS[i];
                            let seen = &mut seen_luns[usize::from(id)][usize::from(lun_n)];
                            if !dup_free(&mut cx, seen, i, key) {
                                continue;
                            }
                            if TARGET_KEYS.contains(&key) {
                                let d = Diagnostic::NotInLun {
                                    line: cx.line(),
                                    key,
                                };
                                cx.report(d);
                                continue;
                            }
                            let mut scratch = devices[usize::from(id)];
                            side_key(&mut cx, key, e.value, &mut scratch, id_scope(id));
                        }
                        continue;
                    }
                    4
                }
                _ => 2,
            };
            let Some(i) = known(&mut cx, &e, key_at, "device", &DEVICE_KEYS) else {
                continue;
            };
            let key = DEVICE_KEYS[i];
            if !dup_free(&mut cx, &mut seen.devices[usize::from(id)], i, key) {
                continue;
            }
            let d = &mut devices[usize::from(id)];
            match key {
                "device" => {}
                "quirks" => {
                    cx.key = "quirks";
                    d.quirks = cx.quirks(e.value, d.quirks, true);
                }
                _ => device_key(&mut cx, key, e.value, d, Scope::Id(id)),
            }
        }

        // SCF-70: a LUN table without keys configures its LUN too.
        for (_, id, lun) in lun_headers(doc.text()) {
            if u32::from(id) < u32::from(board.ids) {
                devices[usize::from(id)].luns |= 1 << lun;
            }
        }
        // SCF-71: the first LUN_POOL LUN tables are kept, each with the
        // keys of its ID's table but the image source; the keys were
        // checked above, so they are read again without messages.
        let mut luns: [Option<LunSettings<'a>>; LUN_POOL] = [None; LUN_POOL];
        let order =
            lun_headers(doc.text()).chain(doc.entries().filter_map(|e| match e.path.segments() {
                [b"device", id, b"lun", n, _, ..] if !e.array_table => {
                    let id = u8::try_from(crate::ini::parse_int(id)?).ok()?;
                    let n = u8::try_from(crate::ini::parse_int(n)?).ok()?;
                    (1..8).contains(&n).then_some((e.pos, id, n))
                }
                _ => None,
            }));
        for (pos, id, lun) in order {
            if u32::from(id) >= u32::from(board.ids)
                || luns.iter().flatten().any(|l| l.id == id && l.lun == lun)
            {
                continue;
            }
            let Some(free) = luns.iter_mut().find(|l| l.is_none()) else {
                if reported_luns[usize::from(id)] & 1 << lun == 0 {
                    reported_luns[usize::from(id)] |= 1 << lun;
                    cx.pos = pos;
                    let d = Diagnostic::LunNotServed {
                        line: cx.line(),
                        id,
                        lun: u32::from(lun),
                    };
                    cx.report(d);
                }
                continue;
            };
            let mut d = devices[usize::from(id)];
            d.images = [None; 10];
            d.image_block_sizes = [0; 10];
            d.img_dir = None;
            d.switch_image = None;
            d.luns = 0;
            let mut quiet = |_: Diagnostic<'a>| {};
            let mut qcx = Cx {
                doc,
                diag: &mut quiet,
                pos: 0,
                key: "device",
            };
            let mut seen = 0u64;
            for e in doc.entries() {
                let [b"device", eid, b"lun", n, _, ..] = e.path.segments() else {
                    continue;
                };
                if e.array_table
                    || crate::ini::parse_int(eid) != Some(i64::from(id))
                    || crate::ini::parse_int(n) != Some(i64::from(lun))
                {
                    continue;
                }
                qcx.pos = e.pos;
                if let Some(i) = known(&mut qcx, &e, 4, "device", &DEVICE_KEYS) {
                    let key = DEVICE_KEYS[i];
                    if first(&mut seen, i) && !TARGET_KEYS.contains(&key) {
                        side_key(&mut qcx, key, e.value, &mut d, id_scope(id));
                    }
                }
            }
            *free = Some(LunSettings { id, lun, device: d });
        }

        // SCF-61: in native mode an image without `type` is a fixed disk.
        if native {
            let mut warned = 0u16;
            for e in doc.entries() {
                if let Some((id, key)) = device_entry(&e, board)
                    && matches!(key, b"image" | b"images" | b"image-dir")
                    && devices[usize::from(id)].device_type.is_none()
                    && warned & 1 << id == 0
                {
                    warned |= 1 << id;
                    cx.pos = e.pos;
                    let d = Diagnostic::NoType {
                        line: cx.line(),
                        id,
                    };
                    cx.report(d);
                }
            }
        }

        // SCF-61a: a block size in an image's name that is not in use.
        let mut warned = 0u16;
        for e in doc.entries() {
            let Some((id, key)) = device_entry(&e, board) else {
                continue;
            };
            let d = &devices[usize::from(id)];
            if warned & 1 << id != 0 || d.block_size.is_some() || d.img_dir.is_some() {
                continue;
            }
            let odd = match key {
                b"image" | b"images" => d
                    .images
                    .iter()
                    .zip(&d.image_block_sizes)
                    .filter(|(_, own)| **own == 0)
                    .find_map(|(p, _)| unused_block_size((*p)?, d, native)),
                b"switch-image" if native && d.switch_files().is_some() => {
                    d.switch_image.and_then(|p| unused_block_size(p, d, native))
                }
                _ => None,
            };
            if let Some((path, named, used)) = odd {
                warned |= 1 << id;
                cx.pos = e.pos;
                let line = cx.line();
                cx.report(Diagnostic::NameBlockSize {
                    line,
                    id,
                    path,
                    named,
                    used,
                });
            }
        }

        // DSK-100: an overlay only on fixed, removable and MO disks.
        for e in doc.entries() {
            if let Some((id, key @ (b"overlay" | b"kiosk"))) = device_entry(&e, board) {
                let d = &devices[usize::from(id)];
                let on = if key == b"kiosk" { d.kiosk } else { d.overlay };
                if on
                    && d.device_type.is_some_and(|t| {
                        !matches!(
                            t,
                            DeviceType::Fixed | DeviceType::Removable | DeviceType::MagnetoOptical
                        )
                    })
                {
                    cx.pos = e.pos;
                    let line = cx.line();
                    let d = if key == b"kiosk" {
                        Diagnostic::KioskNotForType { line, id }
                    } else {
                        Diagnostic::OverlayNotForType { line, id }
                    };
                    cx.report(d);
                }
            }
        }

        // DSK-120, DSK-124: the image switch and what shares its pin.
        let switched = native && devices.iter().any(|d| d.switch_files().is_some());
        for e in doc.entries() {
            let Some((id, key)) = device_entry(&e, board) else {
                continue;
            };
            let d = &devices[usize::from(id)];
            cx.pos = e.pos;
            let line = cx.line();
            if key == b"switch-image" && d.switch_image.is_some() {
                if !native {
                    cx.report(Diagnostic::SwitchNeedsNative { line, id });
                } else if d.switch_files().is_none() {
                    cx.report(Diagnostic::SwitchNeedsImage { line, id });
                }
            }
            if key == b"eject-buttons" && switched && s.disable_i2c && d.eject_button & 2 != 0 {
                cx.report(Diagnostic::SwitchTakesButton { line, id });
            }
        }

        Settings {
            system: s,
            devices,
            luns,
        }
    }
}

/// The block size in the name of `path` and the one in use, when they
/// differ, for a disk or CD-ROM `d` without a block size key (SCF-61a).
fn unused_block_size<'a>(
    path: &'a [u8],
    d: &DeviceSettings<'_>,
    native: bool,
) -> Option<(&'a [u8], u32, u32)> {
    use crate::image_name;
    let t = d.device_type.unwrap_or(DeviceType::Fixed);
    if matches!(
        t,
        DeviceType::Tape | DeviceType::Network | DeviceType::AmigaNetwork | DeviceType::Printer
    ) {
        return None;
    }
    let name = path.rsplit(|&b| b == b'/').next().unwrap_or(path);
    let used = image_name::image_name(name, false)
        .filter(|_| !native)
        .and_then(|n| n.block_size)
        .unwrap_or(t.default_block_size());
    image_name::other_block_size(name, used).map(|named| (path, named, used))
}

/// The `[device.<id>.lun.<n>]` headers of a text, LUN 1 to 7, with their
/// positions.
fn lun_headers(text: &[u8]) -> impl Iterator<Item = (usize, u8, u8)> + '_ {
    let mut pos = 0;
    text.split(|&b| b == b'\n').filter_map(move |line| {
        let at = pos;
        pos += line.len() + 1;
        let t = line.trim_ascii();
        let inner = t.strip_prefix(b"[")?;
        if inner.first() == Some(&b'[') {
            return None;
        }
        let inner = inner.split(|&b| b == b']').next()?;
        let mut segs = inner.split(|&b| b == b'.').map(<[u8]>::trim_ascii);
        let digits = |s: &[u8]| !s.is_empty() && s.len() <= 3 && s.iter().all(u8::is_ascii_digit);
        match (
            segs.next(),
            segs.next(),
            segs.next(),
            segs.next(),
            segs.next(),
        ) {
            (Some(b"device"), Some(id), Some(b"lun"), Some(n), None) if digits(id) && digits(n) => {
                let id = crate::ini::parse_int(id)?;
                let n = crate::ini::parse_int(n)?;
                ((0..16).contains(&id) && (1..8).contains(&n)).then_some((at, id as u8, n as u8))
            }
            _ => None,
        }
    })
}

fn id_scope(id: u8) -> Scope {
    Scope::Id(id)
}

/// A key of a LUN table or of `[device.sca]`, read into a copy for its
/// messages; bus quirks are reported as in a device table (SCF-22).
fn side_key<'a>(
    cx: &mut Cx<'_, 'a>,
    key: &'static str,
    v: Value<'a>,
    d: &mut DeviceSettings<'a>,
    scope: Scope,
) {
    match key {
        "device" => {}
        "quirks" => {
            cx.key = "quirks";
            d.quirks = cx.quirks(v, d.quirks, true);
        }
        _ => device_key(cx, key, v, d, scope),
    }
}

/// `[device.<id>]` (or its LUN 0 table) entries for the board's IDs: the
/// ID and the key.
fn device_entry<'a>(e: &Entry<'a>, board: Board) -> Option<(u8, &'a [u8])> {
    let segs = e.path.segments();
    let (id, key) = match segs {
        [b"device", id, key] => (id, key),
        [b"device", id, b"lun", b"0", key] => (id, key),
        _ => return None,
    };
    if id.is_empty() || id.len() > 3 || !id.iter().all(u8::is_ascii_digit) || e.array_table {
        return None;
    }
    let id = crate::ini::parse_int(id)?;
    (id < i64::from(board.ids)).then_some((id as u8, *key))
}

/// Values applied after all entries are read.
struct Later<'a> {
    system_quirks: Option<(Value<'a>, usize)>,
    defaults_quirks: Option<(Value<'a>, usize)>,
    defaults_device: Option<(Value<'a>, usize)>,
    scan: bool,
    wifi_static: [Option<[u8; 4]>; 3],
}

impl Default for Later<'_> {
    fn default() -> Self {
        Later {
            system_quirks: None,
            defaults_quirks: None,
            defaults_device: None,
            scan: true,
            wifi_static: [None; 3],
        }
    }
}

/// The index in `keys` of the key at segment `at` of `e`, which must be
/// the last segment; an unknown key is reported with the closest name.
fn known<'a>(
    cx: &mut Cx<'_, 'a>,
    e: &Entry<'a>,
    at: usize,
    table: &'static str,
    keys: &[&'static str],
) -> Option<usize> {
    let segs = e.path.segments();
    let key = segs[at];
    let i = index(keys, key).filter(|_| segs.len() == at + 1);
    if i.is_none() {
        let d = Diagnostic::UnknownKey {
            line: cx.line(),
            table,
            key,
            closest: closest(key, keys.iter().copied()),
        };
        cx.report(d);
    }
    cx.key = i.map_or("", |i| keys[i]);
    i
}

/// Marks key `i` given; reports and returns false if it was given before.
fn dup_free(cx: &mut Cx<'_, '_>, seen: &mut u64, i: usize, key: &'static str) -> bool {
    if first(seen, i) {
        return true;
    }
    let d = Diagnostic::DuplicateKey {
        line: cx.line(),
        key,
    };
    cx.report(d);
    false
}

fn system_key<'a>(
    cx: &mut Cx<'_, 'a>,
    key: &'static str,
    v: Value<'a>,
    s: &mut SystemSettings<'a>,
    board: Board,
    later: &mut Later<'a>,
) {
    let ids_mask: u32 = if board.ids >= 16 { 0xFFFF } else { 0xFF };
    match key {
        "system" | "card-mode" => {}
        "quirks" => later.system_quirks = Some((v, cx.pos)),
        "selection-delay" => {
            if let Some(n) = cx.duration(v, 1000, Some(255), 0..=255) {
                s.selection_delay = n as u8;
            }
        }
        "max-sync-speed" => {
            if let Some(n) = cx.sync(v) {
                s.max_sync_speed = n;
            }
        }
        "phy-mode" => {
            let _ = cx.int::<i64>(v, i64::MIN..=i64::MAX);
        }
        "init-pre-delay" => {
            if let Some(n) = cx.duration(v, 1000, None, crate::settings::U32) {
                s.init_pre_delay_ms = n as u32;
            }
        }
        "init-post-delay" => {
            if let Some(n) = cx.duration(v, 1000, None, crate::settings::U32) {
                s.init_post_delay_ms = n as u32;
            }
        }
        "enable-unit-attention" => {
            let mut on = s.enable_unit_attention;
            cx.set_bool(v, &mut on);
            if matches!(v, Value::Bool(_)) {
                s.unit_attention_set = Some(on);
            }
        }
        "enable-scsi2" => cx.set_bool(v, &mut s.enable_scsi2),
        "enable-sel-latch" => cx.set_bool(v, &mut s.enable_sel_latch),
        "map-luns-to-ids" => cx.set_bool(v, &mut s.map_luns_to_ids),
        "enable-parity" => cx.set_bool(v, &mut s.enable_parity),
        "use-fat-alloc-size" => cx.set_bool(v, &mut s.use_fat_alloc_size),
        "enable-cd-audio" => cx.set_bool(v, &mut s.enable_cd_audio),
        "max-volume" => cx.set_int(v, 0..=100, &mut s.max_volume),
        "enable-usb-mass-storage" => cx.set_bool(v, &mut s.enable_usb_mass_storage),
        "usb-mass-storage-wait-period" => {
            if let Some(n) = cx.duration(v, 1000, None, crate::settings::U32) {
                s.usb_mass_storage_wait_period_ms = n as u32;
            }
        }
        "usb-mass-storage-present-images" => cx.set_bool(v, &mut s.usb_mass_storage_present_images),
        "invert-status-led" => cx.set_bool(v, &mut s.invert_status_led),
        "disable-status-led" => cx.set_bool(v, &mut s.disable_status_led),
        "speed-grade" => {
            if let Some(Some(g)) = cx.str(v) {
                s.speed_grade = g;
            }
        }
        "max-bus-width" => {
            if let Some(w) = cx.int::<u8>(v, 0..=255) {
                if w > board.max_width {
                    cx.report(Diagnostic::BusWidthClamped {
                        requested: w,
                        max: board.max_width,
                    });
                }
                s.max_bus_width = w.min(board.max_width);
            }
        }
        "phase-change-delay" => {
            if let Some(n) = cx.duration(v, 1, Some(0), crate::settings::U32) {
                s.phase_change_delay_us = n as u32;
            }
        }
        "data-phase-delay" => {
            if let Some(n) = cx.duration(v, 1, Some(0), crate::settings::U32) {
                s.data_phase_delay_us = n as u32;
            }
        }
        "bus-free-delay" => {
            if let Some(n) = cx.duration(v, 1, Some(0), crate::settings::U32) {
                s.bus_free_delay_us = n as u32;
            }
        }
        "dirs" => {
            if let Some(dirs) = cx.paths(v) {
                s.dirs = dirs;
            }
        }
        "scan" => cx.set_bool(v, &mut later.scan),
        "debug" => cx.set_bool(v, &mut s.debug),
        "debug-ids" => {
            if let Some(m) = cx.mask(v, 0..=31) {
                s.debug_log_mask = (m & ids_mask) as u16;
            }
        }
        "debug-ignore-busy-free" => cx.set_bool(v, &mut s.debug_ignore_busy_free),
        "disable-rom-drive" => cx.set_bool(v, &mut s.disable_rom_drive),
        "rom-drive-scsi-id" => {
            if let Some(id) = cx.int(v, 0..=i64::from(board.ids) - 1) {
                s.rom_drive_scsi_id = Some(id);
            }
        }
        "sca-model-led-enable" => cx.set_bool(v, &mut s.sca_model_led_enable),
        "disable-i2c" => cx.set_bool(v, &mut s.disable_i2c),
        _ => {}
    }
}

fn wifi_key<'a>(cx: &mut Cx<'_, 'a>, key: &'static str, v: Value<'a>, s: &mut SystemSettings<'a>) {
    match key {
        "ssid" | "password" => {
            let max = if key == "ssid" { 32 } else { 64 };
            match cx.str(v) {
                Some(t) if t.unwrap_or(b"").len() <= max => {
                    let t = t.unwrap_or(b"");
                    if key == "ssid" {
                        s.wifi_ssid = t;
                    } else {
                        s.wifi_password = t;
                    }
                }
                Some(_) => {
                    cx.bad::<()>();
                }
                None => {}
            }
        }
        "security" => {
            if let Some(m) = cx.name(v, &WifiSecurity::TOML_NAMES) {
                s.wifi_security = m;
            }
        }
        "mac-address" => match cx.str(v) {
            Some(Some(t)) => match parse_mac(t) {
                Some(m) => s.wifi_mac = Some(m),
                None => cx.report(Diagnostic::InvalidWifiMac(t)),
            },
            Some(None) => {}
            None => {}
        },
        _ => {}
    }
}

fn initiator_key<'a>(
    cx: &mut Cx<'_, 'a>,
    key: &'static str,
    v: Value<'a>,
    s: &mut SystemSettings<'a>,
    board: Board,
) {
    let i = &mut s.initiator;
    match key {
        "mode" => cx.set_bool(v, &mut i.mode),
        "id" => cx.set_int(v, 0..=i64::from(board.ids) - 1, &mut i.id),
        "max-retry" => cx.set_int(v, crate::settings::U32, &mut i.max_retry),
        "density" => cx.set_int(v, 0..=255, &mut i.density),
        "use-read10" => match v {
            Value::Str(t) if t.eq_ignore_ascii_case(b"auto") => i.use_read10 = None,
            _ => {
                if let Some(b) = cx.bool(v) {
                    i.use_read10 = Some(b);
                }
            }
        },
        "identify" => cx.set_bool(v, &mut i.identify),
        "vhd" => cx.set_bool(v, &mut i.vhd),
        "image-handling" => {
            if let Some(h) = cx.name(v, &IMAGE_HANDLING) {
                i.image_handling = h;
            }
        }
        "parity" => cx.set_bool(v, &mut i.parity),
        "bus-width" => {
            if let Some(w) = cx.int(v, 0..=1) {
                i.bus_width = Some(w);
            }
        }
        "msc" => cx.set_bool(v, &mut i.msc),
        "msc-init-delay" => {
            if let Some(n) = cx.duration(v, 1000, None, crate::settings::U32) {
                i.msc_init_delay_ms = n as u32;
            }
        }
        "msc-disable-prefetch" => cx.set_bool(v, &mut i.msc_disable_prefetch),
        "msc-prefetch-sectors" => cx.set_int(v, crate::settings::U32, &mut i.msc_prefetch_sectors),
        "msc-status-interval" => {
            if let Some(n) = cx.duration(v, 1000, None, crate::settings::U32) {
                i.msc_status_interval_ms = n as u32;
            }
        }
        "msc-read-only" => cx.set_bool(v, &mut i.msc_read_only),
        _ => {}
    }
}

fn web_key<'a>(
    cx: &mut Cx<'_, 'a>,
    key: &'static str,
    v: Value<'a>,
    s: &mut SystemSettings<'a>,
    later: &mut Later<'a>,
) {
    let w = &mut s.web;
    match key {
        "hostname" => match cx.str(v) {
            Some(Some(h))
                if h.len() <= 32 && h.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-') =>
            {
                w.hostname = h
            }
            Some(_) => {
                cx.bad::<()>();
            }
            None => {}
        },
        "usb-address" => {
            if let Some(a) = cx.ipv4(v) {
                w.usb_address = a;
            }
        }
        "password" => match cx.str(v) {
            Some(p) if p.unwrap_or(b"").len() <= 64 => w.password = p.unwrap_or(b""),
            Some(_) => {
                cx.bad::<()>();
            }
            None => {}
        },
        "wifi-address" => later.wifi_static[0] = cx.ipv4(v),
        "wifi-netmask" => later.wifi_static[1] = cx.ipv4(v),
        "wifi-gateway" => later.wifi_static[2] = cx.ipv4(v),
        _ => {}
    }
}

/// `[timing]` keys are checked by name; the custom speed grade they
/// describe is not applied yet.
fn timing_key<'a>(cx: &mut Cx<'_, 'a>, e: &Entry<'a>) {
    let segs = e.path.segments();
    match segs {
        [_, key] => {
            known(cx, e, 1, "timing", &TIMING_KEYS);
            let _ = key;
        }
        [_, table, _] => match TIMING_TABLES.iter().find(|(n, _)| n.as_bytes() == *table) {
            Some((_, keys)) => {
                known(cx, e, 2, "timing", keys);
            }
            None => {
                let d = Diagnostic::UnknownKey {
                    line: cx.line(),
                    table: "timing",
                    key: table,
                    closest: closest(table, TIMING_TABLES.iter().map(|t| t.0)),
                };
                cx.report(d);
            }
        },
        _ => {
            known(cx, e, 1, "timing", &TIMING_KEYS);
        }
    }
}

fn device_key<'a>(
    cx: &mut Cx<'_, 'a>,
    key: &'static str,
    v: Value<'a>,
    d: &mut DeviceSettings<'a>,
    scope: Scope,
) {
    let global = scope == Scope::Defaults;
    match key {
        "type" => {
            if let Some(t) = cx.name(v, &DEVICE_TYPES) {
                d.device_type = Some(t);
            }
        }
        "type-modifier" => cx.set_int(v, 0..=0x7F, &mut d.type_modifier),
        "vendor" | "product" | "version" | "serial" => {
            let field = match key {
                "vendor" => &mut d.vendor,
                "product" => &mut d.product,
                "version" => &mut d.version,
                _ => &mut d.serial,
            };
            if let Some(Some(t)) = cx.str(v) {
                if global {
                    field.global = Some(t);
                } else {
                    field.device = Some(t);
                }
            }
        }
        "right-align-strings" => cx.set_bool(v, &mut d.right_align_strings),
        "name-from-image" => cx.set_bool(v, &mut d.name_from_image),
        "block-size" => {
            let sizes = i64::from(*BLOCK_SIZES.start())..=i64::from(*BLOCK_SIZES.end());
            if let Some(b) = cx.size(v, 1, sizes) {
                d.block_size = Some(b as u32);
            }
        }
        "sectors-per-track" => {
            if let Some(n) = cx.int(v, 1..=255) {
                d.sectors_per_track = Some(n);
            }
        }
        "heads-per-cylinder" => {
            if let Some(n) = cx.int(v, 1..=255) {
                d.heads_per_cylinder = Some(n);
            }
        }
        "prefetch" => {
            if let Some(n) = cx.size(v, 1, crate::settings::U32) {
                d.prefetch_bytes = n as u32;
            }
        }
        "image-dir" => {
            if let Some(Some(t)) = cx.str(v) {
                d.img_dir = Some(t);
            }
        }
        "images" => match v {
            Value::Str(t) => {
                d.images = [
                    (!t.is_empty()).then_some(t),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                ];
                d.image_block_sizes = [0; 10];
            }
            _ => {
                if let Some((list, sizes)) = image_list(cx, v) {
                    d.images = list;
                    d.image_block_sizes = sizes;
                }
            }
        },
        "switch-image" => {
            if let Some(t) = cx.str(v) {
                d.switch_image = t.filter(|t| !t.is_empty());
            }
        }
        "switch-on-reset" => cx.set_bool(v, &mut d.switch_on_reset),
        "eject-buttons" => {
            if let Some(m) = cx.mask(v, 1..=2) {
                d.eject_button = (m >> 1) as u8;
            }
        }
        "eject-blink-times" => cx.set_int(v, crate::settings::U32, &mut d.eject_blink_times),
        "eject-blink-period" => {
            if let Some(n) = cx.duration(v, 1000, None, crate::settings::U32) {
                d.eject_blink_period_ms = n as u32;
            }
        }
        "cda-volume" => cx.set_int(v, 0..=255, &mut d.cda_volume),
        "reinsert-cd-on-inquiry" => cx.set_bool(v, &mut d.reinsert_cd_on_inquiry),
        "reinsert-after-eject" => cx.set_bool(v, &mut d.reinsert_after_eject),
        "start-ejected" => cx.set_bool(v, &mut d.start_ejected),
        "disable-mac-sanity-check" => cx.set_bool(v, &mut d.disable_mac_sanity_check),
        "overlay" => cx.set_bool(v, &mut d.overlay),
        "kiosk" => cx.set_bool(v, &mut d.kiosk),
        "sector-sd-begin" => cx.set_int(v, 0..=i64::MAX, &mut d.sector_sd_begin),
        "sector-sd-end" => cx.set_int(v, 0..=i64::MAX, &mut d.sector_sd_end),
        "vendor-extensions" => {
            if let Some(m) = vendor_extensions(cx, v) {
                d.vendor_extensions = m;
            }
        }
        "tape-capacity" => {
            if let Some(n) = cx.size(v, 1 << 20, crate::settings::U32) {
                d.tape_capacity_mb = n as u32;
            }
        }
        "tape-early-warning" => {
            if let Some(n) = cx.size(v, 1 << 10, crate::settings::U32) {
                d.tape_early_warning_kb = Some(n as u32);
            }
        }
        "tape-create-volumes" => cx.set_bool(v, &mut d.tape_create_volumes),
        "enabled" => cx.set_bool(v, &mut d.enabled),
        "max-sync-speed" => {
            if let Some(n) = cx.sync(v) {
                d.max_sync_speed = Some(n);
            }
        }
        "tape-density" => cx.set_int(v, 0..=255, &mut d.tape_density),
        "initiator-start-sector" => cx.set_int(v, 0..=i64::MAX, &mut d.initiator_start_sector),
        _ => {}
    }
}

/// `images`: up to 10 entries, each a path or an inline table
/// `{ path = "…", block-size = n }` (SCF-61); empty paths leave their
/// slot empty.
#[allow(clippy::type_complexity, reason = "the two arrays of the settings")]
fn image_list<'a>(
    cx: &mut Cx<'_, 'a>,
    v: Value<'a>,
) -> Option<([Option<&'a [u8]>; 10], [u16; 10])> {
    let Value::Array(a) = v else {
        return cx.bad();
    };
    let mut out = [None; 10];
    let mut sizes = [0u16; 10];
    for (i, (item, _)) in a.iter().enumerate() {
        if i >= 10 {
            return cx.bad();
        }
        match item {
            Value::Str(s) => out[i] = (!s.is_empty()).then_some(s),
            Value::Table(t) => {
                let mut path = None;
                for (k, val, pos) in t.iter() {
                    cx.pos = pos;
                    match (k, val) {
                        (b"path", Value::Str(s)) => path = Some(s),
                        (b"block-size", val) => {
                            let range =
                                i64::from(*BLOCK_SIZES.start())..=i64::from(*BLOCK_SIZES.end());
                            cx.key = "block-size";
                            if let Some(b) = cx.size(val, 1, range) {
                                sizes[i] = b as u16;
                            }
                            cx.key = "images";
                        }
                        _ => {
                            let d = Diagnostic::UnknownKey {
                                line: cx.line(),
                                table: "images",
                                key: k,
                                closest: closest(k, ["path", "block-size"].into_iter()),
                            };
                            cx.report(d);
                        }
                    }
                }
                match path {
                    Some(p) => out[i] = (!p.is_empty()).then_some(p),
                    None => return cx.bad(),
                }
            }
            _ => return cx.bad(),
        }
    }
    Some((out, sizes))
}

/// `vendor-extensions`: names of [`VENDOR_EXTENSIONS`] or bit numbers.
fn vendor_extensions<'a>(cx: &mut Cx<'_, 'a>, v: Value<'a>) -> Option<u32> {
    let Value::Array(a) = v else { return cx.bad() };
    let mut m = 0u32;
    for (item, pos) in Array::iter(&a) {
        cx.pos = pos;
        match item {
            Value::Int(n) if (0..32).contains(&n) => m |= 1 << n,
            Value::Str(_) => m |= 1 << cx.name(item, &VENDOR_EXTENSIONS)?,
            _ => return cx.bad(),
        }
    }
    Some(m)
}
