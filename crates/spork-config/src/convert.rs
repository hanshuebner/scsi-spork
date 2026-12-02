//! Conversion of `bluescsi.ini` and `bluescsi_timings.ini` to `spork.toml`
//! text (SCF-4, SCF-30, SCF-31).
//!
//! [`KEYS`] maps every CFG- key to its table and `spork.toml` key. Values
//! are read by the CFG- rules (CFG-003 to CFG-005) and written in the
//! `spork.toml` form: numeric enumerations as names, bit masks as arrays,
//! automatic values as `"auto"`, `IMG0` to `IMG9` as `images`. A value the
//! CFG- rules reject is left out, so the converted text keeps the default
//! as `bluescsi.ini` does. Range checks stay with the `spork.toml` reader,
//! which applies the CFG- ranges.

use core::fmt::{self, Write};

use crate::image_name::DeviceType;
use crate::ini::{Ini, parse_bool, parse_int};
use crate::quirks::PROFILES;
use crate::scf::{DEVICE_TYPES, IMAGE_HANDLING, VENDOR_EXTENSIONS};
use crate::settings::{DevicePreset, Quirks, SystemPreset, WifiSecurity, parse_mac};

/// The `spork.toml` table a CFG- key goes to (SCF-30).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// `[SCSI]` global key: `[system]`.
    System,
    /// `WiFi*`: `[wifi]`.
    Wifi,
    /// `Initiator*` global keys: `[initiator]`.
    Initiator,
    /// Device key: `[defaults]` from `[SCSI]`, `[device.<n>]` from
    /// `[SCSIn]`.
    Device,
}

/// How a value is converted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Int,
    Str,
    /// Milliseconds; 255 is `"auto"`.
    MsAuto255,
    /// Microseconds; 0 is `"auto"`.
    UsAuto0,
    /// Device type number to name.
    Type,
    /// `Quirks` number to a profile array.
    Quirks,
    SystemPreset,
    DevicePreset,
    /// `DebugLogMask` to an array of IDs.
    Ids,
    /// `EjectButton` to an array of button numbers.
    Eject,
    /// `VendorExtensions` to an array of names and bit numbers.
    VendorExtensions,
    /// MB to a size string.
    Mib,
    /// KB to a size string.
    Kib,
    ImageHandling,
    WifiSecurity,
    Mac,
    /// `Dir`, `Dir1` to `Dir9` to `dirs`.
    Dirs,
    /// `IMG0` to `IMG9` to `images`.
    Images,
}

/// One CFG- key and its `spork.toml` equivalent.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub ini: &'static str,
    pub scope: Scope,
    pub toml: &'static str,
    pub kind: Kind,
}

const fn k(ini: &'static str, scope: Scope, toml: &'static str, kind: Kind) -> Key {
    Key {
        ini,
        scope,
        toml,
        kind,
    }
}

use Kind as K;
use Scope::{Device as D, Initiator as I, System as S, Wifi as W};

