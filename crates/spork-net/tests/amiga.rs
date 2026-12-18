//! The Amiga network device through the target engine. Test names carry
//! the requirement IDs they cover
//! (docs/requirements/tape-printer-network.md).

mod common;

use common::{Log, MAC, Mock};
use scsi_target::Phase;
use scsi_target::mock::{Initiator, select};
use scsi_target::{BusDelays, Target, TargetConfig};
use spork_disk::NoDelay;
use spork_net::{AmigaNet, Link, NetDevice};

const FIRMWARE: &[u8] = b"spork Pico2W 261218";

type Dev = NetDevice<Mock, [u8; 4096], NoDelay, Log>;

fn device(link: Mock, log: Log) -> Target<Dev> {
    Target::new(
        TargetConfig {
            id: 4,
            sync: None,
            scsi2: false,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        NetDevice::Amiga(AmigaNet::new(4, link, [0u8; 4096], NoDelay, log, FIRMWARE)),
    )
}

fn run(t: &mut Target<Dev>, cdb: &[u8], out: &[u8]) -> Initiator {
    select(t, Initiator::default().command(cdb).data(out))
}

const GOOD: [u8; 1] = [0];
const CHECK: [u8; 1] = [2];

fn sense(t: &mut Target<Dev>) -> (u8, u8) {
    let d = run(t, &[0x03, 0, 0, 0, 18, 0], &[]).data_in();
    (d[2] & 0x0f, d[12])
}

fn frame(n: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| n.wrapping_add(i as u8)).collect()
}

/// An enabled device with `frames` received.
fn with_frames(frames: &[Vec<u8>]) -> (Target<Dev>, Mock) {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    run(&mut t, &[0x0E, 0, 0, 0, 0, 0x80], &[]);
    for f in frames {
        link.receive(f);
    }
    (t, link)
}

#[test]
fn net_40_inquiry_identity_with_firmware_identification() {
    let mut t = device(Mock::default(), Log::default());
    let d = run(&mut t, &[0x12, 0, 0, 0, 56, 0], &[]).data_in();
    assert_eq!((d[0], d[2]), (0x03, 0x01));
    assert_eq!(&d[8..16], b"AmigaNET");
    assert_eq!(&d[16..32], b"SCSI/Link       ");
    assert_eq!(&d[32..36], b"1.0f");
    assert_eq!(&d[36..36 + FIRMWARE.len()], FIRMWARE);
    assert!(d[36 + FIRMWARE.len()..56].iter().all(|&b| b == 0));
}

#[test]
fn net_40_unknown_opcodes_go_to_the_generic_handlers() {
    let mut t = device(Mock::default(), Log::default());
    assert_eq!(run(&mut t, &[0x00, 0, 0, 0, 0, 0], &[]).status(), GOOD);
    let r = run(&mut t, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], &[]);
    assert_eq!(r.status(), CHECK);
    assert_eq!(sense(&mut t), (0x05, 0x20));
    // 1Ah is the device's: GOOD without data (NET-44).
    let r = run(&mut t, &[0x1A, 0, 0, 0, 36, 0], &[]);
    assert_eq!(r.status(), GOOD);
    assert!(r.data_in().is_empty());
}

#[test]
fn net_41_small_allocation_rejected() {
    let mut t = device(Mock::default(), Log::default());
    let r = run(&mut t, &[0x08, 0, 0, 0x05, 0xEF, 0], &[]);
    assert_eq!(r.status(), CHECK);
    assert_eq!(sense(&mut t), (0x05, 0x24));
}

