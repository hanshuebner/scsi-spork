//! The RAM disk buffer as a shared region (BCF-48): the board
//! configuration gives it at boot to the RAM disk, the WiFi link or, on
//! the RP2040, the USB network link (WEB-25). The use that gets it places
//! its state, buffers and task futures in it ([`Region`]); its use is
//! counted and logged (OQ-WEB-13).
//!
//! Core 0 decides at boot ([`decide`]); after a change of the board
//! configuration it logs which use gets the region after a restart
//! ([`board_changed`]). The status page and the console read both from
//! here ([`now`], [`next`], [`usb_off`], [`wifi_off`]).

use core::future::Future;
use core::mem::{align_of, size_of};
use core::pin::Pin;
use core::sync::atomic::Ordering;

use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use portable_atomic::AtomicU8;
use spork_config::board::{BoardConfig, Hw, Key, Val};

use crate::textlog::{log_info, log_warn};

/// What holds the region.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Use {
    /// Nothing: `[web] usb` or `[web] enabled` is off, or a module
    /// without WiFi on the RP2350.
    Unused = 0,
    RamDisk = 1,
    Wifi = 2,
    /// The USB network link (RP2040, WEB-25).
    Usb = 3,
}

impl Use {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Use::RamDisk,
            2 => Use::Wifi,
            3 => Use::Usb,
            _ => Use::Unused,
        }
    }

    /// The use in words, for the log and the console.
    pub fn name(self) -> &'static str {
        match self {
            Use::Unused => "nothing",
            Use::RamDisk => "the RAM disk",
            Use::Wifi => "WiFi",
            Use::Usb => "the USB network link",
        }
    }

    /// The use for the status JSON.
    pub fn key(self) -> &'static str {
        match self {
            Use::Unused => "none",
            Use::RamDisk => "ramdisk",
            Use::Wifi => "wifi",
            Use::Usb => "usb",
        }
    }
}

/// Why the region is unused or a link is off, beside the use that holds
/// the region: an index into [`OFF`].
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Off {
    None = 0,
    WebUsb = 1,
    WebEnabled = 2,
    NoModule = 3,
}

const OFF: [&str; 4] = [
    "",
    "turned off in the board settings",
    "the web interface is turned off",
    "this module has no WiFi chip",
];

static NOW: AtomicU8 = AtomicU8::new(0);
static NEXT: AtomicU8 = AtomicU8::new(0);
static NOW_OFF: AtomicU8 = AtomicU8::new(0);
/// The module has a WiFi chip (PLT-010), as [`decide`] was told.
static WIRELESS: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

/// The use the region was given at boot.
pub fn now() -> Use {
    Use::from_u8(NOW.load(Ordering::Relaxed))
}

/// The use the saved board configuration gives the region at the next
/// boot.
pub fn next() -> Use {
    Use::from_u8(NEXT.load(Ordering::Relaxed))
}

/// The region's size in words: "64 KiB".
const SIZE: &str = if cfg!(feature = "rp2040") {
    "64 KiB"
} else {
    "128 KiB"
};

/// The use `board` gives the region, and why a link is off beside it
/// (BCF-48, WEB-25).
fn choose(wireless: bool, board: &BoardConfig, hw: Hw) -> (Use, Off) {
    if board.ramdisk(hw).is_some() {
        return (Use::RamDisk, Off::None);
    }
    if wireless && (board.has_wifi() || cfg!(feature = "rp2350")) {
        return (Use::Wifi, Off::None);
    }
    if cfg!(feature = "rp2350") {
        return (Use::Unused, Off::NoModule);
    }
    let on = |k| !matches!(board.value(k, hw), Some(Val::Bool(false)));
    if !on(Key::WebEnabled) {
        (Use::Unused, Off::WebEnabled)
    } else if !on(Key::WebUsb) {
        (Use::Unused, Off::WebUsb)
    } else {
        (Use::Usb, Off::None)
    }
}

