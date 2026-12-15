//! Random commands with random DATA OUT against direct-access targets of
//! every disk type, block size and quirk, on small images and on sparse
//! images near the 32-bit block limit. Every command ends in a status with
//! consistent sense, never in a panic, an access outside the image or a
//! hang. Long runs: see the `spork-fuzz` crate.

use std::collections::BTreeMap;

use scsi_target::mock::fuzz::Session;
use scsi_target::{BusDelays, Target, TargetConfig};
use spork_config::identity::Identity;
use spork_config::quirks::QuirkSet;
use spork_config::settings::Quirks;
use spork_config::{Board, DeviceType, Settings};
use spork_disk::{Disk, DiskConfig, ImageStore, NoDelay, StoreError};
use spork_fuzz::{Rng, run};

const PAGE: u64 = 4096;

/// A sparse image: unwritten bytes read as a pattern; accesses outside
/// it fail the test.
struct Sparse {
    size: u64,
    pages: BTreeMap<u64, Box<[u8; PAGE as usize]>>,
    read_only: bool,
    /// Accesses touching this byte fail with a store error.
    fail_at: Option<u64>,
    /// Bytes left to access; accesses beyond fail with a store error, so
    /// a VERIFY of 2^32 blocks ends in a medium error in test time.
    budget: u64,
}

impl Sparse {
    fn check(&mut self, offset: u64, len: usize, what: &str) -> Result<(), StoreError> {
        let end = offset.checked_add(len as u64);
        assert!(
            end.is_some_and(|e| e <= self.size),
            "{what} of {len} bytes at {offset} outside an image of {}",
            self.size
        );
        if self.budget < len as u64 {
            return Err(StoreError::Read);
        }
        self.budget -= len as u64;
        match self.fail_at {
            Some(at) if (offset..offset + len as u64).contains(&at) => Err(StoreError::Read),
            _ => Ok(()),
        }
    }
}

impl ImageStore for Sparse {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_only(&self) -> bool {
        self.read_only
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        self.check(offset, buf.len(), "read")?;
        let mut done = 0;
        while done < buf.len() {
            let at = offset + done as u64;
            let (page, within) = (at / PAGE, (at % PAGE) as usize);
            let n = (PAGE as usize - within).min(buf.len() - done);
            let out = &mut buf[done..done + n];
            match self.pages.get(&page) {
                Some(p) => out.copy_from_slice(&p[within..within + n]),
                None => out.copy_from_slice(&fresh(page)[within..within + n]),
            }
            done += n;
        }
        Ok(())
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        self.check(offset, data.len(), "write")?;
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let (page, within) = (at / PAGE, (at % PAGE) as usize);
            let n = (PAGE as usize - within).min(data.len() - done);
            let p = self.pages.entry(page).or_insert_with(|| fresh(page));
            p[within..within + n].copy_from_slice(&data[done..done + n]);
            done += n;
        }
        Ok(())
    }
}

/// Content of an unwritten page.
fn fresh(page: u64) -> Box<[u8; PAGE as usize]> {
    let mut p = Box::new([0u8; PAGE as usize]);
    for (j, x) in p.iter_mut().enumerate() {
        *x = ((page * PAGE + j as u64) % 251) as u8;
    }
    p
}

const BOARD: Board = Board {
    ids: 8,
    max_width: 0,
    cd_audio_default: false,
};

const QUIRKS: [Quirks; 9] = [
    Quirks::None,
    Quirks::Apple,
    Quirks::Omti,
    Quirks::Xebec,
    Quirks::Vms,
    Quirks::X68000,
    Quirks::Ewsd,
    Quirks::Pc9801,
    Quirks::As400,
];

// DSK-113: `kiosk = true` gives a disk an overlay and marks it for
// emptying at power-up; other device types get neither.
#[test]
fn dsk_113_kiosk_means_an_overlay_on_disks_only() {
    let s = Settings::defaults(BOARD);
    let mut device = s.devices[1];
    device.kiosk = true;
    let id = Identity {
        vendor: *b"QUANTUM ",
        product: *b"KIOSK DISK      ",
        version: *b"2026",
        serial: None,
    };
    let disk = DiskConfig::from_settings(&s.system, &device, DeviceType::Fixed, 512, id, b"spork");
    assert!(disk.overlay && disk.kiosk);
    let cd = DiskConfig::from_settings(&s.system, &device, DeviceType::Optical, 2048, id, b"spork");
    assert!(!cd.overlay && !cd.kiosk);
}