#[test]
fn net_41_non_batch_empty_and_one_packet() {
    let (mut t, link) = with_frames(&[]);
    let r = run(&mut t, &[0x08, 0, 0, 0x06, 0x00, 0], &[]);
    assert_eq!(r.data_in(), vec![0; 6]);
    link.receive(&frame(1, 100));
    link.receive(&frame(2, 100));
    let r = run(&mut t, &[0x08, 0, 0, 0x06, 0x00, 0], &[]);
    let d = r.data_in();
    // Length with the CRC, 10h: more queued; header, then the packet.
    assert_eq!(&d[..6], &[0, 104, 0, 0, 0, 0x10]);
    assert_eq!(&d[6..106], &frame(1, 100)[..]);
    assert_eq!(d.len(), 6 + 104);
    assert_eq!(r.sent(Phase::DataIn).len(), 2);
    let d = run(&mut t, &[0x08, 0, 0, 0x06, 0x00, 0], &[]).data_in();
    assert_eq!(d[5], 0);
    assert_eq!(link.queued(), 0);
}

#[test]
fn net_41_non_batch_length_at_least_64() {
    let (mut t, _) = with_frames(&[frame(3, 20)]);
    let d = run(&mut t, &[0x08, 0, 0, 0x06, 0x00, 0], &[]).data_in();
    // Padded to 60 with the CRC: 64 bytes.
    assert_eq!(&d[..2], &[0, 64]);
    assert_eq!(d.len(), 6 + 64);
}

#[test]
fn net_41_batch_packets_without_crc() {
    let (mut t, link) = with_frames(&[frame(1, 100), frame(2, 200), frame(3, 300)]);
    let r = run(&mut t, &[0x08, 0, 0x40, 0x06, 0x00, 0], &[]);
    let d = r.data_in();
    assert_eq!(r.sent(Phase::DataIn).len(), 1);
    assert_eq!(&d[..4], &[0, 3, 0, 0]);
    let mut at = 4;
    for (n, len) in [(1u8, 100usize), (2, 200), (3, 300)] {
        assert_eq!(usize::from(u16::from_be_bytes([d[at], d[at + 1]])), len);
        assert_eq!(&d[at + 2..at + 2 + len], &frame(n, len)[..]);
        at += 2 + len;
    }
    assert_eq!(at, d.len());
    assert_eq!(link.queued(), 0);
    let d = run(&mut t, &[0x08, 0, 0x40, 0x06, 0x00, 0], &[]).data_in();
    assert_eq!(d, vec![0; 4]);
}

#[test]
fn net_41_batch_stops_at_the_allocation_and_says_more_remain() {
    let (mut t, link) = with_frames(&[frame(1, 1000), frame(2, 1000)]);
    // 1600 bytes: 4 + 2 + 1000 fit, the second does not.
    let d = run(&mut t, &[0x08, 0, 0x40, 0x06, 0x40, 0], &[]).data_in();
    assert_eq!(&d[..4], &[0, 1, 1, 0]);
    assert_eq!(d.len(), 4 + 2 + 1000);
    assert_eq!(link.queued(), 1);
}

#[test]
fn net_42_alternate_read_in_one_transfer_padded() {
    let (mut t, _) = with_frames(&[frame(1, 100)]);
    // A8h: padded to 90 + a multiple of 24 bytes.
    let r = run(&mut t, &[0x1C, 0x08, 0xA8, 0x06, 0x00, 0], &[]);
    let d = r.data_in();
    assert_eq!(r.sent(Phase::DataIn).len(), 1);
    assert_eq!(&d[..2], &[0, 104]);
    assert_eq!(d.len(), 90 + 24); // 110 bytes of data
    assert!(d[110..].iter().all(|&b| b == 0));
    // An empty queue: 6 zero bytes padded to 90.
    let d = run(&mut t, &[0x1C, 0x08, 0xA8, 0x06, 0x00, 0], &[]).data_in();
    assert_eq!(d, vec![0; 90]);
    // Without A8h: no padding.
    let d = run(&mut t, &[0x1C, 0x08, 0x00, 0x06, 0x00, 0], &[]).data_in();
    assert_eq!(d, vec![0; 6]);
}

