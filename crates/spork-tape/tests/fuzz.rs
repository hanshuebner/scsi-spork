//! Random and damaged SIMH TAP and TPC images (TAP-40 to TAP-46), and
//! random commands with random DATA OUT against raw, folder and record
//! tapes of both personalities. Every image ends in objects or damage,
//! every command in a status with consistent sense, never in a panic or a
//! hang. Long runs: see the `spork-fuzz` crate.

mod common;

use common::*;
use embassy_futures::block_on;
use scsi_target::mock::fuzz::Session;
use scsi_target::{BusDelays, Target, TargetConfig};
use spork_config::settings::Quirks;
use spork_disk::ImageStore;
use spork_fuzz::{Rng, mutate, run};
use spork_tape::record::{self, Object, RecordTape};
use spork_tape::{Extension, Format, Framing, Personality, TapeConfig};

const TAP_TOKENS: &[&[u8]] = &[
    &[0, 0, 0, 0],
    &[0xFE, 0xFF, 0xFF, 0xFF],
    &[0xFF, 0xFF, 0xFF, 0xFF],
    &[0xFF, 0xFF],
    &[0, 0],
    &[1, 0, 0, 0x80],
    &[0xFF, 0xFF, 0xFF, 0x0F],
    &[3, 0, 0, 0],
];

/// A record image of random objects with random damage.
fn image(rng: &mut Rng, tpc: bool) -> Vec<u8> {
    let mut v = Vec::new();
    for _ in 0..rng.below(30) {
        match rng.below(10) {
            0 => v.extend_from_slice(if tpc { &TPC_FM[..] } else { &TAP_FM[..] }),
            1 if !tpc => v.extend_from_slice(&[0xFE, 0xFF, 0xFF, 0xFF]),
            2 if !tpc && rng.one_in(4) => v.extend_from_slice(&[0xFF; 4]),
            _ => {
                let len = rng.len(700);
                let data = rng.bytes(len);
                let padded = !rng.one_in(4);
                if tpc {
                    v.extend(tpc_record(&data, padded));
                } else {
                    let class = if rng.one_in(6) { 8 } else { 0 };
                    v.extend(tap_record(&data, class, padded));
                }
            }
        }
    }
    if rng.one_in(3) {
        mutate(rng, &mut v, TAP_TOKENS, 64 * 1024);
    }
    v
}

/// Walks `framing` over `data` with peek, pass, back and seek, checking
/// that the head moves forward over every object it passes and back to
/// where it was.
fn walk(rng: &mut Rng, data: &[u8], framing: Framing) {
    let size = data.len() as u64;
    let mut t = RecordTape::new(Mem::new(data), framing);
    let mut trail: Vec<u64> = vec![0];
    for _ in 0..rng.range(1, 200) {
        match rng.below(8) {
            0 => {
                t.rewind();
                trail.truncate(1);
            }
            1 | 2 => {
                let before = t.offset();
                match block_on(t.back()).unwrap() {
                    None => assert_eq!(t.position(), 0),
                    Some(Object::Record { .. } | Object::Filemark) => {
                        trail.pop();
                        assert_eq!(Some(&t.offset()), trail.last(), "back from {before}");
                    }
                    Some(_) => {}
                }
            }
            3 => {
                let target = rng.below(trail.len() as u64 + 3);
                let _ = block_on(t.seek(target)).unwrap();
                assert!(t.position() <= target);
                trail.truncate(1);
                // Positions behind the head are found again by back().
                let mut offs = vec![t.offset()];
                for _ in 0..t.position() {
                    if !matches!(
                        block_on(t.back()).unwrap(),
                        Some(Object::Record { .. } | Object::Filemark)
                    ) {
                        panic!("back after seek to {target}");
                    }
                    offs.push(t.offset());
                }
                assert_eq!(t.offset(), 0);
                assert_eq!(t.position(), 0);
                offs.reverse();
                for &o in &offs[1..] {
                    let (_, end) = block_on(t.peek()).unwrap();
                    assert_eq!(end, o);
                    t.pass(end);
                }
                trail = offs;
            }
            _ => {
                let (obj, end) = block_on(t.peek()).unwrap();
                match obj {
                    Object::Record { len, data, .. } => {
                        assert!(end > t.offset() && end <= size, "{obj:?} ends at {end}");
                        assert!(data + u64::from(len) <= end, "{obj:?} ends at {end}");
                        t.pass(end);
                        trail.push(end);
                    }
                    Object::Filemark => {
                        assert!(end > t.offset() && end <= size);
                        t.pass(end);
                        trail.push(end);
                    }
                    Object::EndOfData | Object::Damage => assert_eq!(end, t.offset()),
                }
            }
        }
        assert_eq!(t.position() + 1, trail.len() as u64);
    }
}

