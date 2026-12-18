//! The DaynaPORT through the target engine. Test names carry the
//! requirement IDs they cover (docs/requirements/tape-printer-network.md).

use std::cell::RefCell;
use std::rc::Rc;

use scsi_target::Phase;
use scsi_target::mock::{Initiator, select};
use scsi_target::{BusDelays, Target, TargetConfig};
use spork_disk::NoDelay;
use spork_net::scan::ScanList;
use spork_net::{DaynaPort, Entry, Events, Link, Ring};

const MAC: [u8; 6] = [0x00, 0x80, 0x19, 0xC0, 0xFF, 0xEE];

#[derive(Default)]
struct State {
    rx: Ring<20>,
    sent: Vec<Vec<u8>>,
    multicast: Vec<[u8; 6]>,
    scanning: bool,
    scans: u32,
    list: ScanList,
    joined: Option<(Vec<u8>, Vec<u8>, u8)>,
    tx_full: bool,
}

#[derive(Clone, Default)]
struct Mock(Rc<RefCell<State>>);

impl Mock {
    fn receive(&self, frame: &[u8]) {
        self.0.borrow().rx.push_received(frame);
    }
}

impl Link for Mock {
    fn mac(&self) -> [u8; 6] {
        MAC
    }
    fn set_enabled(&mut self, on: bool) {
        self.0.borrow().rx.set_enabled(on);
    }
    fn queued(&self) -> usize {
        self.0.borrow().rx.len()
    }
    fn front(&self) -> Option<&[u8]> {
        // SAFETY: the ring outlives the borrow in these tests; the state
        // is not replaced while a command runs.
        let s = unsafe { &*self.0.as_ptr() };
        s.rx.front()
    }
    fn pop(&mut self) {
        self.0.borrow().rx.pop();
    }
    fn send(&mut self, frame: &[u8]) -> bool {
        let mut s = self.0.borrow_mut();
        if s.tx_full {
            return false;
        }
        s.sent.push(frame.to_vec());
        true
    }
    fn add_multicast(&mut self, mac: [u8; 6]) {
        self.0.borrow_mut().multicast.push(mac);
    }
    fn scan_start(&mut self) -> i8 {
        let mut s = self.0.borrow_mut();
        if s.scanning {
            return -1;
        }
        s.scanning = true;
        s.scans += 1;
        s.list.clear();
        1
    }
    fn scan_running(&self) -> bool {
        self.0.borrow().scanning
    }
    fn scan_results(&self, size: usize, out: &mut [u8]) -> usize {
        self.0.borrow().list.encode(size, out)
    }
    fn info(&self) -> Entry {
        Entry::new(b"lab", [1, 2, 3, 4, 5, 6], -42, 6, true)
    }
    fn join(&mut self, ssid: &[u8], key: &[u8], channel: u8) {
        self.0.borrow_mut().joined = Some((ssid.to_vec(), key.to_vec(), channel));
    }
}

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Events for Log {
    fn parity(&mut self, id: u8) {
        self.0.borrow_mut().push(format!("{id} parity"));
    }
    fn send_dropped(&mut self, id: u8) {
        self.0.borrow_mut().push(format!("{id} dropped"));
    }
}

type Dev = DaynaPort<Mock, [u8; 2048], NoDelay, Log>;

fn device(link: Mock, log: Log) -> Target<Dev> {
    Target::new(
        TargetConfig {
            id: 4,
            sync: None,
            scsi2: false,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        DaynaPort::new(4, link, [0u8; 2048], NoDelay, log),
    )
}

fn run(t: &mut Target<Dev>, cdb: &[u8], out: &[u8]) -> Initiator {
    select(t, Initiator::default().command(cdb).data(out))
}

const GOOD: [u8; 1] = [0];
const CHECK: [u8; 1] = [2];

fn sense(t: &mut Target<Dev>) -> (u8, u8) {
    let r = run(t, &[0x03, 0, 0, 0, 18, 0], &[]);
    let d = r.data_in();
    (d[2] & 0x0f, d[12])
}

fn frame(n: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| n.wrapping_add(i as u8)).collect()
}

