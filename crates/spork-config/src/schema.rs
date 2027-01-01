//! The configuration schema of the web interface (WEB-100): every key of
//! `spork.toml` and of the board configuration with where it is stored,
//! its label, one-line help, value type, unit, names, range, default,
//! the device types it applies to, its apply class (WEB-131) and whether
//! it is an advanced setting. [`write_json`] writes it as the JSON the
//! page renders its forms from; the firmware's build serves it gzipped
//! from flash.

use core::fmt::{self, Write};

use crate::board;
use crate::quirks::{PROFILES, QUIRKS};
use crate::scf;
use crate::settings::{DevicePreset, SystemPreset};

/// Where a key is stored (BCF-21, BCF-22).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    /// `spork.toml` only.
    Card,
    /// The board configuration only.
    Board,
    /// A board default that the card's value overrides (BCF-31).
    BoardDefault,
}

/// Value type of a key, as the form edits it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Bool,
    Int,
    Str,
    /// One of the names of a list ([`LISTS`]).
    Name,
    /// An integer in the unit, or a string with `us`, `ms` or `s`.
    Dur,
    /// An integer in bytes, or a string with `K`, `M` or `G`.
    Size,
    /// MB/s or a sync name.
    Sync,
    /// An array of numbers in the range.
    Nums,
    /// An array of paths.
    Paths,
    /// A path on the card.
    Path,
    /// An array of quirk and profile names (SCF-21).
    Quirks,
    Ip,
    Mac,
    /// Letters, digits and `-`.
    Host,
    /// A SCSI ID of the board.
    Id,
    /// An array of extension names or bit numbers.
    Ext,
    /// `true`, `false` or `"auto"`.
    BoolAuto,
    /// An array of host names or IPv4 addresses.
    Hosts,
}

impl Ty {
    fn name(self) -> &'static str {
        match self {
            Ty::Bool => "bool",
            Ty::Int => "int",
            Ty::Str => "str",
            Ty::Name => "name",
            Ty::Dur => "dur",
            Ty::Size => "size",
            Ty::Sync => "sync",
            Ty::Nums => "nums",
            Ty::Paths => "paths",
            Ty::Hosts => "hosts",
            Ty::Path => "path",
            Ty::Quirks => "quirks",
            Ty::Ip => "ip",
            Ty::Mac => "mac",
            Ty::Host => "host",
            Ty::Id => "id",
            Ty::Ext => "ext",
            Ty::BoolAuto => "boolauto",
        }
    }
}

/// When a changed key takes effect (WEB-131).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apply {
    /// When the targets are set up again (apply).
    Apply,
    /// At the host's next negotiation.
    Negotiation,
    /// After a restart.
    Restart,
}

/// One key.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// `system`, `device` (for `[defaults]` and `[device.<id>]`), `wifi`,
    /// `initiator`, `timing`, or a board table.
    pub table: &'static str,
    pub key: &'static str,
    pub store: Store,
    pub label: &'static str,
    /// The label under a heading that names what the label repeats
    /// (WEB-107a); empty for the label itself.
    pub short: &'static str,
    pub help: &'static str,
    pub ty: Ty,
    pub unit: &'static str,
    /// The list of names for [`Ty::Name`], [`Ty::Sync`] and [`Ty::Ext`];
    /// for [`Ty::Int`] and [`Ty::Nums`] the names of the values from
    /// `min` to `max` (WEB-107b).
    pub list: &'static str,
    /// Range of numbers, or of lengths for strings.
    pub min: i64,
    pub max: i64,
    /// The built-in default in TOML syntax; empty for none.
    pub default: &'static str,
    /// Device types the key applies to; empty for all.
    pub devices: &'static [&'static str],
    pub apply: Apply,
    pub advanced: bool,
    /// The section of the form (WEB-104, WEB-106).
    pub group: &'static str,
    /// The value is a password (WEB-111).
    pub secret: bool,
}

impl Field {
    const fn new(
        table: &'static str,
        key: &'static str,
        group: &'static str,
        label: &'static str,
        help: &'static str,
        ty: Ty,
    ) -> Field {
        Field {
            table,
            key,
            store: Store::Card,
            label,
            short: "",
            help,
            ty,
            unit: "",
            list: "",
            min: 0,
            max: 0,
            default: "",
            devices: &[],
            apply: Apply::Apply,
            advanced: false,
            group,
            secret: false,
        }
    }
    const fn short(mut self, s: &'static str) -> Self {
        self.short = s;
        self
    }
    const fn unit(mut self, u: &'static str) -> Self {
        self.unit = u;
        self
    }
    const fn list(mut self, l: &'static str) -> Self {
        self.list = l;
        self
    }
    const fn range(mut self, min: i64, max: i64) -> Self {
        self.min = min;
        self.max = max;
        self
    }
    const fn def(mut self, d: &'static str) -> Self {
        self.default = d;
        self
    }
    const fn on(mut self, d: &'static [&'static str]) -> Self {
        self.devices = d;
        self
    }
    const fn restart(mut self) -> Self {
        self.apply = Apply::Restart;
        self
    }
    const fn negotiation(mut self) -> Self {
        self.apply = Apply::Negotiation;
        self
    }
    const fn adv(mut self) -> Self {
        self.advanced = true;
        self
    }
    const fn board(mut self) -> Self {
        self.store = Store::Board;
        self
    }
    const fn board_default(mut self) -> Self {
        self.store = Store::BoardDefault;
        self
    }
    const fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    /// Whether `value` (a number) is in the key's range.
    pub fn in_range(&self, n: i64) -> bool {
        self.min == self.max || (self.min..=self.max).contains(&n)
    }
}

const U32: i64 = u32::MAX as i64;
static REMOVABLE: &[&str] = &["removable", "cdrom", "floppy", "mo", "zip100", "tape"];
static DISK: &[&str] = &["fixed", "removable", "floppy", "mo", "zip100"];
static CDROM: &[&str] = &["cdrom"];
static TAPE: &[&str] = &["tape"];
static OVERLAY: &[&str] = &["fixed", "removable", "mo"];

