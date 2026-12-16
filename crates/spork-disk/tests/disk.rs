//! The disk personality driven through the target engine by a scripted
//! initiator. Test names carry the requirement IDs they cover
//! (docs/requirements/block-and-optical.md, target-core.md).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use scsi_core::message;
use scsi_target::mock::{Initiator, check_mode_page_lengths, mode_round_trip, select, select_from};
use scsi_target::{BusDelays, CoreQuirks, LogicalUnit, Phase, Target, TargetConfig};
use spork_config::DeviceType;
use spork_config::identity::Identity;
use spork_config::settings::Quirks;
use spork_disk::{Buffer, Delay, Disk, DiskConfig, Events, ImageStore, StoreError, mac};

/// An image in memory with injectable failures.
#[derive(Clone)]
struct Mem {
    data: Vec<u8>,
    read_only: bool,
    /// Accesses touching this byte offset fail.
    fail_at: Option<(u64, StoreError)>,
    /// Writes store every byte inverted, so read-back comparison fails.
    corrupt_writes: bool,
    /// Offset and length of every read.
    reads: Rc<RefCell<Vec<(u64, usize)>>>,
    /// Reads deliver a block at a time, publish their progress here and
    /// let the sender run in between (DSK-99b), as the SD card does.
    progress: Option<&'static AtomicUsize>,
}

impl Mem {
    fn new(len: usize) -> Self {
        Mem {
            data: (0..len).map(pattern).collect(),
            read_only: false,
            fail_at: None,
            corrupt_writes: false,
            reads: Rc::default(),
            progress: None,
        }
    }

    /// A store that delivers its reads block by block (DSK-99b).
    fn streaming(len: usize) -> Self {
        Mem {
            progress: Some(Box::leak(Box::new(AtomicUsize::new(0)))),
            ..Mem::new(len)
        }
    }

    fn check(&self, offset: u64, len: usize) -> Result<(), StoreError> {
        match self.fail_at {
            Some((at, e)) if (offset..offset + len as u64).contains(&at) => Err(e),
            _ => Ok(()),
        }
    }
}

/// Image content: a byte pattern that differs between neighboring blocks
/// of any size.
fn pattern(i: usize) -> u8 {
    (i % 251) as u8
}

impl ImageStore for Mem {
    fn size(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_only(&self) -> bool {
        self.read_only
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        self.reads.borrow_mut().push((offset, buf.len()));
        if let Some(p) = self.progress {
            for (i, block) in buf.chunks_mut(512).enumerate() {
                let at = offset + (i * 512) as u64;
                self.check(at, block.len())?;
                let o = at as usize;
                block.copy_from_slice(&self.data[o..o + block.len()]);
                p.store(block.as_ptr() as usize + block.len(), Ordering::Release);
                embassy_futures::yield_now().await;
            }
            return Ok(());
        }
        self.check(offset, buf.len())?;
        let o = offset as usize;
        buf.copy_from_slice(&self.data[o..o + buf.len()]);
        Ok(())
    }

    fn read_progress(&self) -> Option<&'static AtomicUsize> {
        self.progress
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        self.check(offset, data.len())?;
        let o = offset as usize;
        for (d, &s) in self.data[o..o + data.len()].iter_mut().zip(data) {
            *d = if self.corrupt_writes { !s } else { s };
        }
        Ok(())
    }
}

/// Records every delay.
#[derive(Clone, Default)]
struct Delays(Rc<RefCell<Vec<u32>>>);

impl Delay for Delays {
    async fn delay_us(&mut self, us: u32) {
        self.0.borrow_mut().push(us);
    }
}

type TestDisk = Disk<Mem, Delays>;

fn config(device_type: DeviceType) -> DiskConfig {
    DiskConfig {
        device_type,
        block_size: 512,
        type_modifier: 0,
        identity: Identity {
            vendor: *b"QUANTUM ",
            product: *b"scsi-spork Pico ",
            version: *b"2026",
            serial: None,
        },
        firmware_id: b"spork Pico2W 261204",
        scsi2: true,
        quirks: Quirks::Apple,
        omti_commands: false,
        eject_overrides_lock: false,
        stopped_unit_serves_media: false,
        original_mode_pages: false,
        geometry: None,
        reinsert_after_eject: true,
        reinsert_on_inquiry: true,
        start_ejected: false,
        prefetch_bytes: 8192,
        sasi: None,
        overlay: false,
        kiosk: false,
    }
}

const BLOCKS: usize = 64;

fn target_with<const N: usize>(
    config: DiskConfig,
    image: Mem,
    unit_attention: bool,
) -> Target<Disk<Mem, Delays, [u8; N]>> {
    Target::new(
        TargetConfig {
            id: 1,
            sync: None,
            scsi2: config.scsi2,
            report_unit_attention: unit_attention,
            delays: BusDelays::default(),
        },
        Disk::new(config, Some(image), Delays::default()),
    )
}

fn disk(device_type: DeviceType) -> Target<TestDisk> {
    target_with(config(device_type), Mem::new(BLOCKS * 512), false)
}

fn fixed() -> Target<TestDisk> {
    disk(DeviceType::Fixed)
}

fn image<const N: usize>(t: &Target<Disk<Mem, Delays, [u8; N]>>) -> &[u8] {
    &t.unit().image().unwrap().data
}

/// A SCSI-2 host: selection with ATN and IDENTIFY.
fn scsi2() -> Initiator {
    Initiator::default().send(Phase::MessageOut, &[message::identify(0, false)])
}

fn cmd(cdb: &[u8]) -> Initiator {
    scsi2().command(cdb)
}

fn sense_of<L: LogicalUnit>(t: &mut Target<L>) -> (u8, u8, u8, Option<u32>) {
    let ini = select(t, cmd(&[0x03, 0, 0, 0, 18, 0]));
    let s = ini.data_in();
    let info = (s[0] & 0x80 != 0).then(|| u32::from_be_bytes([s[3], s[4], s[5], s[6]]));
    (s[2] & 0x0F, s[12], s[13], info)
}

fn read10(lba: u32, blocks: u16) -> [u8; 10] {
    let l = lba.to_be_bytes();
    let n = blocks.to_be_bytes();
    [0x28, 0, l[0], l[1], l[2], l[3], 0, n[0], n[1], 0]
}

fn write10(lba: u32, blocks: u16) -> [u8; 10] {
    let mut c = read10(lba, blocks);
    c[0] = 0x2A;
    c
}

fn cdb16(op: u8, lba: u64, blocks: u32) -> [u8; 16] {
    let mut c = [0u8; 16];
    c[0] = op;
    c[2..10].copy_from_slice(&lba.to_be_bytes());
    c[10..14].copy_from_slice(&blocks.to_be_bytes());
    c
}

fn cdb12(op: u8, lba: u32, blocks: u32) -> [u8; 12] {
    let mut c = [0u8; 12];
    c[0] = op;
    c[2..6].copy_from_slice(&lba.to_be_bytes());
    c[6..10].copy_from_slice(&blocks.to_be_bytes());
    c
}

fn expected(offset: usize, len: usize) -> Vec<u8> {
    (offset..offset + len).map(pattern).collect()
}

const TUR: [u8; 6] = [0; 6];
const GOOD: [u8; 1] = [0x00];
const CHECK: [u8; 1] = [0x02];

// INQUIRY (DSK-2, DSK-10, DSK-11, TGT-97).

#[test]
fn dsk_2_dsk_10_tgt_97_inquiry_of_a_fixed_disk() {
    let ini = select(&mut fixed(), cmd(&[0x12, 0, 0, 0, 255, 0]));
    let d = ini.data_in();
    let tail = b"spork Pico2W 261204\0";
    assert_eq!(d.len(), 36 + tail.len());
    assert_eq!(&d[..4], &[0x00, 0x00, 0x02, 0x02]);
    assert_eq!(usize::from(d[4]), d.len() - 5);
    // Linked; no Sync, the test target is asynchronous only (TGT-97).
    assert_eq!(d[7], 0x08);
    assert_eq!(&d[8..36], b"QUANTUM scsi-spork Pico 2026");
    assert_eq!(&d[36..], tail);
}

#[test]
fn tgt_97_inquiry_versions_follow_host_mode_and_scsi2_setting() {
    let ini = select(
        &mut fixed(),
        Initiator::default().command(&[0x12, 0, 0, 0, 36, 0]),
    );
    // SCSI-1 mode: version 1, CCS format (TGT-97).
    assert_eq!(&ini.data_in()[2..4], &[0x01, 0x01]);
    let mut c = config(DeviceType::Fixed);
    c.scsi2 = false;
    let mut t = target_with::<8192>(c, Mem::new(512), false);
    let ini = select(&mut t, cmd(&[0x12, 0, 0, 0, 36, 0]));
    assert_eq!(&ini.data_in()[2..4], &[0x01, 0x01]);
}

#[test]
fn dsk_2_removable_bit_type_modifier_and_mo_type() {
    for (ty, byte0, byte1) in [
        (DeviceType::Removable, 0x00, 0x80),
        (DeviceType::Floppy, 0x00, 0x80),
        (DeviceType::Zip100, 0x00, 0x80),
        (DeviceType::MagnetoOptical, 0x07, 0x80),
    ] {
        let ini = select(&mut disk(ty), cmd(&[0x12, 0, 0, 0, 36, 0]));
        assert_eq!(&ini.data_in()[..2], &[byte0, byte1], "{ty:?}");
    }
    let mut c = config(DeviceType::Fixed);
    c.type_modifier = 0x05;
    let mut t = target_with::<8192>(c, Mem::new(512), false);
    let ini = select(&mut t, cmd(&[0x12, 0, 0, 0, 36, 0]));
    assert_eq!(ini.data_in()[1], 0x05);
}

#[test]
fn dsk_11_zip_inquiry() {
    let ini = select(&mut disk(DeviceType::Zip100), cmd(&[0x12, 0, 0, 0, 255, 0]));
    let d = ini.data_in();
    assert_eq!(d.len(), 122);
    assert_eq!((d[4], d[7]), (0x75, 0x00));
    assert_eq!(&d[36..44], b"08/20/96");
    assert!(d[44..96].iter().all(|&b| b == 0));
    assert_eq!(&d[96..], b"(c) Copyright IOMEGA 1995 ");
}

// Reads and writes (DSK-53 to DSK-63).

#[test]
fn dsk_53_read_6_10_12_16() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&[0x08, 0, 0, 3, 2, 0]));
    assert_eq!(ini.data_in(), expected(3 * 512, 1024));
    let ini = select(&mut t, cmd(&read10(10, 3)));
    assert_eq!(ini.data_in(), expected(10 * 512, 3 * 512));
    let ini = select(&mut t, cmd(&cdb12(0xA8, 20, 1)));
    assert_eq!(ini.data_in(), expected(20 * 512, 512));
    let ini = select(&mut t, cmd(&cdb16(0x88, 63, 1)));
    assert_eq!(ini.data_in(), expected(63 * 512, 512));
    assert_eq!(ini.status(), GOOD);
}

#[test]
fn dsk_53_read6_length_zero_means_256_blocks() {
    let mut t = target_with::<8192>(config(DeviceType::Fixed), Mem::new(300 * 512), false);
    let ini = select(&mut t, cmd(&[0x08, 0, 0, 0, 0, 0]));
    assert_eq!(ini.data_in().len(), 256 * 512);
}

#[test]
fn dsk_56_read_beyond_capacity_fails_before_data() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&read10(63, 2)));
    assert_eq!(ini.status(), CHECK);
    assert!(ini.data_in().is_empty());
    // The information field holds the first invalid address.
    assert_eq!(sense_of(&mut t), (0x05, 0x21, 0x00, Some(64)));
    select(&mut t, cmd(&read10(100, 1)));
    assert_eq!(sense_of(&mut t), (0x05, 0x21, 0x00, Some(100)));
    select(&mut t, cmd(&[0x2B, 0, 0, 0, 0, 70, 0, 0, 0, 0]));
    assert_eq!(sense_of(&mut t), (0x05, 0x21, 0x00, Some(70)));
}

