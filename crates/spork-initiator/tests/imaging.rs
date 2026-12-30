//! The initiator imaging disks and tapes served by the real target
//! engine and device units. Test names carry the requirement IDs they
//! cover (docs/requirements/initiator.md).

mod common;

use common::{Bus, Card, Lines, Mem, Wire, run, serve};
use scsi_target::{BusDelays, Target, TargetConfig};
use spork_config::DeviceType;
use spork_config::identity::Identity;
use spork_config::settings::Quirks;
use spork_disk::{Disk, DiskConfig, NoDelay};
use spork_initiator::command::{self, Config, Data};
use spork_initiator::image::{Buffers, Existing};
use spork_initiator::imaging::{self, Settings, State};
use spork_initiator::probe::{self, Kind, Options, Probe, Read};
use spork_tape::{Extension, NoPeers, Personality, SingleFile, Tape, TapeConfig};

const CFG: Config = Config {
    initiator_id: 7,
    identify: true,
};

fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i % 251) as u8 ^ (i / 4096) as u8)
        .collect()
}

fn disk_config(device_type: DeviceType, block_size: u32) -> DiskConfig {
    DiskConfig {
        device_type,
        block_size,
        type_modifier: 0,
        identity: Identity {
            vendor: *b"QUANTUM ",
            product: *b"FIREBALL1080S   ",
            version: *b"1Q09",
            serial: None,
        },
        firmware_id: b"spork test 261212",
        scsi2: true,
        quirks: Quirks::None,
        omti_commands: false,
        eject_overrides_lock: false,
        stopped_unit_serves_media: false,
        original_mode_pages: false,
        geometry: None,
        reinsert_after_eject: false,
        reinsert_on_inquiry: false,
        start_ejected: false,
        prefetch_bytes: 0,
        sasi: None,
        overlay: false,
        kiosk: false,
    }
}

type TestDisk = Disk<Mem, NoDelay, [u8; 65536]>;

fn disk(id: u8, device_type: DeviceType, block_size: u32, image: Mem) -> Target<TestDisk> {
    disk_with(id, disk_config(device_type, block_size), image)
}