#[test]
fn net_17_inquiry_identity() {
    let mut t = device(Mock::default(), Log::default());
    let r = run(&mut t, &[0x12, 0, 0, 0, 36, 0], &[]);
    let d = r.data_in();
    assert_eq!((d[0], d[2]), (0x03, 0x01));
    assert_eq!(&d[8..16], b"Dayna   ");
    assert_eq!(&d[16..32], b"SCSI/Link       ");
    assert_eq!(&d[32..36], b"2.0f");
}

#[test]
fn net_17_unknown_opcodes_good_without_data() {
    let mut t = device(Mock::default(), Log::default());
    for cdb in [
        &[0x00, 0, 0, 0, 0, 0][..],
        &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0][..],
        &[0x0C, 0, 0, 0, 0, 0][..],
        &[0x1A, 0, 0, 0, 0, 0][..],
        &[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][..],
    ] {
        let r = run(&mut t, cdb, &[]);
        assert_eq!(r.status(), GOOD, "{:02x}", cdb[0]);
        assert!(r.data_in().is_empty(), "{:02x}", cdb[0]);
    }
}

#[test]
fn net_18_empty_queue_six_zero_bytes() {
    let mut t = device(Mock::default(), Log::default());
    let r = run(&mut t, &[0x08, 0, 0, 0x05, 0xF4, 0x80], &[]);
    assert_eq!(r.data_in(), vec![0; 6]);
    assert_eq!(r.status(), GOOD);
}

#[test]
fn net_18_allocation_of_one_is_rejected() {
    let mut t = device(Mock::default(), Log::default());
    let r = run(&mut t, &[0x08, 0, 0, 0, 1, 0x80], &[]);
    assert_eq!(r.status(), CHECK);
    assert_eq!(sense(&mut t), (0x05, 0x24));
}

#[test]
fn net_18_polled_read_one_packet_with_header() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    run(&mut t, &[0x0E, 0, 0, 0, 0, 0x80], &[]);
    link.receive(&frame(1, 100));
    link.receive(&frame(2, 100));
    let r = run(&mut t, &[0x08, 0, 0, 0x05, 0xF4, 0x80], &[]);
    let d = r.data_in();
    assert_eq!(&d[..6], &[0, 104, 0, 0, 0, 0]);
    assert_eq!(&d[6..106], &frame(1, 100)[..]);
    assert_eq!(d.len(), 6 + 104);
    // Header and packet in one DATA IN phase, as two transfers.
    assert_eq!(r.sent(Phase::DataIn).len(), 2);
    assert_eq!(link.queued(), 1);
}

#[test]
fn net_18_blind_read_several_packets_within_limits() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    run(&mut t, &[0x0E, 0, 0, 0, 0, 0x80], &[]);
    for n in 0..4 {
        link.receive(&frame(n, 200));
    }
    let r = run(&mut t, &[0x08, 0, 0, 0x18, 0x00, 0xC0], &[]);
    let d = r.data_in();
    // 6144 bytes allocated: packets while total + 1530 fits and below
    // 3060 bytes.
    let mut at = 0;
    let mut packets = 0;
    loop {
        let len = usize::from(u16::from_be_bytes([d[at], d[at + 1]]));
        assert_eq!(len, 204);
        packets += 1;
        let more = d[at + 5] == 0x10;
        at += 6 + len;
        if !more {
            break;
        }
    }
    assert_eq!(at, d.len());
    assert_eq!(packets, 4);
    assert_eq!(link.queued(), 0);
    // A small allocation takes one packet.
    for n in 0..3 {
        link.receive(&frame(n, 200));
    }
    let r = run(&mut t, &[0x08, 0, 0, 0x06, 0x00, 0xC0], &[]);
    assert_eq!(r.data_in()[5], 0);
    assert_eq!(link.queued(), 2);
}