#[test]
fn dsk_53a_relative_addressing_is_rejected() {
    let mut t = fixed();
    let mut c = read10(0, 1);
    c[1] = 0x01;
    let ini = select(&mut t, cmd(&c));
    assert_eq!(ini.status(), CHECK);
    assert!(ini.data_in().is_empty());
    assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00, None));
    let mut c = write10(0, 1);
    c[1] = 0x01;
    let ini = select(&mut t, cmd(&c).data(&[0; 512]));
    assert_eq!(ini.status(), CHECK);
    assert!(ini.to_target.len() == 512);
    assert_eq!(image(&t), &expected(0, BLOCKS * 512)[..]);
    for c in [
        vec![0x25, 0x01, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![0x35, 0x01, 0, 0, 0, 0, 0, 0, 0, 0],
        cdb12(0xA8, 0, 1).to_vec(),
    ] {
        let mut c = c;
        c[1] |= 0x01;
        assert_eq!(select(&mut t, cmd(&c)).status(), CHECK);
        assert_eq!(sense_of(&mut t).1, 0x24);
    }
    // READ(6) has no RelAdr: byte 1 holds LBA bits.
    assert_eq!(select(&mut t, cmd(&[0x08, 0, 0, 0, 1, 0])).status(), GOOD);
}

#[test]
fn dsk_55_range_check_without_wrap_around() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&cdb16(0x88, u64::MAX - 1, 4)));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t).1, 0x21);
    // A 64-bit LBA whose low 32 bits are in range.
    let ini = select(&mut t, cmd(&cdb16(0x88, 1 << 32, 1)));
    assert_eq!(ini.status(), CHECK);
    assert!(ini.data_in().is_empty());
}

#[test]
fn dsk_57_zero_length_transfers_are_good() {
    let mut t = fixed();
    for c in [
        read10(0, 0).to_vec(),
        write10(0, 0).to_vec(),
        cdb16(0x88, 0, 0).to_vec(),
    ] {
        let ini = select(&mut t, cmd(&c));
        assert_eq!(ini.status(), GOOD);
        assert!(ini.data_in().is_empty());
    }
}

#[test]
fn dsk_54_write_6_10_12_16() {
    let mut t = fixed();
    let block = |b: u8| vec![b; 512];
    select(&mut t, cmd(&[0x0A, 0, 0, 1, 1, 0]).data(&block(0xA1)));
    select(&mut t, cmd(&write10(2, 1)).data(&block(0xA2)));
    select(&mut t, cmd(&cdb12(0xAA, 3, 1)).data(&block(0xA3)));
    let ini = select(&mut t, cmd(&cdb16(0x8A, 4, 1)).data(&block(0xA4)));
    assert_eq!(ini.status(), GOOD);
    for (lba, b) in [(1, 0xA1), (2, 0xA2), (3, 0xA3), (4, 0xA4)] {
        assert!(
            image(&t)[lba * 512..(lba + 1) * 512]
                .iter()
                .all(|&x| x == b)
        );
    }
    assert_eq!(&image(&t)[5 * 512..6 * 512], &expected(5 * 512, 512)[..]);
    let ini = select(&mut t, cmd(&read10(2, 1)));
    assert_eq!(ini.data_in(), block(0xA2));
}

#[test]
fn dsk_59_tgt_81_write_parity_error_leaves_image_unchanged() {
    let mut t = fixed();
    let before = image(&t).to_vec();
    let mut ini = cmd(&write10(5, 2)).data(&[0x55; 1024]);
    ini.data_out_parity_error_at = Some(700);
    let ini = select(&mut t, ini);
    assert_eq!(ini.status(), CHECK);
    assert_eq!(image(&t), &before[..]);
    assert_eq!(sense_of(&mut t), (0x0B, 0x47, 0x00, Some(5)));
}

#[test]
fn dsk_59_parity_error_spares_the_pieces_before_it() {
    // A 1 KiB buffer receives two blocks per data phase call; the parity
    // error in the second piece leaves it unwritten.
    let mut t = target_with::<1024>(config(DeviceType::Fixed), Mem::new(BLOCKS * 512), false);
    let mut ini = cmd(&write10(0, 4)).data(&[0x66; 2048]);
    ini.data_out_parity_error_at = Some(1500);
    scsi_target::mock::take_parity_errors();
    select(&mut t, ini);
    // TGT-147a: the position counts from the start of the transfer.
    let e = scsi_target::mock::take_parity_errors();
    assert_eq!(e.len(), 1);
    assert_eq!(
        (e[0].command, e[0].offset, e[0].length),
        (Some((0x2A, Some(0))), 1500, 2048)
    );
    assert!(image(&t)[..1024].iter().all(|&b| b == 0x66));
    assert_eq!(&image(&t)[1024..2048], &expected(1024, 1024)[..]);
    assert_eq!(sense_of(&mut t), (0x0B, 0x47, 0x00, Some(2)));
}

#[test]
fn dsk_58_tgt_81_image_failures() {
    let cases = [
        (StoreError::Read, read10(4, 4), 0x11, 0x00),
        (StoreError::Seek, read10(4, 4), 0x02, 0x00),
        (StoreError::Write, write10(4, 4), 0x0C, 0x02),
    ];
    for (err, c, a, q) in cases {
        let mut m = Mem::new(BLOCKS * 512);
        m.fail_at = Some((6 * 512 + 10, err));
        // One block per piece, so the failing block is reported exactly.
        let mut t = target_with::<512>(config(DeviceType::Fixed), m, false);
        let ini = select(&mut t, cmd(&c).data(&[0; 2048]));
        assert_eq!(ini.status(), CHECK);
        assert_eq!(sense_of(&mut t), (0x03, a, q, Some(6)), "{err:?}");
    }
}

#[test]
fn dsk_58_bus_error_during_a_failing_image_write_ends_the_connection() {
    let mut m = Mem::new(BLOCKS * 512);
    m.fail_at = Some((4 * 512, StoreError::Write));
    // One block per piece: block 4 is written while block 5 is received,
    // and the initiator stops after block 4.
    let mut t = target_with::<1024>(config(DeviceType::Fixed), m, false);
    let ini = select(&mut t, cmd(&write10(4, 4)).data(&[0; 512]));
    assert_eq!(ini.status(), [0u8; 0]);
}

#[test]
fn dsk_60_data_phases_break_at_block_boundaries() {
    let mut c = config(DeviceType::Fixed);
    c.block_size = 384;
    let mut t = target_with::<1024>(c, Mem::new(BLOCKS * 512), false);
    let ini = select(&mut t, cmd(&read10(0, 5)));
    // Reads fill half the buffer at a time (512 bytes here): one block.
    let pieces: Vec<usize> = ini.sent(Phase::DataIn).iter().map(Vec::len).collect();
    assert_eq!(pieces, vec![384; 5]);
}

#[test]
fn dsk_62_dsk_43_odd_and_small_block_sizes() {
    for size in [64u32, 96, 256, 520, 2352] {
        let mut c = config(DeviceType::Fixed);
        c.block_size = size;
        let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
        let bs = size as usize;
        let ini = select(&mut t, cmd(&read10(3, 2)));
        assert_eq!(ini.data_in(), expected(3 * bs, 2 * bs), "{size}");
        let ini = select(&mut t, cmd(&write10(1, 1)).data(&vec![0xEE; bs]));
        assert_eq!(ini.status(), GOOD);
        assert!(image(&t)[bs..2 * bs].iter().all(|&b| b == 0xEE));
        assert_eq!(image(&t)[2 * bs], pattern(2 * bs));
        assert_eq!(image(&t)[bs - 1], pattern(bs - 1));
    }
}

#[test]
fn dsk_63_write_protected_image() {
    let mut m = Mem::new(BLOCKS * 512);
    m.read_only = true;
    let mut t = target_with::<8192>(config(DeviceType::Fixed), m, false);
    for c in [write10(0, 1).to_vec(), cdb12(0xAE, 0, 1).to_vec()] {
        let ini = select(&mut t, cmd(&c).data(&[0; 512]));
        assert_eq!(ini.status(), CHECK);
        assert_eq!(sense_of(&mut t), (0x07, 0x27, 0x00, None));
    }
    assert_eq!(image(&t), &expected(0, BLOCKS * 512)[..]);
    // Reads still work, MODE SENSE reports WP.
    let ini = select(&mut t, cmd(&read10(0, 1)));
    assert_eq!(ini.status(), GOOD);
    let ini = select(&mut t, cmd(&[0x1A, 0x08, 0x01, 0, 255, 0]));
    assert_eq!(ini.data_in()[2], 0x80);
}

// Verify (DSK-64 to DSK-66).

#[test]
fn dsk_64_verify_without_byte_check_reads_the_range() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&[0x2F, 0, 0, 0, 0, 2, 0, 0, 8, 0]));
    assert_eq!(ini.status(), GOOD);
    assert!(ini.data_in().is_empty());
    let mut m = Mem::new(BLOCKS * 512);
    m.fail_at = Some((5 * 512, StoreError::Read));
    let mut t = target_with::<512>(config(DeviceType::Fixed), m, false);
    let ini = select(&mut t, cmd(&[0x2F, 0, 0, 0, 0, 2, 0, 0, 8, 0]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x03, 0x11, 0x00, Some(5)));
}

#[test]
fn dsk_64_verify_byte_check_compares_host_data() {
    let mut t = fixed();
    let host = expected(2 * 512, 3 * 512);
    let ini = select(
        &mut t,
        cmd(&[0x2F, 0x02, 0, 0, 0, 2, 0, 0, 3, 0]).data(&host),
    );
    assert_eq!(ini.status(), GOOD);
    let mut host = host;
    host[512 + 100] ^= 0xFF;
    let ini = select(
        &mut t,
        cmd(&[0x2F, 0x02, 0, 0, 0, 2, 0, 0, 3, 0]).data(&host),
    );
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x0E, 0x1D, 0x00, Some(3)));
    // VERIFY(12) and VERIFY(16) take the same path.
    let mut c = cdb12(0xAF, 0, 1);
    c[1] = 0x02;
    let ini = select(&mut t, cmd(&c).data(&expected(0, 512)));
    assert_eq!(ini.status(), GOOD);
    let mut c = cdb16(0x8F, 1, 1);
    c[1] = 0x02;
    let ini = select(&mut t, cmd(&c).data(&expected(0, 512)));
    assert_eq!(ini.status(), CHECK);
}

#[test]
fn dsk_65_write_and_verify() {
    let mut t = fixed();
    let ini = select(
        &mut t,
        cmd(&[0x2E, 0, 0, 0, 0, 7, 0, 0, 1, 0]).data(&[0x77; 512]),
    );
    assert_eq!(ini.status(), GOOD);
    assert!(image(&t)[7 * 512..8 * 512].iter().all(|&b| b == 0x77));
    let mut m = Mem::new(BLOCKS * 512);
    m.corrupt_writes = true;
    let mut t = target_with::<8192>(config(DeviceType::Fixed), m, false);
    let ini = select(&mut t, cmd(&cdb16(0x8E, 9, 2)).data(&[0x77; 1024]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x0E, 0x1D, 0x00, Some(9)));
}

#[test]
fn dsk_66_verify_length_zero_and_range() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&[0x2F, 0x02, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.status(), GOOD);
    let ini = select(&mut t, cmd(&[0x2F, 0, 0, 0, 0, 63, 0, 0, 2, 0]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t).1, 0x21);
}

// Capacity (DSK-67 to DSK-70).

#[test]
fn dsk_67_read_capacity_10() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.data_in(), [0, 0, 0, 63, 0, 0, 2, 0]);
    let ini = select(&mut t, cmd(&[0x25, 0, 0, 0, 0, 1, 0, 0, 0, 0]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00, None));
    let ini = select(&mut t, cmd(&[0x25, 0, 0, 0, 0, 1, 0, 0, 1, 0]));
    assert_eq!(ini.data_in(), [0, 0, 0, 63, 0, 0, 2, 0]);
    // An image smaller than one block has capacity 0.
    let mut t = target_with::<8192>(config(DeviceType::Fixed), Mem::new(100), false);
    let ini = select(&mut t, cmd(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x02, 0x3A, 0x00, None));
}