fn disk_with(id: u8, config: DiskConfig, image: Mem) -> Target<TestDisk> {
    Target::new(
        TargetConfig {
            id,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        Disk::new(config, Some(image), NoDelay),
    )
}

type TestTape = Tape<SingleFile<Mem>, NoPeers, NoDelay>;

fn tape(id: u8, image: Mem) -> Target<TestTape> {
    let config = TapeConfig {
        id,
        personality: Personality::Generic,
        block_size: 512,
        density: 0x13,
        capacity_mb: 0,
        early_warning_kb: 0,
        create_volumes: false,
        type_modifier: 0,
        identity: Identity {
            vendor: *b"SPORK   ",
            product: *b"TAPE            ",
            version: *b"2026",
            serial: None,
        },
        firmware_id: b"spork test 261212",
        build_date: *b"121226",
        scsi2: true,
        quirks: Quirks::None,
        raw_filemarks: false,
    };
    let mut t = Tape::new(config, NoPeers, NoDelay);
    assert!(embassy_futures::block_on(t.insert(SingleFile::new(image), Extension::Tap)).is_ok());
    Target::new(
        TargetConfig {
            id,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        t,
    )
}

fn settings() -> Settings {
    Settings {
        ids: 8,
        cmd: CFG,
        vhd: false,
        handling: Ok(Existing::Number),
        max_retry: 5,
        use_read10: None,
        density: 0,
        start_sector: [0; 8],
    }
}

/// One imaging pass over the targets `serve` puts on `wire`.
fn image_pass(
    wire: Wire,
    targets: impl core::future::Future<Output = ()>,
    s: Settings,
    card: &mut Card,
    bus_setup: impl FnOnce(&mut Bus),
) -> (Lines, State, bool) {
    let mut bus = Bus::new(wire);
    bus_setup(&mut bus);
    let mut lines = Lines::default();
    let mut state = State::default();
    let mut buf = vec![0u8; 64 * 1024];
    let done = run(targets, async {
        imaging::pass(
            &mut bus,
            card,
            &mut lines,
            &s,
            &mut state,
            &mut Buffers::one(&mut buf),
        )
        .await
    });
    (lines, state, done)
}

#[test]
fn ini_017_inquiry_through_the_engine() {
    let wire = Wire::default();
    let image = Mem::new(&pattern(64 * 512));
    let t = serve(wire.clone(), 2, disk(2, DeviceType::Fixed, 512, image));
    let mut bus = Bus::new(wire.clone());
    let mut log = Lines::default();
    let (out, inq) = run(t, async {
        let mut inq = [0u8; 36];
        let cdb = [0x12, 0, 0, 0, 36, 0];
        let out = command::execute(&mut bus, &mut log, &CFG, 2, &cdb, Data::In(&mut inq)).await;
        (out, inq)
    });
    let out = out.unwrap();
    assert_eq!((out.status, out.transferred), (0, 36));
    assert_eq!(&inq[8..16], b"QUANTUM ");
    // Selected with ATN, from ID 7 (INI-011).
    let sel = wire.0.borrow().selections[0];
    assert!(sel.atn);
    assert_eq!(sel.initiator, Some(7));
}

#[test]
fn ini_017_no_response_on_an_empty_id() {
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        2,
        disk(2, DeviceType::Fixed, 512, Mem::new(&[0; 512])),
    );
    let mut bus = Bus::new(wire);
    let mut log = Lines::default();
    let r = run(t, async {
        command::execute(&mut bus, &mut log, &CFG, 3, &[0, 0, 0, 0, 0, 0], Data::None).await
    });
    assert_eq!(r, Err(command::Failure::NoResponse));
}

#[test]
fn ini_031_ini_033_ini_037_probe_of_a_disk() {
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        1,
        disk(1, DeviceType::Fixed, 512, Mem::new(&pattern(100 * 512))),
    );
    let mut bus = Bus::new(wire);
    let mut log = Lines::default();
    let opts = Options {
        use_read10: None,
        buffer: 32 * 1024,
    };
    let mut buf = vec![0u8; 4096];
    let p = run(t, async {
        probe::probe(&mut bus, &mut log, &CFG, &opts, 1, &mut buf).await
    });
    let Probe::Ready(target) = p else {
        panic!("{p:?}")
    };
    assert_eq!(target.kind, Kind::Disk);
    assert_eq!((target.sectors, target.sector_size), (100, 512));
    assert_eq!(target.read, Read::Read10);
    // 32 KiB of buffer: 64 sectors per READ.
    assert_eq!(target.max_sectors, 64);
    assert!(log.has("SCSI ID 1 capacity 100 sectors x 512 bytes"));
    assert!(log.has("[SCSI1] Vendor = \"QUANTUM\" Product = \"FIREBALL1080S\" Version = \"1Q09\""));
    assert!(log.has("SCSI Device Type = Direct Access"));
}

