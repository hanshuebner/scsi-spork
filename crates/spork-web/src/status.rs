//! The data of the status view (WEB-80 to WEB-86) as JSON. The firmware
//! describes each target with a [`TargetInfo`] and its counters with an
//! [`ActivityInfo`]; the page renders the words.

use core::fmt::Write;

use crate::json;

/// The emulated device (WEB-81); the page names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Fixed,
    Removable,
    CdRom,
    Floppy,
    MagnetoOptical,
    Tape,
    Zip100,
    Network,
    Printer,
}

impl Device {
    pub fn code(self) -> &'static str {
        match self {
            Device::Fixed => "fixed",
            Device::Removable => "removable",
            Device::CdRom => "cdrom",
            Device::Floppy => "floppy",
            Device::MagnetoOptical => "mo",
            Device::Tape => "tape",
            Device::Zip100 => "zip",
            Device::Network => "network",
            Device::Printer => "printer",
        }
    }
}

/// How an image file was chosen for its ID (WEB-82); with the card
/// configuration's source the page says "configured in spork.toml",
/// "from bluescsi.ini" or "found by its file name".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// An image or image list of the configuration; the entry in use.
    Configured { index: usize },
    /// An image directory; the entry in use.
    Directory,
    /// Found by its file name.
    Name,
    /// The ID's range of card sectors (SCF-95).
    Range,
}

/// The medium of a target (WEB-82).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Medium<'a> {
    File {
        path: &'a [u8],
        origin: Origin,
        read_only: bool,
    },
    /// A `RAW:` range of card sectors.
    Sectors {
        first: u64,
        last: u64,
        read_only: bool,
    },
    /// The whole card, presented by passthrough (CFG-110).
    Passthrough { read_only: bool },
    /// The RAM disk of the board configuration (BCF-40).
    Ram,
    /// The ROM drive in the board's flash, read-only (DSK-45).
    Rom,
    /// A removable device without medium.
    Ejected,
}

/// The capacity column (WEB-81).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capacity {
    Blocks {
        blocks: u64,
        block_size: u32,
    },
    /// A tape: the image size and the capacity limit in MB, 0 without
    /// one (TAP-96).
    Tape {
        bytes: Option<u64>,
        limit_mb: u32,
    },
    Unknown,
}

/// The synchronous agreement of a target and the initiator that made it
/// (WEB-83, OQ-WEB-10); `by` is `None` before any negotiation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Agreement {
    pub period: u8,
    pub offset: u8,
    pub width: u8,
    pub by: Option<u8>,
}

/// One row of "Devices on the SCSI bus" (WEB-81).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetInfo<'a> {
    pub id: u8,
    pub device: Device,
    pub vendor: &'a [u8],
    pub product: &'a [u8],
    pub revision: &'a [u8],
    pub medium: Medium<'a>,
    pub capacity: Capacity,
    pub agreement: Agreement,
}

/// The counters of one target (WEB-84). `at_ms` is the uptime at which
/// the firmware saw the last command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActivityInfo {
    pub id: u8,
    pub commands: u32,
    pub checks: u32,
    pub faults: u32,
    pub last_opcode: u8,
    pub at_ms: Option<u64>,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// Where a board setting's value comes from (BCF-34).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySource {
    Default,
    Board,
    /// The card configuration.
    Card,
}

impl KeySource {
    pub fn code(self) -> &'static str {
        match self {
            KeySource::Default => "default",
            KeySource::Board => "board",
            KeySource::Card => "card",
        }
    }
}

/// The RAM disk in effect (BCF-40).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RamDiskInfo {
    pub id: u8,
    pub bytes: u32,
    pub block_size: u32,
    pub removable: bool,
}

/// The content of the ROM drive (PLT-121, WEB-80).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RomInfo {
    /// The stored ID; `None` when programmed without one.
    pub id: Option<u8>,
    pub bytes: u32,
    pub block_size: u32,
    pub device: Device,
}

/// The ROM drive of the board (WEB-80): its capacity, its content and a
/// programming in progress (PLT-122).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RomDrive {
    /// The largest image the region holds; 0 without a ROM drive region.
    pub capacity: u32,
    pub content: Option<RomInfo>,
    /// The ID it is presented at now.
    pub active: Option<u8>,
    /// Programming: bytes done and the file's size.
    pub programming: Option<(u32, u32)>,
}

/// The image switch (WEB-82a): its position, the IDs it selects the image
/// of, those that hold the image of the closed switch, and those that
/// follow it at a bus reset, each as a bit per ID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageSwitch {
    /// `None` on a board without the input.
    pub closed: Option<bool>,
    pub ids: u8,
    pub used_closed: u8,
    pub on_reset: u8,
}