#[test]
fn dsk_68_read_capacity_16() {
    let mut t = fixed();
    let mut c = [0u8; 16];
    c[0] = 0x9E;
    c[1] = 0x10;
    c[13] = 32;
    let ini = select(&mut t, cmd(&c));
    let d = ini.data_in();
    assert_eq!(d.len(), 32);
    assert_eq!(&d[..12], &[0, 0, 0, 0, 0, 0, 0, 63, 0, 0, 2, 0]);
    assert!(d[12..].iter().all(|&b| b == 0));
    c[13] = 10;
    assert_eq!(select(&mut t, cmd(&c)).data_in().len(), 10);
    c[1] = 0x11;
    let ini = select(&mut t, cmd(&c));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00, None));
}

#[test]
fn dsk_69_ewsd_pmi_last_lba() {
    let mut c = config(DeviceType::MagnetoOptical);
    c.quirks = Quirks::Ewsd;
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    let ini = select(&mut t, cmd(&[0x25, 0, 0, 0, 0, 0, 0, 0, 1, 0]));
    assert_eq!(&ini.data_in()[..4], &[0, 0, 0x10, 0x53]);
    let ini = select(&mut t, cmd(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert_eq!(&ini.data_in()[..4], &[0, 0, 0, 63]);
}

#[test]
fn dsk_70_tgt_142_capacity_follows_mode_select_block_size() {
    let mut t = fixed();
    let list = [0u8, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00];
    let ini = select(&mut t, cmd(&[0x15, 0x10, 0, 0, 12, 0]).data(&list));
    assert_eq!(ini.status(), GOOD);
    let ini = select(&mut t, cmd(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.data_in(), [0, 0, 0, 31, 0, 0, 4, 0]);
    let ini = select(&mut t, cmd(&read10(1, 1)));
    assert_eq!(ini.data_in(), expected(1024, 1024));
    // TGT-144: the block size survives a bus reset.
    t.bus_reset();
    assert_eq!(t.unit().block_size(), 1024);
}

// Other direct-access commands (DSK-71 to DSK-78).

#[test]
fn dsk_71_format_unit() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&[0x04, 0, 0, 0, 0, 0]));
    assert_eq!(ini.status(), GOOD);
    // FmtData with an initialization pattern: header, pattern header,
    // 8 bytes of defect list and 4 bytes of pattern.
    let mut list = vec![0x00, 0x08, 0x00, 0x08, 0x00, 0x00, 0x00, 0x04];
    list.extend([0xAB; 12]);
    let ini = select(&mut t, cmd(&[0x04, 0x10, 0, 0, 0, 0]).data(&list));
    assert_eq!(ini.status(), GOOD);
    assert!(ini.to_target.is_empty());
    assert_eq!(image(&t), &expected(0, BLOCKS * 512)[..]);
    // Without IP only the defect list follows the header.
    let ini = select(
        &mut t,
        cmd(&[0x04, 0x10, 0, 0, 0, 0]).data(&[0, 0, 0, 2, 9, 9]),
    );
    assert_eq!(ini.status(), GOOD);
    assert!(ini.to_target.is_empty());
    // A write-protected image refuses FORMAT UNIT before the data phase.
    let mut m = Mem::new(BLOCKS * 512);
    m.read_only = true;
    let mut t = target_with::<8192>(config(DeviceType::Fixed), m, false);
    let ini = select(&mut t, cmd(&[0x04, 0x10, 0, 0, 0, 0]).data(&[0, 0, 0, 0]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(ini.to_target.len(), 4);
    assert_eq!(sense_of(&mut t), (0x07, 0x27, 0x00, None));
}

#[test]
fn dsk_72_seek() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&[0x0B, 0, 0, 63, 0, 0]));
    assert_eq!(ini.status(), GOOD);
    let ini = select(&mut t, cmd(&[0x2B, 0, 0, 0, 0, 64, 0, 0, 0, 0]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x05, 0x21, 0x00, Some(64)));
}

#[test]
fn dsk_61_dsk_72_seek_and_floppy_delays() {
    let delays = Delays::default();
    let mut t = Target::new(
        TargetConfig {
            id: 1,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        TestDisk::new(
            config(DeviceType::Fixed),
            Some(Mem::new(BLOCKS * 512)),
            delays.clone(),
        ),
    );
    select(&mut t, cmd(&[0x0B, 0, 0, 1, 0, 0]));
    select(&mut t, Initiator::default().command(&[0x0B, 0, 0, 1, 0, 0]));
    select(&mut t, cmd(&read10(0, 1)));
    assert_eq!(*delays.0.borrow(), vec![10, 10_000]);

    let delays = Delays::default();
    let mut t = Target::new(
        TargetConfig {
            id: 1,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        TestDisk::new(
            config(DeviceType::Floppy),
            Some(Mem::new(2880 * 512)),
            delays.clone(),
        ),
    );
    select(&mut t, cmd(&read10(0, 1)));
    select(&mut t, cmd(&write10(0, 1)).data(&[0; 512]));
    select(&mut t, cmd(&[0x2F, 0, 0, 0, 0, 0, 0, 0, 1, 0]));
    select(&mut t, cmd(&[0x0B, 0, 0, 1, 0, 0]));
    assert_eq!(*delays.0.borrow(), vec![10_000; 4]);
}

#[test]
fn dsk_73_commands_without_effect() {
    let mut t = fixed();
    for c in [
        vec![0x01, 0, 0, 0, 0, 0],
        vec![0x34, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        vec![0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![0x36, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    ] {
        let ini = select(&mut t, cmd(&c));
        assert_eq!(ini.status(), GOOD, "{:02X}", c[0]);
    }
    assert_eq!(image(&t), &expected(0, BLOCKS * 512)[..]);
}

const PREVENT: [u8; 6] = [0x1E, 0, 0, 0, 1, 0];
const ALLOW: [u8; 6] = [0x1E, 0, 0, 0, 0, 0];
const EJECT: [u8; 6] = [0x1B, 0, 0, 0, 0x02, 0];
const LOAD: [u8; 6] = [0x1B, 0, 0, 0, 0x03, 0];

#[test]
fn dsk_73a_prevent_allow_per_initiator() {
    let mut t = disk(DeviceType::Removable);
    select_from(&mut t, 7, cmd(&PREVENT));
    select_from(&mut t, 6, cmd(&PREVENT));
    let ini = select(&mut t, cmd(&EJECT));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x05, 0x53, 0x02, None));
    // Initiator 6 still prevents removal.
    select_from(&mut t, 7, cmd(&ALLOW));
    let ini = select(&mut t, cmd(&EJECT));
    assert_eq!(ini.status(), CHECK);
    select_from(&mut t, 6, cmd(&ALLOW));
    let ini = select(&mut t, cmd(&EJECT));
    assert_eq!(ini.status(), GOOD);
    assert!(t.unit().is_ejected());
}

#[test]
fn dsk_73a_lock_cleared_by_resets_and_overridden_by_button() {
    let mut t = disk(DeviceType::Removable);
    select(&mut t, cmd(&PREVENT));
    t.bus_reset();
    assert!(!t.unit().is_locked());
    select(&mut t, cmd(&PREVENT));
    select(
        &mut t,
        Initiator::default().send(Phase::MessageOut, &[message::code::BUS_DEVICE_RESET]),
    );
    assert!(!t.unit().is_locked());
    select(&mut t, cmd(&PREVENT));
    t.unit_mut().eject_button(true);
    assert!(t.unit().is_ejected());
    assert!(!t.unit().is_locked());
    // A fixed disk accepts PREVENT without effect.
    let mut t = fixed();
    let ini = select(&mut t, cmd(&PREVENT));
    assert_eq!(ini.status(), GOOD);
    assert!(!t.unit().is_locked());
}

#[test]
fn dsk_74_read_defect_data() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&[0x37, 0, 0x1D, 0, 0, 0, 0, 0, 4, 0]));
    assert_eq!(ini.data_in(), [0x00, 0x1D, 0x00, 0x00]);
    let ini = select(&mut t, cmd(&[0x37, 0, 0x1D, 0, 0, 0, 0, 0, 2, 0]));
    assert_eq!(ini.data_in(), [0x00, 0x1D]);
}

#[test]
fn dsk_75_dsk_79_test_unit_ready_after_stop_and_start() {
    let mut t = fixed();
    assert_eq!(select(&mut t, cmd(&TUR)).status(), GOOD);
    select(&mut t, cmd(&[0x1B, 0, 0, 0, 0, 0]));
    assert_eq!(select(&mut t, cmd(&TUR)).status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x02, 0x04, 0x02, None));
    // Media access is refused while stopped.
    assert_eq!(select(&mut t, cmd(&read10(0, 1))).status(), CHECK);
    // LoEj on a fixed disk acts as plain start.
    select(&mut t, cmd(&LOAD));
    assert_eq!(select(&mut t, cmd(&TUR)).status(), GOOD);
    select(&mut t, cmd(&EJECT));
    assert!(!t.unit().is_ejected());
    assert!(!t.unit().is_started());
}

#[test]
fn dsk_75_no_image_is_not_ready() {
    let mut t = fixed();
    t.unit_mut().replace_image(None);
    assert_eq!(select(&mut t, cmd(&TUR)).status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x02, 0x04, 0x02, None));
    // A removable type without an image has no medium.
    let mut t = disk(DeviceType::Removable);
    t.unit_mut().replace_image(None);
    assert_eq!(select(&mut t, cmd(&TUR)).status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x02, 0x3A, 0x00, None));
    assert_eq!(select(&mut t, cmd(&read10(0, 1))).status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x02, 0x3A, 0x00, None));
}

#[test]
fn qrk_502_dsk_79_stopped_unit_and_media_access() {
    for quirk in [false, true] {
        let mut c = config(DeviceType::Removable);
        c.stopped_unit_serves_media = quirk;
        let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
        select(&mut t, cmd(&[0x1B, 0, 0, 0, 0, 0]));
        let ini = select(&mut t, cmd(&read10(0, 1)));
        if quirk {
            assert_eq!(ini.data_in(), expected(0, 512));
        } else {
            assert_eq!(ini.status(), CHECK);
            assert!(ini.data_in().is_empty());
            assert_eq!(sense_of(&mut t), (0x02, 0x04, 0x02, None));
        }
        // TEST UNIT READY reports the stopped unit either way.
        assert_eq!(select(&mut t, cmd(&TUR)).status(), CHECK);
        assert_eq!(sense_of(&mut t), (0x02, 0x04, 0x02, None));
        // Loading a medium starts the unit (DSK-81).
        select(&mut t, cmd(&EJECT));
        t.unit_mut().load();
        assert!(t.unit().is_started());
    }
}

#[test]
fn dsk_76_unsupported_opcodes() {
    let mut t = fixed();
    for c in [
        vec![0x3E, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        vec![0x3F, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        vec![0x07, 0, 0, 0, 0, 0],
        vec![0x2C, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![0xD0, 0, 0, 0, 0, 0],
        vec![0xDA, 0, 0, 0, 0, 0],
    ] {
        let ini = select(&mut t, cmd(&c));
        assert_eq!(ini.status(), CHECK);
        assert_eq!(sense_of(&mut t), (0x05, 0x20, 0x00, None), "{:02X}", c[0]);
    }
    select(&mut t, cmd(&[0x1B, 0, 0, 0, 0, 0]));
    select(&mut t, cmd(&[0x3E, 0, 0, 0, 0, 0, 0, 0, 1, 0]));
    assert_eq!(sense_of(&mut t), (0x02, 0x04, 0x02, None));
}

#[test]
fn dsk_77_mo_erase() {
    let mut t = disk(DeviceType::MagnetoOptical);
    let ini = select(&mut t, cmd(&[0x2C, 0, 0, 0, 0, 0, 0, 0, 1, 0]));
    assert_eq!(ini.status(), GOOD);
    let ini = select(&mut t, cmd(&cdb12(0xAC, 0, 1)));
    assert_eq!(ini.status(), GOOD);
    assert_eq!(image(&t), &expected(0, BLOCKS * 512)[..]);
    let ini = select(&mut t, cmd(&[0x2C, 0, 0, 0, 0, 63, 0, 0, 2, 0]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x05, 0x21, 0x00, Some(64)));
    // A read-only MO image refuses ERASE.
    let mut m = Mem::new(BLOCKS * 512);
    m.read_only = true;
    let mut t = target_with::<8192>(config(DeviceType::MagnetoOptical), m, false);
    let ini = select(&mut t, cmd(&cdb12(0xAC, 0, 1)));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x07, 0x27, 0x00, None));
}

// Removable media (DSK-79 to DSK-86).

#[test]
fn dsk_79_dsk_80_eject_and_load() {
    let mut c = config(DeviceType::Removable);
    c.reinsert_after_eject = false;
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    assert_eq!(select(&mut t, cmd(&EJECT)).status(), GOOD);
    assert!(t.unit().is_ejected());
    assert_eq!(
        t.unit_mut().take_events(),
        Events {
            ejected: true,
            ..Events::default()
        }
    );
    // Ejecting again is GOOD without a new event.
    assert_eq!(select(&mut t, cmd(&EJECT)).status(), GOOD);
    assert_eq!(t.unit_mut().take_events(), Events::default());
    assert_eq!(select(&mut t, cmd(&TUR)).status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x02, 0x3A, 0x00, None));
    // Without reinsert the medium stays out.
    assert_eq!(select(&mut t, cmd(&TUR)).status(), CHECK);
    // The firmware mounts the next image while ejected.
    let mut next = Mem::new(8 * 512);
    next.data.fill(0x42);
    t.unit_mut().replace_image(Some(next));
    assert_eq!(select(&mut t, cmd(&LOAD)).status(), GOOD);
    assert_eq!(select(&mut t, cmd(&TUR)).status(), GOOD);
    assert_eq!(
        select(&mut t, cmd(&read10(7, 1))).data_in(),
        vec![0x42; 512]
    );
}