/// Every CFG- key of CFG-020 and CFG-030 with its `spork.toml` table, key
/// and conversion (SCF-30). `MaxSyncSpeed` is both a global and a device
/// key: in `[SCSI]` it sets both (CFG-021).
pub static KEYS: [Key; 104] = [
    k("System", S, "system", K::SystemPreset),
    k("Quirks", S, "quirks", K::Quirks),
    k("SelectionDelay", S, "selection-delay", K::MsAuto255),
    k("MaxSyncSpeed", S, "max-sync-speed", K::Int),
    k("PhyMode", S, "phy-mode", K::Int),
    k("InitPreDelay", S, "init-pre-delay", K::Int),
    k("InitPostDelay", S, "init-post-delay", K::Int),
    k("EnableUnitAttention", S, "enable-unit-attention", K::Bool),
    k("EnableSCSI2", S, "enable-scsi2", K::Bool),
    k("EnableSelLatch", S, "enable-sel-latch", K::Bool),
    k("MapLunsToIDs", S, "map-luns-to-ids", K::Bool),
    k("EnableParity", S, "enable-parity", K::Bool),
    k("UseFATAllocSize", S, "use-fat-alloc-size", K::Bool),
    k("EnableCDAudio", S, "enable-cd-audio", K::Bool),
    k("MaxVolume", S, "max-volume", K::Int),
    k(
        "EnableUSBMassStorage",
        S,
        "enable-usb-mass-storage",
        K::Bool,
    ),
    k(
        "USBMassStorageWaitPeriod",
        S,
        "usb-mass-storage-wait-period",
        K::Int,
    ),
    k(
        "USBMassStoragePresentImages",
        S,
        "usb-mass-storage-present-images",
        K::Bool,
    ),
    k("InvertStatusLED", S, "invert-status-led", K::Bool),
    k("DisableStatusLED", S, "disable-status-led", K::Bool),
    k("SpeedGrade", S, "speed-grade", K::Str),
    k("MaxBusWidth", S, "max-bus-width", K::Int),
    k("PhaseChangeDelay", S, "phase-change-delay", K::UsAuto0),
    k("DataPhaseDelay", S, "data-phase-delay", K::UsAuto0),
    k("BusFreeDelay", S, "bus-free-delay", K::UsAuto0),
    k("Dir", S, "dirs", K::Dirs),
    k("Dir1", S, "dirs", K::Dirs),
    k("Dir2", S, "dirs", K::Dirs),
    k("Dir3", S, "dirs", K::Dirs),
    k("Dir4", S, "dirs", K::Dirs),
    k("Dir5", S, "dirs", K::Dirs),
    k("Dir6", S, "dirs", K::Dirs),
    k("Dir7", S, "dirs", K::Dirs),
    k("Dir8", S, "dirs", K::Dirs),
    k("Dir9", S, "dirs", K::Dirs),
    k("Debug", S, "debug", K::Bool),
    k("DebugLogMask", S, "debug-ids", K::Ids),
    k("DebugIgnoreBusyFree", S, "debug-ignore-busy-free", K::Bool),
    k("DisableROMDrive", S, "disable-rom-drive", K::Bool),
    k("ROMDriveSCSIID", S, "rom-drive-scsi-id", K::Int),
    k("EnableToolbox", S, "enable-toolbox", K::Bool),
    k("ToolBoxSharedDir", S, "toolbox-shared-dir", K::Str),
    k("SCAModelLEDEnable", S, "sca-model-led-enable", K::Bool),
    k("DisableI2C", S, "disable-i2c", K::Bool),
    k("WiFiSSID", W, "ssid", K::Str),
    k("WiFiPassword", W, "password", K::Str),
    k("WiFiSecurity", W, "security", K::WifiSecurity),
    k("WiFiMACAddress", W, "mac-address", K::Mac),
    k("InitiatorMode", I, "mode", K::Bool),
    k("InitiatorID", I, "id", K::Int),
    k("InitiatorMaxRetry", I, "max-retry", K::Int),
    k("InitiatorUseRead10", I, "use-read10", K::Bool),
    k("InitiatorIdentify", I, "identify", K::Bool),
    k("InitiatorVHD", I, "vhd", K::Bool),
    k(
        "InitiatorImageHandling",
        I,
        "image-handling",
        K::ImageHandling,
    ),
    k("InitiatorParity", I, "parity", K::Bool),
    k("InitiatorBusWidth", I, "bus-width", K::Int),
    k("InitiatorMSC", I, "msc", K::Bool),
    k("InitiatorMSCInitDelay", I, "msc-init-delay", K::Int),
    k(
        "InitiatorMSCDisablePrefetch",
        I,
        "msc-disable-prefetch",
        K::Bool,
    ),
    k(
        "InitiatorMSCPrefetchSectors",
        I,
        "msc-prefetch-sectors",
        K::Int,
    ),
    k(
        "InitiatorMSCStatusInterval",
        I,
        "msc-status-interval",
        K::Int,
    ),
    k("InitiatorMSCReadOnly", I, "msc-read-only", K::Bool),
    k("Type", D, "type", K::Type),
    k("TypeModifier", D, "type-modifier", K::Int),
    k("Device", D, "device", K::DevicePreset),
    k("Vendor", D, "vendor", K::Str),
    k("Product", D, "product", K::Str),
    k("Version", D, "version", K::Str),
    k("Serial", D, "serial", K::Str),
    k("RightAlignStrings", D, "right-align-strings", K::Bool),
    k("NameFromImage", D, "name-from-image", K::Bool),
    k("BlockSize", D, "block-size", K::Int),
    k("SectorsPerTrack", D, "sectors-per-track", K::Int),
    k("HeadsPerCylinder", D, "heads-per-cylinder", K::Int),
    k("PrefetchBytes", D, "prefetch", K::Int),
    k("ImgDir", D, "image-dir", K::Str),
    k("IMG0", D, "images", K::Images),
    k("IMG1", D, "images", K::Images),
    k("IMG2", D, "images", K::Images),
    k("IMG3", D, "images", K::Images),
    k("IMG4", D, "images", K::Images),
    k("IMG5", D, "images", K::Images),
    k("IMG6", D, "images", K::Images),
    k("IMG7", D, "images", K::Images),
    k("IMG8", D, "images", K::Images),
    k("IMG9", D, "images", K::Images),
    k("EjectButton", D, "eject-buttons", K::Eject),
    k("EjectBlinkTimes", D, "eject-blink-times", K::Int),
    k("EjectBlinkPeriod", D, "eject-blink-period", K::Int),
    k("CDAVolume", D, "cda-volume", K::Int),
    k("ReinsertCDOnInquiry", D, "reinsert-cd-on-inquiry", K::Bool),
    k("ReinsertAfterEject", D, "reinsert-after-eject", K::Bool),
    k("StartEjected", D, "start-ejected", K::Bool),
    k(
        "DisableMacSanityCheck",
        D,
        "disable-mac-sanity-check",
        K::Bool,
    ),
    k("SectorSDBegin", D, "sector-sd-begin", K::Int),
    k("SectorSDEnd", D, "sector-sd-end", K::Int),
    k(
        "VendorExtensions",
        D,
        "vendor-extensions",
        K::VendorExtensions,
    ),
    k("TapeCapacityMB", D, "tape-capacity", K::Mib),
    k("TapeEarlyWarningKB", D, "tape-early-warning", K::Kib),
    k("TapeCreateVolumes", D, "tape-create-volumes", K::Bool),
    k("MaxSyncSpeed", D, "max-sync-speed", K::Int),
    k("TapeDensity", D, "tape-density", K::Int),
    k("InitiatorStartSector", D, "initiator-start-sector", K::Int),
];