/// The image switch as a JSON object, `null` without its input.
pub fn image_switch(out: &mut impl Write, s: &ImageSwitch) {
    let _ = match s.closed {
        None => out.write_str("null"),
        Some(closed) => write!(
            out,
            "{{\"closed\":{closed},\"ids\":{},\"used\":{},\"reset\":{}}}",
            s.ids, s.used_closed, s.on_reset
        ),
    };
}

/// The ROM drive as a JSON object (WEB-80); `path` is the file being
/// programmed.
pub fn rom_drive(out: &mut impl Write, r: &RomDrive, path: &[u8]) {
    let _ = write!(out, "{{\"capacity\":{},\"content\":", r.capacity);
    let _ = match r.content {
        Some(c) => {
            let _ = out.write_str("{\"id\":");
            json::opt(out, c.id);
            write!(
                out,
                ",\"bytes\":{},\"block_size\":{},\"device\":\"{}\"}}",
                c.bytes,
                c.block_size,
                c.device.code()
            )
        }
        None => out.write_str("null"),
    };
    let _ = out.write_str(",\"active\":");
    json::opt(out, r.active);
    let _ = out.write_str(",\"programming\":");
    let _ = match r.programming {
        Some((done, total)) => {
            let _ = out.write_str("{\"path\":");
            json::string(out, path);
            write!(out, ",\"done\":{done},\"total\":{total}}}")
        }
        None => out.write_str("null"),
    };
    let _ = out.write_str("}");
}

/// The board configuration in effect (WEB-80, BCF-91, WEB-86).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoardInfo {
    /// A stored copy was loaded; factory defaults otherwise.
    pub loaded: bool,
    /// Messages of the load at start-up.
    pub messages: u32,
    /// The save count (BCF-6).
    pub saves: u32,
    /// A change waits to be saved.
    pub pending: bool,
    pub ramdisk: Option<RamDiskInfo>,
    pub ramdisk_source: KeySource,
    pub passthrough: bool,
    pub passthrough_id: u8,
    pub passthrough_read_only: bool,
    pub passthrough_source: KeySource,
    /// The board has an SCA connector, so `sca-model-led-enable` applies
    /// (WEB-108b).
    pub sca: bool,
}

/// The board configuration as a JSON object.
pub fn board(out: &mut impl Write, b: &BoardInfo) {
    let _ = write!(
        out,
        "{{\"loaded\":{},\"messages\":{},\"saves\":{},\"pending\":{},\"ramdisk\":",
        b.loaded, b.messages, b.saves, b.pending
    );
    let _ = match b.ramdisk {
        Some(r) => write!(
            out,
            "{{\"id\":{},\"bytes\":{},\"block_size\":{},\"removable\":{}}}",
            r.id, r.bytes, r.block_size, r.removable
        ),
        None => out.write_str("null"),
    };
    let _ = write!(
        out,
        ",\"ramdisk_src\":\"{}\",\"passthrough\":{{\"on\":{},\"id\":{},\"ro\":{}}},\"passthrough_src\":\"{}\",\"sca\":{}}}",
        b.ramdisk_source.code(),
        b.passthrough,
        b.passthrough_id,
        b.passthrough_read_only,
        b.passthrough_source.code(),
        b.sca
    );
}

/// One board setting of `GET /api/board` (BCF-34): its `table.key`
/// name, its value in TOML syntax (`None` without one), and its source;
/// `line` is the card configuration's line for a card source.
pub fn board_setting(
    out: &mut impl Write,
    name: &str,
    value: Option<&str>,
    source: KeySource,
    line: Option<u32>,
) {
    let _ = out.write_str("{\"key\":");
    json::string(out, name.as_bytes());
    let _ = out.write_str(",\"value\":");
    match value {
        Some(v) => json::string(out, v.as_bytes()),
        None => {
            let _ = out.write_str("null");
        }
    }
    let _ = write!(out, ",\"src\":\"{}\"", source.code());
    if let Some(l) = line {
        let _ = write!(out, ",\"line\":{l}");
    }
    let _ = out.write_str("}");
}

