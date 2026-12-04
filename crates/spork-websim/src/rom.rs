//! The ROM drive (`firmware/src/romdrive.rs`): its region by the chip,
//! the content, programming from a `.rom` file of the card in steps, and
//! the ROM drive as a read-only target (DSK-44 to DSK-46, PLT-120 to
//! PLT-122, CFG-071, WEB-80, WEB-166).

use core::fmt::Write as _;

use spork_config::DeviceType;
use spork_config::discovery::{self, EntryInfo, Name, NotFound};
use spork_config::identity::identity;
use spork_config::image_name::CreateCommand;
use spork_config::rom_drive::{self, Activation, Header, Programmer, Region};
use spork_config::settings::Settings;
use spork_web::status::{self, Agreement, Capacity, RomInfo};

use crate::Chip;
use crate::card;
use crate::json::Cap;
use crate::sim::{Counters, Done, OwnedMedium, PLATFORM, Sim, Target};

/// Bytes a programming step of the simulator moves per tick (100 ms).
const STEP: u32 = 64 * 1024;

/// A programming in progress (PLT-122).
pub struct RomJob {
    pub path: String,
    pub header: Header,
    pub done: u32,
    /// The file becomes `<name>_loaded` at the end (compatible mode).
    pub rename: bool,
}

/// The ROM drive of the simulated board.
#[derive(Default)]
pub struct RomSim {
    pub content: Option<Header>,
    pub job: Option<RomJob>,
    /// The ID it is presented at.
    pub active: Option<u8>,
    /// The device table naming `image = "ROM:"` (SCF-63).
    pub table: Option<(u8, DeviceType, u32)>,
}

/// Image discovery's file system with `CLEAR_ROM` noted (CFG-071).
pub struct LoadFs<'a> {
    pub fs: card::DiscoveryFs<'a>,
    pub cleared: bool,
}

impl discovery::Fs for LoadFs<'_> {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        self.fs.entry(dir, index, name)
    }

    fn create_image(&mut self, dir: &[u8], command: &[u8], cmd: &CreateCommand<'_>) -> bool {
        self.fs.create_image(dir, command, cmd)
    }

    fn clear_rom(&mut self, path: &[u8]) {
        self.cleared = true;
        self.fs.clear_rom(path);
    }
}

fn device_code(t: DeviceType) -> status::Device {
    match t {
        DeviceType::Removable => status::Device::Removable,
        DeviceType::Floppy => status::Device::Floppy,
        DeviceType::MagnetoOptical => status::Device::MagnetoOptical,
        DeviceType::Zip100 => status::Device::Zip100,
        _ => status::Device::Fixed,
    }
}

impl Sim {
    /// The region on the flash of the module: 2 MiB on a Pico, 4 MiB on
    /// a Pico 2 (PLT-120).
    pub fn rom_region(&self) -> Option<Region> {
        match self.opts.chip {
            Chip::Rp2040 => Region::new(rom_drive::FIRMWARE_RP2040, 2 << 20),
            Chip::Rp2350 => Region::new(rom_drive::FIRMWARE_RP2350, 4 << 20),
        }
    }

    /// The header of an explicit programming (SCF-63, SCF-90).
    fn rom_header_for(&self, name: &[u8], size: u32) -> Header {
        if self.mode.is_native() {
            let (id, device_type, block_size) = self
                .rom
                .table
                .map_or((-1, DeviceType::Fixed, 512), |(id, t, bs)| {
                    (i32::from(id), t, bs)
                });
            Header {
                id,
                size,
                block_size,
                device_type,
            }
        } else {
            Header::from_name(name, size, false)
        }
    }