#[test]
fn net_18_blind_read_stops_at_3060_bytes() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    run(&mut t, &[0x0E, 0, 0, 0, 0, 0x80], &[]);
    for n in 0..4 {
        link.receive(&frame(n, 1500));
    }
    let r = run(&mut t, &[0x08, 0, 0, 0xFF, 0xFF, 0xC0], &[]);
    // 3020 bytes after two packets, below 3060: a third follows.
    assert_eq!(r.data_in().len(), 3 * (6 + 1504));
    assert_eq!(link.queued(), 1);
}

#[test]
fn net_19_single_packet_sent_unchanged() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    let f = frame(9, 342);
    let r = run(&mut t, &[0x0A, 0, 0, 0x01, 0x56, 0], &f);
    assert_eq!(r.status(), GOOD);
    assert_eq!(link.0.borrow().sent, vec![f]);
}

#[test]
fn net_19_preambles_until_length_zero() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    let (a, b) = (frame(1, 60), frame(2, 90));
    let mut out = vec![0, 60, 0, 0];
    out.extend(&a);
    out.extend([0, 90, 0, 0]);
    out.extend(&b);
    out.extend([0, 0, 0, 0]);
    let r = run(&mut t, &[0x0A, 0, 0, 0, 0, 0x80], &out);
    assert_eq!(r.status(), GOOD);
    assert_eq!(link.0.borrow().sent, vec![a, b]);
}

#[test]
fn net_19_parity_error_logged_and_good() {
    let link = Mock::default();
    let log = Log::default();
    let mut t = device(link.clone(), log.clone());
    let mut ini = Initiator::default()
        .command(&[0x0A, 0, 0, 0, 64, 0])
        .data(&frame(0, 64));
    ini.data_out_parity_error_at = Some(10);
    let r = select(&mut t, ini);
    assert_eq!(r.status(), GOOD);
    assert_eq!(*log.0.borrow(), vec!["4 parity"]);
    assert_eq!(link.0.borrow().sent.len(), 1);
}

#[test]
fn net_20_mac_and_counters_truncated() {
    let mut t = device(Mock::default(), Log::default());
    let r = run(&mut t, &[0x09, 0, 0, 0, 18, 0], &[]);
    let mut want = MAC.to_vec();
    want.extend([0; 12]);
    assert_eq!(r.data_in(), want);
    let r = run(&mut t, &[0x09, 0, 0, 0, 6, 0], &[]);
    assert_eq!(r.data_in(), MAC.to_vec());
}

#[test]
fn net_22_multicast_address_added() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    let m = [0x09, 0x00, 0x07, 0xff, 0xff, 0xff];
    let r = run(&mut t, &[0x0D, 0, 0, 0, 6, 0], &m);
    assert_eq!(r.status(), GOOD);
    assert_eq!(link.0.borrow().multicast, vec![m]);
}

#[test]
fn net_23_enable_empties_and_disable_stops_queueing() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    link.receive(&frame(1, 60));
    assert_eq!(link.queued(), 0);
    run(&mut t, &[0x0E, 0, 0, 0, 0, 0x80], &[]);
    link.receive(&frame(1, 60));
    assert_eq!(link.queued(), 1);
    run(&mut t, &[0x0E, 0, 0, 0, 0, 0x80], &[]);
    assert_eq!(link.queued(), 0);
    run(&mut t, &[0x0E, 0, 0, 0, 0, 0], &[]);
    link.receive(&frame(1, 60));
    assert_eq!(link.queued(), 0);
}