#[test]
fn dsk_81_dsk_82_reinsert_after_eject_with_unit_attention() {
    let mut t = target_with::<8192>(config(DeviceType::Removable), Mem::new(BLOCKS * 512), true);
    // Consume the power-on unit attention.
    select(&mut t, cmd(&TUR));
    select(&mut t, cmd(&EJECT));
    assert_eq!(select(&mut t, cmd(&TUR)).status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x02, 0x3A, 0x00, None));
    // The tray closed after reporting 3A once; the next command sees the
    // medium change.
    assert_eq!(select(&mut t, cmd(&TUR)).status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x06, 0x28, 0x00, None));
    assert_eq!(select(&mut t, cmd(&TUR)).status(), GOOD);
}

#[test]
fn dsk_81_tgt_87_engine_suppression_hides_the_medium_change() {
    let mut t = disk(DeviceType::Removable);
    select(&mut t, cmd(&EJECT));
    select(&mut t, cmd(&TUR));
    assert_eq!(select(&mut t, cmd(&TUR)).status(), GOOD);
}

#[test]
fn dsk_83_inquiry_closes_the_tray() {
    let mut t = disk(DeviceType::Floppy);
    select(&mut t, cmd(&EJECT));
    select(&mut t, cmd(&[0x12, 0, 0, 0, 36, 0]));
    assert!(!t.unit().is_ejected());
    let mut c = config(DeviceType::Floppy);
    c.reinsert_on_inquiry = false;
    let mut t = target_with::<8192>(c, Mem::new(2880 * 512), false);
    select(&mut t, cmd(&EJECT));
    select(&mut t, cmd(&[0x12, 0, 0, 0, 36, 0]));
    assert!(t.unit().is_ejected());
}

#[test]
fn dsk_84_eject_button() {
    let mut t = disk(DeviceType::Zip100);
    t.unit_mut().eject_button(false);
    assert!(t.unit().is_ejected());
    t.unit_mut().eject_button(false);
    assert!(!t.unit().is_ejected());
    let mut t = fixed();
    t.unit_mut().eject_button(true);
    assert!(!t.unit().is_ejected());
    assert_eq!(t.unit_mut().take_events(), Events::default());
}

#[test]
fn qrk_501_dsk_73a_dsk_84_short_press_honours_prevent() {
    for quirk in [false, true] {
        let mut c = config(DeviceType::Removable);
        c.eject_overrides_lock = quirk;
        let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
        select(&mut t, cmd(&PREVENT));
        t.unit_mut().eject_button(false);
        let events = t.unit_mut().take_events();
        if quirk {
            assert!(t.unit().is_ejected());
            assert!(events.ejected && !events.eject_prevented);
        } else {
            assert!(!t.unit().is_ejected());
            assert!(t.unit().is_locked());
            assert!(events.eject_prevented && !events.ejected);
            // A long press ejects and releases the lock.
            t.unit_mut().eject_button(true);
            assert!(t.unit().is_ejected());
            assert!(!t.unit().is_locked());
        }
        // Loading is never prevented.
        select(&mut t, cmd(&PREVENT));
        t.unit_mut().eject_button(false);
        assert!(!t.unit().is_ejected());
    }
}