/// Decides at boot which use gets the region and logs why the others
/// do not (BCF-48, BRD-3, WEB-25, WEB-32, WEB-39, NET-3).
pub fn decide(wireless: bool, board: &BoardConfig, hw: Hw) -> Use {
    WIRELESS.store(wireless, Ordering::Relaxed);
    let (u, off) = choose(wireless, board, hw);
    NOW.store(u as u8, Ordering::Relaxed);
    NEXT.store(u as u8, Ordering::Relaxed);
    NOW_OFF.store(off as u8, Ordering::Relaxed);
    let link = board.wifi(hw);
    if !wireless && link.is_some() {
        log_warn!("WiFi off: [wifi] ssid is set, but this module has no WiFi chip");
    }
    if wireless {
        match link {
            None => log_info!("WiFi: no [wifi] ssid on the board"),
            Some(l) if !l.serves_web() => log_info!("WiFi waits for [web] password; chip off"),
            Some(_) => {}
        }
        if u == Use::RamDisk && link.is_some() {
            log_warn!(
                "WiFi off: the RAM disk at SCSI ID {} holds the RAM WiFi needs; \
                 unset ramdisk.id for WiFi (BCF-48)",
                board.ramdisk(hw).map_or(0, |r| r.id)
            );
        }
    }
    match off {
        Off::WebUsb | Off::WebEnabled => {
            log_info!("USB network link off: {}", OFF[off as usize])
        }
        _ => {}
    }
    log_info!("The {} RAM region goes to {}", SIZE, u.name());
    u
}

/// After a change of the board configuration: logs the use the region
/// goes to after a restart when it differs from the one that holds it
/// (BCF-48, WEB-25).
pub fn board_changed(board: &BoardConfig, hw: Hw) {
    let (u, _) = choose(WIRELESS.load(Ordering::Relaxed), board, hw);
    if NEXT.swap(u as u8, Ordering::Relaxed) == u as u8 {
        return;
    }
    if u == now() {
        log_info!("The {} RAM region stays with {}", SIZE, u.name());
    } else {
        log_info!(
            "The {} RAM region goes to {} after a restart; {} holds it now",
            SIZE,
            u.name(),
            now().name()
        );
    }
}

/// Why the USB network link is off (WEB-25); `None` while it runs, and
/// always on the RP2350, whose USB link has RAM of its own.
pub fn usb_off() -> Option<&'static str> {
    if cfg!(feature = "rp2350") {
        return None;
    }
    match now() {
        Use::Usb => None,
        Use::RamDisk => Some("the RAM disk is in use"),
        Use::Wifi => Some("WiFi is in use"),
        Use::Unused => Some(OFF[usize::from(NOW_OFF.load(Ordering::Relaxed))]),
    }
}

/// Why WiFi has no RAM (BCF-48, WEB-25); `None` while WiFi holds the
/// region.
pub fn wifi_off() -> Option<&'static str> {
    if !WIRELESS.load(Ordering::Relaxed) {
        return Some(OFF[Off::NoModule as usize]);
    }
    match now() {
        Use::Wifi => None,
        Use::RamDisk => Some("the RAM disk is in use"),
        Use::Usb => Some("no WiFi network is set; the USB link is in use"),
        Use::Unused => Some("no WiFi network is set"),
    }
}

/// Core 0 has decided at boot which use gets the region and handed it
/// over.
static DECIDED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Marks the region as handed over: the use on core 1 may start.
pub fn decided() {
    DECIDED.signal(());
}

/// Waits until core 0 has handed the region over.
#[cfg(feature = "rp2040")]
pub async fn wait_decided() {
    DECIDED.wait().await;
}

pub struct Region {
    base: *mut u8,
    len: usize,
    used: usize,
    /// Jobs spawned so far.
    jobs: u32,
}

// SAFETY: the region owns its memory; it moves to core 1 once, before
// core 1 places anything in it.
unsafe impl Send for Region {}

impl Region {
    /// A region over `mem`, which nothing else uses from now on.
    pub fn new(mem: &'static mut [u8]) -> Self {
        Self {
            base: mem.as_mut_ptr(),
            len: mem.len(),
            used: 0,
            jobs: 0,
        }
    }

