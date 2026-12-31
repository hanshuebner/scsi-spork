//! The model of the SD card tab (WEB-102, WEB-104 to WEB-108, WEB-110):
//! the keys set in the working copy with their lines, and per scope the
//! effective values with their sources: `device` (`[device.<id>]`),
//! `defaults`, `system`, `preset` (with its name), `board`, `name` (the
//! image file name) and `default`.

use core::fmt::{self, Write};

use heapless::String;

use crate::form::{JsonStr, json_bytes};
use crate::identity::{self, Platform};
use crate::image_name::{DeviceType, image_name};
use crate::quirks::{QUIRKS, QuirkSet};
use crate::scf::{DEVICE_KEYS, DEVICE_TYPES, SYSTEM_KEYS, VENDOR_EXTENSIONS};
use crate::settings::{
    Board, DevicePreset, DeviceSettings, Settings, SystemPreset, SystemSettings,
    apply_device_preset, apply_system_preset,
};
use crate::{flash, pieces};

/// What the firmware knows of an ID beyond the configuration: its image
/// and how it was found (WEB-104).
#[derive(Clone, Copy, Debug, Default)]
pub struct Present<'a> {
    /// The ID answers on the bus.
    pub answers: bool,
    /// The image path, empty without one.
    pub path: &'a [u8],
    /// The image was found by its file name (CFG-060).
    pub by_name: bool,
    /// The RAM disk of the board configuration has this ID (BCF-33).
    pub ram: bool,
    /// The whole card is presented at this ID (CFG-110).
    pub passthrough: bool,
    /// The image is a tape or CD-ROM that found no free media slot
    /// (WEB-104e).
    pub no_room: bool,
    /// `enabled = false` took the ID off the bus; `path` is the image it
    /// would serve (SCF-15).
    pub off: bool,
    /// Sectors per track and heads of the open disk image (DSK-48 to
    /// DSK-50).
    pub geometry: Option<(u16, u8)>,
}

/// One value as TOML text; long enough for a quirk set of every
/// compatible-mode quirk with a quirk mode on top.
type Val = String<512>;

fn quoted(v: &mut Val, b: &[u8]) {
    let _ = v.write_char('"');
    for c in b.utf8_chunks() {
        let _ = JsonStr(v).write_str(c.valid());
    }
    let _ = v.write_char('"');
}

fn list(v: &mut Val, items: impl Iterator<Item = Option<&'static str>>, nums: &[u32]) {
    let _ = v.write_char('[');
    let mut first = true;
    for i in items.flatten() {
        let _ = pieces!(v, { if first { "" } else { ", " } }, "\"", { i }, "\"");
        first = false;
    }
    for n in nums {
        let _ = pieces!(v, { if first { "" } else { ", " } }, { n });
        first = false;
    }
    let _ = v.write_char(']');
}

fn quirks(v: &mut Val, q: QuirkSet) {
    // Names that do not fit are left out, so the list stays valid TOML.
    let _ = v.write_char('[');
    let mut first = true;
    for (b, x) in QUIRKS.iter().enumerate() {
        if q.0 & 1 << b == 0 || v.len() + x.1.len() + 5 > v.capacity() {
            continue;
        }
        let _ = pieces!(v, { if first { "" } else { ", " } }, "\"", { x.1 }, "\"");
        first = false;
    }
    let _ = v.write_char(']');
}

fn type_name(t: DeviceType) -> &'static str {
    DEVICE_TYPES.iter().find(|n| n.1 == t).map_or("", |n| n.0)
}