const fn sys(
    key: &'static str,
    group: &'static str,
    label: &'static str,
    help: &'static str,
    ty: Ty,
) -> Field {
    Field::new("system", key, group, label, help, ty)
}

const fn dev(
    key: &'static str,
    group: &'static str,
    label: &'static str,
    help: &'static str,
    ty: Ty,
) -> Field {
    Field::new("device", key, group, label, help, ty)
}

const fn ini(key: &'static str, label: &'static str, help: &'static str, ty: Ty) -> Field {
    Field::new("initiator", key, "initiator", label, help, ty).restart()
}

const fn brd(
    table: &'static str,
    key: &'static str,
    label: &'static str,
    help: &'static str,
    ty: Ty,
) -> Field {
    Field::new(table, key, table, label, help, ty).board()
}

/// Every key of `spork.toml` and the board configuration, in form order.
/// `[timing]` subtables come from [`scf::TIMING_TABLES`].
#[allow(
    clippy::large_const_arrays,
    reason = "a constant, so only the table of checks derived from it is in the firmware"
)]
pub const FIELDS: [Field; 133] = [
    // [system] (WEB-106).
    sys(
        "card-mode",
        "preset",
        "Card mode",
        "compatible: file names assign images and the original defaults apply; native: the configuration assigns every device",
        Ty::Name,
    )
    .list("card-mode")
    .def("\"compatible\""),
    sys(
        "system",
        "preset",
        "System preset",
        "Settings for a host family, applied before the keys below",
        Ty::Name,
    )
    .list("system"),
    sys(
        "quirks",
        "quirks",
        "Host quirks",
        "Quirk profiles and single quirks for every device",
        Ty::Quirks,
    )
    .def("[\"apple\"]"),
    sys(
        "enable-parity",
        "bus",
        "Parity check",
        "Check parity on data from the host",
        Ty::Bool,
    )
    .def("true"),
    sys(
        "enable-scsi2",
        "bus",
        "SCSI-2",
        "Sync and wide negotiation and SCSI-2 INQUIRY data",
        Ty::Bool,
    )
    .def("true"),
    sys(
        "enable-unit-attention",
        "bus",
        "Unit attention",
        "Report UNIT ATTENTION after a reset or medium change",
        Ty::Bool,
    )
    .def("false"),
    sys(
        "enable-sel-latch",
        "bus",
        "Selection latch",
        "Latch a selection seen while busy (Mac Plus style hosts)",
        Ty::Bool,
    )
    .def("false"),
    sys(
        "selection-delay",
        "bus",
        "Selection delay",
        "Wait after selection before answering; auto: 1 ms until the host shows SCSI-2",
        Ty::Dur,
    )
    .unit("ms")
    .range(0, 254)
    .def("\"auto\""),
    sys(
        "phase-change-delay",
        "bus",
        "Phase change delay",
        "Extra wait on every phase change; auto: 100 us for SCSI-1 hosts",
        Ty::Dur,
    )
    .unit("us")
    .range(0, U32)
    .def("\"auto\"")
    .adv(),
    sys(
        "data-phase-delay",
        "bus",
        "Data phase delay",
        "Wait before a data phase; auto: 400 us for SCSI-1 hosts",
        Ty::Dur,
    )
    .unit("us")
    .range(0, U32)
    .def("\"auto\"")
    .adv(),
    sys(
        "bus-free-delay",
        "bus",
        "Bus free delay",
        "Wait when going to BUS FREE; auto: 2 us for SCSI-1 hosts",
        Ty::Dur,
    )
    .unit("us")
    .range(0, U32)
    .def("\"auto\"")
    .adv(),
    sys(
        "max-sync-speed",
        "bus",
        "Fastest sync rate",
        "Highest synchronous rate offered to the host",
        Ty::Sync,
    )
    .unit("MB/s")
    .list("sync")
    .range(0, 255)
    .def("20")
    .negotiation(),
    sys(
        "max-bus-width",
        "bus",
        "Bus width",
        "16-bit where the board has a wide bus",
        Ty::Int,
    )
    .list("width")
    .range(0, 1)
    .def("0")
    .negotiation()
    .adv(),
    sys(
        "map-luns-to-ids",
        "bus",
        "Map LUNs to IDs",
        "LUN n of the selected ID addresses ID n (Atari Mega STE)",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    sys(
        "phy-mode",
        "bus",
        "PHY mode",
        "Accepted for old files; has no effect",
        Ty::Int,
    )
    .restart()
    .adv(),
    sys(
        "init-pre-delay",
        "bus",
        "Delay before start",
        "Wait after mounting the card, before the bus starts",
        Ty::Dur,
    )
    .unit("ms")
    .range(0, U32)
    .def("0")
    .restart()
    .adv(),
    sys(
        "init-post-delay",
        "bus",
        "Delay after start",
        "Wait after the bus starts",
        Ty::Dur,
    )
    .unit("ms")
    .range(0, U32)
    .def("0")
    .restart()
    .adv(),
    sys(
        "scan",
        "images",
        "Find images by name",
        "Look for image files by name (HD0.hda) in the directories",
        Ty::Bool,
    )
    .def("true"),
    sys(
        "dirs",
        "images",
        "Image directories",
        "Directories searched for image files, in order",
        Ty::Paths,
    )
    .short("Directories")
    .range(0, 10)
    .def("[\"/\"]"),
    sys(
        "use-fat-alloc-size",
        "images",
        "Capacity from allocation",
        "Report capacity from the contiguous allocation instead of the file length",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    sys(
        "debug",
        "logging",
        "Debug log",
        "Log every command and phase",
        Ty::Bool,
    )
    .def("false")
    .board_default(),
    sys(
        "debug-ids",
        "logging",
        "Debug IDs",
        "With debug on, log only these IDs",
        Ty::Nums,
    )
    .range(0, 15)
    .adv(),
    sys(
        "debug-ignore-busy-free",
        "logging",
        "Hide bus free lines",
        "With debug on, leave out BUS FREE and BUSY lines",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    sys(
        "invert-status-led",
        "led",
        "Invert LED",
        "The status LED is on when the pin is low",
        Ty::Bool,
    )
    .def("false")
    .board_default(),
    sys(
        "disable-status-led",
        "led",
        "LED off",
        "Keep the status LED off",
        Ty::Bool,
    )
    .def("false")
    .board_default(),
    sys(
        "sca-model-led-enable",
        "led",
        "SCA LED",
        "Drive the activity LED through the SCA connector",
        Ty::Bool,
    )
    .def("false")
    .board_default()
    .adv(),
    sys(
        "enable-usb-mass-storage",
        "usb",
        "Card reader mode",
        "Offer the card over USB at boot",
        Ty::Bool,
    )
    .def("false")
    .board_default()
    .restart(),
    sys(
        "usb-mass-storage-wait-period",
        "usb",
        "Card reader wait",
        "How long to wait for the computer at boot",
        Ty::Dur,
    )
    .unit("ms")
    .range(0, U32)
    .def("1000")
    .restart()
    .adv(),
    sys(
        "usb-mass-storage-present-images",
        "usb",
        "Present images",
        "Card reader mode shows the images as drives",
        Ty::Bool,
    )
    .def("false")
    .restart()
    .adv(),
    sys(
        "speed-grade",
        "speed",
        "Speed grade",
        "Clock of the chip; Custom takes the clock from the timing settings",
        Ty::Name,
    )
    .list("speed")
    .def("\"Default\"")
    .board_default()
    .restart(),
    sys(
        "enable-cd-audio",
        "audio",
        "CD audio",
        "Play CD audio tracks",
        Ty::Bool,
    )
    .adv(),
    sys(
        "max-volume",
        "audio",
        "Master volume",
        "Audio volume in percent",
        Ty::Int,
    )
    .unit("%")
    .range(0, 100)
    .def("100")
    .adv(),
    sys(
        "disable-rom-drive",
        "rom",
        "ROM drive off",
        "Leave a programmed ROM drive off",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    sys(
        "rom-drive-scsi-id",
        "rom",
        "ROM drive ID",
        "SCSI ID of the ROM drive",
        Ty::Id,
    )
    .short("SCSI ID")
    .adv(),
    sys(
        "disable-i2c",
        "misc",
        "Buttons on GPIO 16 and 17",
        "GPIO 16 and 17 read the two buttons; off: they carry the I2C bus",
        Ty::Bool,
    )
    .def("false")
    .board_default()
    .adv(),
    sys(
        "enable-front-panel",
        "misc",
        "Front panel",
        "Drive the front panel display and buttons",
        Ty::Bool,
    )
    .def("false")
    .board_default()
    .adv(),
    // [defaults] and [device.<id>] (WEB-104).
    dev(
        "image",
        "image",
        "Image",
        "One image file, or RAW:first:last for card sectors",
        Ty::Path,
    ),
    dev(
        "images",
        "image",
        "Image list",
        "Images the eject button steps through, in order",
        Ty::Paths,
    )
    .range(0, 10),
    dev(
        "image-dir",
        "image",
        "Image directory",
        "A directory whose files the eject button steps through",
        Ty::Path,
    ),
    dev(
        "switch-image",
        "image",
        "Image with the switch closed",
        "The image while the switch at the board is closed",
        Ty::Path,
    )
    .short("Switch closed")
    .on(DISK),
    dev(
        "switch-on-reset",
        "image",
        "Switch at bus reset",
        "A SCSI bus reset changes to the image the switch selects; otherwise only a start of the board does",
        Ty::Bool,
    )
    .def("false")
    .on(DISK),
    dev(
        "type",
        "type",
        "Device type",
        "What the host sees; default from the image name",
        Ty::Name,
    )
    .short("Type")
    .list("type")
    .def("\"fixed\""),
    dev(
        "device",
        "type",
        "Device preset",
        "Identity and settings of a known drive",
        Ty::Name,
    )
    .short("Preset")
    .list("device"),
    dev("vendor", "identity", "Vendor", "INQUIRY vendor", Ty::Str).range(0, 8),
    dev("product", "identity", "Product", "INQUIRY product", Ty::Str).range(0, 16),
    dev(
        "version",
        "identity",
        "Revision",
        "INQUIRY revision",
        Ty::Str,
    )
    .range(0, 4),
    dev(
        "serial",
        "identity",
        "Serial",
        "Unit serial number; default from the SD card",
        Ty::Str,
    )
    .range(0, 16),
    dev(
        "block-size",
        "type",
        "Block size",
        "Logical block size; default 512, or 2048 for optical drives; in compatible card mode the image's name can set it",
        Ty::Size,
    )
    .unit("bytes")
    .range(64, 8192)
    .def("512"),
    dev(
        "max-sync-speed",
        "type",
        "Fastest sync rate",
        "Highest synchronous rate this ID offers",
        Ty::Sync,
    )
    .unit("MB/s")
    .list("sync")
    .range(0, 255)
    .negotiation(),
    dev(
        "quirks",
        "quirks",
        "Quirks",
        "Quirks added (name) or removed (-name) for this device",
        Ty::Quirks,
    ),
    dev(
        "eject-buttons",
        "removable",
        "Eject buttons",
        "The board's buttons that eject this device",
        Ty::Nums,
    )
    .list("buttons")
    .range(1, 2)
    .on(REMOVABLE),
    dev(
        "eject-blink-times",
        "removable",
        "Eject blinks",
        "LED blinks on eject",
        Ty::Int,
    )
    .range(0, U32)
    .def("20")
    .on(REMOVABLE)
    .adv(),
    dev(
        "eject-blink-period",
        "removable",
        "Eject blink period",
        "LED blink period on eject",
        Ty::Dur,
    )
    .unit("ms")
    .range(0, U32)
    .def("50")
    .on(REMOVABLE)
    .adv(),
    dev(
        "reinsert-cd-on-inquiry",
        "removable",
        "Close tray on INQUIRY",
        "An ejected medium returns when the host sends INQUIRY",
        Ty::Bool,
    )
    .def("true")
    .on(REMOVABLE),
    dev(
        "reinsert-after-eject",
        "removable",
        "Reinsert after eject",
        "Reinsert the medium after an eject",
        Ty::Bool,
    )
    .def("true")
    .on(REMOVABLE),
    dev(
        "start-ejected",
        "removable",
        "Start ejected",
        "Start with the tray open",
        Ty::Bool,
    )
    .def("false")
    .on(REMOVABLE),
    dev(
        "cda-volume",
        "cdrom",
        "CD audio volume",
        "Initial volume, both channels",
        Ty::Int,
    )
    .short("Audio volume")
    .range(0, 255)
    .def("63")
    .on(CDROM),
    dev(
        "vendor-extensions",
        "cdrom",
        "Vendor extensions",
        "plextor-d8: the Plextor CD-DA read command",
        Ty::Ext,
    )
    .list("ext")
    .on(CDROM)
    .adv(),
    dev(
        "tape-capacity",
        "tape",
        "Tape capacity",
        "Capacity limit; 0 for none",
        Ty::Size,
    )
    .short("Capacity")
    .unit("M")
    .range(0, U32)
    .def("0")
    .on(TAPE),
    dev(
        "tape-early-warning",
        "tape",
        "Early warning",
        "Early-warning zone before the capacity limit",
        Ty::Size,
    )
    .unit("K")
    .range(0, U32)
    .on(TAPE),
    dev(
        "tape-density",
        "tape",
        "Density code",
        "Density reported until the host selects one",
        Ty::Int,
    )
    .range(0, 255)
    .def("19")
    .on(TAPE),
    dev(
        "tape-create-volumes",
        "tape",
        "Create volumes",
        "Unloading a full last volume creates the next one",
        Ty::Bool,
    )
    .def("true")
    .on(TAPE),
    dev(
        "sectors-per-track",
        "geometry",
        "Sectors per track",
        "Geometry in MODE SENSE",
        Ty::Int,
    )
    .range(1, 255)
    .on(DISK),
    dev(
        "heads-per-cylinder",
        "geometry",
        "Heads",
        "Geometry in MODE SENSE",
        Ty::Int,
    )
    .range(1, 255)
    .on(DISK),
    dev(
        "type-modifier",
        "advanced",
        "Type modifier",
        "Byte 1 of the INQUIRY data",
        Ty::Int,
    )
    .range(0, 127)
    .def("0")
    .adv(),
    dev(
        "right-align-strings",
        "advanced",
        "Right-align identity",
        "Right-align vendor, product and revision",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    dev(
        "name-from-image",
        "advanced",
        "Identity from file name",
        "Vendor and product from the image file name",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    dev(
        "prefetch",
        "advanced",
        "Read prefetch",
        "Read-ahead in bytes; 0 for off",
        Ty::Size,
    )
    .unit("bytes")
    .range(0, U32)
    .def("8192")
    .adv(),
    dev(
        "overlay",
        "image",
        "Overlay",
        "Writes go to <image>.ovl; the image stays unchanged",
        Ty::Bool,
    )
    .def("false")
    .on(OVERLAY),
    dev(
        "kiosk",
        "image",
        "Kiosk",
        "An overlay that is emptied at every power-up: the disk starts as its image",
        Ty::Bool,
    )
    .def("false")
    .on(OVERLAY),
    dev(
        "disable-mac-sanity-check",
        "advanced",
        "No Apple image check",
        "Skip the Apple image warnings",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    dev(
        "sector-sd-begin",
        "advanced",
        "First card sector",
        "Card sector range of a device preset",
        Ty::Int,
    )
    .range(0, U32)
    .def("0")
    .adv(),
    dev(
        "sector-sd-end",
        "advanced",
        "Last card sector",
        "Card sector range of a device preset",
        Ty::Int,
    )
    .range(0, U32)
    .def("0")
    .adv(),
    dev(
        "initiator-start-sector",
        "advanced",
        "Initiator start sector",
        "Initiator mode: start imaging this ID here",
        Ty::Int,
    )
    .range(0, U32)
    .def("0")
    .adv(),
    // SCF-15, WEB-104f: the "On the bus" switch of the ID's status line.
    dev(
        "enabled",
        "status",
        "On the bus",
        "Off takes the ID off the bus; its image stays on the card",
        Ty::Bool,
    )
    .def("true"),
    // [wifi] on the card (BCF-32).
    Field::new(
        "wifi",
        "ssid",
        "wifi",
        "Network",
        "WiFi network; used while the board has none",
        Ty::Str,
    )
    .range(0, 32)
    .restart(),
    Field::new(
        "wifi",
        "password",
        "wifi",
        "Passphrase",
        "8 to 63 characters, or 64 hex digits",
        Ty::Str,
    )
    .range(0, 64)
    .restart()
    .secret(),
    Field::new(
        "wifi",
        "security",
        "wifi",
        "Security",
        "WiFi security mode",
        Ty::Name,
    )
    .list("security")
    .def("\"wpa2\"")
    .restart(),
    Field::new(
        "wifi",
        "mac-address",
        "wifi",
        "MAC address",
        "xx:xx:xx:xx:xx:xx; default the module's",
        Ty::Mac,
    )
    .restart()
    .adv(),
    // [initiator].
    ini(
        "mode",
        "Initiator mode",
        "Start as initiator and image the devices on the bus",
        Ty::Bool,
    )
    .def("false"),
    ini("id", "Own ID", "SCSI ID of the board as initiator", Ty::Id).def("7"),
    ini(
        "max-retry",
        "Retries",
        "Read retries per failed block",
        Ty::Int,
    )
    .range(0, U32)
    .def("5"),
    ini(
        "density",
        "Tape density",
        "Density code selected before a tape is imaged; 0 is the drive's default",
        Ty::Int,
    )
    .range(0, 255)
    .def("0"),
    ini(
        "use-read10",
        "READ(10)",
        "Force READ(10) on or off; auto detects",
        Ty::BoolAuto,
    )
    .def("\"auto\""),
    ini(
        "identify",
        "IDENTIFY",
        "Select with ATN and send IDENTIFY",
        Ty::Bool,
    )
    .def("true"),
    ini("vhd", "VHD images", "Write fixed VHD images", Ty::Bool).def("false"),
    ini(
        "image-handling",
        "Existing images",
        "What to do when the image file exists",
        Ty::Name,
    )
    .list("handling")
    .def("\"copy\""),
    ini(
        "parity",
        "Parity",
        "Check parity on data from the target",
        Ty::Bool,
    )
    .def("true"),
    ini(
        "bus-width",
        "Bus width",
        "Requested bus width; setting it makes it mandatory",
        Ty::Int,
    )
    .list("width")
    .range(0, 1),
    ini(
        "msc",
        "USB drive mode",
        "Offer the targets as USB drives",
        Ty::Bool,
    )
    .def("false"),
    ini(
        "msc-init-delay",
        "USB drive delay",
        "Wait before USB drive mode",
        Ty::Dur,
    )
    .short("Delay")
    .unit("ms")
    .range(0, U32)
    .def("300")
    .adv(),
    ini(
        "msc-disable-prefetch",
        "No read-ahead",
        "Turn off read-ahead in USB drive mode",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    ini(
        "msc-prefetch-sectors",
        "Read-ahead",
        "Read-ahead in sectors",
        Ty::Int,
    )
    .range(0, U32)
    .def("32")
    .adv(),
    ini(
        "msc-status-interval",
        "Status interval",
        "Throughput log interval; 0 for off",
        Ty::Dur,
    )
    .unit("ms")
    .range(0, U32)
    .def("5000")
    .adv(),
    ini(
        "msc-read-only",
        "Read-only",
        "Refuse writes from the computer",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    // [timing].
    Field::new(
        "timing",
        "extends-speed-grade",
        "timing",
        "Base grade",
        "Speed grade the custom timing starts from",
        Ty::Name,
    )
    .list("speed")
    .def("\"Default\"")
    .restart()
    .adv(),
    Field::new(
        "timing",
        "boot-with-sync-value",
        "timing",
        "Forced sync period",
        "0 leaves negotiation alone",
        Ty::Int,
    )
    .range(0, 255)
    .def("0")
    .restart()
    .adv(),
    Field::new(
        "timing",
        "boot-with-offset-value",
        "timing",
        "Forced sync offset",
        "Offset with a forced period",
        Ty::Int,
    )
    .range(0, 15)
    .def("15")
    .restart()
    .adv(),
    Field::new(
        "timing",
        "clk-hz",
        "timing",
        "System clock",
        "Clock in Hz",
        Ty::Int,
    )
    .unit("Hz")
    .range(1, 252_000_000)
    .restart()
    .adv(),
    Field::new(
        "timing",
        "disable",
        "timing",
        "Timing off",
        "Ignore the custom timing",
        Ty::Bool,
    )
    .def("false")
    .restart()
    .adv(),
    // The board configuration (BCF-21).
    brd(
        "ramdisk",
        "id",
        "SCSI ID",
        "The RAM disk answers at this ID; unset for no RAM disk",
        Ty::Id,
    ),
    brd(
        "ramdisk",
        "size",
        "Size",
        "At most the board's RAM disk buffer",
        Ty::Size,
    )
    .unit("K"),
    brd(
        "ramdisk",
        "type",
        "Type",
        "Fixed or removable disk",
        Ty::Name,
    )
    .list("ramdisk-type")
    .def("\"fixed\""),
    brd(
        "ramdisk",
        "block-size",
        "Block size",
        "A power of two from 64 to 8192",
        Ty::Int,
    )
    .unit("bytes")
    .range(64, 8192)
    .def("512"),
    brd(
        "passthrough",
        "enabled",
        "Passthrough",
        "Present the whole card when no images are found",
        Ty::Bool,
    )
    .def("false"),
    brd(
        "passthrough",
        "id",
        "SCSI ID",
        "ID of the whole-card disk",
        Ty::Id,
    )
    .def("1"),
    brd(
        "passthrough",
        "read-only",
        "Read-only",
        "The whole-card disk refuses writes",
        Ty::Bool,
    )
    .def("false"),
    brd(
        "web",
        "enabled",
        "Web interface",
        "Serve this page",
        Ty::Bool,
    )
    .def("true")
    .restart(),
    brd(
        "web",
        "usb",
        "USB network link",
        "Serve the page over USB",
        Ty::Bool,
    )
    .def("true")
    .restart(),
    brd(
        "web",
        "hostname",
        "Host name",
        "Name on the network: <name>.local",
        Ty::Host,
    )
    .range(1, 32)
    .def("\"spork\"")
    .restart(),
    brd(
        "web",
        "usb-address",
        "USB address",
        "Address of the board on the USB link",
        Ty::Ip,
    )
    .def("\"10.83.0.1\"")
    .restart(),
    brd(
        "web",
        "password",
        "Web password",
        "Needed over WiFi; empty turns the WiFi server off",
        Ty::Str,
    )
    .short("Password")
    .range(0, 64)
    .restart()
    .secret(),
    brd(
        "web",
        "wifi-address",
        "WiFi address",
        "Static address; empty for DHCP",
        Ty::Ip,
    )
    .short("Address")
    .restart()
    .adv(),
    brd(
        "web",
        "wifi-netmask",
        "WiFi netmask",
        "With a static address",
        Ty::Ip,
    )
    .short("Netmask")
    .restart()
    .adv(),
    brd(
        "web",
        "wifi-gateway",
        "WiFi gateway",
        "With a static address",
        Ty::Ip,
    )
    .short("Gateway")
    .restart()
    .adv(),
    brd(
        "web",
        "update-check",
        "Check for new versions",
        "The page asks the update server for new firmware releases; unset until answered",
        Ty::Bool,
    ),
    brd(
        "web",
        "update-feed",
        "Update feed",
        "Address of the list of firmware releases",
        Ty::Str,
    )
    .range(1, 64)
    .def("\"https://updates.netzhansa.com/scsi-spork/releases.json\"")
    .adv(),
    brd(
        "web",
        "help-url",
        "Help service",
        "Address that Get help in the log view opens; empty hides the button",
        Ty::Str,
    )
    .range(0, 64)
    .def("\"https://scsi-spork.classic-computing.de/\"")
    .adv(),
    brd(
        "web",
        "update-id",
        "Board number",
        "Anonymous number sent with the update check; set while the check is on",
        Ty::Str,
    )
    .range(16, 16)
    .adv(),
    brd(
        "web",
        "allow-unsigned-firmware",
        "Allow unsigned firmware",
        "Install images without a release signature from the web interface; not settable over WiFi",
        Ty::Bool,
    )
    .def("false")
    .adv(),
    brd("wifi", "ssid", "Network", "WiFi network to join", Ty::Str)
        .range(0, 32)
        .restart(),
    brd(
        "wifi",
        "password",
        "Passphrase",
        "8 to 63 characters, or 64 hex digits",
        Ty::Str,
    )
    .range(0, 64)
    .restart()
    .secret(),
    brd(
        "wifi",
        "security",
        "Security",
        "WiFi security mode",
        Ty::Name,
    )
    .list("security")
    .def("\"wpa2\"")
    .restart(),
    brd(
        "wifi",
        "mac-address",
        "MAC address",
        "xx:xx:xx:xx:xx:xx; default the module's",
        Ty::Mac,
    )
    .restart()
    .adv(),
    brd(
        "board",
        "reset-sensing",
        "Reset sensing",
        "How the v2 Desktop board senses a bus reset",
        Ty::Name,
    )
    .list("reset")
    .def("\"shared\"")
    .restart()
    .adv(),
    brd(
        "board",
        "export-on-change",
        "Export on change",
        "Write a copy of the board configuration to the card after each save",
        Ty::Bool,
    )
    .def("true"),
    brd(
        "time",
        "timezone",
        "Time zone",
        "POSIX TZ string for log lines, file times and the status page, like CET-1CEST,M3.5.0,M10.5.0/3",
        Ty::Str,
    )
    .range(1, 64)
    .def("\"UTC0\""),
    brd(
        "time",
        "from-browser",
        "Time from the browser",
        "Set the clock from the computer showing this page until NTP has worked",
        Ty::Bool,
    )
    .def("true"),
    brd(
        "time",
        "ntp-servers",
        "NTP servers",
        "Host names or IPv4 addresses, tried in order; empty uses the servers DHCP names, then pool.ntp.org",
        Ty::Hosts,
    )
    .range(0, 4),
    brd(
        "initiator",
        "auto-image",
        "Image automatically",
        "In initiator mode, image every device found on the bus; off, the web page starts each copy. By card mode: on with a card in compatible mode, off in native mode",
        Ty::Bool,
    ),
    brd(
        "log",
        "time-of-day",
        "Time of day in the log",
        "Prefix every log line with the date and time as well as the milliseconds",
        Ty::Bool,
    )
    .def("false"),
    brd(
        "log",
        "file-size",
        "Log file size",
        "log.txt starts anew before it passes this size; the old one becomes lastlog.txt",
        Ty::Size,
    )
    .range(64 << 10, 1 << 30)
    .def("\"16M\""),
    brd(
        "log",
        "keep",
        "Older logs kept",
        "lastlog.txt, lastlog2.txt and so on; the oldest goes when a new one comes",
        Ty::Int,
    )
    .range(1, 20)
    .def("3"),
];

/// Device type names for `type`, the first name of each type.
const TYPE_NAMES: [&str; 10] = [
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
];

/// Speed grade names (PLT-041), matched without regard to case.
pub static SPEED_GRADES: [&str; 11] = [
    "Default",
    "TurboMax",
    "A",
    "B",
    "C",
    "AudioSPDIF",
    "AudioI2S",
    "WifiRM2",
    "Base203",
    "Base155",
    "Custom",
];

/// The `type` name of a device type: its first name (SCF-12).
fn type_name(t: crate::image_name::DeviceType) -> &'static str {
    scf::DEVICE_TYPES
        .iter()
        .find(|(_, d)| *d == t)
        .map_or("", |(n, _)| n)
}

/// The quirk names of `set`.
fn members(set: crate::quirks::QuirkSet) -> impl Iterator<Item = &'static str> {
    QUIRKS
        .iter()
        .enumerate()
        .filter(move |(b, _)| set.0 & 1 << b != 0)
        .map(|(_, q)| q.1)
}

fn strings(out: &mut dyn Write, names: impl Iterator<Item = &'static str>) -> fmt::Result {
    out.write_char('[')?;
    for (i, n) in names.enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "\"{n}\"")?;
    }
    out.write_char(']')
}

/// What the firmware's checks need of a key: the [`Field`] without its
/// texts, which only the page shows. Its constant table keeps the labels
/// and help texts out of the firmware.
#[derive(Clone, Copy, Debug)]
pub struct Check {
    pub table: &'static str,
    pub key: &'static str,
    pub store: Store,
    pub ty: Ty,
    pub unit: &'static str,
    pub list: &'static str,
    pub min: i64,
    pub max: i64,
    /// `"auto"` is a value of the key.
    pub auto: bool,
}

const fn checks() -> [Check; FIELDS.len()] {
    let mut out = [Check {
        table: "",
        key: "",
        store: Store::Card,
        ty: Ty::Bool,
        unit: "",
        list: "",
        min: 0,
        max: 0,
        auto: false,
    }; FIELDS.len()];
    let mut i = 0;
    while i < FIELDS.len() {
        let f = &FIELDS[i];
        out[i] = Check {
            table: f.table,
            key: f.key,
            store: f.store,
            ty: f.ty,
            unit: f.unit,
            list: f.list,
            min: f.min,
            max: f.max,
            auto: matches!(f.default.as_bytes(), b"\"auto\""),
        };
        i += 1;
    }
    out
}

/// The keys as the firmware checks them, in the order of [`FIELDS`].
pub static CHECKS: [Check; FIELDS.len()] = checks();

/// The fields of the card's `[system]` and the board's `[system]` share
/// one entry; the board table name for it.
pub fn board_table(f: &Field) -> Option<&'static str> {
    match f.store {
        Store::Board => Some(f.table),
        Store::BoardDefault => Some("system"),
        Store::Card => None,
    }
}

/// The field of `table.key`: `device` stands for `[defaults]` and
/// `[device.<id>]`; `board` selects the board configuration's keys.
pub fn field(table: &str, key: &str, board: bool) -> Option<&'static Check> {
    CHECKS.iter().find(|f| {
        f.table == table
            && f.key == key
            && match f.store {
                Store::Card => !board,
                Store::Board => board,
                Store::BoardDefault => true,
            }
    })
}

/// Writes the schema as JSON: `{"lists":{…},"profiles":[…],"quirks":[…],
/// "bus":[…],"fields":[…],"timing":[…]}`. Each field is an object with
/// `t` table, `k` key, `s` store (`c`, `b`, `bd`), `l` label, `h` help,
/// `ty` type and, where they apply, `sl` short label, `u` unit, `n` list
/// name, `min`/`max`,
/// `d` default, `dev` device types, `a` apply class (`neg`, `restart`),
/// `adv`, `sec` and `g` group.
pub fn write_json(out: &mut dyn Write) -> fmt::Result {
    out.write_str("{\"lists\":{\"type\":")?;
    strings(out, TYPE_NAMES.iter().copied())?;
    out.write_str(",\"system\":")?;
    strings(
        out,
        SystemPreset::TOML_NAMES
            .iter()
            .map(|n| n.0)
            .filter(|n| *n != "x68000-scsi"),
    )?;
    out.write_str(",\"card-mode\":")?;
    strings(
        out,
        crate::settings::CardMode::TOML_NAMES.iter().map(|n| n.0),
    )?;
    out.write_str(",\"device\":")?;
    strings(out, DevicePreset::TOML_NAMES.iter().map(|n| n.0))?;
    out.write_str(",\"device-type\":")?;
    strings(
        out,
        DevicePreset::TOML_NAMES
            .iter()
            .map(|n| type_name(n.1.device_type())),
    )?;
    out.write_str(",\"speed\":")?;
    strings(out, SPEED_GRADES.iter().copied())?;
    out.write_str(",\"width\":")?;
    strings(out, ["8-bit", "16-bit"].into_iter())?;
    out.write_str(",\"buttons\":")?;
    strings(out, ["Button 1", "Button 2"].into_iter())?;
    out.write_str(",\"sync\":")?;
    strings(out, scf::SYNC_NAMES.iter().map(|n| n.0))?;
    out.write_str(",\"security\":")?;
    strings(
        out,
        crate::settings::WifiSecurity::TOML_NAMES
            .iter()
            .map(|n| n.0),
    )?;
    out.write_str(",\"handling\":")?;
    strings(out, scf::IMAGE_HANDLING.iter().map(|n| n.0))?;
    out.write_str(",\"ext\":")?;
    strings(out, scf::VENDOR_EXTENSIONS.iter().map(|n| n.0))?;
    out.write_str(",\"ramdisk-type\":")?;
    strings(out, ["fixed", "removable"].into_iter())?;
    out.write_str(",\"reset\":")?;
    strings(out, board::RESET_SENSING.iter().copied())?;
    out.write_str("},\"quirks\":")?;
    strings(out, QUIRKS.iter().map(|q| q.1))?;
    out.write_str(",\"profiles\":[")?;
    for (i, (name, set, _)) in PROFILES.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "[\"{name}\",")?;
        strings(out, members(*set))?;
        out.write_char(']')?;
    }
    out.write_str("],\"bus\":")?;
    strings(out, members(crate::quirks::BUS))?;
    out.write_str(",\"exclusive\":[")?;
    for (i, g) in crate::quirks::EXCLUSIVE.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        strings(out, members(*g))?;
    }
    out.write_str("],\"fields\":[")?;
    for (i, f) in FIELDS.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        field_json(out, f)?;
    }
    out.write_str("],\"timing\":[")?;
    for (i, (table, keys)) in scf::TIMING_TABLES.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write!(out, "[\"{table}\",")?;
        strings(out, keys.iter().copied())?;
        out.write_char(']')?;
    }
    out.write_str("]}")
}