    /// Extends the region by `more`, which directly follows it and which
    /// nothing else uses from now on.
    #[cfg(feature = "rp2040")]
    pub fn extend(&mut self, more: &'static mut [u8]) {
        assert_eq!(
            self.base as usize + self.len,
            more.as_ptr() as usize,
            "RAM region not contiguous"
        );
        self.len += more.len();
    }

    /// Places the value `f` returns in the region. Panics when the region
    /// is full, which the RAM figures of OQ-WEB-13 rule out.
    pub fn take<T>(&mut self, f: impl FnOnce() -> T) -> &'static mut T {
        let at = self.base as usize + self.used;
        let start = at.next_multiple_of(align_of::<T>()) - self.base as usize;
        let end = start + size_of::<T>();
        assert!(end <= self.len, "RAM region full");
        self.used = end;
        // SAFETY: [start, end) lies in the region, is aligned for T and
        // overlaps no earlier placement; the region lives for 'static.
        unsafe {
            let p = self.base.add(start).cast::<T>();
            p.write(f());
            &mut *p
        }
    }

    /// Places a `T` made of zero bytes, written in place so a large value
    /// takes no room on the stack.
    ///
    /// # Safety
    ///
    /// All zero bytes must be a valid `T`.
    pub unsafe fn take_zeroed<T>(&mut self) -> &'static mut T {
        let at = self.base as usize + self.used;
        let start = at.next_multiple_of(align_of::<T>()) - self.base as usize;
        let end = start + size_of::<T>();
        assert!(end <= self.len, "RAM region full");
        self.used = end;
        // SAFETY: as in `take`; the caller vouches for the zero value.
        unsafe {
            let p = self.base.add(start).cast::<T>();
            core::ptr::write_bytes(p, 0, 1);
            &mut *p
        }
    }

    /// The free memory after the last placement as a `T` of the caller,
    /// for a use that ends before the next placement: it stays free.
    ///
    /// # Safety
    ///
    /// Any bytes must be a valid `T`.
    pub unsafe fn scratch<T>(&mut self) -> &mut T {
        let at = self.base as usize + self.used;
        let start = at.next_multiple_of(align_of::<T>()) - self.base as usize;
        assert!(start + size_of::<T>() <= self.len, "RAM region full");
        // SAFETY: the bytes lie in the region after every placement and
        // are aligned for T; the borrow of `self` ends the use before the
        // next placement; the caller vouches for the bytes.
        unsafe { &mut *self.base.add(start).cast::<T>() }
    }

    /// Bytes placed so far, with alignment padding.
    pub fn used(&self) -> usize {
        self.used
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// Places `fut` in the region and runs it in a task of its own.
    pub fn spawn<F: Future<Output = ()> + 'static>(
        &mut self,
        spawner: Spawner,
        fut: impl FnOnce() -> F,
    ) {
        let f: &'static mut F = self.take(fut);
        // SAFETY: the region is never freed and the future never moves out
        // of it, so it stays pinned.
        let job: Job = unsafe { Pin::new_unchecked(f) };
        spawner.spawn(job_task(job, self.jobs).unwrap());
        self.jobs += 1;
    }
}

/// A future placed in the region and pinned there.
type Job = Pin<&'static mut dyn Future<Output = ()>>;

/// Tasks of the use that holds the region: the WiFi link's driver,
/// network stack, HTTP workers, mDNS and NTP client (PLT-192), or the USB
/// network link's NCM runner, network stack, DHCP server, mDNS, HTTP
/// workers and link watch. A spawn beyond them panics on core 1, which
/// takes WiFi and USB down with it.
const JOBS: usize = if cfg!(feature = "rp2040") {
    crate::web::http::WORKERS + 5
} else {
    crate::wifi::HTTP_WORKERS + 4
};

/// Runs one job. The futures live in the region, so the task storage
/// outside it holds only the reference (OQ-WEB-13).
#[embassy_executor::task(pool_size = JOBS)]
async fn job_task(mut job: Job, k: u32) {
    core::future::poll_fn(|cx| {
        crate::core1_mark(0x100 + k);
        let r = job.as_mut().poll(cx);
        crate::core1_mark(0x200 + k);
        r
    })
    .await
}