/// The value of a device key as TOML text; empty for none.
fn device_value(key: &str, d: &DeviceSettings<'_>) -> Val {
    let mut v = Val::new();
    let num = |v: &mut Val, n: u64| {
        let _ = write!(v, "{}", n);
    };
    match key {
        "type" => {
            if let Some(t) = d.device_type {
                quoted(&mut v, type_name(t).as_bytes());
            }
        }
        "device" => {
            if let Some(p) = d.preset {
                quoted(&mut v, p.toml_name().as_bytes());
            }
        }
        "quirks" => quirks(&mut v, d.quirks),
        "type-modifier" => num(&mut v, d.type_modifier.into()),
        "vendor" | "product" | "version" | "serial" => {
            let l = match key {
                "vendor" => d.vendor,
                "product" => d.product,
                "version" => d.version,
                _ => d.serial,
            };
            if let Some(s) = l.device.or(l.preset).or(l.global) {
                quoted(&mut v, s);
            }
        }
        "right-align-strings" => {
            let _ = write!(v, "{}", d.right_align_strings);
        }
        "name-from-image" => {
            let _ = write!(v, "{}", d.name_from_image);
        }
        "block-size" => {
            if let Some(b) = d.block_size {
                num(&mut v, b.into());
            }
        }
        "sectors-per-track" => {
            if let Some(n) = d.sectors_per_track {
                num(&mut v, n.into());
            }
        }
        "heads-per-cylinder" => {
            if let Some(n) = d.heads_per_cylinder {
                num(&mut v, n.into());
            }
        }
        "prefetch" => num(&mut v, d.prefetch_bytes.into()),
        "image-dir" => {
            if let Some(p) = d.img_dir {
                quoted(&mut v, p);
            }
        }
        "images" => {
            if d.images.iter().any(Option::is_some) {
                let _ = v.write_char('[');
                for (i, p) in d.images.iter().flatten().enumerate() {
                    if i > 0 {
                        let _ = v.write_str(flash!(", "));
                    }
                    quoted(&mut v, p);
                }
                let _ = v.write_char(']');
            }
        }
        "switch-image" => {
            if let Some(p) = d.switch_image {
                quoted(&mut v, p);
            }
        }
        "switch-on-reset" => {
            let _ = write!(v, "{}", d.switch_on_reset);
        }
        "eject-buttons" => {
            let nums: heapless::Vec<u32, 2> = (0..2)
                .filter(|b| d.eject_button & 1 << b != 0)
                .map(|b| b + 1)
                .collect();
            list(&mut v, core::iter::empty(), &nums);
        }
        "eject-blink-times" => num(&mut v, d.eject_blink_times.into()),
        "eject-blink-period" => num(&mut v, d.eject_blink_period_ms.into()),
        "cda-volume" => num(&mut v, d.cda_volume.into()),
        "reinsert-cd-on-inquiry" => {
            let _ = write!(v, "{}", d.reinsert_cd_on_inquiry);
        }
        "reinsert-after-eject" => {
            let _ = write!(v, "{}", d.reinsert_after_eject);
        }
        "start-ejected" => {
            let _ = write!(v, "{}", d.start_ejected);
        }
        "disable-mac-sanity-check" => {
            let _ = write!(v, "{}", d.disable_mac_sanity_check);
        }
        "overlay" => {
            let _ = write!(v, "{}", d.overlay);
        }
        "kiosk" => {
            let _ = write!(v, "{}", d.kiosk);
        }
        "sector-sd-begin" => num(&mut v, d.sector_sd_begin),
        "sector-sd-end" => num(&mut v, d.sector_sd_end),
        "vendor-extensions" => list(
            &mut v,
            VENDOR_EXTENSIONS
                .iter()
                .map(|e| (d.vendor_extensions & 1 << e.1 != 0).then_some(e.0)),
            &[],
        ),
        "tape-capacity" => {
            let _ = pieces!(&mut v, "\"", { d.tape_capacity_mb }, "M\"");
        }
        "tape-early-warning" => {
            if let Some(k) = d.tape_early_warning_kb {
                let _ = pieces!(&mut v, "\"", { k }, "K\"");
            }
        }
        "tape-create-volumes" => {
            let _ = write!(v, "{}", d.tape_create_volumes);
        }
        "max-sync-speed" => {
            if let Some(n) = d.max_sync_speed {
                num(&mut v, n.into());
            }
        }
        "tape-density" => num(&mut v, d.tape_density.into()),
        "initiator-start-sector" => num(&mut v, d.initiator_start_sector),
        "enabled" => {
            let _ = write!(v, "{}", d.enabled);
        }
        _ => {}
    }
    v
}