/// Something about the conversion worth a log line; `line` is the line of
/// `bluescsi.ini`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note<'a> {
    pub line: u32,
    pub key: &'a [u8],
    pub kind: NoteKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    /// A key that is no CFG- key.
    UnknownKey,
    /// A section other than `[SCSI]` and `[SCSI0]` to `[SCSI15]`.
    UnknownSection,
    /// A global key in a `[SCSIn]` section, which has no effect there.
    NotADeviceKey,
    /// A value the CFG- rules reject; the default stays.
    InvalidValue,
}

impl fmt::Display for Note<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            NoteKind::UnknownKey => "unknown key",
            NoteKind::UnknownSection => "unknown section",
            NoteKind::NotADeviceKey => "not a device key",
            NoteKind::InvalidValue => "invalid value",
        };
        write!(
            f,
            "line {}: {} {}, not converted",
            self.line,
            what,
            crate::toml::Bytes(self.key)
        )
    }
}

/// The output did not fit in the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overflow;

/// Output into a byte buffer.
struct Out<'b> {
    buf: &'b mut [u8],
    len: usize,
    full: bool,
}

impl Out<'_> {
    fn bytes(&mut self, b: &[u8]) {
        match self.buf.get_mut(self.len..self.len + b.len()) {
            Some(dst) => {
                dst.copy_from_slice(b);
                self.len += b.len();
            }
            None => self.full = true,
        }
    }

    /// A TOML basic string.
    fn string(&mut self, v: &[u8]) {
        self.bytes(b"\"");
        for &b in v {
            match b {
                b'"' => self.bytes(b"\\\""),
                b'\\' => self.bytes(b"\\\\"),
                b'\t' => self.bytes(b"\t"),
                0..0x20 | 0x7F => {
                    let _ = write!(self, "\\u{:04X}", b);
                }
                _ => self.bytes(&[b]),
            }
        }
        self.bytes(b"\"");
    }

    /// `# <line>` for an original line.
    /// Control characters, which a TOML comment cannot hold, become `?`.
    fn comment(&mut self, line: &[u8], why: Option<&str>) {
        self.bytes(b"# ");
        for &b in line {
            self.bytes(&[if is_control(b) { b'?' } else { b }]);
        }
        if let Some(why) = why {
            self.bytes(b"  (");
            self.bytes(why.as_bytes());
            self.bytes(b")");
        }
        self.bytes(b"\n");
    }
}