fn field_json(out: &mut dyn Write, f: &Field) -> fmt::Result {
    let store = match f.store {
        Store::Card => "c",
        Store::Board => "b",
        Store::BoardDefault => "bd",
    };
    write!(
        out,
        "{{\"t\":\"{}\",\"k\":\"{}\",\"s\":\"{store}\",\"l\":\"{}\",\"h\":\"{}\",\"ty\":\"{}\",\"g\":\"{}\"",
        f.table,
        f.key,
        f.label,
        f.help,
        f.ty.name(),
        f.group
    )?;
    if !f.short.is_empty() {
        write!(out, ",\"sl\":\"{}\"", f.short)?;
    }
    if !f.unit.is_empty() {
        write!(out, ",\"u\":\"{}\"", f.unit)?;
    }
    if !f.list.is_empty() {
        write!(out, ",\"n\":\"{}\"", f.list)?;
    }
    if f.min != f.max {
        write!(out, ",\"min\":{},\"max\":{}", f.min, f.max)?;
    }
    if !f.default.is_empty() {
        out.write_str(",\"d\":\"")?;
        for c in f.default.chars() {
            if c == '"' {
                out.write_str("\\\"")?;
            } else {
                out.write_char(c)?;
            }
        }
        out.write_char('"')?;
    }
    if !f.devices.is_empty() {
        out.write_str(",\"dev\":")?;
        strings(out, f.devices.iter().copied())?;
    }
    match f.apply {
        Apply::Apply => {}
        Apply::Negotiation => out.write_str(",\"a\":\"neg\"")?,
        Apply::Restart => out.write_str(",\"a\":\"restart\"")?,
    }
    if f.advanced {
        out.write_str(",\"adv\":1")?;
    }
    if f.secret {
        out.write_str(",\"sec\":1")?;
    }
    out.write_char('}')
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::io::Write as _;
    use std::string::String;

    use super::*;

    fn json() -> String {
        let mut s = String::new();
        write_json(&mut s).unwrap();
        s
    }

    fn card_keys() -> BTreeSet<String> {
        let mut k = BTreeSet::new();
        for key in scf::SYSTEM_KEYS {
            k.insert(format!("system.{key}"));
        }
        for key in scf::DEVICE_KEYS {
            k.insert(format!("device.{key}"));
        }
        for key in scf::WIFI_KEYS {
            k.insert(format!("wifi.{key}"));
        }
        for key in scf::INITIATOR_KEYS {
            k.insert(format!("initiator.{key}"));
        }
        for key in scf::TIMING_KEYS {
            k.insert(format!("timing.{key}"));
        }
        k
    }

    #[test]
    fn web_100_schema_lists_every_key_of_the_parsers() {
        let schema_card: BTreeSet<String> = FIELDS
            .iter()
            .filter(|f| f.store != Store::Board)
            .map(|f| format!("{}.{}", f.table, f.key))
            .collect();
        assert_eq!(schema_card, card_keys());
        let schema_board: BTreeSet<String> = FIELDS
            .iter()
            .filter_map(|f| board_table(f).map(|t| format!("{t}.{}", f.key)))
            .collect();
        let board_keys: BTreeSet<String> = board::KEYS.iter().map(|d| d.name.into()).collect();
        assert_eq!(schema_board, board_keys);
        // Board defaults are the BCF-22 keys of the board's [system].
        for f in FIELDS.iter().filter(|f| f.store == Store::BoardDefault) {
            assert!(
                board::Key::find(b"system", f.key.as_bytes()).is_some(),
                "{}",
                f.key
            );
        }
    }

    #[test]
    fn web_100_schema_and_docs_name_the_same_keys() {
        let doc = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/manual/src/configuration.md"
        ))
        .unwrap();
        for f in FIELDS.iter().filter(|f| f.table != "timing") {
            assert!(
                doc.contains(&format!("`{}`", f.key)),
                "docs/manual/src/configuration.md does not name {}.{}",
                f.table,
                f.key
            );
        }
        for (t, _) in scf::TIMING_TABLES {
            assert!(doc.contains(&format!("`[timing.{t}]`")), "{t}");
        }
        for t in board::TABLES {
            assert!(doc.contains(&format!("`[{t}]`")), "{t}");
        }
    }

    #[test]
    fn web_100_schema_is_json_of_at_most_8_kib_gzipped() {
        let s = json();
        assert!(s.starts_with('{') && s.ends_with('}'));
        // Balanced brackets outside strings and no raw control characters.
        let (mut depth, mut in_str, mut esc) = (0i32, false, false);
        for c in s.chars() {
            assert!(c >= ' ');
            if in_str {
                match (esc, c) {
                    (true, _) => esc = false,
                    (false, '\\') => esc = true,
                    (false, '"') => in_str = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => in_str = true,
                '{' | '[' => depth += 1,
                '}' | ']' => depth -= 1,
                _ => {}
            }
            assert!(depth >= 0);
        }
        assert_eq!(depth, 0);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(s.as_bytes()).unwrap();
        let n = gz.finish().unwrap().len();
        assert!(n <= 8192, "schema is {n} bytes gzipped");
        // Recorded copy for the page test (firmware/src/web/page-test.cjs).
        let recorded = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../spork-web/testdata/schema.json"
        ))
        .unwrap_or_default();
        if recorded.trim() != s {
            std::fs::write(
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../spork-web/testdata/schema.json"
                ),
                format!("{s}\n"),
            )
            .unwrap();
            panic!("crates/spork-web/testdata/schema.json was out of date and is rewritten");
        }
    }

    #[test]
    fn web_100_every_field_has_label_help_and_sane_range() {
        for f in FIELDS {
            assert!(!f.label.is_empty() && !f.help.is_empty(), "{}", f.key);
            assert!(!f.help.contains('"') && !f.label.contains('"'), "{}", f.key);
            assert!(f.min <= f.max, "{}", f.key);
            if matches!(f.ty, Ty::Name | Ty::Sync | Ty::Ext) {
                assert!(!f.list.is_empty(), "{}", f.key);
            }
            assert!(!f.short.contains('"'), "{}", f.key);
        }
    }

    #[test]
    fn web_107b_value_names_cover_the_range() {
        let s = json();
        for f in FIELDS
            .iter()
            .filter(|f| matches!(f.ty, Ty::Int | Ty::Nums) && !f.list.is_empty())
        {
            let at = s.find(&format!("\"{}\":[", f.list)).unwrap() + f.list.len() + 4;
            let names = s[at..at + s[at..].find(']').unwrap()].split(',').count();
            assert_eq!(names as i64, f.max - f.min + 1, "{}", f.key);
        }
    }

    #[test]
    fn web_104_device_presets_name_their_type() {
        let s = json();
        assert!(s.contains(
            "\"device-type\":[\"fixed\",\"tape\",\"tape\",\"tape\",\"tape\",\"tape\",\"tape\",\"tape\",\"fixed\",\"fixed\",\"fixed\",\"fixed\",\"fixed\",\"fixed\",\"fixed\",\"fixed\"]"
        ));
        for (_, p) in DevicePreset::TOML_NAMES {
            let mut d = crate::settings::DeviceSettings::default();
            crate::settings::apply_device_preset(p, &mut d);
            assert_eq!(d.device_type, Some(p.device_type()));
        }
    }
}
