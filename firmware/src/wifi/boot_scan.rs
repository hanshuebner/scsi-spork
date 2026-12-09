//! RP2040: the start-up WiFi scan (WEB-155a, PLT-162). On a W module
//! whose RAM region goes to the USB network link, core 0 loads the gSPI
//! program and hands the chip's pins with a part of the region to core 1
//! before it starts the card ([`prepare`]). Core 1 loads the chip's
//! firmware, scans once, keeps the networks in [`List`] and powers the
//! chip down ([`task`]); then the USB link takes the whole region
//! ([`wait`], [`give_back`]). Core 0 never waits for it.
//!
//! The scan's state and futures live in the region; the list keeps the
//! region's last bytes, which the USB link leaves alone.

use core::pin::Pin;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

use cyw43::{A4, Aligned, ScanOptions, ScanType};
use cyw43_pio::{DEFAULT_CLOCK_DIVIDER, PioSpi};
use embassy_futures::select::{Either, select};
use embassy_rp::gpio::{Level, Output};
use embassy_rp::peripherals::PIO0;
use embassy_rp::pio::Common;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, with_timeout};
use spork_web::wifi::{BootScan, Net, Security};

use super::Parts;
use super::radio::Spi;
use crate::region::Region;
use crate::web::{CsCell, note};

/// The networks the start-up scan found, in 1 KiB.
pub type List = BootScan<1024>;
/// Bytes at the end of the region the list keeps.
pub const LIST_BYTES: usize = size_of::<List>().next_multiple_of(8);
/// Longest start-up scan, from the chip's power-up to the last result.
const BOUND: Duration = Duration::from_secs(3);

/// What core 0 hands to core 1.
struct Prepared {
    pwr: Output<'static>,
    spi: Spi,
    work: &'static mut [u8],
    list: &'static mut [u8],
}

// SAFETY: core 0 builds the value and never touches it again; core 1
// takes it once in `task`.
unsafe impl Send for Prepared {}

static PREPARED: CsCell<Option<Prepared>> = CsCell::new(None);
/// Core 0 prepared a scan; set before it hands the region over.
static WANTED: AtomicBool = AtomicBool::new(false);
static GO: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static DONE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// The scan's working memory, back from core 1's scan for the USB link.
static BACK: CsCell<Option<&'static mut [u8]>> = CsCell::new(None);
/// The list, once the scan has ended with a result; read-only from then
/// on.
static LIST: AtomicPtr<List> = AtomicPtr::new(core::ptr::null_mut());
/// The chip started and the scan began.
static SCANNING: AtomicBool = AtomicBool::new(false);
/// Results the scan delivered, with each network's repeats.
static RESULTS: AtomicU32 = AtomicU32::new(0);

/// Loads the gSPI program into PIO 0 state machine 3 and hands the chip
/// with `work` and `list` to core 1, which scans in [`task`]. Core 0
/// calls it once at boot; the chip stays off until core 1 starts it.
#[inline(never)]
pub fn prepare(
    common: &mut Common<'static, PIO0>,
    parts: Parts,
    work: &'static mut [u8],
    list: &'static mut [u8],
) {
    let pwr = Output::new(parts.pwr, Level::Low);
    let cs = Output::new(parts.cs, Level::High);
    let spi = Spi::new(PioSpi::new(
        common,
        parts.sm,
        DEFAULT_CLOCK_DIVIDER,
        parts.irq,
        cs,
        parts.dio,
        parts.clk,
        parts.dma,
    ));
    PREPARED.with(|p| {
        *p = Some(Prepared {
            pwr,
            spi,
            work,
            list,
        })
    });
    WANTED.store(true, Ordering::Relaxed);
    GO.signal(());
}

/// Waits until the start-up scan has ended, at once when there is none.
pub async fn wait() {
    if WANTED.load(Ordering::Relaxed) {
        DONE.wait().await;
    }
}

/// The scan's working memory, which directly follows the part of the
/// region core 0 handed to the USB link; `None` without a scan.
pub fn give_back() -> Option<&'static mut [u8]> {
    BACK.with(|b| b.take())
}

/// The networks of the start-up scan; `None` without a result.
pub fn list() -> Option<&'static List> {
    let p = LIST.load(Ordering::Acquire);
    // SAFETY: published once after the scan, never written again.
    (!p.is_null()).then(|| unsafe { &*p })
}

