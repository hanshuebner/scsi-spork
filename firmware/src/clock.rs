//! The time of day (PLT-190 to PLT-199): the clock of `spork-time` next
//! to the monotonic count, set by the browser (PLT-191a) or estimated
//! from the SD card (PLT-191b), the time zone of the board configuration
//! (PLT-197), and the stamps of the files the board writes (PLT-198).
//! Both cores read it; it changes in critical sections.

use core::cell::{Cell, RefCell};

use critical_section::Mutex;
use embassy_time::Instant;
use portable_atomic::{AtomicBool, Ordering};
use spork_config::board::BoardConfig;
use spork_fs::{BlockDevice, NAME_BUF_LEN, Volume};
use spork_time::{Clock, DateTime, FatStamp, IsoUtc, Outcome, Source, Tz};

use crate::textlog::log_info;

static CLOCK: Mutex<Cell<Clock>> = Mutex::new(Cell::new(Clock::new()));
static ZONE: Mutex<Cell<Tz>> = Mutex::new(Cell::new(Tz::UTC));
/// `[time] ntp-servers` as kept (PLT-192), and a count of its changes:
/// a new list starts a new NTP round at once (BCF-55).
static NTP_SERVERS: Mutex<RefCell<(u32, heapless::Vec<u8, 64>)>> =
    Mutex::new(RefCell::new((0, heapless::Vec::new())));
static FROM_BROWSER: AtomicBool = AtomicBool::new(true);

/// The firmware's commit time, the floor of the estimate (PLT-191b).
const COMMIT_SECONDS: i64 = parse_seconds(env!("SPORK_COMMIT_TIME"));

const fn parse_seconds(s: &str) -> i64 {
    let b = s.as_bytes();
    let mut v = 0i64;
    let mut i = 0;
    while i < b.len() {
        v = v * 10 + (b[i] - b'0') as i64;
        i += 1;
    }
    v
}

/// Takes the time settings of the board configuration: the time zone,
/// browser time and the time of day in log lines.
pub fn configure(c: &BoardConfig) {
    let tz = c.time_zone();
    critical_section::with(|cs| ZONE.borrow(cs).set(tz));
    let servers: &[u8] = match c.get(spork_config::board::Key::TimeNtpServers) {
        Some(spork_config::board::Val::Str(s)) => s,
        _ => b"",
    };
    critical_section::with(|cs| {
        let mut n = NTP_SERVERS.borrow_ref_mut(cs);
        if n.1.as_slice() != servers {
            n.1.clear();
            let _ = n.1.extend_from_slice(servers);
            n.0 = n.0.wrapping_add(1);
        }
    });
    FROM_BROWSER.store(c.time_from_browser(crate::HW), Ordering::Relaxed);
    spork_log::set_time_of_day(c.log_time_of_day(crate::HW));
}

/// The count of changes of `[time] ntp-servers` (BCF-55).
pub fn ntp_generation() -> u32 {
    critical_section::with(|cs| NTP_SERVERS.borrow_ref(cs).0)
}

/// Calls `f` with the `i`th configured NTP server, `None` past the last.
pub fn with_ntp_server<R>(i: usize, f: impl FnOnce(Option<&[u8]>) -> R) -> R {
    critical_section::with(|cs| {
        let n = NTP_SERVERS.borrow_ref(cs);
        f(spork_config::board::server_names(&n.1).nth(i))
    })
}

fn mono_us() -> u64 {
    Instant::now().as_micros()
}

/// Offers `utc_ms` from `source` and logs what it did (PLT-195).
pub fn offer(source: Source, utc_ms: i64) {
    let out = critical_section::with(|cs| {
        let cell = CLOCK.borrow(cs);
        let mut c = cell.get();
        let out = c.offer(source, utc_ms * 1000, mono_us());
        cell.set(c);
        out
    });
    let utc = IsoUtc(DateTime::from_unix_ms(utc_ms));
    match out {
        Outcome::Set if source == Source::Estimate => {
            log_info!("Time estimated from the SD card: {}", utc)
        }
        Outcome::Set => log_info!("Time set from {}: {}", source.name(), utc),
        Outcome::Corrected(ms) if ms.abs() > 1000 => {
            log_info!(
                "Time corrected from {} by {} ms: {}",
                source.name(),
                ms,
                utc
            )
        }
        _ => {}
    }
}

/// The browser's time (PLT-191a); `false` when `[time] from-browser` is
/// off.
pub fn from_browser(utc_ms: i64) -> bool {
    if !FROM_BROWSER.load(Ordering::Relaxed) {
        return false;
    }
    offer(Source::Browser, utc_ms);
    true
}

/// UTC milliseconds now and the source, while the time is valid.
pub fn now() -> Option<(i64, Source)> {
    let c = critical_section::with(|cs| CLOCK.borrow(cs).get());
    Some((c.utc_us(mono_us())?.div_euclid(1000), c.source()?))
}

pub fn zone() -> Tz {
    critical_section::with(|cs| ZONE.borrow(cs).get())
}

/// The local time now, and whether it is only estimated.
pub fn local_now() -> Option<(DateTime, bool)> {
    let (ms, source) = now()?;
    Some((spork_time::local(&zone(), ms), source == Source::Estimate))
}

/// The stamp for a file the board writes now (PLT-198), while the time
/// is valid.
pub fn stamp() -> Option<FatStamp> {
    FatStamp::of(&zone(), now()?.0)
}

/// The firmware's commit time as a stamp: the launch drive's dates
/// while the time is not valid (USB-7).
#[cfg(feature = "rp2350")]
pub fn commit_stamp() -> Option<FatStamp> {
    FatStamp::of(&zone(), COMMIT_SECONDS * 1000)
}

/// Estimates the time from the newest modification time in the card's
/// root directory, at least the firmware's commit time (PLT-191b). It
/// applies only to a clock without a time.
pub async fn estimate<D: BlockDevice>(vol: &Volume, dev: &mut D) {
    if now().is_some() {
        return;
    }
    let tz = zone();
    let mut newest = COMMIT_SECONDS * 1000;
    if let Ok(dir) = vol.open_dir(dev, b"/").await {
        let mut it = dir.iter();
        let mut name = [0u8; NAME_BUF_LEN];
        while let Ok(Some(e)) = it.next(vol, dev, &mut name).await {
            if let Some(ms) = e.modified.utc_ms(&tz) {
                newest = newest.max(ms);
            }
        }
    }
    if newest > 0 {
        offer(Source::Estimate, newest);
    }
}

/// The status member of PLT-199, with a comma after it:
/// `"time":{"ms":…,"source":"browser","local":"2026-12-09 14:35:12.345","offset":3600},`
/// or `"time":null,` while the time is not set.
pub struct StatusJson;

impl core::fmt::Display for StatusJson {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some((ms, source)) = now() else {
            return f.write_str("\"time\":null,");
        };
        let tz = zone();
        write!(
            f,
            "\"time\":{{\"ms\":{},\"source\":\"{}\",\"local\":\"{}\",\"offset\":{}}},",
            ms,
            source.name(),
            spork_time::Local(spork_time::local(&tz, ms)),
            tz.offset_at(ms.div_euclid(1000))
        )
    }
}