#[test]
fn net_24_set_mac_ignored() {
    let mut t = device(Mock::default(), Log::default());
    let r = run(
        &mut t,
        &[0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        &[1, 2, 3, 4, 5, 6],
    );
    assert_eq!(r.status(), GOOD);
    let r = run(&mut t, &[0x09, 0, 0, 0, 6, 0], &[]);
    assert_eq!(r.data_in(), MAC.to_vec());
}

#[test]
fn net_31_32_33_scan_complete_and_results() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    assert_eq!(
        run(&mut t, &[0x1C, 0x01, 0, 0, 1, 0], &[]).data_in(),
        vec![1]
    );
    assert_eq!(
        run(&mut t, &[0x1C, 0x01, 0, 0, 1, 0], &[]).data_in(),
        vec![0xFF]
    );
    assert_eq!(
        run(&mut t, &[0x1C, 0x02, 0, 0, 1, 0], &[]).data_in(),
        vec![0]
    );
    let r = run(&mut t, &[0x1C, 0x03, 0, 0x04, 0x00, 0], &[]);
    assert_eq!(r.status(), CHECK);
    assert_eq!(sense(&mut t), (0x05, 0x24));
    {
        let mut s = link.0.borrow_mut();
        s.scanning = false;
        s.list.add(Entry::new(b"lab", [1; 6], -40, 6, true));
    }
    assert_eq!(
        run(&mut t, &[0x1C, 0x02, 0, 0, 1, 0], &[]).data_in(),
        vec![1]
    );
    let d = run(&mut t, &[0x1C, 0x03, 0, 0x04, 0x00, 0], &[]).data_in();
    assert_eq!(&d[..2], &[0, 74]);
    assert_eq!(&d[2..6], b"lab\0");
    let r = run(&mut t, &[0x1C, 0x03, 0, 0, 1, 0], &[]);
    assert_eq!(r.status(), CHECK);
}

#[test]
fn net_35_info_entry() {
    let mut t = device(Mock::default(), Log::default());
    let d = run(&mut t, &[0x1C, 0x04, 0, 0, 76, 0], &[]).data_in();
    assert_eq!(d.len(), 76);
    assert_eq!(&d[..2], &[0, 0x4A]);
    assert_eq!(&d[2..6], b"lab\0");
    assert_eq!(&d[66..72], &[1, 2, 3, 4, 5, 6]);
    assert_eq!(d[74], 1);
}

#[test]
fn net_36_join_terminates_fields_and_checks_length() {
    let link = Mock::default();
    let mut t = device(link.clone(), Log::default());
    let r = run(&mut t, &[0x1C, 0x05, 0, 0, 129, 0], &[]);
    assert_eq!(r.status(), CHECK);
    assert!(r.sent(Phase::DataOut).is_empty());
    assert_eq!(sense(&mut t), (0x05, 0x24));
    let mut p = vec![0u8; 130];
    p[..3].copy_from_slice(b"lab");
    p[64..128].fill(b'a');
    p[128] = 6;
    let r = run(&mut t, &[0x1C, 0x05, 0, 0, 130, 0], &p);
    assert_eq!(r.status(), GOOD);
    assert_eq!(
        link.0.borrow().joined,
        Some((b"lab".to_vec(), vec![b'a'; 64], 6))
    );
    let mut long = vec![b'x'; 130];
    long[33] = 0;
    let r = run(&mut t, &[0x1C, 0x05, 0, 0, 130, 0], &long);
    assert_eq!(r.status(), CHECK);
    assert_eq!(sense(&mut t), (0x05, 0x26));
}

#[test]
fn net_37_unknown_wifi_subcommand_good() {
    let mut t = device(Mock::default(), Log::default());
    let r = run(&mut t, &[0x1C, 0x09, 0, 0, 10, 0], &[]);
    assert_eq!(r.status(), GOOD);
    assert!(r.data_in().is_empty());
}

#[test]
fn net_19_full_transmit_queue_drops_after_waiting() {
    let link = Mock::default();
    let log = Log::default();
    let mut t = device(link.clone(), log.clone());
    link.0.borrow_mut().tx_full = true;
    let r = run(&mut t, &[0x0A, 0, 0, 0, 60, 0], &frame(0, 60));
    assert_eq!(r.status(), GOOD);
    assert_eq!(*log.0.borrow(), vec!["4 dropped"]);
}