/// The value of a `[system]` key as TOML text; empty for none.
fn system_value(key: &str, s: &SystemSettings<'_>) -> Val {
    let mut v = Val::new();
    let b = |v: &mut Val, x: bool| {
        let _ = write!(v, "{}", x);
    };
    let n = |v: &mut Val, x: u32| {
        let _ = write!(v, "{}", x);
    };
    let auto_us = |v: &mut Val, x: u32| {
        if x == 0 {
            let _ = v.write_str(flash!("\"auto\""));
        } else {
            let _ = pieces!(v, "\"", { x }, "us\"");
        }
    };
    match key {
        "system" => {
            if let Some(p) = s.preset {
                quoted(&mut v, p.toml_name().as_bytes());
            }
        }
        "card-mode" => {
            if s.card_mode == crate::settings::CardMode::Native {
                quoted(&mut v, b"native");
            }
        }
        "quirks" => quirks(&mut v, s.quirk_set),
        "selection-delay" if s.selection_delay == 255 => {
            let _ = v.write_str(flash!("\"auto\""));
        }
        "selection-delay" => {
            let _ = pieces!(&mut v, "\"", { s.selection_delay }, "ms\"");
        }
        "max-sync-speed" => n(&mut v, s.max_sync_speed.into()),
        "init-pre-delay" => n(&mut v, s.init_pre_delay_ms),
        "init-post-delay" => n(&mut v, s.init_post_delay_ms),
        "enable-unit-attention" => b(&mut v, s.enable_unit_attention),
        "enable-scsi2" => b(&mut v, s.enable_scsi2),
        "enable-sel-latch" => b(&mut v, s.enable_sel_latch),
        "map-luns-to-ids" => b(&mut v, s.map_luns_to_ids),
        "enable-parity" => b(&mut v, s.enable_parity),
        "use-fat-alloc-size" => b(&mut v, s.use_fat_alloc_size),
        "enable-cd-audio" => b(&mut v, s.enable_cd_audio),
        "max-volume" => n(&mut v, s.max_volume.into()),
        "enable-usb-mass-storage" => b(&mut v, s.enable_usb_mass_storage),
        "usb-mass-storage-wait-period" => n(&mut v, s.usb_mass_storage_wait_period_ms),
        "usb-mass-storage-present-images" => b(&mut v, s.usb_mass_storage_present_images),
        "invert-status-led" => b(&mut v, s.invert_status_led),
        "disable-status-led" => b(&mut v, s.disable_status_led),
        "speed-grade" => quoted(&mut v, s.speed_grade),
        "max-bus-width" => n(&mut v, s.max_bus_width.into()),
        "phase-change-delay" => auto_us(&mut v, s.phase_change_delay_us),
        "data-phase-delay" => auto_us(&mut v, s.data_phase_delay_us),
        "bus-free-delay" => auto_us(&mut v, s.bus_free_delay_us),
        "dirs" => {
            let _ = v.write_char('[');
            for (i, p) in s.dirs.iter().flatten().enumerate() {
                if i > 0 {
                    let _ = v.write_str(flash!(", "));
                }
                quoted(&mut v, p);
            }
            let _ = v.write_char(']');
        }
        "debug" => b(&mut v, s.debug),
        "debug-ignore-busy-free" => b(&mut v, s.debug_ignore_busy_free),
        "disable-rom-drive" => b(&mut v, s.disable_rom_drive),
        "rom-drive-scsi-id" => {
            if let Some(id) = s.rom_drive_scsi_id {
                n(&mut v, id.into());
            }
        }
        "sca-model-led-enable" => b(&mut v, s.sca_model_led_enable),
        "disable-i2c" => b(&mut v, s.disable_i2c),
        _ => {}
    }
    v
}

/// Writes the keys set in `text`: `[[table, key, value, line], …]`, the
/// value as written.
fn set_keys(out: &mut dyn Write, text: &[u8]) -> fmt::Result {
    out.write_char('[')?;
    let mut table: &[u8] = b"";
    let mut first = true;
    for (i, line) in text.split(|&b| b == b'\n').enumerate() {
        let t = line.trim_ascii();
        if t.first() == Some(&b'[') {
            let inner = &t[1..];
            table = inner
                .iter()
                .position(|&b| b == b']')
                .map_or(inner, |e| inner[..e].trim_ascii());
            continue;
        }
        if t.first() == Some(&b'#') || t.is_empty() {
            continue;
        }
        let p = crate::form::place(text, i as u32 + 1);
        if p.key.is_empty() {
            continue;
        }
        out.write_str(if first { "[" } else { ",[" })?;
        first = false;
        json_bytes(out, table)?;
        out.write_char(',')?;
        json_bytes(out, p.key)?;
        out.write_char(',')?;
        // WEB-111: a password's value never leaves the board.
        if table == b"wifi" && p.key == b"password" && p.value.len() > 2 {
            json_bytes(out, b"\"[set]\"")?;
        } else {
            json_bytes(out, p.value)?;
        }
        pieces!(out, ",", { i + 1 }, "]")?;
    }
    out.write_char(']')
}