    /// Starts programming `path` (PLT-122).
    pub fn rom_start(
        &mut self,
        path: &str,
        header: impl FnOnce(&Self, &[u8], u32) -> Header,
        rename: bool,
    ) -> Result<Header, String> {
        if let Some(j) = &self.rom.job {
            return Err(format!("the ROM drive is being programmed from {}", j.path));
        }
        let region = self
            .rom_region()
            .ok_or("this board has no room for a ROM drive")?;
        let size = match self.volume().and_then(|v| v.lookup(path)) {
            Some(e) if e.dir => return Err(format!("{path}: a folder")),
            Some(e) => e.size,
            None => return Err(format!("{path}: no such file")),
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        let h = header(
            self,
            name.as_bytes(),
            u32::try_from(size).unwrap_or(u32::MAX),
        );
        let prog = Programmer::new(h, size, &region).map_err(|r| format!("{path}: {r}"))?;
        let h = *prog.header();
        self.log(&format!("ROM drive: programming {path}: {h}"));
        self.rom.job = Some(RomJob {
            path: path.into(),
            header: h,
            done: 0,
            rename,
        });
        // The drive leaves the bus before its flash changes.
        if let Some(id) = self.rom.active.take() {
            self.targets.retain(|t| t.medium != OwnedMedium::Rom);
            self.log(&format!("SCSI ID {id}: ROM drive removed"));
        }
        Ok(h)
    }

    /// `POST /api/rom?path=…` (WEB-166, SCF-63).
    pub fn rom(&mut self, q: &str) -> Done {
        if self.volume().is_none() {
            return Done::failed("no SD card");
        }
        let Some(p) = crate::json::query_text(q, "path") else {
            return Done::failed("path= names the file");
        };
        let path = format!("/{}", card::norm(&p));
        let rename = !self.mode.is_native();
        match self.rom_start(&path, Self::rom_header_for, rename) {
            Ok(h) => {
                self.publish();
                Done::ok(format!(
                    "{{\"started\":true,\"bytes\":{},\"id\":{},\"block_size\":{},\"device\":\"{}\",\"renamed\":{rename}}}",
                    h.size,
                    h.id,
                    h.block_size,
                    rom_drive::type_name(h.device_type)
                ))
            }
            Err(e) => Done::failed(&e),
        }
    }

    /// Moves a programming on by one tick; at its end the file is renamed
    /// in compatible mode and the targets are set up again.
    pub fn tick_rom(&mut self) {
        let Some(j) = &mut self.rom.job else { return };
        let total = j.header.size;
        let before = j.done;
        j.done = (j.done + STEP).min(total);
        let done = j.done;
        if done > before && done < total {
            self.log(&format!(
                "ROM drive: {} of {} KiB",
                done / 1024,
                total.div_ceil(1024)
            ));
            return;
        }
        let j = self.rom.job.take().expect("a job");
        self.rom.content = Some(j.header);
        self.log(&format!("ROM drive: {} programmed", j.path));
        if j.rename {
            let to = format!("{}_loaded", j.path);
            let ok = self
                .volume_mut()
                .is_some_and(|v| v.lookup(&to).is_none() && v.rename(&j.path, &to));
            self.log(&if ok {
                format!("ROM drive: {} renamed to {to}", j.path)
            } else {
                format!("ROM drive: renaming {} to {to} failed", j.path)
            });
            self.files_changed();
        }
        self.reload();
    }

    /// `CLEAR_ROM`: the header is erased (CFG-071).
    pub fn rom_clear(&mut self) {
        if self.rom.job.is_some() {
            self.log("CLEAR_ROM: the ROM drive is being programmed, header kept");
            return;
        }
        self.rom.content = None;
        self.log("CLEAR_ROM: ROM drive header erased");
    }

    /// The ROM drive as a target after discovery (CFG-060 step 3,
    /// DSK-45): `taken` holds the IDs of the card's images and the RAM
    /// disk.
    pub fn rom_target(
        &mut self,
        settings: &Settings<'_>,
        taken: u16,
        card: bool,
        lines: &mut Vec<String>,
    ) -> Option<Target> {
        self.rom.active = None;
        if self.rom.job.is_some() {
            return None;
        }
        let system = &settings.system;
        let Some(h) = self.rom.content else {
            if let Some((id, ..)) = self.rom.table {
                lines.push(format!(
                    "SCSI ID {id}: ROM: names the ROM drive, which is empty"
                ));
            }
            return None;
        };
        let ids = crate::sim::BOARD.ids;
        let (id, t, block_size) = match self.rom.table {
            Some(_) if system.disable_rom_drive => {
                lines.push("ROM drive off (DisableROMDrive)".into());
                return None;
            }
            Some(t) => t,
            None if system.card_mode.is_native() && card => return None,
            None => match rom_drive::activation(
                &h,
                ids,
                system.rom_drive_scsi_id,
                system.disable_rom_drive,
                |id| taken & 1 << id != 0,
            ) {
                Activation::Active(id) => (id, h.device_type, h.block_size),
                Activation::Disabled => {
                    lines.push("ROM drive off (DisableROMDrive)".into());
                    return None;
                }
                Activation::NoId => {
                    lines.push("ROM drive not activated: no SCSI ID; set ROMDriveSCSIID".into());
                    return None;
                }
                Activation::InUse(id) => {
                    lines.push(format!(
                        "ROM drive not activated: SCSI ID {id} is already in use"
                    ));
                    return None;
                }
            },
        };
        if !rom_drive::servable(t) {
            lines.push(format!(
                "SCSI ID {id}: a {t:?} device cannot be the ROM drive"
            ));
            return None;
        }
        if !card {
            lines.push("Enabled ROM drive without SD card".into());
        }
        lines.push(format!(
            "SCSI ID {id}: ROM drive, {} bytes, read-only",
            h.size
        ));
        self.rom.active = Some(id);
        let device = &settings.devices[usize::from(id)];
        let ident = identity(device, t, device.profile(), PLATFORM, b"ROMDRIVE");
        Some(Target {
            id,
            device: device_code(t),
            vendor: ident.vendor,
            product: ident.product,
            revision: ident.version,
            medium: OwnedMedium::Rom,
            capacity: Capacity::Blocks {
                blocks: u64::from(h.size / block_size),
                block_size,
            },
            agreement: Agreement::default(),
            counters: Counters::default(),
            removable: false,
            ejected: None,
        })
    }

    /// The ROM drive of the status (WEB-80).
    pub fn rom_part(&self, out: &mut Cap) {
        let r = status::RomDrive {
            capacity: self.rom_region().map_or(0, |r| r.max_image()),
            content: self.rom.content.map(|h| RomInfo {
                id: u8::try_from(h.id)
                    .ok()
                    .filter(|&i| i < crate::sim::BOARD.ids),
                bytes: h.size,
                block_size: h.block_size,
                device: device_code(h.device_type),
            }),
            active: self.rom.active,
            programming: self.rom.job.as_ref().map(|j| (j.done, j.header.size)),
        };
        let _ = out.write_str(",\"rom\":");
        let path = self.rom.job.as_ref().map_or("", |j| j.path.as_str());
        status::rom_drive(out, &r, path.as_bytes());
    }
}
