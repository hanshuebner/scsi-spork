//! The ROM drive's region, header and programming (PLT-120 to PLT-122,
//! DSK-44, DSK-45, CFG-071) against a simulated NOR flash that can lose
//! power at any operation.

use spork_config::DeviceType;
use spork_config::rom_drive::{
    self, Activation, FIRMWARE_RP2040, FIRMWARE_RP2350, Failed, HEADER_BYTES, Header, Invalid,
    PAGE, Programmer, Refused, Region, RomFlash, SECTOR, Step,
};

/// A NOR flash region: erase sets a sector to FFh, programming clears
/// bits. `power` counts the erases and programs left before the power
/// fails; every operation after that fails without effect.
struct Flash {
    bytes: Vec<u8>,
    erases: usize,
    programs: usize,
    power: Option<usize>,
    /// Programming leaves this byte set (a stuck bit) for verify tests.
    stuck: Option<u32>,
}

#[derive(Debug, PartialEq)]
struct PowerLost;

impl Flash {
    fn new(region: &Region) -> Self {
        Flash {
            bytes: vec![0xFF; region.len as usize],
            erases: 0,
            programs: 0,
            power: None,
            stuck: None,
        }
    }

    fn use_power(&mut self) -> Result<(), PowerLost> {
        match &mut self.power {
            Some(0) => Err(PowerLost),
            Some(n) => {
                *n -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }
}

impl RomFlash for Flash {
    type Error = PowerLost;
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> Result<(), PowerLost> {
        let at = offset as usize;
        buf.copy_from_slice(&self.bytes[at..at + buf.len()]);
        Ok(())
    }
    fn erase(&mut self, offset: u32) -> Result<(), PowerLost> {
        assert_eq!(offset as usize % SECTOR, 0);
        self.use_power()?;
        self.erases += 1;
        let at = offset as usize;
        self.bytes[at..at + SECTOR].fill(0xFF);
        Ok(())
    }
    fn program(&mut self, offset: u32, data: &[u8]) -> Result<(), PowerLost> {
        assert_eq!(offset as usize % PAGE, 0);
        assert_eq!(data.len() % PAGE, 0);
        self.use_power()?;
        self.programs += 1;
        let at = offset as usize;
        for (i, &d) in data.iter().enumerate() {
            let stuck = self.stuck == Some((at + i) as u32);
            self.bytes[at + i] &= if stuck { 0xFF } else { d };
        }
        Ok(())
    }
}

fn region() -> Region {
    // 64 KiB of region: a 4 KiB header and 60 KiB of data.
    Region::new(FIRMWARE_RP2040, FIRMWARE_RP2040 + 64 * 1024 + 8192).unwrap()
}

fn image(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

fn header(id: i32, size: u32) -> Header {
    Header {
        id,
        size,
        block_size: 512,
        device_type: DeviceType::Fixed,
    }
}

/// Runs a programming to the end; the steps taken.
fn program(
    flash: &mut Flash,
    region: &Region,
    h: Header,
    data: &[u8],
) -> Result<Vec<Step>, Failed<PowerLost>> {
    let mut p = Programmer::new(h, data.len() as u64, region).unwrap();
    let mut buf = Box::new([0u8; SECTOR]);
    let mut steps = Vec::new();
    loop {
        if let Some((at, len)) = p.want() {
            buf[..len].copy_from_slice(&data[at as usize..at as usize + len]);
        }
        let s = p.step(flash, &mut buf)?;
        steps.push(s);
        if matches!(s, Step::Finished { .. }) {
            return Ok(steps);
        }
    }
}

fn contents(flash: &mut Flash, region: &Region) -> Option<(Header, Vec<u8>)> {
    let h = rom_drive::read_header(flash, region).ok()?;
    let at = SECTOR;
    Some((h, flash.bytes[at..at + h.size as usize].to_vec()))
}

#[test]
fn plt_120_region_between_the_firmware_and_the_board_configuration() {
    let mib = 1024 * 1024;
    let r = Region::new(FIRMWARE_RP2040, 2 * mib).unwrap();
    assert_eq!(r.start, 1664 * 1024);
    assert_eq!(r.len, 376 * 1024);
    assert_eq!(r.max_image(), 372 * 1024);
    let r = Region::new(FIRMWARE_RP2350, 4 * mib).unwrap();
    assert_eq!(r.start, 3 * mib);
    assert_eq!(r.len, 1016 * 1024);
    // A 16 MiB flash on an RP2040 board.
    let r = Region::new(FIRMWARE_RP2040, 16 * mib).unwrap();
    assert_eq!(r.start + r.len, 16 * mib - 8192);
    // No room: a flash the firmware region fills.
    assert_eq!(Region::new(FIRMWARE_RP2350, 2 * mib), None);
    assert_eq!(
        Region::new(FIRMWARE_RP2040, FIRMWARE_RP2040 + 8192 + 4096),
        None
    );
}

#[test]
fn plt_121_header_layout_little_endian_with_reserved_zero() {
    let h = Header {
        id: 5,
        size: 0x0001_2345,
        block_size: 2048,
        device_type: DeviceType::MagnetoOptical,
    };
    let b = h.encode();
    assert_eq!(b.len(), HEADER_BYTES);
    assert_eq!(&b[..8], b"ROMDRIVE");
    assert_eq!(b[8..12], [5, 0, 0, 0]);
    assert_eq!(b[12..16], [0x45, 0x23, 0x01, 0]);
    assert_eq!(b[16..20], [0, 8, 0, 0]);
    assert_eq!(b[20..24], [4, 0, 0, 0]);
    assert!(b[24..].iter().all(|&x| x == 0));
    assert_eq!(b[24..].len(), 128);
    assert_eq!(Header::decode(&b, 1 << 20), Ok(h));
    // No ID: −1.
    let b = header(-1, 512).encode();
    assert_eq!(b[8..12], [0xFF; 4]);
    assert_eq!(Header::decode(&b, 1 << 20).unwrap().stored_id(8), None);
}

#[test]
fn plt_121_header_validity() {
    let max = 60 * 1024;
    assert_eq!(Header::decode(&[0xFF; 4096], max), Err(Invalid::Empty));
    assert_eq!(Header::decode(&[0u8; 4096], max), Err(Invalid::Magic));
    let bad = |f: &dyn Fn(&mut [u8; HEADER_BYTES])| {
        let mut b = header(3, 4096).encode();
        f(&mut b);
        Header::decode(&b, max)
    };
    assert_eq!(bad(&|b| b[12..16].fill(0)), Err(Invalid::Size(0)));
    assert_eq!(
        bad(&|b| b[12..16].copy_from_slice(&(max + 1).to_le_bytes())),
        Err(Invalid::Size(max + 1))
    );
    assert_eq!(
        bad(&|b| b[16..20].copy_from_slice(&32u32.to_le_bytes())),
        Err(Invalid::BlockSize(32))
    );
    assert_eq!(
        bad(&|b| b[16..20].copy_from_slice(&16384u32.to_le_bytes())),
        Err(Invalid::BlockSize(16384))
    );
    // A CD-ROM, a tape and an unknown type are not served.
    for t in [2u32, 5, 42] {
        assert_eq!(
            bad(&|b| b[20..24].copy_from_slice(&t.to_le_bytes())),
            Err(Invalid::DeviceType(t))
        );
    }
    assert_eq!(
        bad(&|b| b[12..16].copy_from_slice(&max.to_le_bytes()))
            .unwrap()
            .size,
        max
    );
}

#[test]
fn dsk_44_cfg_077_header_from_the_file_name() {
    assert_eq!(
        Header::from_name(b"HD5_1024.rom", 4096, false),
        Header {
            id: 5,
            size: 4096,
            block_size: 1024,
            device_type: DeviceType::Fixed
        }
    );
    let h = Header::from_name(b"MO2.rom", 100, false);
    assert_eq!(
        (h.id, h.device_type, h.block_size),
        (2, DeviceType::MagnetoOptical, 512)
    );
    // A name without ID character: no ID.
    assert_eq!(Header::from_name(b"HDboot.rom", 1, false).id, -1);
    // No device prefix: a fixed disk with 512-byte blocks and no ID.
    assert_eq!(Header::from_name(b"boot.rom", 1, false), header(-1, 1));
    assert_eq!(
        format!("{}", Header::from_name(b"FD3.rom", 1474560, false)),
        "1474560 bytes, ID 3, floppy, 512-byte blocks"
    );
}

#[test]
fn dsk_45_activation() {
    let h = header(5, 512);
    let none = |_: u8| false;
    assert_eq!(
        rom_drive::activation(&h, 8, None, false, none),
        Activation::Active(5)
    );
    assert_eq!(
        rom_drive::activation(&h, 8, Some(2), false, none),
        Activation::Active(2)
    );
    assert_eq!(
        rom_drive::activation(&h, 8, None, true, none),
        Activation::Disabled
    );
    assert_eq!(
        rom_drive::activation(&h, 8, None, false, |id| id == 5),
        Activation::InUse(5)
    );
    // A stored ID outside the board: only ROMDriveSCSIID gives one.
    let wide = header(12, 512);
    assert_eq!(
        rom_drive::activation(&wide, 8, None, false, none),
        Activation::NoId
    );
    assert_eq!(
        rom_drive::activation(&wide, 16, None, false, none),
        Activation::Active(12)
    );
    assert_eq!(
        rom_drive::activation(&wide, 8, Some(1), false, none),
        Activation::Active(1)
    );
    let no_id = header(-1, 512);
    assert_eq!(
        rom_drive::activation(&no_id, 8, None, false, none),
        Activation::NoId
    );
    // An override beyond the board's IDs does not count.
    assert_eq!(
        rom_drive::activation(&no_id, 8, Some(9), false, none),
        Activation::NoId
    );
}

#[test]
fn plt_122_refuses_before_touching_the_flash() {
    let r = region();
    let max = r.max_image();
    assert_eq!(
        Programmer::new(header(1, 0), u64::from(max) + 1, &r),
        Err(Refused::TooLarge {
            size: u64::from(max) + 1,
            max
        })
    );
    assert_eq!(Programmer::new(header(1, 0), 0, &r), Err(Refused::Empty));
    let cd = Header {
        device_type: DeviceType::Optical,
        ..header(1, 0)
    };
    assert_eq!(
        Programmer::new(cd, 2048, &r),
        Err(Refused::DeviceType(DeviceType::Optical))
    );
    let bs = Header {
        block_size: 16,
        ..header(1, 0)
    };
    assert_eq!(Programmer::new(bs, 2048, &r), Err(Refused::BlockSize(16)));
    assert_eq!(
        format!("{}", Refused::TooLarge { size: 70000, max }),
        "the file has 70000 bytes, the ROM drive holds at most 61440 bytes"
    );
    // The size of the file wins over the header's.
    let p = Programmer::new(header(1, 0), u64::from(max), &r).unwrap();
    assert_eq!(p.header().size, max);
}

#[test]
fn plt_122_programs_in_sector_steps_header_last() {
    let r = region();
    let mut flash = Flash::new(&r);
    let data = image(3 * SECTOR + 100, 7);
    let steps = program(&mut flash, &r, header(4, 0), &data).unwrap();
    assert_eq!(steps.len(), 5);
    assert_eq!(
        steps[0],
        Step::Sector {
            done: 4096,
            total: data.len() as u32,
            written: true
        }
    );
    assert_eq!(
        steps[3],
        Step::Sector {
            done: data.len() as u32,
            total: data.len() as u32,
            written: true
        }
    );
    assert_eq!(steps[4], Step::Finished { written: true });
    let (h, got) = contents(&mut flash, &r).unwrap();
    assert_eq!(h, header(4, data.len() as u32));
    assert_eq!(got, data);
    // The short last sector is padded with FFh; the header page rest
    // stays erased.
    assert!(
        flash.bytes[SECTOR + data.len()..5 * SECTOR]
            .iter()
            .all(|&b| b == 0xFF)
    );
    assert!(flash.bytes[HEADER_BYTES..SECTOR].iter().all(|&b| b == 0xFF));
    // Header erase, four sectors erased, then the header programmed.
    assert_eq!(flash.erases, 5);
}

#[test]
fn plt_122_unchanged_content_writes_nothing() {
    let r = region();
    let mut flash = Flash::new(&r);
    let data = image(2 * SECTOR, 1);
    program(&mut flash, &r, header(4, 0), &data).unwrap();
    let (e, p) = (flash.erases, flash.programs);
    let steps = program(&mut flash, &r, header(4, 0), &data).unwrap();
    assert_eq!(*steps.last().unwrap(), Step::Finished { written: false });
    assert!(
        steps
            .iter()
            .all(|s| !matches!(s, Step::Sector { written: true, .. }))
    );
    assert_eq!((flash.erases, flash.programs), (e, p));
    // One sector changed: the header and that sector are written again.
    let mut changed = data.clone();
    changed[SECTOR + 10] ^= 1;
    let steps = program(&mut flash, &r, header(4, 0), &changed).unwrap();
    assert!(matches!(steps[0], Step::Sector { written: false, .. }));
    assert!(matches!(steps[1], Step::Sector { written: true, .. }));
    assert_eq!(flash.erases, e + 2);
    assert_eq!(contents(&mut flash, &r).unwrap().1, changed);
    // The same data with another ID: the header alone.
    let e = flash.erases;
    program(&mut flash, &r, header(6, 0), &changed).unwrap();
    assert_eq!(flash.erases, e + 1);
    assert_eq!(contents(&mut flash, &r).unwrap().0.id, 6);
}

#[test]
fn plt_122_power_loss_at_any_step_leaves_the_old_drive_or_an_empty_one() {
    let r = region();
    let old = image(5 * SECTOR, 3);
    let new = image(7 * SECTOR - 9, 200);
    let mut ops = 0;
    loop {
        let mut flash = Flash::new(&r);
        program(&mut flash, &r, header(2, 0), &old).unwrap();
        flash.power = Some(ops);
        let r1 = program(&mut flash, &r, header(3, 0), &new);
        flash.power = None;
        let got = contents(&mut flash, &r);
        match r1 {
            Ok(_) => {
                assert_eq!(got, Some((header(3, new.len() as u32), new.clone())));
                break;
            }
            Err(Failed::Flash(PowerLost)) => match got {
                None => {}
                Some((h, d)) => {
                    assert_eq!(
                        (h, d),
                        (header(2, old.len() as u32), old.clone()),
                        "ops {ops}"
                    );
                }
            },
            Err(e) => panic!("{e:?}"),
        }
        // A later programming completes from whatever is left.
        program(&mut flash, &r, header(3, 0), &new).unwrap();
        assert_eq!(contents(&mut flash, &r).unwrap().1, new);
        ops += 1;
    }
    assert!(ops > 10);
}

#[test]
fn plt_122_verify_failure_ends_with_an_empty_drive() {
    let r = region();
    let mut flash = Flash::new(&r);
    program(&mut flash, &r, header(2, 0), &image(SECTOR, 1)).unwrap();
    flash.stuck = Some((SECTOR + 2 * SECTOR + 17) as u32);
    let e = program(&mut flash, &r, header(2, 0), &image(4 * SECTOR, 9)).unwrap_err();
    assert_eq!(e, Failed::Verify(3 * SECTOR as u32));
    assert_eq!(rom_drive::read_header(&mut flash, &r), Err(Invalid::Empty));
}

#[test]
fn cfg_071_clear_rom_erases_the_header() {
    let r = region();
    let mut flash = Flash::new(&r);
    program(&mut flash, &r, header(2, 0), &image(SECTOR, 1)).unwrap();
    assert!(rom_drive::read_header(&mut flash, &r).is_ok());
    rom_drive::clear(&mut flash).unwrap();
    assert_eq!(rom_drive::read_header(&mut flash, &r), Err(Invalid::Empty));
}