impl Write for Out<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.bytes(s.as_bytes());
        Ok(())
    }
}

/// A byte a TOML comment cannot hold: control characters other than tab.
fn is_control(b: u8) -> bool {
    (b < 0x20 && b != b'\t') || b == 0x7F
}

/// The line number and the text of the line that `part` (a slice of
/// `text`) is on.
fn line_of<'a>(text: &'a [u8], part: &[u8]) -> (u32, &'a [u8]) {
    let offset = (part.as_ptr() as usize)
        .saturating_sub(text.as_ptr() as usize)
        .min(text.len());
    let start = text[..offset]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    let end = text[offset..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(text.len(), |i| offset + i);
    let line = text[..offset].iter().filter(|&&b| b == b'\n').count() as u32 + 1;
    (line, text[start..end].trim_ascii())
}

/// The CFG- keys named `key` (case-insensitive).
fn keys_named(key: &[u8]) -> impl Iterator<Item = &'static Key> + '_ {
    KEYS.iter()
        .filter(move |k| k.ini.as_bytes().eq_ignore_ascii_case(key))
}

/// `prefix` followed by `n` in decimal.
fn numbered<'b>(buf: &'b mut [u8; 12], prefix: &[u8], n: u8) -> &'b [u8] {
    let mut len = prefix.len();
    buf[..len].copy_from_slice(prefix);
    if n >= 10 {
        buf[len] = b'0' + n / 10;
        len += 1;
    }
    buf[len] = b'0' + n % 10;
    &buf[..len + 1]
}

/// The `[SCSIn]` sections, `n` decimal 0 to 15.
fn device_section(section: &[u8]) -> Option<u8> {
    (0..16u8).find(|&n| numbered(&mut [0; 12], b"SCSI", n).eq_ignore_ascii_case(section))
}