/// Whether `table` of `text` sets `key`.
fn is_set(text: &[u8], table: &[u8], key: &str) -> bool {
    crate::form::find_line(text, table, key.as_bytes()).is_some()
        || (key == "images" && crate::form::find_line(text, table, b"image").is_some())
}

fn entry(out: &mut dyn Write, first: &mut bool, key: &str, v: &Val, src: &str) -> fmt::Result {
    out.write_str(if *first { "[\"" } else { ",[\"" })?;
    *first = false;
    pieces!(out, { key }, "\",")?;
    json_bytes(out, v.as_bytes())?;
    pieces!(out, ",\"", { src }, "\"]")
}

/// Writes the card model of the working copy `text` with its settings
/// `s` (WEB-102): `{"set":[…],"mode":"compatible"|"native","system":
/// [[key, value, source], …],"defaults":[…],"devices":[{"id","state",
/// "type","block_size","vendor","product","revision","image","named",
/// "luns","quirks","eff":[…]}, …]}`. `named` lists the keys the image's
/// file name decides in compatible mode, shown read-only (SCF-56,
/// WEB-104a); `luns` the LUNs 1 to 7 with a table (SCF-70, WEB-104c).
/// `present` tells what each ID has on the bus; `board_set` whether the
/// board configuration sets a `[system]` key (BCF-31).
pub fn card_model(
    out: &mut dyn Write,
    text: &[u8],
    s: &Settings<'_>,
    board: Board,
    platform: Platform<'_>,
    present: &dyn Fn(u8) -> Present<'static>,
    board_set: &dyn Fn(&str) -> bool,
) -> fmt::Result {
    out.write_str(flash!("{\"set\":"))?;
    set_keys(out, text)?;
    let native = s.system.card_mode.is_native();
    pieces!(
        out,
        ",\"mode\":\"",
        { s.system.card_mode.toml_name() },
        "\""
    )?;

    // [system]: the file, the board, the preset, the default (CFG-010).
    out.write_str(flash!(",\"system\":["))?;
    let base = SystemSettings::defaults(board);
    let mut with_preset = base;
    let mut dev_base = DeviceSettings::default();
    if let Some(p) = s.system.preset {
        apply_system_preset(p, &mut with_preset, &mut dev_base);
    }
    let mut base = base;
    base.quirk_set = base
        .card_mode
        .base_quirks()
        .union(QuirkSet::of(base.quirks));
    base.apply_quirk_keys();
    with_preset.quirk_set = with_preset
        .card_mode
        .base_quirks()
        .union(QuirkSet::of(with_preset.quirks));
    with_preset.apply_quirk_keys();
    let preset_name = s.system.preset.map_or("", SystemPreset::toml_name);
    let mut first = true;
    for key in SYSTEM_KEYS {
        let v = system_value(key, &s.system);
        let src = if is_set(text, b"system", key) {
            flash!("system")
        } else if board_set(key) {
            flash!("board")
        } else if system_value(key, &with_preset) != system_value(key, &base) {
            flash!("preset")
        } else if v != system_value(key, &base) {
            flash!("board")
        } else {
            continue;
        };
        entry(out, &mut first, key, &v, src)?;
    }
    out.write_str(flash!("],\"preset\":"))?;
    json_bytes(out, preset_name.as_bytes())?;

    // [defaults] and each ID.
    let none = DeviceSettings::default();
    out.write_str(flash!(",\"devices\":["))?;
    for id in 0..board.ids {
        let d = &s.devices[usize::from(id)];
        let mut table = String::<12>::new();
        let _ = pieces!(&mut table, "device.", { id });
        let here = present(id);
        let mut header = String::<14>::new();
        let _ = pieces!(&mut header, "[", { table.as_str() }, "]");
        let configured = text
            .split(|&b| b == b'\n')
            .any(|l| l.trim_ascii() == header.as_bytes());
        // The name that assigned the image: the file's, else its
        // directory's (`CD3/a.iso`, CFG-090).
        let by_name = here.by_name && (here.answers || here.no_room || here.off) && !native;
        let mut segments = here.path.rsplit(|&b| b == b'/');
        let file_name = segments.next().unwrap_or(b"");
        let dir_name = segments.next().unwrap_or(b"");
        let name = image_name(file_name, board.ids > 8)
            .or_else(|| image_name(dir_name, board.ids > 8))
            .filter(|_| by_name);
        let t = d
            .device_type
            .or(name.map(|n| n.device_type))
            .unwrap_or(DeviceType::Fixed);
        let bs = name
            .and_then(|n| n.block_size)
            .or(d.block_size)
            .unwrap_or(t.default_block_size());
        let ident = identity::identity(
            d,
            t,
            d.quirks.profile(),
            platform,
            here.path.rsplit(|&b| b == b'/').next().unwrap_or(b""),
        );
        let state = match () {
            _ if here.ram => flash!("ram"),
            _ if here.passthrough => flash!("passthrough"),
            _ if !d.enabled => flash!("off"),
            _ if here.no_room => flash!("noroom"),
            _ if by_name => flash!("name"),
            _ if configured => flash!("configured"),
            _ if here.answers => flash!("configured"),
            _ => flash!("unused"),
        };
        pieces!(
            out,
            { if id == 0 { "{\"id\":" } else { ",{\"id\":" } },
            { id },
            ",\"state\":\"",
            { state },
            "\",\"type\":\"",
            { type_name(t) },
            "\",\"block_size\":",
            { bs },
            ",\"vendor\":"
        )?;
        json_bytes(out, crate::form::trim_end(&ident.vendor))?;
        out.write_str(flash!(",\"product\":"))?;
        json_bytes(out, crate::form::trim_end(&ident.product))?;
        out.write_str(flash!(",\"revision\":"))?;
        json_bytes(out, crate::form::trim_end(&ident.version))?;
        if let Some(serial) = ident.serial {
            out.write_str(flash!(",\"serial\":"))?;
            json_bytes(out, serial.trim_ascii())?;
        }
        // The whole card has no image path; the state names it.
        out.write_str(flash!(",\"image\":"))?;
        json_bytes(out, if here.passthrough { b"" } else { here.path })?;
        out.write_str(flash!(",\"named\":["))?;
        if by_name {
            out.write_str(flash!("\"image\""))?;
            if d.device_type.is_none() && name.is_some() {
                out.write_str(flash!(",\"type\""))?;
            }
            if name.is_some_and(|n| n.block_size.is_some()) {
                out.write_str(flash!(",\"block-size\""))?;
            }
        }
        out.write_str(flash!("],\"luns\":["))?;
        let mut sep = "";
        for lun in 1..8u8 {
            if d.luns & 1 << lun != 0 {
                pieces!(out, { sep }, { lun })?;
                sep = ",";
            }
        }
        out.write_str(flash!("],\"quirks\":"))?;
        let mut q = Val::new();
        quirks(&mut q, d.quirks);
        out.write_str(q.as_str())?;
        out.write_str(flash!(",\"eff\":["))?;
        let mut preset_only = none;
        if let Some(p) = d.preset {
            apply_device_preset(p, &mut preset_only);
        }
        let dev_preset = d.preset.map_or("", DevicePreset::toml_name);
        let mut first = true;
        for key in DEVICE_KEYS.iter().filter(|k| **k != "image") {
            let v = device_value(key, d);
            let src = if is_set(text, table.as_bytes(), key) {
                flash!("device")
            } else if d.preset.is_some()
                && device_value(key, &preset_only) != device_value(key, &none)
            {
                flash!("preset")
            } else if is_set(text, b"defaults", key) {
                flash!("defaults")
            } else if device_value(key, &dev_base) != device_value(key, &none) {
                flash!("system-preset")
            } else if key == &"type" && name.is_some() {
                let mut nv = Val::new();
                quoted(&mut nv, type_name(t).as_bytes());
                entry(out, &mut first, key, &nv, flash!("name"))?;
                continue;
            } else if key == &"block-size" && name.is_some_and(|n| n.block_size.is_some()) {
                let mut nv = Val::new();
                let _ = write!(nv, "{}", bs);
                entry(out, &mut first, key, &nv, flash!("name"))?;
                continue;
            } else {
                // Values the device derives: the geometry of its open
                // image, the tape's early-warning zone from its capacity.
                // The effective quirks come with the ID's `quirks`.
                let mut nv = Val::new();
                let src = match (*key, here.geometry) {
                    ("sectors-per-track", Some((n, _))) => {
                        let _ = write!(nv, "{n}");
                        flash!("image")
                    }
                    ("heads-per-cylinder", Some((_, n))) => {
                        let _ = write!(nv, "{n}");
                        flash!("image")
                    }
                    ("tape-early-warning", _) if t == DeviceType::Tape => {
                        let _ = pieces!(&mut nv, "\"", { d.tape_early_warning_kb() }, "K\"");
                        flash!("default")
                    }
                    _ => continue,
                };
                entry(out, &mut first, key, &nv, src)?;
                continue;
            };
            entry(out, &mut first, key, &v, src)?;
        }
        pieces!(out, "],\"preset\":\"", { dev_preset }, "\"}")?;
    }
    out.write_str(flash!("]}"))
}