fn medium(out: &mut impl Write, m: &Medium<'_>) {
    let _ = match *m {
        Medium::File {
            path,
            origin,
            read_only,
        } => {
            let _ = out.write_str("{\"kind\":\"file\",\"path\":");
            json::string(out, path);
            let _ = match origin {
                Origin::Configured { index } => {
                    write!(out, ",\"from\":\"config\",\"index\":{index}")
                }
                Origin::Directory => out.write_str(",\"from\":\"dir\""),
                Origin::Name => out.write_str(",\"from\":\"name\""),
                Origin::Range => out.write_str(",\"from\":\"range\""),
            };
            write!(out, ",\"ro\":{read_only}}}")
        }
        Medium::Sectors {
            first,
            last,
            read_only,
        } => write!(
            out,
            "{{\"kind\":\"sectors\",\"first\":{first},\"last\":{last},\"ro\":{read_only}}}"
        ),
        Medium::Passthrough { read_only } => {
            write!(out, "{{\"kind\":\"passthrough\",\"ro\":{read_only}}}")
        }
        Medium::Ram => out.write_str("{\"kind\":\"ram\"}"),
        Medium::Rom => out.write_str("{\"kind\":\"rom\",\"ro\":true}"),
        Medium::Ejected => out.write_str("{\"kind\":\"ejected\"}"),
    };
}

/// A row of the device table as a JSON object.
pub fn target(out: &mut impl Write, t: &TargetInfo<'_>) {
    let _ = write!(
        out,
        "{{\"id\":{},\"device\":\"{}\",\"vendor\":",
        t.id,
        t.device.code()
    );
    json::string(out, json::trimmed(t.vendor));
    let _ = out.write_str(",\"product\":");
    json::string(out, json::trimmed(t.product));
    let _ = out.write_str(",\"revision\":");
    json::string(out, json::trimmed(t.revision));
    let _ = out.write_str(",\"medium\":");
    medium(out, &t.medium);
    let _ = match t.capacity {
        Capacity::Blocks { blocks, block_size } => {
            write!(out, ",\"blocks\":{blocks},\"block_size\":{block_size}")
        }
        Capacity::Tape { bytes, limit_mb } => {
            let _ = out.write_str(",\"tape_bytes\":");
            json::opt(out, bytes);
            write!(out, ",\"tape_limit_mb\":{limit_mb}")
        }
        Capacity::Unknown => Ok(()),
    };
    let a = t.agreement;
    let _ = write!(
        out,
        ",\"sync\":{{\"period\":{},\"offset\":{},\"width\":{},\"by\":",
        a.period, a.offset, a.width
    );
    json::opt(out, a.by);
    let _ = out.write_str("}}");
}

/// The counters of a target as a JSON object.
pub fn activity(out: &mut impl Write, a: &ActivityInfo) {
    let _ = write!(
        out,
        "{{\"id\":{},\"n\":{},\"chk\":{},\"flt\":{},\"op\":{},\"at\":",
        a.id, a.commands, a.checks, a.faults, a.last_opcode
    );
    json::opt(out, a.at_ms);
    let _ = write!(out, ",\"rd\":{},\"wr\":{}}}", a.bytes_in, a.bytes_out);
}

/// When each ID last ran a command, from its command count seen at each
/// snapshot (WEB-84): the count moving means a command ran since the
/// last look.
pub struct ActivityClock {
    seen: [(u32, Option<u64>); 16],
}

impl Default for ActivityClock {
    fn default() -> Self {
        Self::new()
    }
}

impl ActivityClock {
    pub const fn new() -> Self {
        Self {
            seen: [(0, None); 16],
        }
    }

    /// The uptime of the last command of `id`, given its command count
    /// now. A count of 0 is a target that has run nothing yet (also one
    /// set up again by a reload).
    pub fn observe(&mut self, id: u8, commands: u32, now_ms: u64) -> Option<u64> {
        let s = &mut self.seen[usize::from(id & 15)];
        if commands == 0 {
            *s = (0, None);
        } else if commands != s.0 {
            *s = (commands, Some(now_ms));
        }
        s.1
    }
}

/// A card conversion as the status shows it (WEB-145, WEB-146).
#[derive(Clone, Copy, Debug, Default)]
pub struct Conversion<'a> {
    /// Renames done and total while a conversion runs.
    pub running: Option<(u16, u16)>,
    /// The outcome of the last run, empty before one.
    pub outcome: &'a [u8],
    /// A conversion journal stays on the card after a failed undo.
    pub journal: bool,
}