fn random_config(rng: &mut Rng) -> (DiskConfig, Quirks) {
    let s = Settings::defaults(BOARD);
    let mut system = s.system;
    let mut device = s.devices[1];
    let quirks = *rng.pick(&QUIRKS);
    device.quirks = QuirkSet::of(quirks);
    for name in [
        "eject-overrides-lock",
        "stopped-unit-serves-media",
        "original-mode-pages",
    ] {
        if rng.bool() {
            device.quirks = device
                .quirks
                .union(QuirkSet::named(name.as_bytes()).unwrap());
        }
    }
    system.enable_scsi2 = !rng.one_in(4);
    system.enable_unit_attention = rng.bool();
    if rng.one_in(4) {
        device.sectors_per_track = Some(rng.range(1, 255) as u32);
        device.heads_per_cylinder = Some(rng.range(1, 255) as u32);
    }
    device.type_modifier = rng.u8() & 0x7F;
    device.reinsert_after_eject = rng.bool();
    device.reinsert_cd_on_inquiry = rng.bool();
    device.start_ejected = rng.one_in(6);
    device.prefetch_bytes = *rng.pick(&[0, 512, 8192, 65536]);
    let device_type = *rng.pick(&[
        DeviceType::Fixed,
        DeviceType::Removable,
        DeviceType::Floppy,
        DeviceType::MagnetoOptical,
        DeviceType::Zip100,
    ]);
    let block_size = match rng.below(4) {
        0 => rng.range(64, 8192) as u32,
        _ => *rng.pick(&[512u32, 512, 256, 1024, 2048, 4096, 8192, 64, 520]),
    };
    let identity = Identity {
        vendor: *b"QUANTUM ",
        product: *b"FUZZ DISK       ",
        version: *b"2026",
        serial: rng.bool().then_some(*b"0123456789ABCDEF"),
    };
    let c = DiskConfig::from_settings(
        &system,
        &device,
        device_type,
        block_size,
        identity,
        b"spork Pico 261204",
    );
    (c, quirks)
}

fn random_image(rng: &mut Rng, block_size: u32) -> Sparse {
    let bs = u64::from(block_size);
    let size = match rng.below(8) {
        0 => rng.below(3) * bs + rng.below(bs),
        1 => (u64::from(u32::MAX) + rng.below(3)).saturating_sub(rng.below(3)) * bs,
        2 => rng.below(1 << 40),
        _ => rng.range(1, 300) * bs + if rng.one_in(4) { rng.below(bs) } else { 0 },
    };
    Sparse {
        size,
        pages: BTreeMap::new(),
        read_only: rng.one_in(6),
        fail_at: rng.one_in(8).then(|| rng.below(size.max(1))),
        budget: 64 << 20,
    }
}

#[test]
fn dsk_random_commands_on_disks() {
    run("disk", 300, |rng| {
        let (c, quirks) = random_config(rng);
        let image = (!rng.one_in(12)).then(|| random_image(rng, c.block_size));
        let size = image.as_ref().map_or(0, |i| i.size);
        let bs = u64::from(c.block_size);
        let mut t = Target::new(
            TargetConfig {
                id: 1,
                sync: None,
                scsi2: c.scsi2,
                report_unit_attention: rng.bool(),
                delays: BusDelays::default(),
            },
            Disk::<Sparse, NoDelay>::new(c, image, NoDelay),
        );
        let blocks = size / bs.max(1);
        let mut s = Session::new(1, vec![blocks, blocks.saturating_sub(1), bs, 0xFFFF_FFFF]);
        s.quirk_sense = matches!(quirks, Quirks::Omti | Quirks::Xebec);
        for _ in 0..rng.range(1, 60) {
            match rng.below(40) {
                0 => t.unit_mut().eject(),
                1 => t.unit_mut().load(),
                2 => t.unit_mut().eject_button(rng.one_in(2)),
                3 => t.bus_reset(),
                4 => {
                    let _ = t.unit_mut().take_events();
                }
                5 => {
                    let img = random_image(rng, c.block_size);
                    t.unit_mut().replace_image(Some(img));
                }
                _ => {
                    s.random_command(&mut t, rng);
                }
            }
            let _ = (t.unit().capacity(), t.unit().block_size());
        }
    });
}