#[cfg(test)]
mod tests {
    use std::string::String;
    use std::vec::Vec;

    use super::*;
    use crate::board::{BoardConfig, Hw};
    use crate::form::{Ctx, Severity, check_card, json_bytes};
    use crate::toml::Document;

    const BOARD: Board = Board {
        ids: 8,
        max_width: 0,
        cd_audio_default: true,
    };
    const HW: Hw = Hw {
        ids: 8,
        ramdisk_max: 128 * 1024,
    };
    const PLATFORM: Platform<'static> = Platform {
        apple_disk_product: b"scsi-spork Pico",
        revision: b"0.1",
    };
    static SAMPLE: &str = "# lab\n[system]\nsystem = \"next\"\nmax-volume = 120\n\n[defaults]\nvendor = \"LAB\"\n\n[device.1]\ntype = \"cdrom\"\nimage = \"cd/a.iso\"\nblock-size = 520\n\n[device.3]\nimage = \"cd/a.iso\"\ndevice = \"tz30\"\nquirks = [\"-apple-cd-audio\"]\n";

    fn present(id: u8) -> Present<'static> {
        match id {
            0 => Present {
                answers: true,
                path: b"HD0_1024.hda",
                by_name: true,
                geometry: Some((32, 4)),
                ..Present::default()
            },
            5 => Present {
                answers: true,
                ram: true,
                ..Present::default()
            },
            6 => Present {
                answers: true,
                path: b"RAW:0:0xFFFFFFFF",
                passthrough: true,
                ..Present::default()
            },
            _ => Present::default(),
        }
    }

    /// The answer of `POST /api/config/check` for [`SAMPLE`] without
    /// operations, as the firmware writes it.
    fn answer() -> String {
        let mut buf = SAMPLE.as_bytes().to_vec();
        let bcf = BoardConfig::default();
        let doc = Document::parse(&mut buf, |_| {});
        let ctx = Ctx {
            text: SAMPLE.as_bytes(),
            board: false,
            ids: 8,
        };
        let mut out = String::from("{\"rev\":305419896,\"splice\":[0,0,\"\"],\"messages\":[");
        let mut errors = 0;
        let mut first = true;
        let s = check_card(&doc, SAMPLE.as_bytes(), BOARD, &bcf, HW, |m| {
            if m.severity == Severity::Error {
                errors += 1;
            }
            if !first {
                out.push(',');
            }
            first = false;
            m.json(&mut out, &ctx).unwrap();
        });
        out.push_str(&format!("],\"errors\":{errors},\"model\":"));
        card_model(
            &mut out,
            SAMPLE.as_bytes(),
            &s,
            BOARD,
            PLATFORM,
            &present,
            &|k| k == "debug",
        )
        .unwrap();
        out.push('}');
        out
    }

    #[test]
    fn web_102_model_sources_per_scope() {
        let a = answer();
        // Keys set, with their lines (WEB-102).
        assert!(a.contains("[\"system\",\"max-volume\",\"120\",4]"), "{a}");
        assert!(
            a.contains("[\"device.3\",\"device\",\"\\\"tz30\\\"\",16]"),
            "{a}"
        );
        // Sources: the system preset, [defaults], the device, its preset,
        // the image name.
        assert!(a.contains("\"preset\":\"next\""), "{a}");
        assert!(
            a.contains("[\"vendor\",\"\\\"LAB\\\"\",\"defaults\"]"),
            "{a}"
        );
        assert!(a.contains("[\"type\",\"\\\"cdrom\\\"\",\"device\"]"), "{a}");
        assert!(a.contains("[\"tape-density\",\"10\",\"preset\"]"), "{a}");
        assert!(
            a.contains("[\"sectors-per-track\",\"139\",\"system-preset\"]"),
            "{a}"
        );
        assert!(a.contains("[\"block-size\",\"1024\",\"name\"]"), "{a}");
        // Device states and effective identity (WEB-104, WEB-108).
        assert!(a.contains("{\"id\":0,\"state\":\"name\",\"type\":\"fixed\",\"block_size\":1024,\"vendor\":\"LAB\""), "{a}");
        assert!(a.contains("{\"id\":5,\"state\":\"ram\""), "{a}");
        assert!(a.contains("{\"id\":6,\"state\":\"passthrough\""), "{a}");
        assert!(!a.contains("RAW:0:0xFFFFFFFF"), "{a}");
        assert!(a.contains("{\"id\":2,\"state\":\"unused\""), "{a}");
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../spork-web/testdata/card.json"
        );
        let recorded = std::fs::read_to_string(path).unwrap_or_default();
        if recorded.trim() != a {
            std::fs::write(path, format!("{a}\n")).unwrap();
            panic!("crates/spork-web/testdata/card.json was out of date and is rewritten");
        }
    }

    #[test]
    fn web_107_model_carries_derived_values() {
        let text = "[device.0]\ntype = \"fixed\"\n\n[device.1]\ntype = \"tape\"\ntape-capacity = \"200M\"\n";
        let mut buf = text.as_bytes().to_vec();
        let doc = Document::parse(&mut buf, |_| {});
        let bcf = BoardConfig::default();
        let s = check_card(&doc, text.as_bytes(), BOARD, &bcf, HW, |_| {});
        let mut out = String::new();
        card_model(
            &mut out,
            text.as_bytes(),
            &s,
            BOARD,
            PLATFORM,
            &present,
            &|_| false,
        )
        .unwrap();
        // The geometry of the open image, the tape's early-warning zone
        // and an identity's serial (WEB-107, WEB-108).
        assert!(
            out.contains(
                "[\"sectors-per-track\",\"32\",\"image\"],[\"heads-per-cylinder\",\"4\",\"image\"]"
            ),
            "{out}"
        );
        assert!(
            out.contains("[\"tape-early-warning\",\"\\\"2048K\\\"\",\"default\"]"),
            "{out}"
        );
        assert!(out.contains("\"vendor\":\"QUANTUM\""), "{out}");
        assert!(out.contains("\"serial\":\"1.0\""), "{out}");
    }

    #[test]
    fn web_126_card_checks_across_keys() {
        let a = answer();
        let msgs: Vec<&str> = a
            .split("\"m\":\"")
            .skip(1)
            .map(|m| &m[..m.find('"').unwrap_or(0)])
            .collect();
        assert!(
            msgs.iter().any(|m| m
                .starts_with("line 15: [device.3] image: cd/a.iso is the image of [device.1] too")),
            "{msgs:?}"
        );
        assert!(msgs.iter().any(|m| m.starts_with("line 4: [system] max-volume = 120: max volume must be a whole number from 0 to 100 %")), "{msgs:?}");
        let mut s = String::new();
        json_bytes(&mut s, b"x").unwrap();
        assert_eq!(s, "\"x\"");
    }
}