#[test]
fn ini_037_ini_050_a_second_buffer_makes_each_half_whole() {
    // Two 64 KiB buffers: 128 sectors per READ, the 64 KiB cap of
    // INI-037; one 64 KiB buffer alone gives 64.
    let data = pattern(1000 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        0,
        disk(0, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    let mut bus = Bus::new(wire);
    let mut lines = Lines::default();
    let mut state = State::default();
    let (mut main, mut second) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    let mut bufs = Buffers {
        main: &mut main,
        second: &mut second,
    };
    assert_eq!(bufs.half(), 64 * 1024);
    let s = settings();
    run(t, async {
        imaging::pass(&mut bus, &mut card, &mut lines, &s, &mut state, &mut bufs).await
    });
    assert_eq!(card.file("HD00_imaged.hda"), data);
    let first = lines
        .info
        .iter()
        .find(|l| l.contains("SCSI read succeeded"))
        .unwrap();
    assert!(first.contains("sectors done: 128 / 1000"), "{first}");
}

#[test]
fn ini_050_progress_is_logged_at_most_once_per_percent() {
    // 40,000 sectors in batches of 64: 625 batches, 100 whole percents.
    let data = pattern(40_000 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        0,
        disk(0, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    let (lines, _, _) = image_pass(wire, t, settings(), &mut card, |_| {});
    assert_eq!(card.file("HD00_imaged.hda"), data);
    let progress: Vec<&String> = lines
        .info
        .iter()
        .filter(|l| l.contains("SCSI read succeeded"))
        .collect();
    assert!(progress.len() <= 101, "{} progress lines", progress.len());
    assert!(progress.len() >= 99, "{} progress lines", progress.len());
    assert!(progress.last().unwrap().contains("40000 / 40000"));
    assert!(progress.last().unwrap().ends_with("- 100%"));
}

#[test]
fn ini_050_ini_070_disk_image_equals_the_drive() {
    let data = pattern(1000 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        0,
        disk(0, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    let (lines, state, done) = image_pass(wire, t, settings(), &mut card, |_| {});
    assert_eq!(card.file("HD00_imaged.hda"), data);
    assert!(state.is_imaged(0));
    assert!(!done, "IDs 1 to 6 have not answered");
    assert!(lines.has("Starting to copy drive data to HD00_imaged.hda"));
    assert!(lines.has("SCSI read succeeded, sectors done: 1000 / 1000"));
    assert!(lines.has("Finished imaging drive with id 0"));
    assert!(lines.has("SCSI ID 0 marked as imaged, it will not be asked again"));
}

/// WEB-176: the pass reports what each probe found and the job with its
/// end.
#[test]
fn web_176_probes_and_jobs_are_reported() {
    let data = pattern(200 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        0,
        disk(0, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    let (lines, _, _) = image_pass(wire, t, settings(), &mut card, |_| {});
    assert_eq!(lines.seen[0], (0, "found Disk 200".to_string()));
    assert!(lines.seen[1..].iter().all(|(_, s)| s == "NoResponse"));
    assert_eq!(lines.seen.len(), 7);
    assert_eq!(lines.jobs, [(0, "HD00_imaged.hda".to_string(), 200, 512)]);
    assert_eq!(lines.ends, [(0, spork_initiator::JobEnd::Done { bad: 0 })]);
}

/// INI-005: looking at the bus shows a drive that is ready and one that
/// is stopped, starts no motor and logs nothing; a copy started by hand
/// starts the drive.
#[test]
fn ini_005_a_look_shows_devices_and_leaves_a_stopped_drive_stopped() {
    let data = pattern(100 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        3,
        disk(3, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut bus = Bus::new(wire);
    let mut lines = Lines::default();
    let mut card = Card::new();
    let mut buf = vec![0u8; 64 * 1024];
    let s = settings();
    let imaged = run(t, async {
        imaging::look(&mut bus, &mut lines, &s, 2).await;
        imaging::look(&mut bus, &mut lines, &s, 3).await;
        imaging::unit(&mut bus, &mut lines, &s, 3, false).await;
        lines.info.clear();
        imaging::look(&mut bus, &mut lines, &s, 3).await;
        imaging::look(&mut bus, &mut lines, &s, 3).await;
        assert!(lines.info.is_empty() && lines.jobs.is_empty());
        imaging::image_one(
            &mut bus,
            &mut card,
            &mut lines,
            &s,
            &mut State::default(),
            &mut Buffers::one(&mut buf),
            3,
            "d.img",
            false,
        )
        .await
            && {
                imaging::look(&mut bus, &mut lines, &s, 3).await;
                true
            }
    });
    // The drive is stopped after the copy (INI-052).
    assert!(lines.seen.last().unwrap().1.contains("Stopped"));
    assert_eq!(lines.seen[0], (2, "NoResponse".to_string()));
    assert_eq!(lines.seen[1], (3, "found Disk 100".to_string()));
    assert!(lines.seen[2].1.contains("Stopped"), "{:?}", lines.seen);
    assert_eq!(lines.seen[2], lines.seen[3]);
    assert!(imaged);
    assert_eq!(card.file("d.img"), data);
}

/// INI-005, WEB-177: a device imaged on request goes into the name
/// given, replacing a file of that name.
#[test]
fn ini_005_web_177_image_one_into_a_given_name() {
    let data = pattern(300 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        2,
        disk(2, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    card.put("my disk.img", &[1, 2, 3]);
    let mut bus = Bus::new(wire);
    let mut lines = Lines::default();
    let mut state = State::default();
    let mut buf = vec![0u8; 64 * 1024];
    let ok = run(t, async {
        imaging::image_one(
            &mut bus,
            &mut card,
            &mut lines,
            &settings(),
            &mut state,
            &mut Buffers::one(&mut buf),
            2,
            "my disk.img",
            false,
        )
        .await
    });
    assert!(ok);
    assert_eq!(card.file("my disk.img"), data);
    assert!(lines.has("Starting to copy drive data to my disk.img"));
    assert_eq!(lines.ends, [(2, spork_initiator::JobEnd::Done { bad: 0 })]);
}

/// INI-006: a stop ends the copy after the batch in progress; the file
/// holds the sectors copied, and the loop does not image the ID again.
#[test]
fn ini_006_a_stopped_job_keeps_what_it_copied() {
    let data = pattern(2000 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        0,
        disk(0, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    // FAT32: the file grows with the copy (INI-044).
    let mut card = Card {
        exfat: false,
        ..Card::new()
    };
    let mut bus = Bus::new(wire);
    let mut lines = Lines {
        stop_after: Some(2),
        ..Lines::default()
    };
    let mut state = State::default();
    let mut buf = vec![0u8; 64 * 1024];
    run(t, async {
        imaging::pass(
            &mut bus,
            &mut card,
            &mut lines,
            &settings(),
            &mut state,
            &mut Buffers::one(&mut buf),
        )
        .await;
        imaging::look(&mut bus, &mut lines, &settings(), 0).await;
    });
    // The drive is stopped (INI-006).
    assert!(lines.seen.last().unwrap().1.contains("Stopped"));
    let file = card.file("HD00_imaged.hda");
    assert!(!file.is_empty() && file.len() < data.len());
    assert_eq!(file[..], data[..file.len()]);
    assert!(lines.has(&format!(
        "Imaging of SCSI ID 0 stopped after {} of 2000 sectors",
        file.len() / 512
    )));
    assert_eq!(
        lines.ends,
        [(0, spork_initiator::JobEnd::Stopped { deleted: false })]
    );
    assert!(state.is_imaged(0));
}

#[test]
fn ini_037_ini_050_odd_sector_size_images_exactly() {
    // 520-byte sectors: batches of 64 sectors keep the writes whole
    // multiples of lcm(520, 512) = 33,280 bytes.
    assert_eq!(spork_initiator::image::batch_sectors(520, 126), 64);
    let data = pattern(300 * 520);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        3,
        disk(3, DeviceType::Fixed, 520, Mem::new(&data)),
    );
    let mut card = Card::new();
    image_pass(wire, t, settings(), &mut card, |_| {});
    assert_eq!(card.file("HD30_imaged.hda"), data);
}

#[test]
fn ini_042_existing_files_get_numbered_copies() {
    let data = pattern(64 * 512);
    let mut card = Card::new();
    card.files
        .borrow_mut()
        .insert("HD20_imaged.hda".into(), vec![1]);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        2,
        disk(2, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    image_pass(wire, t, settings(), &mut card, |_| {});
    assert_eq!(card.file("HD20_imaged.hda"), vec![1]);
    assert_eq!(card.file("HD20_imaged-002.hda"), data);
}

#[test]
fn ini_042_skip_and_overwrite() {
    let data = pattern(64 * 512);
    for (handling, kept) in [(Existing::Skip, true), (Existing::Overwrite, false)] {
        let mut card = Card::new();
        card.files
            .borrow_mut()
            .insert("HD20_imaged.hda".into(), vec![1]);
        let wire = Wire::default();
        let t = serve(
            wire.clone(),
            2,
            disk(2, DeviceType::Fixed, 512, Mem::new(&data)),
        );
        let s = Settings {
            handling: Ok(handling),
            ..settings()
        };
        let (_, state, _) = image_pass(wire, t, s, &mut card, |_| {});
        assert_eq!(card.file("HD20_imaged.hda") == vec![1], kept);
        assert!(state.is_imaged(2));
    }
}

#[test]
fn ini_043_not_enough_space() {
    let mut card = Card::new();
    card.free = 1000;
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        2,
        disk(2, DeviceType::Fixed, 512, Mem::new(&pattern(64 * 512))),
    );
    let (lines, state, _) = image_pass(wire, t, settings(), &mut card, |_| {});
    assert!(card.names().is_empty());
    assert!(state.is_imaged(2));
    assert!(lines.has("not enough free space to image SCSI ID 2"));
}

/// A drive that reports `size` bytes and reads zeros.
#[derive(Clone)]
struct Big(u64);

impl spork_disk::ImageStore for Big {
    fn size(&self) -> u64 {
        self.0
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn read(&mut self, _offset: u64, buf: &mut [u8]) -> Result<(), spork_disk::StoreError> {
        buf.fill(0);
        Ok(())
    }

    async fn write(&mut self, _offset: u64, _data: &[u8]) -> Result<(), spork_disk::StoreError> {
        Err(spork_disk::StoreError::Write)
    }
}

#[test]
fn ini_036_too_large_for_fat32() {
    let mut card = Card::new();
    card.exfat = false;
    let wire = Wire::default();
    let big: Target<Disk<Big, NoDelay, [u8; 65536]>> = Target::new(
        TargetConfig {
            id: 2,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        Disk::new(
            disk_config(DeviceType::Fixed, 512),
            Some(Big(5 << 30)),
            NoDelay,
        ),
    );
    let t = serve(wire.clone(), 2, big);
    let (lines, state, _) = image_pass(wire, t, settings(), &mut card, |_| {});
    assert!(card.names().is_empty());
    assert!(state.is_imaged(2));
    assert!(lines.has("is too large for this card's file system"));
    assert!(!lines.has("Starting to copy"));
}

#[test]
fn ini_051_a_bad_sector_is_retried_and_skipped() {
    let data = pattern(200 * 512);
    let mut image = Mem::new(&data);
    image.fail_at = Some(77 * 512 + 3);
    let wire = Wire::default();
    let t = serve(wire.clone(), 1, disk(1, DeviceType::Fixed, 512, image));
    let mut card = Card::new();
    let (lines, _, _) = image_pass(wire, t, settings(), &mut card, |_| {});
    let out = card.file("HD10_imaged.hda");
    assert_eq!(out.len(), data.len());
    assert_eq!(out[..77 * 512], data[..77 * 512]);
    assert!(out[77 * 512..78 * 512].iter().all(|&b| b == 0));
    assert_eq!(out[78 * 512..], data[78 * 512..]);
    assert!(lines.has("Failed to transfer"));
    assert!(lines.has("Retrying.. 1/5"));
    assert!(lines.has("Multiple failures, retrying sector-by-sector"));
    assert!(lines.has("Retry limit exceeded, skipping one sector"));
    assert!(lines.has("NOTE: There were 1 bad sectors"));
    assert!(lines.has("sense_key 3 (MEDIUM ERROR)"));
}

#[test]
fn ini_075_ini_076_vhd_output() {
    let data = pattern(2048 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        0,
        disk(0, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    let s = Settings {
        vhd: true,
        ..settings()
    };
    let (lines, _, _) = image_pass(wire, t, s, &mut card, |_| {});
    let out = card.file("HD00_imaged.vhd");
    assert_eq!(out.len(), data.len() + 512);
    assert_eq!(out[..data.len()], data[..]);
    let footer: [u8; 512] = out[data.len()..].try_into().unwrap();
    // Our own VHD reader accepts it as a fixed disk of that size.
    let vhd = spork_disk::vhd::parse_footer(&footer, out.len() as u64)
        .unwrap()
        .unwrap();
    assert_eq!(vhd.blocks(), 2048);
    assert!(lines.has("VHD output enabled for SCSI ID 0"));
    assert!(lines.has("VHD footer written successfully"));
}

#[test]
fn ini_075_vhd_needs_512_byte_sectors() {
    let data = pattern(64 * 1024);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        0,
        disk(0, DeviceType::Fixed, 1024, Mem::new(&data)),
    );
    let mut card = Card::new();
    let s = Settings {
        vhd: true,
        ..settings()
    };
    let (lines, _, _) = image_pass(wire, t, s, &mut card, |_| {});
    assert_eq!(card.file("HD00_imaged.hda"), data);
    assert!(lines.has("WARNING: VHD requested but drive uses 1024 -byte sectors"));
}

#[test]
fn ini_035_ini_040_cd_rom_and_mo_names() {
    use spork_initiator::image::name;
    assert_eq!(
        name(Kind::Optical, false, 3, None, 1).as_str(),
        "CD30_imaged.iso"
    );
    assert_eq!(
        name(Kind::Optical, false, 3, None, 2).as_str(),
        "CD30_imaged-002.iso"
    );
    assert_eq!(
        name(Kind::Mo, false, 5, None, 1).as_str(),
        "MO50_imaged.img"
    );
    assert_eq!(
        name(Kind::Removable, false, 1, Some(2), 1).as_str(),
        "RM10_imaged(2).img"
    );
    assert_eq!(
        name(Kind::Removable, false, 1, Some(2), 3).as_str(),
        "RM10_imaged(2)-003.img"
    );
    assert_eq!(
        name(Kind::Disk, true, 0, None, 1).as_str(),
        "HD00_imaged.vhd"
    );
    assert_eq!(
        name(Kind::Tape, false, 6, None, 1).as_str(),
        "TP60_imaged.tap"
    );
}

#[test]
fn ini_041_ini_052_removable_medium_is_counted_and_ejected() {
    let data = pattern(64 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        4,
        disk(4, DeviceType::Removable, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    let (lines, state, _) = image_pass(wire, t, settings(), &mut card, |_| {});
    assert_eq!(card.file("RM40_imaged(1).img"), data);
    assert!(!state.is_imaged(4), "the next medium is imaged too");
    assert_eq!(state.media[4], 1);
    assert!(lines.has("Ejecting media on SCSI ID: 4"));
}

#[test]
fn ini_053_all_imaged() {
    let wire = Wire::default();
    let mut targets = Vec::new();
    for id in 0..7 {
        targets.push(serve(
            wire.clone(),
            id,
            disk(id, DeviceType::Fixed, 512, Mem::new(&pattern(16 * 512))),
        ));
    }
    let all = async move {
        let futs: Vec<_> = targets.into_iter().map(Box::pin).collect();
        embassy_futures::join::join_array::<_, 7>(futs.try_into().ok().unwrap()).await;
    };
    let mut card = Card::new();
    let (lines, state, done) = image_pass(wire, all, settings(), &mut card, |_| {});
    assert!(done);
    assert!(state.complete(&settings()));
    assert_eq!(card.names().len(), 7);
    assert!(lines.has("Initiator: all SCSI IDs imaged - imaging complete"));
}

#[test]
fn ini_100_ini_011_boards_without_atn() {
    let data = pattern(64 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        0,
        disk(0, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    image_pass(wire.clone(), t, settings(), &mut card, |b| {
        b.atn_output = false
    });
    assert_eq!(card.file("HD00_imaged.hda"), data);
    assert!(wire.0.borrow().selections.iter().all(|s| !s.atn));
}

#[test]
fn ini_055_alternate_start_sector() {
    let data = pattern(100 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        1,
        disk(1, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    let mut s = settings();
    s.start_sector[1] = 10;
    let (lines, _, _) = image_pass(wire, t, s, &mut card, |_| {});
    assert_eq!(card.file("HD10_imaged.hda"), data[10 * 512..]);
    assert!(lines.has("Using Alternate Start Sector 10 For SCSI ID 1"));
}

/// A SIMH TAP image: records of the given lengths and filemarks (`None`).
fn tap(objects: &[Option<usize>]) -> Vec<u8> {
    let mut v = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        match o {
            None => v.extend(0u32.to_le_bytes()),
            Some(n) => {
                let m = (*n as u32).to_le_bytes();
                v.extend(m);
                v.extend((0..*n).map(|j| (i * 7 + j) as u8));
                if n % 2 == 1 {
                    v.push(0);
                }
                v.extend(m);
            }
        }
    }
    v
}

#[test]
fn ini_090_tape_image_keeps_records_and_filemarks() {
    let objects = [
        Some(512),
        Some(512),
        Some(100),
        None,
        Some(4000),
        Some(33),
        None,
        Some(512),
        None,
    ];
    let src = tap(&objects);
    let wire = Wire::default();
    let t = serve(wire.clone(), 5, tape(5, Mem::new(&src)));
    let mut card = Card::new();
    let (lines, state, _) = image_pass(wire, t, settings(), &mut card, |_| {});
    let out = card.file("TP50_imaged.tap");
    // The same objects, then the end-of-medium marker (INI-090).
    let mut expected = src.clone();
    expected.extend(0xFFFF_FFFFu32.to_le_bytes());
    assert_eq!(out, expected, "{:?}", lines.info);
    assert!(state.is_imaged(5));
    assert!(lines.has("6 records, 3 filemarks"));
}

#[test]
fn ini_020_unit_attention_is_repeated() {
    let wire = Wire::default();
    // A unit attention pending from power-on.
    let target: Target<TestDisk> = Target::new(
        TargetConfig {
            id: 2,
            sync: None,
            scsi2: true,
            report_unit_attention: true,
            delays: BusDelays::default(),
        },
        Disk::new(
            disk_config(DeviceType::Fixed, 512),
            Some(Mem::new(&pattern(64 * 512))),
            NoDelay,
        ),
    );
    let t = serve(wire.clone(), 2, target);
    let mut bus = Bus::new(wire);
    let mut log = Lines::default();
    let r = run(t, async {
        command::run(
            &mut bus,
            &mut log,
            &CFG,
            2,
            &[0, 0, 0, 0, 0, 0],
            Data::None,
            true,
        )
        .await
    });
    assert!(r.is_ok(), "{r:?}");
}

/// INI-006: a stopped copy's image is deleted when that is asked for.
#[test]
fn ini_006_a_stopped_job_deletes_its_image_on_request() {
    let data = pattern(2000 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        0,
        disk(0, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut card = Card::new();
    let mut bus = Bus::new(wire);
    let mut lines = Lines {
        stop_after: Some(2),
        discard: true,
        ..Lines::default()
    };
    let mut buf = vec![0u8; 64 * 1024];
    run(t, async {
        imaging::image_one(
            &mut bus,
            &mut card,
            &mut lines,
            &settings(),
            &mut State::default(),
            &mut Buffers::one(&mut buf),
            0,
            "d.img",
            false,
        )
        .await
    });
    assert!(!card.files.borrow().contains_key("d.img"));
    assert!(lines.has("Deleted d.img"));
    assert_eq!(
        lines.ends,
        [(0, spork_initiator::JobEnd::Stopped { deleted: true })]
    );
}

/// INI-005, WEB-177a: a unit stops and starts on request, and a drive
/// without a medium differs from a stopped one.
#[test]
fn ini_005_stopped_started_and_empty_units_are_told_apart() {
    let data = pattern(100 * 512);
    let wire = Wire::default();
    let t = serve(
        wire.clone(),
        3,
        disk(3, DeviceType::Fixed, 512, Mem::new(&data)),
    );
    let mut bus = Bus::new(wire);
    let mut lines = Lines::default();
    let s = settings();
    run(t, async {
        for start in [false, true] {
            imaging::unit(&mut bus, &mut lines, &s, 3, start).await;
            imaging::look(&mut bus, &mut lines, &s, 3).await;
        }
    });
    assert!(lines.seen[0].1.contains("Stopped"), "{:?}", lines.seen);
    assert_eq!(lines.seen[1].1, "found Disk 100");
    assert!(lines.has("Stopping the unit on SCSI ID 3"));
    assert!(lines.has("Starting the unit on SCSI ID 3"));
}

/// INI-005: a stopped drive is asked for its capacity; one that does not
/// tell shows none.
#[test]
fn ini_005_a_stopped_drive_that_tells_its_capacity_shows_it() {
    for tells in [true, false] {
        let wire = Wire::default();
        let mut cfg = disk_config(DeviceType::Fixed, 512);
        cfg.stopped_unit_serves_media = tells;
        let t = serve(
            wire.clone(),
            3,
            disk_with(3, cfg, Mem::new(&pattern(100 * 512))),
        );
        let mut bus = Bus::new(wire);
        let mut lines = Lines::default();
        let s = settings();
        run(t, async {
            imaging::unit(&mut bus, &mut lines, &s, 3, false).await;
            imaging::look(&mut bus, &mut lines, &s, 3).await;
        });
        let seen = &lines.seen[0].1;
        let cap = if tells { "(100, 512)" } else { "(0, 512)" };
        assert!(seen.contains("Stopped") && seen.contains(cap), "{seen}");
    }
}