#[test]
fn net_43_non_batch_write_one_frame() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    let f = frame(9, 300);
    let r = run(&mut t, &[0x0A, 0, 0, 0x01, 0x2C, 0], &f);
    assert_eq!(r.status(), GOOD);
    assert_eq!(link.0.borrow().sent, vec![f]);
}

#[test]
fn net_43_batch_write_packets_and_inconsistency() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    let (a, b) = (frame(1, 60), frame(2, 90));
    let mut out = vec![0, 2];
    for f in [&a, &b] {
        out.extend((f.len() as u16).to_be_bytes());
        out.extend(f);
    }
    let n = out.len() as u16;
    let r = run(&mut t, &[0x0A, 0, 0x40, (n >> 8) as u8, n as u8, 0], &out);
    assert_eq!(r.status(), GOOD);
    assert_eq!(link.0.borrow().sent, vec![a.clone(), b]);
    // The second length runs past the data: the first goes, the rest is
    // received and dropped.
    let mut out = vec![0, 2, 0, 60];
    out.extend(&a);
    out.extend([0x05, 0xDC, 1, 2, 3]);
    let n = out.len() as u16;
    let r = run(&mut t, &[0x0A, 0, 0x40, (n >> 8) as u8, n as u8, 0], &out);
    assert_eq!(r.status(), GOOD);
    assert_eq!(link.0.borrow().sent.len(), 3);
    // Fewer than 4 bytes: rejected before the data phase.
    let r = run(&mut t, &[0x0A, 0, 0x40, 0, 3, 0], &[]);
    assert_eq!(r.status(), CHECK);
    assert_eq!(sense(&mut t), (0x05, 0x24));
}

#[test]
fn net_44_mac_and_limits() {
    let mut t = device(Mock::default(), Log::default());
    let d = run(&mut t, &[0x1C, 0x09, 0, 0, 6, 0], &[]).data_in();
    assert_eq!(d, MAC.to_vec());
    let d = run(&mut t, &[0x1C, 0x0B, 0, 0, 12, 0], &[]).data_in();
    assert_eq!(&d[..2], &4096u16.to_be_bytes());
    assert_eq!(&d[2..4], &[0, 16]);
    assert_eq!(&d[4..6], &[0, 0]);
    assert_eq!(&d[6..12], &MAC);
}

#[test]
fn net_44_wifi_subcommands_shared() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    assert_eq!(
        run(&mut t, &[0x1C, 0x01, 0, 0, 1, 0], &[]).data_in(),
        vec![1]
    );
    assert_eq!(
        run(&mut t, &[0x1C, 0x02, 0, 0, 1, 0], &[]).data_in(),
        vec![0]
    );
    let d = run(&mut t, &[0x1C, 0x04, 0, 0, 76, 0], &[]).data_in();
    assert_eq!(&d[..2], &[0, 0x4A]);
    let mut p = vec![0u8; 130];
    p[..3].copy_from_slice(b"lab");
    assert_eq!(run(&mut t, &[0x1C, 0x05, 0, 0, 130, 0], &p).status(), GOOD);
    assert_eq!(
        link.0.borrow().joined.as_ref().map(|j| j.0.clone()),
        Some(b"lab".to_vec())
    );
    assert_eq!(run(&mut t, &[0x1C, 0x0F, 0, 0, 4, 0], &[]).status(), GOOD);
}

#[test]
fn net_44_enable_and_multicast_as_dayna() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    assert_eq!(run(&mut t, &[0x0E, 0, 0, 0, 0, 0x80], &[]).status(), GOOD);
    link.receive(&frame(1, 60));
    assert_eq!(link.queued(), 1);
    let m = [0x01, 0x00, 0x5e, 0, 0, 0x09];
    assert_eq!(run(&mut t, &[0x0D, 0, 0, 0, 6, 0], &m).status(), GOOD);
    assert_eq!(link.0.borrow().multicast, vec![m]);
}