#[test]
fn dsk_86_medium_access_fails_while_ejected() {
    let mut c = config(DeviceType::Removable);
    c.reinsert_after_eject = false;
    c.start_ejected = true;
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    assert!(t.unit().is_ejected());
    let medium_access: Vec<Vec<u8>> = vec![
        read10(0, 1).to_vec(),
        write10(0, 1).to_vec(),
        vec![0x2F, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        vec![0x2E, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        vec![0x0B, 0, 0, 0, 0, 0],
        vec![0x34, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![0x04, 0x10, 0, 0, 0, 0],
        vec![0x37, 0, 0, 0, 0, 0, 0, 0, 4, 0],
    ];
    for c in medium_access {
        let ini = select(&mut t, cmd(&c));
        assert_eq!(ini.status(), CHECK, "{:02X}", c[0]);
        assert!(ini.data_in().is_empty());
        assert_eq!(sense_of(&mut t), (0x02, 0x3A, 0x00, None), "{:02X}", c[0]);
    }
    for c in [
        vec![0x12, 0, 0, 0, 36, 0],
        vec![0x1A, 0, 0x3F, 0, 255, 0],
        vec![0x15, 0x10, 0, 0, 0, 0],
        PREVENT.to_vec(),
        ALLOW.to_vec(),
    ] {
        let mut c2 = config(DeviceType::Removable);
        c2.reinsert_after_eject = false;
        c2.reinsert_on_inquiry = false;
        c2.start_ejected = true;
        let mut t = target_with::<8192>(c2, Mem::new(BLOCKS * 512), false);
        assert_eq!(select(&mut t, cmd(&c)).status(), GOOD, "{:02X}", c[0]);
    }
}

// Mode parameters (DSK-87 to DSK-95).

fn page_codes(d: &[u8], mut i: usize) -> Vec<u8> {
    let mut codes = Vec::new();
    while i < d.len() {
        codes.push(d[i] & 0x3F);
        i += 2 + usize::from(d[i + 1]);
    }
    codes
}

#[test]
fn dsk_87_dsk_89_dsk_91_fixed_disk_all_pages() {
    let ini = select(&mut fixed(), cmd(&[0x1A, 0, 0x3F, 0, 255, 0]));
    let d = ini.data_in();
    assert_eq!(&d[1..4], &[0x00, 0x00, 0x08]);
    assert_eq!(&d[4..12], &[0, 0, 0, 0, 0, 0, 0x02, 0x00]);
    assert_eq!(
        page_codes(&d, 12),
        vec![0x01, 0x02, 0x03, 0x04, 0x07, 0x08, 0x0A, 0x0C, 0x30, 0x00]
    );
}

#[test]
fn dsk_48_dsk_49_dsk_92_geometry_pages() {
    // 64 blocks: 16 heads × 4 sectors × 1 cylinder (DSK-49).
    let ini = select(&mut fixed(), cmd(&[0x1A, 0x08, 0x04, 0, 255, 0]));
    assert_eq!(&ini.data_in()[4..10], &[0x04, 0x16, 0, 0, 1, 16]);
    let mut c = config(DeviceType::Fixed);
    c.geometry = Some(spork_disk::Geometry {
        heads: 4,
        sectors_per_track: 8,
    });
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    let ini = select(&mut t, cmd(&[0x1A, 0x08, 0x03, 0, 255, 0]));
    assert_eq!(&ini.data_in()[14..16], &[0, 8]);
    let ini = select(&mut t, cmd(&[0x1A, 0x08, 0x04, 0, 255, 0]));
    assert_eq!(&ini.data_in()[4..10], &[0x04, 0x16, 0, 0, 2, 4]);
}

#[test]
fn qrk_503_dsk_92_page_03_ps_and_rmb() {
    let page_03 = |t: &mut Target<TestDisk>| {
        let ini = select(t, cmd(&[0x1A, 0x08, 0x03, 0, 255, 0]));
        let d = ini.data_in();
        (d[4], d[24])
    };
    assert_eq!(page_03(&mut fixed()), (0x03, 0x80));
    for ty in [
        DeviceType::Removable,
        DeviceType::Zip100,
        DeviceType::Floppy,
        DeviceType::MagnetoOptical,
    ] {
        assert_eq!(page_03(&mut disk(ty)), (0x03, 0xA0), "{ty:?}");
    }
    for ty in [DeviceType::Fixed, DeviceType::Removable] {
        let mut c = config(ty);
        c.original_mode_pages = true;
        let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
        assert_eq!(page_03(&mut t), (0x83, 0xC0));
    }
    // Page 04h rotation rate 1518h = 5400 rpm.
    let ini = select(&mut fixed(), cmd(&[0x1A, 0x08, 0x04, 0, 255, 0]));
    assert_eq!(&ini.data_in()[24..26], &[0x15, 0x18]);
}

#[test]
fn dsk_50_dsk_88_dsk_92_floppy_medium_type_and_page_05() {
    let mut t = target_with::<8192>(config(DeviceType::Floppy), Mem::new(1440 * 512), false);
    let ini = select(&mut t, cmd(&[0x1A, 0, 0x05, 0, 255, 0]));
    let d = ini.data_in();
    assert_eq!(d[1], 0x1E);
    let p = &d[12..];
    assert_eq!(p.len(), 32);
    assert_eq!(
        &p[..14],
        &[
            0x05, 0x1E, 0x00, 0xFA, 2, 9, 0x02, 0x00, 0, 80, 0, 80, 0, 80
        ]
    );
    assert!(p[14..].iter().all(|&b| b == 0));
    let ini = select(&mut t, cmd(&[0x1A, 0x08, 0x3F, 0, 255, 0]));
    assert_eq!(page_codes(&ini.data_in(), 4)[4], 0x05);
    // Changeable values of page 05h are all zero.
    let ini = select(&mut t, cmd(&[0x1A, 0x08, 0x45, 0, 255, 0]));
    assert!(ini.data_in()[6..].iter().all(|&b| b == 0));
}

#[test]
fn dsk_88_mo_medium_type_and_zip_page_2f() {
    let ini = select(
        &mut disk(DeviceType::MagnetoOptical),
        cmd(&[0x1A, 0x08, 0x00, 0, 255, 0]),
    );
    let d = ini.data_in();
    assert_eq!(d[1], 0x03);
    assert_eq!(&d[4..], &[0x00, 0x02, 0x90, 0x07]);
    let ini = select(
        &mut disk(DeviceType::Zip100),
        cmd(&[0x1A, 0x08, 0x3F, 0, 255, 0]),
    );
    let d = ini.data_in();
    let codes = page_codes(&d, 4);
    let at = codes.iter().position(|&c| c == 0x2F).unwrap();
    assert_eq!(&codes[at - 1..], &[0x0C, 0x2F, 0x30, 0x00]);
    let ini = select(
        &mut disk(DeviceType::Zip100),
        cmd(&[0x1A, 0x08, 0x2F, 0, 255, 0]),
    );
    assert_eq!(&ini.data_in()[4..], &[0x2F, 0x04, 0x5C, 0x0F, 0xFF, 0x0F]);
    // Page 2Fh belongs to the Zip only.
    let mut t = fixed();
    assert_eq!(
        select(&mut t, cmd(&[0x1A, 0x08, 0x2F, 0, 255, 0])).status(),
        CHECK
    );
}

#[test]
fn dsk_52_geometry_warning_once() {
    let mut c = config(DeviceType::Fixed);
    c.geometry = Some(spork_disk::Geometry {
        heads: 4,
        sectors_per_track: 17,
    });
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    select(&mut t, cmd(&[0x1A, 0x08, 0x01, 0, 255, 0]));
    assert_eq!(t.unit_mut().take_events(), Events::default());
    select(&mut t, cmd(&[0x1A, 0x08, 0x3F, 0, 255, 0]));
    assert!(t.unit_mut().take_events().geometry_mismatch);
    select(&mut t, cmd(&[0x5A, 0x08, 0x04, 0, 0, 0, 0, 0, 255, 0]));
    assert!(!t.unit_mut().take_events().geometry_mismatch);
}

#[test]
fn dsk_95_page_03_select_changes_block_size_for_reads() {
    let mut t = fixed();
    // The current page 03h with 256 bytes per sector (TGT-143).
    let page = select(&mut t, cmd(&[0x1A, 0x08, 0x03, 0, 255, 0])).data_in();
    let mut list = vec![0u8, 0, 0, 0];
    list.extend(&page[4..]);
    list[4 + 12] = 0x01;
    list[4 + 13] = 0x00;
    let ini = select(
        &mut t,
        cmd(&[0x15, 0x10, 0, 0, list.len() as u8, 0]).data(&list),
    );
    assert_eq!(ini.status(), GOOD);
    assert_eq!(t.unit().block_size(), 256);
    let ini = select(&mut t, cmd(&read10(3, 1)));
    assert_eq!(ini.data_in(), expected(768, 256));
}

// Vendor commands (DSK-96 to DSK-98).

#[test]
fn dsk_96_iomega_non_sense() {
    let mut t = disk(DeviceType::Zip100);
    let ini = select(&mut t, cmd(&[0x06, 0, 0x01, 0, 255, 0]));
    let d = ini.data_in();
    assert_eq!(d.len(), 58);
    assert_eq!(&d[..2], &[0x01, 56]);
    assert_eq!(
        &d[2..15],
        &[
            0x01, 0, 0, 0, 0x05, 0xDC, 0x06, 0x0C, 0x05, 0xDC, 0x06, 0x0C, 0x00
        ]
    );
    assert!(d[15..].iter().all(|&b| b == 0xFF));
    let ini = select(&mut t, cmd(&[0x06, 0, 0x02, 0, 255, 0]));
    let d = ini.data_in();
    assert_eq!(d.len(), 63);
    assert_eq!(
        (d[0], d[1], d[3], d[6], d[7], d[8]),
        (2, 61, 2, 2, 0xFF, 0xFF)
    );
    assert_eq!((d[14], d[18], d[20], d[0x3E]), (0x7E, 0x7E, 0, 1));
    assert_eq!(&d[25..45], b"ABCDEFGHIJKLMNOPQRST");
    let ini = select(&mut t, cmd(&[0x06, 0, 0x02, 0, 10, 0]));
    assert_eq!(ini.data_in().len(), 10);
    let ini = select(&mut t, cmd(&[0x06, 0, 0x03, 0, 255, 0]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x05, 0x25, 0x00, None));
    // Other disks do not know the command.
    let mut t = fixed();
    select(&mut t, cmd(&[0x06, 0, 0x01, 0, 255, 0]));
    assert_eq!(sense_of(&mut t), (0x05, 0x20, 0x00, None));
}

#[test]
fn dsk_98_qrk_802_omti_commands() {
    // Standard: unknown vendor commands.
    let mut t = fixed();
    let ini = select(&mut t, cmd(&[0xC0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.status(), CHECK);
    // Quirk: C0h ends GOOD, C2h takes 10 bytes.
    let mut c = config(DeviceType::Fixed);
    c.omti_commands = true;
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    assert_eq!(select(&mut t, cmd(&[0xC0, 0, 0, 0, 0, 0])).status(), GOOD);
    let ini = select(&mut t, cmd(&[0xC2, 0, 0, 0, 0, 0]).data(&[1; 10]));
    assert_eq!(ini.status(), GOOD);
    assert!(ini.to_target.is_empty());
}

#[test]
fn dsk_98_xebec_commands_only_with_quirk() {
    let mut c = config(DeviceType::Fixed);
    c.quirks = Quirks::Xebec;
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    let ini = select(
        &mut t,
        Initiator::default()
            .command(&[0x0C, 0, 0, 0, 0, 0])
            .data(&[0; 8]),
    );
    assert_eq!(ini.status(), [0x00]);
    assert!(ini.to_target.is_empty());
    let ini = select(
        &mut t,
        Initiator::default()
            .command(&[0x0F, 0, 0, 0, 0, 0])
            .data(&[0; 512]),
    );
    assert!(ini.to_target.is_empty());
    assert_eq!(image(&t), &expected(0, BLOCKS * 512)[..]);
    for op in [0xE0, 0xE4] {
        let ini = select(&mut t, Initiator::default().command(&[op, 0, 0, 0, 0, 0]));
        assert_eq!(ini.status(), [0x00]);
    }
    let mut t = fixed();
    select(&mut t, cmd(&[0xE0, 0, 0, 0, 0, 0]));
    assert_eq!(sense_of(&mut t), (0x05, 0x20, 0x00, None));
}

// Read prefetch (DSK-99).

/// Runs the pending read-ahead to its end, as the firmware does while the
/// bus is free; returns the number of pieces.
fn read_ahead<S: ImageStore, B: Buffer>(t: &mut Target<Disk<S, Delays, B>>) -> usize {
    let mut pieces = 0;
    while t.unit().wants_read_ahead() {
        embassy_futures::block_on(t.unit_mut().read_ahead());
        pieces += 1;
    }
    pieces
}

/// Image reads since the last call.
fn reads<const N: usize>(t: &Target<Disk<Mem, Delays, [u8; N]>>) -> Vec<(u64, usize)> {
    core::mem::take(&mut *t.unit().image().unwrap().reads.borrow_mut())
}

#[test]
fn dsk_99_sequential_read_starts_from_read_ahead() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&read10(0, 4)));
    assert_eq!(ini.data_in(), expected(0, 2048));
    reads(&t);
    // 8192 bytes of buffer: the read-ahead takes its first half.
    assert_eq!(read_ahead(&mut t), 1);
    assert_eq!(reads(&t), [(2048, 4096)]);
    let ini = select(&mut t, cmd(&read10(4, 4)));
    assert_eq!(ini.data_in(), expected(2048, 2048));
    assert_eq!(reads(&t), []);
}

#[test]
fn dsk_99_read_beyond_read_ahead_reads_only_the_rest() {
    let mut t = fixed();
    select(&mut t, cmd(&read10(0, 1)));
    read_ahead(&mut t);
    reads(&t);
    let ini = select(&mut t, cmd(&read10(1, 20)));
    assert_eq!(ini.status(), GOOD);
    assert_eq!(ini.data_in(), expected(512, 20 * 512));
    // Blocks 1-8 come from the read-ahead.
    assert_eq!(reads(&t), [(9 * 512, 4096), (17 * 512, 2048)]);
}

#[test]
fn dsk_99_single_block_reads_use_the_rest_of_the_read_ahead() {
    let mut t = fixed();
    select(&mut t, cmd(&read10(0, 1)));
    read_ahead(&mut t);
    reads(&t);
    for lba in 1..9 {
        let ini = select(&mut t, cmd(&read10(lba, 1)));
        assert_eq!(ini.data_in(), expected(lba as usize * 512, 512));
        if lba < 8 {
            assert!(!t.unit().wants_read_ahead(), "block {lba}");
        }
    }
    assert_eq!(reads(&t), []);
    // The last block of the read-ahead was read: the next one follows.
    assert_eq!(read_ahead(&mut t), 1);
    assert_eq!(reads(&t), [(9 * 512, 4096)]);
}

#[test]
fn dsk_99_dsk_100_work_on_the_image_between_commands_keeps_the_read_ahead() {
    // The firmware looks after an overlay's room after every command; the
    // single-block reads that follow still come from the read-ahead.
    let mut t = fixed();
    select(&mut t, cmd(&read10(0, 1)));
    read_ahead(&mut t);
    reads(&t);
    for lba in 1..9 {
        assert!(t.unit_mut().image_same_blocks().is_some());
        let ini = select(&mut t, cmd(&read10(lba, 1)));
        assert_eq!(ini.data_in(), expected(lba as usize * 512, 512));
    }
    assert_eq!(reads(&t), []);
}

#[test]
fn dsk_99_read_elsewhere_reads_the_image() {
    let mut t = fixed();
    select(&mut t, cmd(&read10(0, 4)));
    read_ahead(&mut t);
    reads(&t);
    let ini = select(&mut t, cmd(&read10(20, 4)));
    assert_eq!(ini.data_in(), expected(20 * 512, 2048));
    assert_eq!(reads(&t), [(20 * 512, 2048)]);
    // A read before the read-ahead data misses too.
    read_ahead(&mut t);
    reads(&t);
    let ini = select(&mut t, cmd(&read10(23, 2)));
    assert_eq!(ini.data_in(), expected(23 * 512, 1024));
    assert_eq!(reads(&t), [(23 * 512, 1024)]);
}

#[test]
fn dsk_99b_a_short_read_goes_out_as_its_blocks_arrive() {
    // 4 KiB in one piece: the blocks go to the bus while the read runs,
    // from one read of the store.
    let mut t = target_with::<8192>(
        config(DeviceType::Fixed),
        Mem::streaming(BLOCKS * 512),
        false,
    );
    let ini = select(&mut t, cmd(&read10(16, 8)));
    assert_eq!(ini.status(), GOOD, "{:?}", sense_of(&mut t));
    assert_eq!(ini.data_in(), expected(16 * 512, 4096));
    assert!(
        ini.sent(Phase::DataIn).len() > 1,
        "one transfer: the bus waited for the whole read"
    );
    assert_eq!(reads(&t), [(16 * 512, 4096)]);
    // One block needs no streaming; a read longer than a piece keeps the
    // pieces of PLT-060.
    let ini = select(&mut t, cmd(&read10(40, 1)));
    assert_eq!(ini.data_in(), expected(40 * 512, 512));
    let ini = select(&mut t, cmd(&read10(30, 20)));
    assert_eq!(ini.status(), GOOD);
    assert_eq!(ini.data_in(), expected(30 * 512, 20 * 512));
}

#[test]
fn dsk_99b_a_store_without_progress_sends_after_the_read() {
    let mut t = fixed();
    let ini = select(&mut t, cmd(&read10(16, 8)));
    assert_eq!(ini.data_in(), expected(16 * 512, 4096));
    assert_eq!(ini.sent(Phase::DataIn).len(), 1);
}

#[test]
fn dsk_99b_a_read_error_ends_the_stream_with_its_sense() {
    // The store fails at block 5 of the 8: the blocks before it may have
    // gone out, nothing after it does, and the command ends with MEDIUM
    // ERROR.
    let mut m = Mem::streaming(BLOCKS * 512);
    m.fail_at = Some((21 * 512, StoreError::Read));
    let mut t = target_with::<8192>(config(DeviceType::Fixed), m, false);
    let ini = select(&mut t, cmd(&read10(16, 8)));
    assert_eq!(ini.status(), CHECK);
    let got = ini.data_in();
    assert!(got.len() <= 5 * 512, "{} bytes sent", got.len());
    assert_eq!(got, expected(16 * 512, got.len()));
    assert_eq!(sense_of(&mut t).0, 0x03);
}

#[test]
fn dsk_99a_only_a_continued_read_reads_ahead() {
    let mut t = fixed();
    // The first read has nothing to go by and reads ahead.
    select(&mut t, cmd(&read10(0, 1)));
    assert!(t.unit().wants_read_ahead());
    read_ahead(&mut t);
    // A read elsewhere does not.
    select(&mut t, cmd(&read10(40, 1)));
    assert!(!t.unit().wants_read_ahead());
    select(&mut t, cmd(&read10(7, 2)));
    assert!(!t.unit().wants_read_ahead());
    reads(&t);
    // The read that continues it does, from its end.
    let ini = select(&mut t, cmd(&read10(9, 2)));
    assert_eq!(ini.data_in(), expected(9 * 512, 1024));
    assert_eq!(read_ahead(&mut t), 1);
    assert_eq!(reads(&t), [(9 * 512, 1024), (11 * 512, 4096)]);
    // So do the reads served from the read-ahead.
    let ini = select(&mut t, cmd(&read10(11, 8)));
    assert_eq!(ini.data_in(), expected(11 * 512, 4096));
    assert_eq!(reads(&t), []);
    assert!(t.unit().wants_read_ahead());
    // A write in between ends the run: the next read is elsewhere.
    let block = vec![0x5Au8; 512];
    select(&mut t, cmd(&write10(60, 1)).data(&block));
    select(&mut t, cmd(&read10(30, 1)));
    assert!(!t.unit().wants_read_ahead());
}

#[test]
fn dsk_99_write_drops_read_ahead() {
    let mut t = fixed();
    select(&mut t, cmd(&read10(0, 4)));
    read_ahead(&mut t);
    let block = vec![0xA5u8; 512];
    let ini = select(&mut t, cmd(&write10(5, 1)).data(&block));
    assert_eq!(ini.status(), GOOD);
    let ini = select(&mut t, cmd(&read10(4, 2)));
    let mut want = expected(2048, 512);
    want.extend(&block);
    assert_eq!(ini.data_in(), want);
}

#[test]
fn dsk_99_write_elsewhere_drops_read_ahead() {
    let mut t = fixed();
    select(&mut t, cmd(&read10(0, 4)));
    read_ahead(&mut t);
    let ini = select(&mut t, cmd(&write10(40, 1)).data(&[0u8; 512]));
    assert_eq!(ini.status(), GOOD);
    reads(&t);
    select(&mut t, cmd(&read10(4, 1)));
    assert_eq!(reads(&t), [(2048, 512)]);
}

#[test]
fn dsk_99_other_buffer_uses_drop_read_ahead() {
    // VERIFY with byte check receives into the buffer; bus reset, MODE
    // SELECT of the block size, a new image and access to the image
    // around the disk drop the data as well.
    type Step = fn(&mut Target<TestDisk>);
    let steps: [(&str, Step); 5] = [
        ("verify", |t| {
            let mut c = read10(30, 1);
            c[0] = 0x2F;
            c[1] = 0x02;
            select(t, cmd(&c).data(&expected(30 * 512, 512)));
        }),
        ("bus reset", |t| t.bus_reset()),
        ("mode select", |t| {
            let list = [0u8, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00];
            select(t, cmd(&[0x15, 0x10, 0, 0, 12, 0]).data(&list));
            assert_eq!(t.unit().block_size(), 1024);
        }),
        ("replace image", |t| {
            let img = t.unit_mut().replace_image(None);
            t.unit_mut().replace_image(img);
        }),
        ("image access", |t| {
            t.unit_mut().image_mut();
        }),
    ];
    for (what, step) in steps {
        let mut t = fixed();
        select(&mut t, cmd(&read10(0, 4)));
        read_ahead(&mut t);
        step(&mut t);
        reads(&t);
        let bs = t.unit().block_size() as u64;
        let ini = select(&mut t, cmd(&read10((2048 / bs) as u32, 1)));
        assert_eq!(ini.data_in(), expected(2048, bs as usize), "{what}");
        assert_eq!(reads(&t), [(2048, bs as usize)], "{what}");
    }
}

/// A transfer buffer shared by several disks, with the generation count
/// of the firmware's shared buffer.
#[derive(Clone)]
struct SharedBuf {
    data: Rc<RefCell<Vec<u8>>>,
    generation: Rc<core::cell::Cell<u32>>,
}

impl Buffer for SharedBuf {
    fn bytes(&mut self) -> &mut [u8] {
        self.generation.set(self.generation.get() + 1);
        let mut data = self.data.borrow_mut();
        // SAFETY: the disks sharing the buffer run one command at a time,
        // and the vector never reallocates.
        unsafe { core::slice::from_raw_parts_mut(data.as_mut_ptr(), data.len()) }
    }

    fn generation(&self) -> u32 {
        self.generation.get()
    }
}

fn shared_disk(id: u8, image: Mem, buf: SharedBuf) -> Target<Disk<Mem, Delays, SharedBuf>> {
    Target::new(
        TargetConfig {
            id,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        Disk::with_buffer(
            config(DeviceType::Fixed),
            Some(image),
            Delays::default(),
            buf,
        ),
    )
}

#[test]
fn dsk_99_buffer_use_by_another_unit_drops_read_ahead() {
    let buf = SharedBuf {
        data: Rc::new(RefCell::new(vec![0; 8192])),
        generation: Rc::default(),
    };
    let mut a = shared_disk(1, Mem::new(BLOCKS * 512), buf.clone());
    let mut other = Mem::new(BLOCKS * 512);
    other.data.iter_mut().for_each(|b| *b = !*b);
    let mut b = shared_disk(2, other, buf.clone());
    select(&mut a, cmd(&read10(0, 4)));
    assert_eq!(read_ahead(&mut a), 1);
    let ini = select(&mut b, cmd(&read10(0, 8)));
    assert_eq!(ini.status(), GOOD);
    assert!(!a.unit().wants_read_ahead());
    let reads_a = a.unit().image().unwrap().reads.clone();
    reads_a.borrow_mut().clear();
    let ini = select(&mut a, cmd(&read10(4, 4)));
    assert_eq!(ini.data_in(), expected(2048, 2048));
    assert_eq!(*reads_a.borrow(), [(2048, 2048)]);
    // Another user of the buffer between pieces stops the read-ahead.
    select(&mut a, cmd(&read10(0, 1)));
    let mut user = buf.clone();
    user.bytes();
    assert!(!a.unit().wants_read_ahead());
    assert!(!embassy_futures::block_on(a.unit_mut().read_ahead()));
}

#[test]
fn dsk_99_read_ahead_runs_in_pieces_and_stops_at_the_end() {
    let mut t = target_with::<32768>(config(DeviceType::Fixed), Mem::new(BLOCKS * 512), false);
    select(&mut t, cmd(&read10(0, 4)));
    reads(&t);
    assert_eq!(read_ahead(&mut t), 2);
    assert_eq!(reads(&t), [(2048, 4096), (6144, 4096)]);
    let ini = select(&mut t, cmd(&read10(4, 16)));
    assert_eq!(ini.data_in(), expected(2048, 8192));
    assert_eq!(reads(&t), []);
    // Two blocks before the end, the read-ahead takes those two; the
    // read before makes it a continued read (DSK-99a).
    select(&mut t, cmd(&read10(BLOCKS as u32 - 6, 2)));
    read_ahead(&mut t);
    select(&mut t, cmd(&read10(BLOCKS as u32 - 4, 2)));
    reads(&t);
    assert_eq!(read_ahead(&mut t), 1);
    assert_eq!(reads(&t), [(((BLOCKS - 2) * 512) as u64, 1024)]);
    select(&mut t, cmd(&read10(BLOCKS as u32 - 2, 2)));
    assert!(!t.unit().wants_read_ahead());
}

#[test]
fn dsk_99_prefetch_bytes_bounds_and_disables_read_ahead() {
    let mut c = config(DeviceType::Fixed);
    c.prefetch_bytes = 1024;
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    select(&mut t, cmd(&read10(0, 1)));
    reads(&t);
    read_ahead(&mut t);
    assert_eq!(reads(&t), [(512, 1024)]);
    c.prefetch_bytes = 0;
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    select(&mut t, cmd(&read10(0, 1)));
    assert!(!t.unit().wants_read_ahead());
}

#[test]
fn dsk_99_failed_read_ahead_is_dropped() {
    let mut img = Mem::new(BLOCKS * 512);
    img.fail_at = Some((3 * 512, StoreError::Read));
    let mut t = target_with::<8192>(config(DeviceType::Fixed), img, false);
    select(&mut t, cmd(&read10(0, 1)));
    assert_eq!(read_ahead(&mut t), 1);
    assert!(!t.unit().wants_read_ahead());
    // The read itself reports the error, at the first block of the piece.
    let ini = select(&mut t, cmd(&read10(1, 4)));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x03, 0x11, 0x00, Some(1)));
}

// Mac image check (DSK-47).

#[test]
fn dsk_47_mac_check_on_an_image() {
    let mut m = Mem::new(BLOCKS * 512);
    m.data[1024..1026].copy_from_slice(b"BD");
    m.data[0..2].copy_from_slice(b"ER");
    m.data[2..4].copy_from_slice(&512u16.to_be_bytes());
    m.data[16..18].copy_from_slice(&1u16.to_be_bytes());
    m.data[18..22].copy_from_slice(&20u32.to_be_bytes());
    m.data[20 * 512 + 24..20 * 512 + 28].copy_from_slice(b"CMS_");
    let w = embassy_futures::block_on(mac::check(&mut m)).unwrap();
    assert!(w.bare_hfs && w.lido);
    let w = embassy_futures::block_on(mac::check(&mut Mem::new(BLOCKS * 512))).unwrap();
    assert_eq!(w, mac::MacWarnings::default());
}

#[test]
fn dsk_78_dsk_52_translate_address_uses_disk_geometry() {
    let mut c = config(DeviceType::Fixed);
    c.geometry = Some(spork_disk::Geometry {
        heads: 2,
        sectors_per_track: 5,
    });
    let mut t = target_with::<8192>(c, Mem::new(BLOCKS * 512), false);
    let page = [0x40, 0, 0, 0x0A, 0, 4, 0, 0, 0, 13, 0, 0, 0, 0];
    select(&mut t, cmd(&[0x1D, 0x10, 0, 0, 14, 0]).data(&page));
    let ini = select(&mut t, cmd(&[0x1C, 0, 0, 0, 14, 0]));
    // LBA 13 = cylinder 1, head 0, sector 3 → 3 × 512 bytes from index.
    assert_eq!(&ini.data_in()[6..], &[0, 0, 1, 0, 0, 0, 0x06, 0x00]);
    // 64 blocks are not a whole number of 10-block cylinders.
    assert!(t.unit_mut().take_events().geometry_mismatch);
}

/// Every disk device type with each quirk that changes the pages, with
/// SCSI-2 enabled and disabled.
fn mode_variants() -> Vec<Target<TestDisk>> {
    let mut v = Vec::new();
    for device_type in [
        DeviceType::Fixed,
        DeviceType::Removable,
        DeviceType::Floppy,
        DeviceType::MagnetoOptical,
        DeviceType::Zip100,
    ] {
        for quirks in [Quirks::None, Quirks::Apple, Quirks::Pc9801] {
            for scsi2 in [true, false] {
                let mut c = config(device_type);
                c.quirks = quirks;
                c.scsi2 = scsi2;
                let blocks = if device_type == DeviceType::Floppy {
                    1440
                } else {
                    BLOCKS
                };
                v.push(target_with(c, Mem::new(blocks * 512), false));
            }
        }
    }
    v
}

#[test]
fn tgt_171_disk_pages_match_their_lengths() {
    for mut t in mode_variants() {
        assert!(check_mode_page_lengths(&mut t, scsi2) > 0);
        assert!(check_mode_page_lengths(&mut t, Initiator::default) > 0);
    }
}

#[test]
fn tgt_172_disk_mode_sense_data_round_trips_through_mode_select() {
    for mut t in mode_variants() {
        for host in [scsi2 as fn() -> Initiator, Initiator::default] {
            let before = select(&mut t, host().command(&[0x1A, 0, 0x3F, 0, 255, 0])).data_in();
            for ten in [false, true] {
                for dbd in [false, true] {
                    for page in [0x01, 0x03, 0x04, 0x3F] {
                        assert_eq!(
                            mode_round_trip(&mut t, host, ten, dbd, page),
                            (0x00, 0, 0),
                            "page {page:02X}h ten {ten} dbd {dbd}"
                        );
                    }
                }
            }
            let after = select(&mut t, host().command(&[0x1A, 0, 0x3F, 0, 255, 0])).data_in();
            assert_eq!(after, before);
        }
    }
}

// WRITE SAME (TGT-167).

fn write_same(flags: u8, lba: u32, blocks: u16) -> [u8; 10] {
    let mut c = write10(lba, blocks);
    c[0] = 0x41;
    c[1] = flags;
    c
}

#[test]
fn tgt_167_write_same_repeats_one_block() {
    let mut t = fixed();
    let block: Vec<u8> = (0..512).map(|i| (i % 7) as u8 + 1).collect();
    let ini = select(&mut t, cmd(&write_same(0, 3, 4)).data(&block));
    assert_eq!(ini.status(), GOOD);
    assert!(ini.to_target.is_empty());
    let img = image(&t);
    assert_eq!(&img[..3 * 512], &expected(0, 3 * 512)[..]);
    for b in 3..7 {
        assert_eq!(&img[b * 512..(b + 1) * 512], &block[..], "block {b}");
    }
    assert_eq!(&img[7 * 512..], &expected(7 * 512, (BLOCKS - 7) * 512)[..]);
}

#[test]
fn tgt_167_write_same_count_zero_runs_to_the_end_with_lbdata() {
    // A buffer of two blocks: the range is written in several pieces.
    let mut t = target_with::<1024>(config(DeviceType::Fixed), Mem::new(BLOCKS * 512), false);
    let block = vec![0xA5u8; 512];
    let ini = select(&mut t, cmd(&write_same(0x02, 59, 0)).data(&block));
    assert_eq!(ini.status(), GOOD);
    let img = image(&t);
    assert_eq!(&img[..59 * 512], &expected(0, 59 * 512)[..]);
    for b in 59..BLOCKS {
        let at = b * 512;
        assert_eq!(&img[at..at + 4], &(b as u32).to_be_bytes(), "block {b}");
        assert!(img[at + 4..at + 512].iter().all(|&x| x == 0xA5));
    }
}

#[test]
fn tgt_167_write_same_rejects_pbdata_reladr_ranges_and_protected_images() {
    let mut t = fixed();
    for flags in [0x04, 0x06, 0x01] {
        let ini = select(&mut t, cmd(&write_same(flags, 0, 1)));
        assert_eq!(ini.status(), CHECK, "flags {flags:02x}");
        assert!(ini.to_target.is_empty());
        assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00, None));
    }
    for (lba, blocks) in [(BLOCKS as u32 - 1, 2), (BLOCKS as u32, 0)] {
        let ini = select(&mut t, cmd(&write_same(0, lba, blocks)));
        assert_eq!(ini.status(), CHECK);
        assert!(ini.to_target.is_empty());
        assert_eq!(sense_of(&mut t).0, 0x05);
    }
    let mut m = Mem::new(BLOCKS * 512);
    m.read_only = true;
    let mut t = target_with::<8192>(config(DeviceType::Fixed), m, false);
    let ini = select(&mut t, cmd(&write_same(0, 0, 1)));
    assert_eq!(ini.status(), CHECK);
    assert!(ini.to_target.is_empty());
    assert_eq!(sense_of(&mut t), (0x07, 0x27, 0x00, None));
}