/// Writes `ini` as `spork.toml` text into `out` and returns its length
/// (SCF-30). With `comments`, each converted key has its original line as
/// a comment above it (SCF-4), and lines that are not converted appear as
/// comments with the reason. `note` receives what is not converted.
pub fn convert(
    ini: &Ini<'_>,
    out: &mut [u8],
    comments: bool,
    mut note: impl FnMut(Note<'_>),
) -> Result<usize, Overflow> {
    let mut o = Out {
        buf: out,
        len: 0,
        full: false,
    };
    if comments {
        o.bytes(b"# spork.toml converted from bluescsi.ini; each key has its\n");
        o.bytes(b"# bluescsi.ini line as a comment above it.\n");
    }
    for (name, scope) in [
        (&b"system"[..], Scope::System),
        (b"defaults", Scope::Device),
        (b"wifi", Scope::Wifi),
        (b"initiator", Scope::Initiator),
    ] {
        section(ini, b"SCSI", name, scope, comments, &mut o, &mut note);
    }
    for n in 0..16u8 {
        let (mut t, mut s) = ([0; 12], [0; 12]);
        let table = numbered(&mut t, b"device.", n);
        let name = numbered(&mut s, b"SCSI", n);
        section(ini, name, table, Scope::Device, comments, &mut o, &mut note);
    }
    // Sections that are not converted, once each.
    let text = ini.text();
    let mut header = false;
    for (i, e) in ini.entries().enumerate() {
        if e.section.eq_ignore_ascii_case(b"SCSI") || device_section(e.section).is_some() {
            continue;
        }
        let new_section = !ini
            .entries()
            .take(i)
            .any(|p| p.section.eq_ignore_ascii_case(e.section));
        let (line, original) = line_of(text, e.key);
        if new_section {
            note(Note {
                line,
                key: e.section,
                kind: NoteKind::UnknownSection,
            });
        }
        if comments {
            if !header {
                o.bytes(b"\n# Not converted:\n");
                header = true;
            }
            o.comment(original, Some("unknown section"));
        }
    }
    if o.full { Err(Overflow) } else { Ok(o.len) }
}

/// Writes the keys of `section` that go to `scope` as table `table`.
fn section(
    ini: &Ini<'_>,
    section: &[u8],
    table: &[u8],
    scope: Scope,
    comments: bool,
    o: &mut Out<'_>,
    note: &mut impl FnMut(Note<'_>),
) {
    let text = ini.text();
    let device_section = section != b"SCSI";
    // Lines about keys that are not converted are written in one pass per
    // section: the [system] pass for [SCSI], the only pass for [SCSIn].
    let reporting = device_section || table == b"system";
    let mut header = false;
    let mut write_header = |o: &mut Out<'_>| {
        if !header {
            header = true;
            o.bytes(b"\n[");
            o.bytes(table);
            o.bytes(b"]\n");
        }
    };
    let in_section = |e: &crate::ini::Entry<'_>| e.section.eq_ignore_ascii_case(section);
    for (i, e) in ini.entries().enumerate() {
        if !in_section(&e) {
            continue;
        }
        let (line, original) = line_of(text, e.key);
        let mut named = keys_named(e.key).peekable();
        if named.peek().is_none() {
            if reporting {
                note(Note {
                    line,
                    key: e.key,
                    kind: NoteKind::UnknownKey,
                });
                if comments {
                    write_header(o);
                    o.comment(original, Some("unknown key, not converted"));
                }
            }
            continue;
        }
        let Some(key) = named.find(|k| k.scope == scope) else {
            if device_section && reporting {
                note(Note {
                    line,
                    key: e.key,
                    kind: NoteKind::NotADeviceKey,
                });
                if comments {
                    write_header(o);
                    o.comment(original, Some("not a device key, not converted"));
                }
            }
            continue;
        };
        let earlier = |pred: &dyn Fn(&crate::ini::Entry<'_>) -> bool| {
            ini.entries().take(i).any(|p| in_section(&p) && pred(&p))
        };
        if earlier(&|p| p.key.eq_ignore_ascii_case(e.key)) {
            if comments {
                write_header(o);
                o.comment(original, Some("repeated key, the first one is used"));
            }
            continue;
        }
        let group = matches!(key.kind, Kind::Dirs | Kind::Images);
        if group && earlier(&|p| keys_named(p.key).any(|k| k.kind == key.kind)) {
            continue;
        }
        if e.value.is_empty() && !group {
            if comments {
                write_header(o);
                o.comment(original, Some("empty, the default is kept"));
            }
            continue;
        }
        write_header(o);
        if comments {
            if group {
                // Every first entry of the group, in file order.
                for (j, g) in ini.entries().enumerate() {
                    let member = in_section(&g) && keys_named(g.key).any(|k| k.kind == key.kind);
                    let repeated = ini
                        .entries()
                        .take(j)
                        .any(|p| in_section(&p) && p.key.eq_ignore_ascii_case(g.key));
                    if member && !repeated {
                        o.comment(line_of(text, g.key).1, None);
                    }
                }
            } else {
                o.comment(original, None);
            }
        }
        let start = o.len;
        let _ = write!(o, "{} = ", key.toml);
        let ok = match key.kind {
            Kind::Dirs => dirs(ini, section, o),
            Kind::Images => images(ini, section, device_section.then_some(&b"SCSI"[..]), o),
            _ => value(key.kind, e.value, o),
        };
        if ok {
            o.bytes(b"\n");
        } else {
            o.len = start;
            note(Note {
                line,
                key: e.key,
                kind: NoteKind::InvalidValue,
            });
            if comments {
                o.comment(b"", Some("invalid value, not converted"));
            }
        }
    }
}

/// `dirs`: `Dir` (default `/`), then `Dir1` to `Dir9` (CFG-020).
fn dirs(ini: &Ini<'_>, section: &[u8], o: &mut Out<'_>) -> bool {
    o.bytes(b"[");
    let mut first = true;
    for n in 0..10 {
        let mut buf = [0; 12];
        let key = match n {
            0 => &b"Dir"[..],
            _ => numbered(&mut buf, b"Dir", n),
        };
        let v = match (ini_get(ini, section, key), n) {
            (Some(v), _) => v,
            (None, 0) => b"/",
            (None, _) => continue,
        };
        if !first {
            o.bytes(b", ");
        }
        first = false;
        o.string(v);
    }
    o.bytes(b"]");
    true
}

/// `images`: `IMG0` to `IMG9` in order; an empty first entry when `IMG0`
/// is missing, so an image directory keeps its own first image (CFG-090,
/// CFG-091). A slot missing in `section` comes from `fallback`: the list of
/// a `[device.<id>]` table replaces the one of `[defaults]`, while in
/// `bluescsi.ini` each `[SCSIn] IMGn` key overrides only its `[SCSI]`
/// counterpart.
fn images(ini: &Ini<'_>, section: &[u8], fallback: Option<&[u8]>, o: &mut Out<'_>) -> bool {
    o.bytes(b"[");
    let mut first = true;
    for n in 0..10 {
        let mut buf = [0; 12];
        let key = numbered(&mut buf, b"IMG", n);
        let v = ini_get(ini, section, key).or_else(|| ini_get(ini, fallback?, key));
        let v = match (v, n) {
            (Some(v), _) => v,
            (None, 0) => b"",
            (None, _) => continue,
        };
        if !first {
            o.bytes(b", ");
        }
        first = false;
        o.string(v);
    }
    o.bytes(b"]");
    true
}

fn ini_get<'a>(ini: &Ini<'a>, section: &[u8], key: &[u8]) -> Option<&'a [u8]> {
    ini.entries()
        .find(|e| e.section.eq_ignore_ascii_case(section) && e.key.eq_ignore_ascii_case(key))
        .map(|e| e.value)
        .filter(|v| !v.is_empty())
}

