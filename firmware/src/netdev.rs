//! The network device (NET-, RP2350): the DaynaPORT on the SCSI bus of
//! core 0 and the WiFi link of core 1, which share the chip's MAC address
//! with the board's own network stack (NET-51).
//!
//! The rings of received and sent frames lie in the WiFi region, which
//! both cores reach; core 1 places them there when WiFi starts
//! ([`place_rings`]), and its driver tap (`wifi::tap`) fills one and
//! empties the other. Until then the device has nothing to receive and
//! drops what the host sends. The
//! scan, the join and the multicast filter go through the station link's
//! requests.

use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, Ordering};

use embassy_sync::waitqueue::AtomicWaker;
use spork_net::scan::ScanList;
use spork_net::{Entry, Ring};

use crate::textlog::log_info;
use crate::web::CsCell;
use crate::wifi::link as wl;

/// The frames between the host and the chip.
pub struct Rings {
    /// Received frames for the host (NET-15).
    pub rx: Ring<20>,
    /// Frames the host sent, waiting for the chip.
    pub tx: Ring<4>,
}

static RINGS: AtomicPtr<Rings> = AtomicPtr::new(core::ptr::null_mut());
/// The host enabled reception before the rings were placed (NET-23).
static ENABLE_LATER: AtomicBool = AtomicBool::new(false);

/// Core 1: the rings in the WiFi region.
pub fn place_rings(region: &mut crate::region::Region) {
    // SAFETY: zero counters, a disabled ring and zero slots are a valid
    // empty ring.
    let r: &'static mut Rings = unsafe { region.take_zeroed() };
    r.rx.set_enabled(ENABLE_LATER.load(Ordering::Relaxed));
    RINGS.store(r, Ordering::Release);
}

/// The rings, once core 1 placed them.
pub fn rings() -> Option<&'static Rings> {
    // SAFETY: set once to a placement that lives for 'static.
    unsafe { RINGS.load(Ordering::Acquire).as_ref() }
}
/// Wakes core 1's network runner when [`TX`] has a frame.
pub static TX_WAKER: AtomicWaker = AtomicWaker::new();

/// A network device is served (NET-55: at most one).
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Multicast addresses the host added (NET-22): `GROUP_COUNT` entries of
/// two words each. Core 0 writes an entry, then the count; core 1 reads.
const GROUPS: usize = 8;
static GROUP_WORDS: [AtomicU32; 2 * GROUPS] = [const { AtomicU32::new(0) }; 2 * GROUPS];
static GROUP_COUNT: AtomicU8 = AtomicU8::new(0);

/// A scan the host started runs (NET-31, NET-32).
static SCANNING: AtomicBool = AtomicBool::new(false);
/// The host's list of the last scan (NET-34).
static SCAN_LIST: CsCell<ScanList> = CsCell::new(ScanList::new());

/// Registers the network device at boot; `false` when one is served
/// already (NET-55).
pub fn register() -> bool {
    if ACTIVE.swap(true, Ordering::Relaxed) {
        return false;
    }
    // A card loaded after WiFi started: the rings, the MAC address and
    // the chip's start come with the next restart.
    if crate::wifi::READY.load(Ordering::Relaxed) && rings().is_none() {
        log_info!("Network device: WiFi started without it; it works after a restart");
    }
    true
}

/// The targets are made anew (a card change or a reload).
pub fn release() {
    ACTIVE.store(false, Ordering::Relaxed);
}

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// The default MAC address of NET-9: the DaynaPORT OUI with bytes 3 to 5
/// of the board's unique ID when all three are non-zero.
pub fn default_mac() -> [u8; 6] {
    let id = crate::bcf::UNIQUE_ID.load(Ordering::Relaxed).to_be_bytes();
    if id[3..6].iter().all(|&b| b != 0) {
        [0x00, 0x80, 0x19, id[3], id[4], id[5]]
    } else {
        [0x00, 0x80, 0x19, 0xC0, 0xFF, 0xEE]
    }
}

/// The MAC address the chip joins with: `[wifi] mac-address`, else the
/// default of NET-9 while a network device is served (NET-3), else the
/// chip's own.
pub fn effective_mac(setting: Option<[u8; 6]>) -> Option<[u8; 6]> {
    setting.or_else(|| active().then(default_mac))
}

fn group(i: usize) -> [u8; 6] {
    let hi = GROUP_WORDS[2 * i].load(Ordering::Relaxed).to_be_bytes();
    let lo = GROUP_WORDS[2 * i + 1].load(Ordering::Relaxed).to_be_bytes();
    [hi[2], hi[3], lo[0], lo[1], lo[2], lo[3]]
}

/// The multicast addresses the host added (NET-22).
pub fn host_groups() -> impl Iterator<Item = [u8; 6]> {
    (0..usize::from(GROUP_COUNT.load(Ordering::Acquire)).min(GROUPS)).map(group)
}

pub fn host_group(m: &[u8; 6]) -> bool {
    host_groups().any(|g| g == *m)
}