#[test]
fn tap_40_tap_46_record_images_with_damage() {
    run("tape-records", 5000, |rng| {
        let tpc = rng.bool();
        let data = image(rng, tpc);
        let ext = *rng.pick(&[Extension::Tap, Extension::Tpc, Extension::Other]);
        let mut m = Mem::new(&data);
        let framing = block_on(record::classify(&mut m, ext)).unwrap();
        let framing = framing.unwrap_or(Framing {
            format: if tpc { Format::Tpc } else { Format::Tap },
            padded: rng.bool(),
        });
        let mut off = 0;
        for _ in 0..data.len() + 2 {
            match block_on(record::parse(&mut m, framing, off)).unwrap() {
                (Object::Record { .. } | Object::Filemark, end) => {
                    assert!(end > off);
                    off = end;
                }
                (_, end) => {
                    assert_eq!(end, off);
                    break;
                }
            }
        }
        walk(rng, &data, framing);
        assert_eq!(m.size(), data.len() as u64);
    });
}

fn random_config(rng: &mut Rng) -> TapeConfig {
    let mut c = config();
    if rng.one_in(3) {
        c = c.tdc3820(rng.u8(), *b"120126");
        c.personality = Personality::Tdc3820;
    }
    c.block_size = *rng.pick(&[512, 512, 1024, 64, 2048, 8192]);
    c.density = rng.u8();
    c.capacity_mb = *rng.pick(&[0, 0, 1, 2, 100]);
    c.early_warning_kb = *rng.pick(&[0, 0, 1, 64]);
    c.create_volumes = rng.bool();
    c.raw_filemarks = rng.bool();
    c.scsi2 = !rng.one_in(4);
    c.quirks = *rng.pick(&[
        Quirks::None,
        Quirks::Apple,
        Quirks::Omti,
        Quirks::Xebec,
        Quirks::Vms,
        Quirks::As400,
    ]);
    c
}

fn random_folder(rng: &mut Rng) -> (Folder, Extension) {
    match rng.below(4) {
        0 => {
            let n = rng.below(4) as usize;
            let names: Vec<String> = (0..n).map(|i| format!("TP2_{i}.img")).collect();
            let datas: Vec<Vec<u8>> = (0..n)
                .map(|_| {
                    let len = rng.below(8) as usize * 512
                        + rng.below(2) as usize * rng.below(600) as usize;
                    rng.bytes(len)
                })
                .collect();
            let files: Vec<(&str, &[u8])> = names
                .iter()
                .zip(&datas)
                .map(|(n, d)| (n.as_str(), d.as_slice()))
                .collect();
            (Folder::tape(&files), Extension::Other)
        }
        1 => {
            let len = rng.below(16) as usize * 512 + rng.below(3) as usize;
            (Folder::single(&rng.bytes(len)), Extension::Other)
        }
        2 => (Folder::single(&image(rng, true)), Extension::Tpc),
        _ => (Folder::single(&image(rng, false)), Extension::Tap),
    }
}

#[test]
fn tap_random_commands_on_tapes() {
    run("tape", 300, |rng| {
        let c = random_config(rng);
        let (folder, ext) = random_folder(rng);
        if rng.one_in(6) {
            folder.set_read_only();
        }
        let disks = Disks::default();
        for id in [0u8, 1, 3] {
            if rng.bool() {
                let bs = *rng.pick(&[512u32, 1024, 2048]);
                let blocks = rng.below(64) as usize;
                disks.add(id, bs, &vec![0x5A; blocks * bs as usize]);
            }
        }
        let mut tape = TestTape::new(c, disks, Delays::default());
        if !rng.one_in(10) && block_on(tape.insert(folder.clone(), ext)).is_err() {
            return;
        }
        let mut t = Target::new(
            TargetConfig {
                id: TAPE_ID,
                sync: None,
                scsi2: c.scsi2,
                report_unit_attention: rng.bool(),
                delays: BusDelays::default(),
            },
            tape,
        );
        let mut s = Session::new(TAPE_ID, vec![u64::from(c.block_size), 512, 1, 0x00FF_FFFF]);
        s.quirk_sense = matches!(c.quirks, Quirks::Omti | Quirks::Xebec);
        for _ in 0..rng.range(1, 60) {
            match rng.below(40) {
                0 => t.unit_mut().eject(),
                1 => t.unit_mut().load(),
                2 => t.bus_reset(),
                3 => {
                    let _ = t.unit_mut().take_events();
                }
                4 => {
                    let (f, e) = random_folder(rng);
                    let _ = block_on(t.unit_mut().insert(f, e));
                }
                5 => {
                    let _ = block_on(t.unit_mut().remove());
                }
                _ => {
                    s.random_command(&mut t, rng);
                }
            }
            let _ = (t.unit().position(), t.unit().is_blank(), t.unit().is_full());
        }
    });
}