/// An array of the set bits of `mask`, each written by `item`.
fn bit_array(o: &mut Out<'_>, mask: u32, mut item: impl FnMut(&mut Out<'_>, u32)) {
    o.bytes(b"[");
    let mut first = true;
    for bit in 0..32 {
        if mask & 1 << bit != 0 {
            if !first {
                o.bytes(b", ");
            }
            first = false;
            item(o, bit);
        }
    }
    o.bytes(b"]");
}

/// Writes the `spork.toml` value of a CFG- value; false if the CFG- rules
/// reject it.
fn value(kind: Kind, v: &[u8], o: &mut Out<'_>) -> bool {
    let int = parse_int(v);
    let u32_value = int.filter(|n| (0..=i64::from(u32::MAX)).contains(n));
    match kind {
        Kind::Bool => match parse_bool(v) {
            Some(b) => {
                let _ = write!(o, "{b}");
            }
            None => return false,
        },
        Kind::Int => match int {
            Some(n) => {
                let _ = write!(o, "{n}");
            }
            None => return false,
        },
        Kind::Str | Kind::Dirs | Kind::Images => o.string(v),
        Kind::MsAuto255 => match int {
            Some(255) => o.bytes(b"\"auto\""),
            Some(n) => {
                let _ = write!(o, "{n}");
            }
            None => return false,
        },
        Kind::UsAuto0 => match int {
            Some(0) => o.bytes(b"\"auto\""),
            Some(n) => {
                let _ = write!(o, "{n}");
            }
            None => return false,
        },
        Kind::Type => match int.and_then(DeviceType::from_key) {
            Some(t) => {
                let name = DEVICE_TYPES.iter().find(|d| d.1 == t).map_or("", |d| d.0);
                o.string(name.as_bytes());
            }
            None => return false,
        },
        Kind::Quirks => match int.and_then(Quirks::from_key) {
            Some(Quirks::None) => o.bytes(b"[]"),
            Some(q) => {
                let name = PROFILES.iter().find(|p| p.2 == q).map_or("", |p| p.0);
                o.bytes(b"[");
                o.string(name.as_bytes());
                o.bytes(b"]");
            }
            None => return false,
        },
        Kind::SystemPreset => match SystemPreset::from_name(v) {
            Some(p) => o.string(p.toml_name().as_bytes()),
            None => return false,
        },
        // An unknown name stays, so the device keeps no preset.
        Kind::DevicePreset => match DevicePreset::from_name(v) {
            Some(p) => o.string(p.toml_name().as_bytes()),
            None => o.string(v),
        },
        Kind::Ids => match u32_value {
            Some(m) => bit_array(o, m as u32, |o, bit| {
                let _ = write!(o, "{bit}");
            }),
            None => return false,
        },
        Kind::Eject => match int.filter(|n| (0..=3).contains(n)) {
            Some(m) => bit_array(o, m as u32, |o, bit| {
                let _ = write!(o, "{}", bit + 1);
            }),
            None => return false,
        },
        Kind::VendorExtensions => match u32_value {
            Some(m) => bit_array(o, m as u32, |o, bit| {
                match VENDOR_EXTENSIONS.iter().find(|x| u32::from(x.1) == bit) {
                    Some(x) => o.string(x.0.as_bytes()),
                    None => {
                        let _ = write!(o, "{bit}");
                    }
                }
            }),
            None => return false,
        },
        Kind::Mib | Kind::Kib => match u32_value {
            Some(0) => o.bytes(b"0"),
            Some(n) => {
                let unit = if kind == Kind::Mib { 'M' } else { 'K' };
                let _ = write!(o, "\"{n}{unit}\"");
            }
            None => return false,
        },
        Kind::ImageHandling => match IMAGE_HANDLING.iter().find(|h| int == Some(i64::from(h.1))) {
            Some(h) => o.string(h.0.as_bytes()),
            None => return false,
        },
        Kind::WifiSecurity => {
            const MODES: [(&[u8], WifiSecurity); 4] = [
                (b"WPA2", WifiSecurity::Wpa2),
                (b"WPA2AES", WifiSecurity::Wpa2Aes),
                (b"WPA3", WifiSecurity::Wpa3),
                (b"WPA3WPA2", WifiSecurity::Wpa3Wpa2),
            ];
            let mode = MODES.iter().find(|m| m.0.eq_ignore_ascii_case(v));
            match mode.and_then(|m| WifiSecurity::TOML_NAMES.iter().find(|t| t.1 == m.1)) {
                Some(t) => o.string(t.0.as_bytes()),
                None => return false,
            }
        }
        Kind::Mac => match parse_mac(v) {
            Some(_) => o.string(v),
            None => return false,
        },
    }
    true
}