/// Core 1, after a scan: the host's list from the networks found.
pub fn scanned(found: &wl::Networks) {
    if !SCANNING.load(Ordering::Relaxed) {
        return;
    }
    SCAN_LIST.with(|l| {
        l.clear();
        for f in found {
            l.add(Entry::new(
                &f.ssid[..usize::from(f.len)],
                f.bssid,
                f.rssi.clamp(-128, 127) as i8,
                f.channel,
                f.protected,
            ));
        }
    });
    SCANNING.store(false, Ordering::Relaxed);
}

/// The DaynaPORT's view of the WiFi link.
pub struct WifiLink {
    mac: [u8; 6],
}

impl WifiLink {
    /// For the device registered with [`register`].
    pub fn new() -> Self {
        let setting = crate::wifi::link(crate::bcf::board(), crate::HW).mac;
        WifiLink {
            mac: effective_mac(setting).unwrap_or_else(default_mac),
        }
    }
}

impl spork_net::Link for WifiLink {
    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn set_enabled(&mut self, on: bool) {
        ENABLE_LATER.store(on, Ordering::Relaxed);
        if let Some(r) = rings() {
            r.rx.set_enabled(on);
        }
    }

    fn queued(&self) -> usize {
        rings().map_or(0, |r| r.rx.len())
    }

    fn front(&self) -> Option<&[u8]> {
        rings()?.rx.front()
    }

    fn pop(&mut self) {
        if let Some(r) = rings() {
            r.rx.pop();
        }
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        // Without WiFi the frame has nowhere to go.
        let Some(r) = rings() else { return true };
        let queued = r.tx.push(frame);
        if queued {
            TX_WAKER.wake();
        }
        queued
    }

    fn add_multicast(&mut self, mac: [u8; 6]) {
        if host_group(&mac) {
            return;
        }
        let n = usize::from(GROUP_COUNT.load(Ordering::Relaxed));
        if n >= GROUPS {
            log_info!("Network device: no room for another multicast address");
            return;
        }
        GROUP_WORDS[2 * n].store(
            u32::from_be_bytes([0, 0, mac[0], mac[1]]),
            Ordering::Relaxed,
        );
        GROUP_WORDS[2 * n + 1].store(
            u32::from_be_bytes([mac[2], mac[3], mac[4], mac[5]]),
            Ordering::Relaxed,
        );
        GROUP_COUNT.store(n as u8 + 1, Ordering::Release);
        wl::GROUPS_CHANGED.signal(());
    }

    fn scan_start(&mut self) -> i8 {
        if SCANNING.load(Ordering::Relaxed) || !crate::wifi::READY.load(Ordering::Relaxed) {
            return -1;
        }
        SCAN_LIST.with(ScanList::clear);
        SCANNING.store(true, Ordering::Relaxed);
        wl::START.signal(());
        wl::SCAN.signal(());
        1
    }

    fn scan_running(&self) -> bool {
        SCANNING.load(Ordering::Relaxed)
    }

    fn scan_results(&self, size: usize, out: &mut [u8]) -> usize {
        SCAN_LIST.with(|l| l.encode(size, out))
    }

    fn info(&self) -> Entry {
        let ssid = wl::CURRENT.with(|c| c.clone());
        let (bssid, channel) = wl::with_networks(|n| {
            n.iter()
                .find(|f| f.ssid[..usize::from(f.len)] == *ssid.as_bytes())
                .map_or(([0; 6], 0), |f| (f.bssid, f.channel))
        })
        .unwrap_or(([0; 6], 0));
        let joined = wl::STATE.load(Ordering::Relaxed) == 2;
        Entry::new(
            ssid.as_bytes(),
            bssid,
            wl::RSSI.load(Ordering::Relaxed).clamp(-128, 127) as i8,
            channel,
            joined && wl::SECURED.load(Ordering::Relaxed),
        )
    }

    fn join(&mut self, ssid: &[u8], key: &[u8], _channel: u8) {
        let security = crate::wifi::link(crate::bcf::board(), crate::HW).security;
        wl::START.signal(());
        let asked = wl::request_join(|j| {
            j.ssid.clear();
            j.passphrase.clear();
            let _ = j.ssid.push_str(core::str::from_utf8(ssid).unwrap_or(""));
            let _ = j
                .passphrase
                .push_str(core::str::from_utf8(key).unwrap_or(""));
            j.security = security;
        });
        if !asked {
            log_info!("Network device: JOIN while WiFi has not started");
        }
    }
}

/// The DaynaPORT's log lines.
pub struct NetLog;

impl spork_net::Events for NetLog {
    fn parity(&mut self, id: u8) {
        log_info!(
            "SCSI ID {}: network device: parity error in a sent frame",
            id
        );
    }

    fn send_dropped(&mut self, id: u8) {
        log_info!(
            "SCSI ID {}: network device: send queue full, frame dropped",
            id
        );
    }

    fn enabled(&mut self, id: u8, on: bool) {
        log_info!(
            "SCSI ID {}: network device {}",
            id,
            if on { "enabled" } else { "disabled" }
        );
    }

    fn join(&mut self, id: u8, ssid: &[u8]) {
        log_info!(
            "SCSI ID {}: network device asks to join \"{}\"",
            id,
            core::str::from_utf8(ssid).unwrap_or("?")
        );
    }
}