#[test]
fn tgt_167_write_same_failure_reports_the_block() {
    let mut m = Mem::new(BLOCKS * 512);
    m.fail_at = Some((5 * 512, StoreError::Write));
    let mut t = target_with::<8192>(config(DeviceType::Fixed), m, false);
    let ini = select(&mut t, cmd(&write_same(0, 0, 8)).data(&[0; 512]));
    assert_eq!(ini.status(), CHECK);
    assert_eq!(sense_of(&mut t), (0x03, 0x0C, 0x02, Some(0)));
}

// READ BUFFER and WRITE BUFFER on the transfer buffer (TGT-107 to TGT-110).

fn buffer_cdb(op: u8, mode: u8, id: u8, offset: u32, len: u32) -> [u8; 10] {
    let o = offset.to_be_bytes();
    let l = len.to_be_bytes();
    [op, mode, id, o[1], o[2], o[3], l[1], l[2], l[3], 0]
}

#[test]
fn tgt_108_tgt_109_buffer_round_trips_and_descriptor() {
    let mut t = target_with::<1024>(config(DeviceType::Fixed), Mem::new(BLOCKS * 512), false);
    // Descriptor: offset boundary 0, capacity 1024; other IDs have none.
    let ini = select(&mut t, cmd(&buffer_cdb(0x3C, 3, 0, 0, 255)));
    assert_eq!(ini.data_in(), [0x00, 0x00, 0x04, 0x00]);
    let ini = select(&mut t, cmd(&buffer_cdb(0x3C, 3, 1, 0, 4)));
    assert_eq!((ini.status(), ini.data_in()), (GOOD.to_vec(), vec![0; 4]));
    // Mode 0: the header is dropped, the rest stored from offset 0.
    let data: Vec<u8> = (1..=14).collect();
    let ini = select(&mut t, cmd(&buffer_cdb(0x3B, 0, 0, 0, 14)).data(&data));
    assert_eq!(ini.status(), GOOD);
    assert!(ini.to_target.is_empty());
    let ini = select(&mut t, cmd(&buffer_cdb(0x3C, 0, 0, 0, 14)));
    assert_eq!(&ini.data_in()[..4], &[0x00, 0x00, 0x04, 0x00]);
    assert_eq!(&ini.data_in()[4..], &data[4..]);
    // Mode 0 returns at most header and buffer.
    let ini = select(&mut t, cmd(&buffer_cdb(0x3C, 0, 0, 0, 5000)));
    assert_eq!(ini.data_in().len(), 1028);
    // Mode 2 at an offset.
    let ini = select(
        &mut t,
        cmd(&buffer_cdb(0x3B, 2, 0, 1000, 3)).data(&[7, 8, 9]),
    );
    assert_eq!(ini.status(), GOOD);
    let ini = select(&mut t, cmd(&buffer_cdb(0x3C, 2, 0, 999, 100)));
    assert_eq!(ini.data_in().len(), 25);
    assert_eq!(&ini.data_in()[1..4], &[7, 8, 9]);
    // The mode is CDB byte 1 bits 2-0.
    let ini = select(&mut t, cmd(&buffer_cdb(0x3C, 0x18 | 3, 0, 0, 4)));
    assert_eq!(ini.data_in(), [0x00, 0x00, 0x04, 0x00]);
}