/// The card mode and the conversion inside `"config"` (SCF-53, WEB-80,
/// WEB-145, WEB-146): `,"mode":"native","convert":{"running":true,
/// "done":3,"total":7,"outcome":"…","journal":false}`.
pub fn conversion(out: &mut impl Write, mode: &str, c: &Conversion<'_>) {
    let (running, done, total) = match c.running {
        Some((d, t)) => (true, d, t),
        None => (false, 0, 0),
    };
    let _ = write!(
        out,
        ",\"mode\":\"{mode}\",\"convert\":{{\"running\":{running},\"done\":{done},\"total\":{total},\"outcome\":"
    );
    json::string(out, c.outcome);
    let _ = write!(out, ",\"journal\":{}}}", c.journal);
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::String;

    use super::*;

    fn row(t: &TargetInfo<'_>) -> String {
        let mut s = String::new();
        target(&mut s, t);
        s
    }

    fn disk(medium: Medium<'_>) -> TargetInfo<'_> {
        TargetInfo {
            id: 3,
            device: Device::Fixed,
            vendor: b"QUANTUM ",
            product: b"FIREBALL  1080S ",
            revision: b"1.0 ",
            medium,
            capacity: Capacity::Blocks {
                blocks: 2_097_152,
                block_size: 512,
            },
            agreement: Agreement::default(),
        }
    }

    #[test]
    fn web_82a_image_switch() {
        let mut s = String::new();
        let mut i = ImageSwitch::default();
        image_switch(&mut s, &i);
        assert_eq!(s, "null");
        s.clear();
        i.closed = Some(true);
        (i.ids, i.used_closed, i.on_reset) = (3, 1, 2);
        image_switch(&mut s, &i);
        assert_eq!(s, r#"{"closed":true,"ids":3,"used":1,"reset":2}"#);
    }

    #[test]
    fn web_81_web_82_file_row() {
        let t = disk(Medium::File {
            path: b"images/HD3_512.hda",
            origin: Origin::Name,
            read_only: true,
        });
        assert_eq!(
            row(&t),
            "{\"id\":3,\"device\":\"fixed\",\"vendor\":\"QUANTUM\",\
             \"product\":\"FIREBALL  1080S\",\"revision\":\"1.0\",\
             \"medium\":{\"kind\":\"file\",\"path\":\"images/HD3_512.hda\",\
             \"from\":\"name\",\"ro\":true},\"blocks\":2097152,\"block_size\":512,\
             \"sync\":{\"period\":0,\"offset\":0,\"width\":0,\"by\":null}}"
        );
    }

    #[test]
    fn web_82_special_media() {
        let cases: [(Medium<'_>, &str); 6] = [
            (
                Medium::Passthrough { read_only: false },
                "{\"kind\":\"passthrough\",\"ro\":false}",
            ),
            (
                Medium::Sectors {
                    first: 2048,
                    last: 4095,
                    read_only: false,
                },
                "{\"kind\":\"sectors\",\"first\":2048,\"last\":4095,\"ro\":false}",
            ),
            (Medium::Ram, "{\"kind\":\"ram\"}"),
            (Medium::Rom, "{\"kind\":\"rom\",\"ro\":true}"),
            (Medium::Ejected, "{\"kind\":\"ejected\"}"),
            (
                Medium::File {
                    path: b"CD3/b.iso",
                    origin: Origin::Configured { index: 1 },
                    read_only: false,
                },
                "{\"kind\":\"file\",\"path\":\"CD3/b.iso\",\"from\":\"config\",\"index\":1,\"ro\":false}",
            ),
        ];
        for (m, want) in cases {
            let r = row(&disk(m));
            assert!(r.contains(want), "{r}");
        }
    }

    #[test]
    fn web_81_tape_capacity() {
        let mut t = disk(Medium::Ejected);
        t.device = Device::Tape;
        t.capacity = Capacity::Tape {
            bytes: Some(1_000_000),
            limit_mb: 0,
        };
        let r = row(&t);
        assert!(r.contains("\"device\":\"tape\""), "{r}");
        assert!(
            r.contains(",\"tape_bytes\":1000000,\"tape_limit_mb\":0,"),
            "{r}"
        );
    }

    #[test]
    fn web_83_agreement_with_its_initiator() {
        let mut t = disk(Medium::Ram);
        t.agreement = Agreement {
            period: 25,
            offset: 15,
            width: 0,
            by: Some(7),
        };
        assert!(row(&t).ends_with("\"sync\":{\"period\":25,\"offset\":15,\"width\":0,\"by\":7}}"));
    }

    #[test]
    fn web_80_board_configuration() {
        let mut s = String::new();
        board(
            &mut s,
            &BoardInfo {
                loaded: true,
                messages: 0,
                saves: 4,
                pending: false,
                ramdisk: Some(RamDiskInfo {
                    id: 5,
                    bytes: 262_144,
                    block_size: 512,
                    removable: false,
                }),
                ramdisk_source: KeySource::Board,
                passthrough: false,
                passthrough_id: 1,
                passthrough_read_only: false,
                passthrough_source: KeySource::Default,
                sca: false,
            },
        );
        assert_eq!(
            s,
            "{\"loaded\":true,\"messages\":0,\"saves\":4,\"pending\":false,\
             \"ramdisk\":{\"id\":5,\"bytes\":262144,\"block_size\":512,\"removable\":false},\
             \"ramdisk_src\":\"board\",\"passthrough\":{\"on\":false,\"id\":1,\"ro\":false},\
             \"passthrough_src\":\"default\",\"sca\":false}"
        );
    }

    #[test]
    fn web_80_rom_drive() {
        let mut s = String::new();
        rom_drive(&mut s, &RomDrive::default(), b"");
        assert_eq!(
            s,
            "{\"capacity\":0,\"content\":null,\"active\":null,\"programming\":null}"
        );
        s.clear();
        rom_drive(
            &mut s,
            &RomDrive {
                capacity: 380_928,
                content: Some(RomInfo {
                    id: None,
                    bytes: 65536,
                    block_size: 512,
                    device: Device::Fixed,
                }),
                active: Some(5),
                programming: Some((8192, 65536)),
            },
            b"/roms/HD5.rom",
        );
        assert_eq!(
            s,
            "{\"capacity\":380928,\"content\":{\"id\":null,\"bytes\":65536,\"block_size\":512,\"device\":\"fixed\"},\
             \"active\":5,\"programming\":{\"path\":\"/roms/HD5.rom\",\"done\":8192,\"total\":65536}}"
        );
    }

    #[test]
    fn web_151_board_setting_rows() {
        let mut s = String::new();
        board_setting(
            &mut s,
            "ramdisk.size",
            Some("\"256K\""),
            KeySource::Board,
            None,
        );
        assert_eq!(
            s,
            "{\"key\":\"ramdisk.size\",\"value\":\"\\\"256K\\\"\",\"src\":\"board\"}"
        );
        s.clear();
        board_setting(&mut s, "system.debug", None, KeySource::Card, Some(4));
        assert_eq!(
            s,
            "{\"key\":\"system.debug\",\"value\":null,\"src\":\"card\",\"line\":4}"
        );
    }

    #[test]
    fn web_84_activity_object() {
        let mut s = String::new();
        activity(
            &mut s,
            &ActivityInfo {
                id: 1,
                commands: 12,
                checks: 1,
                faults: 0,
                last_opcode: 0x28,
                at_ms: Some(5000),
                bytes_in: 4096,
                bytes_out: 512,
            },
        );
        assert_eq!(
            s,
            "{\"id\":1,\"n\":12,\"chk\":1,\"flt\":0,\"op\":40,\"at\":5000,\"rd\":4096,\"wr\":512}"
        );
    }

    /// The page's test (`firmware/src/web/page-test.cjs`) renders this
    /// recorded status; its rows are what the writers produce.
    #[test]
    fn web_81_page_fixture_matches_the_writers() {
        let fixture = include_str!("../testdata/status.json");
        let mut t = disk(Medium::File {
            path: b"images/HD0_512.hda",
            origin: Origin::Name,
            read_only: true,
        });
        t.id = 0;
        t.agreement = Agreement {
            period: 25,
            offset: 15,
            width: 0,
            by: Some(7),
        };
        let r = row(&t);
        assert!(fixture.contains(&r), "{r}");
        let mut a = String::new();
        activity(
            &mut a,
            &ActivityInfo {
                id: 0,
                commands: 1203,
                checks: 1,
                faults: 0,
                last_opcode: 0x28,
                at_ms: Some(123_500),
                bytes_in: 52_428_800,
                bytes_out: 0,
            },
        );
        assert!(fixture.contains(&a), "{a}");
    }

    #[test]
    fn web_84_clock_marks_the_snapshot_that_saw_a_command() {
        let mut c = ActivityClock::new();
        assert_eq!(c.observe(2, 0, 1000), None);
        assert_eq!(c.observe(2, 5, 2000), Some(2000));
        assert_eq!(c.observe(2, 5, 3000), Some(2000));
        assert_eq!(c.observe(2, 6, 4000), Some(4000));
        // A reload sets the target up again.
        assert_eq!(c.observe(2, 0, 5000), None);
        assert_eq!(c.observe(2, 6, 6000), Some(6000));
    }
}