/// The chip's files read through the XIP alias that does not allocate
/// cache lines, so loading them leaves the cache to the code of both
/// cores.
fn no_alloc<const N: usize>(a: &'static Aligned<A4, [u8; N]>) -> &'static Aligned<A4, [u8]> {
    const XIP_NOALLOC: usize = 0x0100_0000;
    let p = (core::ptr::from_ref(a) as usize + XIP_NOALLOC) as *const u8;
    // SAFETY: the alias reads the same flash bytes, which never change
    // while the firmware runs; the alignment is that of `a`.
    unsafe { &*(core::ptr::slice_from_raw_parts(p, N) as *const Aligned<A4, [u8]>) }
}

/// Runs the start-up scan on core 1 once core 0 has prepared it, then
/// powers the chip down and hands the working memory back.
#[embassy_executor::task]
pub async fn task() {
    GO.wait().await;
    let Some(p) = PREPARED.with(|p| p.take()) else {
        return;
    };
    let started = Instant::now();
    let (work_at, work_len) = (p.work.as_mut_ptr(), p.work.len());
    let mut region = Region::new(p.work);
    let list: *mut List = Region::new(p.list).take(List::new);
    let state = region.take(cyw43::State::new);
    // SAFETY: zero bytes are a valid buffer.
    let buf = unsafe { region.take_zeroed::<Aligned<A4, [u8; spork_inflate::BLOCK]>>() };
    let scan: *mut _ = region.take(|| run(state, p.pwr, p.spi, list, buf));
    let used = region.used();
    // SAFETY: the future stays in the region until it is dropped in
    // place below, so it is pinned.
    let ended = with_timeout(BOUND, unsafe { Pin::new_unchecked(&mut *scan) }).await;
    // Dropping the driver returns WL_ON to its reset state, input with
    // pull-down, which powers the chip down (WEB-39), and stops state
    // machine 3.
    // SAFETY: the future is not polled again and nothing refers to it.
    unsafe { core::ptr::drop_in_place(scan) };
    let ms = started.elapsed().as_millis();
    if SCANNING.load(Ordering::Relaxed) {
        // SAFETY: the scan that wrote the list has ended.
        let n = unsafe { &*list }.len();
        LIST.store(list, Ordering::Release);
        note(format_args!(
            "WiFi: start-up scan found {} networks ({} results) in {} ms{}, scan status {}; \
             chip off ({} bytes of the region)",
            n,
            RESULTS.load(Ordering::Relaxed),
            ms,
            if ended.is_err() { ", cut at 3 s" } else { "" },
            cyw43::SCAN_STATUS.load(Ordering::Relaxed),
            used
        ));
    } else {
        note(format_args!(
            "WiFi: start-up scan without a result: {} after {} ms; chip off",
            match ended {
                Ok(Err(why)) => why,
                _ => "the chip did not start within 3 s",
            },
            ms
        ));
    }
    // SAFETY: the working memory is the slice `prepare` handed over;
    // nothing in it is used any more.
    BACK.with(|b| *b = Some(unsafe { core::slice::from_raw_parts_mut(work_at, work_len) }));
    DONE.signal(());
}

/// Starts the chip, scans and records each network in `list`.
async fn run(
    state: &'static mut cyw43::State,
    pwr: Output<'static>,
    spi: Spi,
    list: *mut List,
    buf: &'static mut Aligned<A4, [u8; spork_inflate::BLOCK]>,
) -> Result<(), &'static str> {
    cyw43::set_ie_summary(spork_web::wifi::ie_summary);
    let mut fw = super::link::Packed::new(no_alloc(&super::link::FW), buf);
    let nvram = no_alloc(&super::link::NVRAM);
    let (_device, mut control, runner) = cyw43::new(state, pwr, spi, &mut fw, nvram)
        .await
        .map_err(|()| "the chip did not start")?;
    let scan = async {
        control
            .init(&super::link::CLM[..])
            .await
            .map_err(|()| "the chip's configuration failed")?;
        SCANNING.store(true, Ordering::Relaxed);
        // The chip listens for beacons on each channel; an active scan
        // right after `init` ends at once without results (measured on a
        // Pico W).
        let mut opts = ScanOptions::default();
        opts.scan_type = ScanType::Passive;
        let mut scanner = control.scan(opts).await;
        while let Some((b, ies)) = scanner.next_with_summary().await {
            let protected = b.capability & 0x0010 != 0;
            let net = Net {
                ssid: &b.ssid[..usize::from(b.ssid_len).min(32)],
                rssi: b.rssi.clamp(-128, 127) as i8,
                channel: (b.chanspec & 0xff) as u8,
                protected,
                security: Security::of(ies, protected),
            };
            RESULTS.store(RESULTS.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
            // SAFETY: the list is this scan's until it ends.
            unsafe { &mut *list }.add(net);
        }
        Ok(())
    };
    match select(runner.run(), scan).await {
        Either::First(never) => never,
        Either::Second(r) => r,
    }
}