#[test]
fn tgt_108_tgt_109_buffer_errors() {
    let mut t = target_with::<1024>(config(DeviceType::Fixed), Mem::new(BLOCKS * 512), false);
    for c in [
        buffer_cdb(0x3C, 1, 0, 0, 4),
        buffer_cdb(0x3C, 2, 1, 0, 4),
        buffer_cdb(0x3C, 2, 0, 1025, 4),
        buffer_cdb(0x3C, 4, 0, 0, 4),
        buffer_cdb(0x3B, 0, 0, 0, 1029),
        buffer_cdb(0x3B, 2, 0, 1022, 3),
        buffer_cdb(0x3B, 2, 1, 0, 1),
        buffer_cdb(0x3B, 4, 0, 0, 1),
    ] {
        let ini = select(&mut t, cmd(&c));
        assert_eq!(ini.status(), CHECK, "{c:02x?}");
        assert!(ini.data_in().is_empty());
        assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00, None), "{c:02x?}");
    }
}

// Sense formats of the Xebec and OMTI quirks and of SASI targets (TGT-84,
// TGT-84a, TGT-85, SAS-1).

fn with_core(quirks: CoreQuirks, read_only: bool) -> Target<TestDisk> {
    let mut m = Mem::new(BLOCKS * 512);
    m.read_only = read_only;
    let mut t = target_with::<8192>(config(DeviceType::Fixed), m, false);
    t.set_quirks(quirks);
    t
}

/// READ(6) beyond the capacity with CDB byte 1 bits 6-5 set, WRITE(6) on
/// a protected image, an unknown command and no error: the REQUEST SENSE
/// data after each, with allocation length 18.
fn sense_layouts(t: &mut Target<TestDisk>, host: fn(&[u8]) -> Initiator) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for c in [
        [0x08, 0x61, 0x00, 0x40, 1, 0],
        [0x0A, 0x00, 0x00, 0x05, 1, 0],
        [0x02, 0, 0, 0, 0, 0],
        TUR,
    ] {
        select(t, host(&c));
        out.push(select(t, host(&[0x03, 0, 0, 0, 18, 0])).data_in());
    }
    out
}

#[test]
fn tgt_84_qrk_103_xebec_sense() {
    // Standard: fixed-format sense of the allocation length.
    let standard = sense_layouts(&mut with_core(CoreQuirks::default(), true), cmd);
    assert!(
        standard
            .iter()
            .all(|s| s.len() == 18 && s[0] & 0x7F == 0x70)
    );
    let xebec = CoreQuirks {
        xebec_sense: true,
        ..CoreQuirks::default()
    };
    let s = sense_layouts(&mut with_core(xebec, true), cmd);
    assert_eq!(
        s,
        [
            vec![0xA1, 0x61, 0x00, 0x40],
            vec![0x93, 0x00, 0x00, 0x05],
            vec![0x20, 0x00, 0x00, 0x00],
            vec![0x00, 0x00, 0x00, 0x00],
        ]
    );
}

#[test]
fn tgt_85_qrk_102_omti_sense() {
    let omti = CoreQuirks {
        omti_sense: true,
        ..CoreQuirks::default()
    };
    let s = sense_layouts(&mut with_core(omti, true), cmd);
    assert_eq!(
        s,
        [
            vec![0xA1, 0x61, 0x00, 0x40],
            vec![0x97, 0x00, 0x00, 0x05],
            vec![0x20, 0x00, 0x00, 0x00],
            vec![0x00, 0x00, 0x00, 0x00],
        ]
    );
}

#[test]
fn tgt_84_xebec_codes_of_the_disk_errors() {
    let xebec = CoreQuirks {
        xebec_sense: true,
        ..CoreQuirks::default()
    };
    let mut m = Mem::new(BLOCKS * 512);
    m.fail_at = Some((8 * 512, StoreError::Read));
    let mut t = target_with::<8192>(config(DeviceType::Fixed), m, false);
    t.set_quirks(xebec);
    select(&mut t, cmd(&read10(8, 4)));
    // Medium error at the failing block.
    let ini = select(&mut t, cmd(&[0x03, 0, 0, 0, 4, 0]));
    assert_eq!(ini.data_in(), [0x91, 0x00, 0x00, 0x08]);
    // Stopped unit: NOT READY 04/02, controller not initialized.
    select(&mut t, cmd(&[0x1B, 0, 0, 0, 0, 0]));
    select(&mut t, cmd(&read10(0, 1)));
    let ini = select(&mut t, cmd(&[0x03, 0, 0, 0, 4, 0]));
    assert_eq!(ini.data_in(), [0x8A, 0x00, 0x00, 0x00]);
}

fn sasi_host(cdb: &[u8]) -> Initiator {
    Initiator::default().command(cdb)
}

#[test]
fn sas_1_sasi_target_mode() {
    let mut t = with_core(CoreQuirks::default(), true);
    t.set_sasi(true);
    let s = sense_layouts(&mut t, sasi_host);
    assert_eq!(
        s,
        [
            // LUN 3 (CDB byte 1 bits 7-5) is not supported; the READ has
            // an address.
            vec![0xA2, 0x61, 0x00, 0x40],
            vec![0x93, 0x00, 0x00, 0x05],
            vec![0x20, 0x00, 0x00, 0x00],
            vec![0x00, 0x00, 0x00, 0x00],
        ]
    );
    let ini = select(&mut t, sasi_host(&[0x08, 0x01, 0x00, 0x40, 1, 0]));
    assert_eq!(ini.status(), CHECK);
    // Status, then COMMAND COMPLETE.
    assert_eq!(ini.sent(Phase::MessageIn), [vec![0x00]]);
    let ini = select(&mut t, sasi_host(&[0x03, 0, 0, 0, 0, 0]));
    assert_eq!(ini.data_in(), [0xA1, 0x01, 0x00, 0x40]);
    // REQUEST SENSE to LUN 4 reports it in bits 7-5.
    let ini = select(&mut t, sasi_host(&[0x03, 0x80, 0, 0, 4, 0]));
    assert_eq!(ini.data_in(), [0x22, 0x80, 0x00, 0x00]);
    // A host with ATN and IDENTIFY gets the SCSI-1 host mode.
    let ini = select(&mut t, cmd(&[0x12, 0, 0, 0, 36, 0]));
    assert_eq!(&ini.data_in()[2..4], &[0x01, 0x01]);
}

#[test]
fn sas_1a_bus_behaviour_selects_no_sasi_mode() {
    // A host without ATN is a SCSI-1 host with extended sense.
    let mut t = with_core(CoreQuirks::default(), true);
    let s = sense_layouts(&mut t, sasi_host);
    assert!(s.iter().all(|s| s.len() == 18 && s[0] & 0x7F == 0x70));
}

// SASI controller personalities (SAS-2, SAS-3, SAS-8 to SAS-17).

use spork_disk::sasi::{self, SasiController};