/// The `bluescsi.ini` line a converted key came from: the comment above
/// line `line` of a text [`convert`] wrote with comments.
pub fn origin(text: &[u8], line: u32) -> Option<&[u8]> {
    let above = text
        .split(|&b| b == b'\n')
        .nth((line as usize).checked_sub(2)?)?;
    let comment = above.strip_prefix(b"# ")?;
    Some(comment.trim_ascii())
}

/// Writes `bluescsi_timings.ini` (CFG-141) as the `[timing]` table:
/// `[settings]` keys in `[timing]`, the other sections as subtables, names
/// in kebab case. Integers stay integers, `clk_for_audio` and `disable`
/// become booleans, other values strings.
pub fn convert_timings(ini: &Ini<'_>, out: &mut [u8], comments: bool) -> Result<usize, Overflow> {
    let mut o = Out {
        buf: out,
        len: 0,
        full: false,
    };
    let text = ini.text();
    let mut current: Option<&[u8]> = None;
    for (i, e) in ini.entries().enumerate() {
        let repeated = ini.entries().take(i).any(|p| {
            p.section.eq_ignore_ascii_case(e.section) && p.key.eq_ignore_ascii_case(e.key)
        });
        if repeated || e.value.is_empty() {
            continue;
        }
        if current.is_none_or(|c| !c.eq_ignore_ascii_case(e.section)) {
            current = Some(e.section);
            o.bytes(b"\n[timing");
            if !e.section.eq_ignore_ascii_case(b"settings") {
                o.bytes(b".");
                kebab(&mut o, e.section);
            }
            o.bytes(b"]\n");
        }
        if comments {
            o.comment(line_of(text, e.key).1, None);
        }
        kebab(&mut o, e.key);
        o.bytes(b" = ");
        let boolean =
            e.key.eq_ignore_ascii_case(b"clk_for_audio") || e.key.eq_ignore_ascii_case(b"disable");
        match (boolean, parse_bool(e.value), parse_int(e.value)) {
            (true, Some(b), _) => {
                let _ = write!(o, "{b}");
            }
            (false, _, Some(n))
                if e.value
                    .iter()
                    .all(|b| b.is_ascii_hexdigit() || matches!(b, b'x' | b'X' | b'-' | b'+')) =>
            {
                let _ = write!(o, "{n}");
            }
            _ => o.string(e.value),
        }
        o.bytes(b"\n");
    }
    if o.full { Err(Overflow) } else { Ok(o.len) }
}

/// A name in lower case with `-` for `_`.
fn kebab(o: &mut Out<'_>, name: &[u8]) {
    for &b in name {
        let c = if b == b'_' {
            b'-'
        } else {
            b.to_ascii_lowercase()
        };
        o.bytes(&[c]);
    }
}
