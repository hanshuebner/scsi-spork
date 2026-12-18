//! The link and the log the network device tests share.

#![allow(dead_code, reason = "each test file uses a part")]

use std::cell::RefCell;
use std::rc::Rc;

use spork_net::scan::ScanList;
use spork_net::{Entry, Events, Link, Ring};

pub const MAC: [u8; 6] = [0x00, 0x80, 0x19, 0xC0, 0xFF, 0xEE];

#[derive(Default)]
pub struct State {
    pub rx: Ring<20>,
    pub sent: Vec<Vec<u8>>,
    pub multicast: Vec<[u8; 6]>,
    pub scanning: bool,
    pub scans: u32,
    pub list: ScanList,
    pub joined: Option<(Vec<u8>, Vec<u8>, u8)>,
    pub tx_full: bool,
}

#[derive(Clone, Default)]
pub struct Mock(pub Rc<RefCell<State>>);

impl Mock {
    pub fn receive(&self, frame: &[u8]) {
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
pub struct Log(pub Rc<RefCell<Vec<String>>>);

impl Events for Log {
    fn parity(&mut self, id: u8) {
        self.0.borrow_mut().push(format!("{id} parity"));
    }
    fn send_dropped(&mut self, id: u8) {
        self.0.borrow_mut().push(format!("{id} dropped"));
    }
}