fn sasi_disk(c: SasiController) -> Target<TestDisk> {
    let mut cfg = config(DeviceType::Fixed);
    cfg.sasi = Some(c);
    let mut t = target_with::<8192>(cfg, Mem::new(BLOCKS * 512), false);
    t.set_quirks(sasi::core_quirks(c, CoreQuirks::default()));
    t.set_sasi(true);
    t
}

/// Status of `cdb`, and the error code of the 4-byte sense after it.
fn sasi_run(t: &mut Target<TestDisk>, cdb: &[u8]) -> (Vec<u8>, u8) {
    let status = select(t, sasi_host(cdb)).status();
    let sense = select(t, sasi_host(&[0x03, 0, 0, 0, 4, 0])).data_in();
    (status, sense[0] & 0x7F)
}

fn read6(lba: u32, blocks: u8) -> [u8; 6] {
    [
        0x08,
        (lba >> 16) as u8 & 0x1F,
        (lba >> 8) as u8,
        lba as u8,
        blocks,
        0,
    ]
}

const REPORT_LUNS_16: [u8; 12] = [0xA0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0];

#[test]
fn sas_2_sas_9_every_personality_reads_and_rejects_foreign_commands() {
    use SasiController::*;
    for c in [
        Generic, XebecS1410, XebecS1420, Omti5000, Dtc510, Sa1400, Wd1002Shd, Acb4000,
    ] {
        let mut t = sasi_disk(c);
        let ini = select(&mut t, sasi_host(&read6(3, 2)));
        assert_eq!(ini.status(), [0x00], "{c:?}");
        assert_eq!(ini.data_in().len(), 1024);
        assert_eq!(sasi_run(&mut t, &TUR), (vec![0x00], 0x00));
        assert_eq!(sasi_run(&mut t, &[0x01, 0, 0, 0, 0, 0]), (vec![0x00], 0x00));
        // Beyond the capacity: illegal disk address.
        assert_eq!(sasi_run(&mut t, &read6(BLOCKS as u32, 1)).1, 0x21, "{c:?}");
        // REPORT LUNS is in no SASI command set.
        assert_eq!(sasi_run(&mut t, &REPORT_LUNS_16).1, 0x20, "{c:?}");
        // INQUIRY only on the generic personality; opcode 12h is READ
        // INITIALIZE DATA on the S1420.
        let ini = select(&mut t, sasi_host(&[0x12, 0, 0, 0, 36, 0]));
        match c {
            Generic => assert_eq!(ini.data_in().len(), 36),
            XebecS1420 => assert_eq!(ini.data_in(), [0; 10]),
            _ => assert_eq!(ini.data_in().len(), 0, "{c:?}"),
        }
    }
    // SASI target mode without a personality serves both.
    let mut t = with_core(CoreQuirks::default(), false);
    t.set_sasi(true);
    assert_eq!(sasi_run(&mut t, &REPORT_LUNS_16).0, [0x00]);
}

#[test]
fn sas_2_status_bytes_of_the_personalities() {
    use SasiController::*;
    // A command to LUN 1 fails; the status carries the drive bits where
    // the manual puts them.
    let lun1 = [0x00, 0x20, 0, 0, 0, 0];
    for (c, status) in [
        (Generic, 0x02),
        (Acb4000, 0x02),
        (XebecS1410, 0x22),
        (XebecS1420, 0x22),
        (Omti5000, 0x22),
        (Dtc510, 0x22),
        (Sa1400, 0x22),
        (Wd1002Shd, 0x22),
    ] {
        let mut t = sasi_disk(c);
        let ini = select(&mut t, sasi_host(&lun1));
        assert_eq!(ini.status(), [status], "{c:?}");
        assert_eq!(ini.sent(Phase::MessageIn), [vec![0x00]]);
    }
    // OMTI links (TGT-118); the Xebec reads LINK as a step option.
    let linked = [0x00, 0, 0, 0, 0, 0x01];
    let ini = select(&mut sasi_disk(Omti5000), sasi_host(&linked).command(&TUR));
    assert_eq!(ini.status(), [0x00]);
    let ini = select(&mut sasi_disk(XebecS1410), sasi_host(&linked));
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(ini.sent(Phase::MessageIn), [vec![0x00]]);
}

#[test]
fn sas_11_sas_16_xebec_s1410_and_wd_vendor_commands() {
    use SasiController::*;
    for c in [XebecS1410, Wd1002Shd] {
        let mut t = sasi_disk(c);
        // Sector buffer: write, read back.
        let block: Vec<u8> = (0..512).map(|i| (i * 7) as u8).collect();
        let ini = select(&mut t, sasi_host(&[0x0F, 0, 0, 0, 0, 0]).data(&block));
        assert_eq!(ini.status(), [0x00]);
        let ini = select(&mut t, sasi_host(&[0x10, 0, 0, 0, 0, 0]));
        assert_eq!(ini.data_in(), block);
        // ECC burst length, alternate track, diagnostics, track formats.
        let ini = select(&mut t, sasi_host(&[0x0D, 0, 0, 0, 0, 0]));
        assert_eq!(ini.data_in(), [0x00]);
        let ini = select(
            &mut t,
            sasi_host(&[0x0E, 0, 0, 0x11, 0, 0]).data(&[0, 0, 0x22]),
        );
        assert_eq!(ini.status(), [0x00]);
        for op in [0xE0, 0xE3, 0xE4, 0x05, 0x06, 0x07] {
            assert_eq!(sasi_run(&mut t, &[op, 0, 0, 0, 0, 0]), (vec![0x00], 0x00));
        }
        // FORMAT DRIVE has no data phase, whatever byte 1 holds.
        assert_eq!(sasi_run(&mut t, &[0x04, 0x10, 0, 0, 0, 0]).0, [0x00]);
        // Not in the set: START STOP UNIT.
        assert_eq!(sasi_run(&mut t, &[0x1B, 0, 0, 0, 1, 0]).1, 0x20);
    }
}

#[test]
fn sas_3_initialize_drive_characteristics_limits_the_capacity() {
    use SasiController::*;
    for c in [XebecS1410, Wd1002Shd] {
        let mut t = sasi_disk(c);
        // Until a geometry is set the image decides.
        assert_eq!(sasi_run(&mut t, &read6(BLOCKS as u32 - 1, 1)).0, [0x00]);
        // 2 cylinders, 1 head, 17 sectors per track: 34 blocks.
        let p = [0x00, 0x02, 0x01, 0x00, 0x80, 0x00, 0x40, 0x0B];
        let ini = select(&mut t, sasi_host(&[0x0C, 0, 0, 0, 0, 0]).data(&p));
        assert_eq!(ini.status(), [0x00]);
        assert!(t.unit_mut().take_events().geometry_set);
        let g = t.unit().host_geometry().unwrap();
        assert_eq!((g.cylinders, g.heads, g.sectors), (2, 1, 17));
        assert_eq!(sasi_run(&mut t, &read6(33, 1)).0, [0x00]);
        assert_eq!(sasi_run(&mut t, &read6(34, 1)).1, 0x21);
        assert_eq!(sasi_run(&mut t, &[0x0B, 0, 0, 40, 0, 0]).1, 0x21);
        // Nine heads: the invalid-command code of these controllers, and
        // the geometry stays.
        let bad = [0x00, 0x02, 0x09, 0x00, 0x80, 0x00, 0x40, 0x0B];
        let ini = select(&mut t, sasi_host(&[0x0C, 0, 0, 0, 0, 0]).data(&bad));
        assert_eq!(ini.status(), [0x02]);
        let ini = select(&mut t, sasi_host(&[0x03, 0, 0, 0, 4, 0]));
        assert_eq!(ini.data_in()[0], 0x20);
        assert_eq!(t.unit().host_geometry(), Some(g));
        // A geometry stored with the image applies on the next mount.
        let mut t2 = sasi_disk(c);
        t2.unit_mut().set_host_geometry(Some(g));
        assert_eq!(sasi_run(&mut t2, &read6(34, 1)).1, 0x21);
    }
}

#[test]
fn sas_3_sas_12_s1420_initialize_format_and_read_back() {
    let mut t = sasi_disk(SasiController::XebecS1420);
    // 3 cylinders (cylinder 0 holds the parameters), 1 head, 512 bytes.
    let p = [0x00, 0x03, 0x01, 0x00, 0x02, 0x00, 0x80, 0x00, 0x40, 0x0B];
    let ini = select(&mut t, sasi_host(&[0x11, 0, 0, 0, 0, 0]).data(&p));
    assert_eq!(ini.status(), [0x00]);
    let ini = select(&mut t, sasi_host(&[0x12, 0, 0, 0, 0, 0]));
    assert_eq!(ini.data_in(), p);
    assert_eq!(sasi_run(&mut t, &read6(33, 1)).0, [0x00]);
    assert_eq!(sasi_run(&mut t, &read6(34, 1)).1, 0x21);
    // Sector size code 00b: illegal parameter.
    let mut bad = p;
    bad[4] = 0;
    let ini = select(&mut t, sasi_host(&[0x11, 0, 0, 0, 0, 0]).data(&bad));
    assert_eq!(ini.status(), [0x02]);
    let ini = select(&mut t, sasi_host(&[0x03, 0, 0, 0, 4, 0]));
    assert_eq!(ini.data_in()[0], 0x22);
    // FORMAT TRACKS takes a track count; READ VERIFY checks the address.
    let ini = select(&mut t, sasi_host(&[0x06, 0, 0, 0, 0, 0]).data(&[0, 1]));
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(sasi_run(&mut t, &[0x09, 0, 0, 40, 1, 0]).1, 0x21);
    // 0Ch is reserved on the S1420.
    assert_eq!(sasi_run(&mut t, &[0x0C, 0, 0, 0, 0, 0]).1, 0x20);
}

#[test]
fn sas_3_sas_13_omti_assign_disk_parameters_and_buffer() {
    let mut t = sasi_disk(SasiController::Omti5000);
    // 2 heads, 1 cylinder, 17 sectors per track.
    let p = [9, 0x3C, 0, 1, 0, 0, 0x80, 0, 16, 0];
    let ini = select(&mut t, sasi_host(&[0xC2, 0, 0, 0, 0, 0]).data(&p));
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(sasi_run(&mut t, &read6(33, 1)).0, [0x00]);
    assert_eq!(sasi_run(&mut t, &read6(34, 1)).1, 0x21);
    let block = vec![0x5A; 512];
    select(&mut t, sasi_host(&[0xEF, 0, 0, 0, 0, 0]).data(&block));
    assert_eq!(
        select(&mut t, sasi_host(&[0xEC, 0, 0, 0, 0, 0])).data_in(),
        block
    );
    assert_eq!(sasi_run(&mut t, &[0xC0, 0, 0, 0, 0, 0]).0, [0x00]);
}

#[test]
fn sas_3_sas_17_acb_4000_mode_select_and_sense() {
    let mut t = sasi_disk(SasiController::Acb4000);
    let mut p = [0u8; 22];
    p[3] = 8;
    p[10] = 0x02;
    p[12] = 1;
    p[14] = 2; // 2 cylinders
    p[15] = 1; // 1 head
    let ini = select(&mut t, sasi_host(&[0x15, 0, 0, 0, 22, 0]).data(&p));
    assert_eq!(ini.status(), [0x00]);
    let ini = select(&mut t, sasi_host(&[0x1A, 0, 0, 0, 22, 0]));
    let mut expect = p;
    expect[7] = 34;
    assert_eq!(ini.data_in(), expect);
    let ini = select(&mut t, sasi_host(&[0x1A, 0, 0, 0, 12, 0]));
    assert_eq!(ini.data_in(), expect[..12]);
    // READ CAPACITY reports the geometry's last block.
    let ini = select(&mut t, sasi_host(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.data_in(), [0, 0, 0, 33, 0, 0, 2, 0]);
    // Block size 1000: refused.
    p[10] = 0x03;
    p[11] = 0xE8;
    let ini = select(&mut t, sasi_host(&[0x15, 0, 0, 0, 22, 0]).data(&p));
    assert_eq!(ini.status(), [0x02]);
    // The 1024-byte data buffer.
    let data = vec![0xA5; 1024];
    select(&mut t, sasi_host(&[0x13, 0, 0, 0, 0, 0]).data(&data));
    assert_eq!(
        select(&mut t, sasi_host(&[0x14, 0, 0, 0, 0, 0])).data_in(),
        data
    );
}
