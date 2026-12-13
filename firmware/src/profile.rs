//! Time spent per stage of a connection, accumulated on the board, and the
//! flash cache's accesses and misses per stage; `:profile` writes it into
//! the log and starts a new one (BCF-84).

use core::sync::atomic::{AtomicBool, Ordering};

use embassy_time::Instant;
use scsi_target::Phase;

use crate::textlog::log_info;

static REQUESTED: AtomicBool = AtomicBool::new(false);
/// Whether the next profile counts the flash cache and the zones.
static CACHE_NEXT: AtomicBool = AtomicBool::new(false);
/// Whether the running profile counts them. Only builds with the feature
/// `profile-cache` count: the counting code in the bus path costs about
/// 6 % of 4 KiB transfers on the RP2040, even while it is off.
static COUNTING: AtomicBool = AtomicBool::new(false);

/// Whether this build counts the flash cache and the zones.
pub const CACHE_COUNTS: bool = cfg!(feature = "profile-cache");

/// Asks the bus loop for the profile; with `cache` the next one counts the
/// flash cache and the zones (BCF-84).
pub fn request(cache: bool) {
    CACHE_NEXT.store(cache, Ordering::Relaxed);
    REQUESTED.store(true, Ordering::Relaxed);
}

#[inline(always)]
fn counting() -> bool {
    CACHE_COUNTS && COUNTING.load(Ordering::Relaxed)
}

/// Whether the profile was asked for; clears the request.
pub fn take_request() -> bool {
    // The RP2040 has no atomic swap; both sides run on core 0.
    let asked = REQUESTED.load(Ordering::Relaxed);
    if asked {
        REQUESTED.store(false, Ordering::Relaxed);
    }
    asked
}

/// Parts of the engine stage, timed in processor cycles with their flash
/// cache counts, each including the zones it encloses (BCF-84).
#[derive(Clone, Copy)]
pub enum Zone {
    /// An image's read: its file's mapping to card sectors and the card.
    ImageRead,
    /// The card's read of a run of sectors.
    CardRead,
    /// The CRC check of the blocks the card sent.
    CardCrc,
    /// Away from the card's read while its data arrives: the executor and
    /// the other work of the task (the bus sending the previous piece).
    CardYield,
    /// The card's read command and its answer.
    CardCommand,
    /// From the answer to the first block's data.
    CardFirst,
    /// The stop command and the wait until the card is ready.
    CardStop,
}

/// The flash cache counts and zones, in builds with `profile-cache`.
#[cfg(feature = "profile-cache")]
mod cache {
    use embassy_rp::pac;

    use super::*;
    use crate::cell::Core0Cell;

    const ZONES: usize = 7;
    const ZONE_NAMES: [&str; ZONES] = [
        "image read",
        "card read",
        "card CRC",
        "card wait",
        "card command",
        "card first data",
        "card stop",
    ];

    /// The flash cache's accesses and misses since the last call; clears its
    /// counters, which saturate at 2^32.
    #[inline(always)]
    fn xip() -> (u32, u32) {
        let x = pac::XIP_CTRL;
        let hits = x.ctr_hit().read();
        let accesses = x.ctr_acc().read();
        x.ctr_hit().write_value(0);
        x.ctr_acc().write_value(0);
        (accesses, accesses.saturating_sub(hits))
    }

    struct Counts {
        /// Flash cache accesses and misses since start-up, as far as read.
        accesses: u64,
        misses: u64,
        zone_calls: [u32; ZONES],
        zone_cycles: [u64; ZONES],
        zone_accesses: [u64; ZONES],
        zone_misses: [u64; ZONES],
    }

    static COUNTS: Core0Cell<Counts> = Core0Cell::new(Counts {
        accesses: 0,
        misses: 0,
        zone_calls: [0; ZONES],
        zone_cycles: [0; ZONES],
        zone_accesses: [0; ZONES],
        zone_misses: [0; ZONES],
    });

    /// The flash cache's accesses and misses since start-up.
    #[inline(never)]
    fn totals() -> (u64, u64) {
        COUNTS.with(|c| {
            let (a, m) = xip();
            c.accesses += u64::from(a);
            c.misses += u64::from(m);
            (c.accesses, c.misses)
        })
    }

    /// Starts the processor cycle counter the zones use: SysTick, counting
    /// down over 24 bits without an interrupt.
    pub fn start_cycles() {
        // SAFETY: nothing else uses SysTick (the time driver uses TIMER).
        let mut p = unsafe { cortex_m::Peripherals::steal() };
        p.SYST.set_reload(0x00FF_FFFF);
        p.SYST.clear_current();
        p.SYST
            .set_clock_source(cortex_m::peripheral::syst::SystClkSource::Core);
        p.SYST.enable_counter();
    }

    /// Times a zone until dropped (BCF-84).
    pub struct ZoneGuard {
        /// None on core 1, which the counts leave out.
        zone: Option<Zone>,
        cycles: u32,
        accesses: u64,
        misses: u64,
    }

    impl ZoneGuard {
        /// Ends the zone here.
        #[inline(always)]
        pub fn end(self) {}
    }

    /// Starts timing `zone`.
    #[inline(always)]
    pub fn zone(zone: Zone) -> ZoneGuard {
        if !counting() || pac::SIO.cpuid().read() != 0 {
            return ZoneGuard {
                zone: None,
                cycles: 0,
                accesses: 0,
                misses: 0,
            };
        }
        let (accesses, misses) = totals();
        ZoneGuard {
            zone: Some(zone),
            cycles: cortex_m::peripheral::SYST::get_current(),
            accesses,
            misses,
        }
    }

    impl Drop for ZoneGuard {
        #[inline(always)]
        fn drop(&mut self) {
            let Some(zone) = self.zone else {
                return;
            };
            let cycles = self
                .cycles
                .wrapping_sub(cortex_m::peripheral::SYST::get_current())
                & 0x00FF_FFFF;
            close(zone, cycles, self.accesses, self.misses);
        }
    }

    /// Adds a zone's run that took `cycles` and started at the cache totals
    /// `accesses` and `misses`.
    #[inline(never)]
    fn close(zone: Zone, cycles: u32, accesses: u64, misses: u64) {
        let now = totals();
        let z = zone as usize;
        COUNTS.with(|c| {
            c.zone_calls[z] = c.zone_calls[z].saturating_add(1);
            c.zone_cycles[z] += u64::from(cycles);
            c.zone_accesses[z] += now.0 - accesses;
            c.zone_misses[z] += now.1 - misses;
        });
    }

    /// Flash cache counts per stage of the running profile.
    pub struct StageCache {
        accesses: [u64; STAGES],
        misses: [u64; STAGES],
        /// The totals at the last stage boundary.
        last: (u64, u64),
    }

    impl StageCache {
        pub const fn new() -> Self {
            StageCache {
                accesses: [0; STAGES],
                misses: [0; STAGES],
                last: (0, 0),
            }
        }

        /// The counts since the last stage boundary go to stage `i`.
        #[inline(always)]
        pub fn charge(&mut self, i: usize) {
            if !counting() {
                return;
            }
            let now = totals();
            self.accesses[i] += now.0 - self.last.0;
            self.misses[i] += now.1 - self.last.1;
            self.last = now;
        }

        /// Stage `i`'s accesses and misses.
        pub fn get(&self, i: usize) -> (u64, u64) {
            (self.accesses[i], self.misses[i])
        }

        /// Starts counting from now.
        pub fn start(&mut self) {
            self.last = totals();
        }
    }

    /// Logs the zones per connection over `n` connections and clears them.
    pub fn report_zones(n: u64) {
        let mhz = u64::from(embassy_rp::clocks::clk_sys_freq() / 1_000_000).max(1);
        COUNTS.with(|c| {
            for (z, name) in ZONE_NAMES.iter().enumerate() {
                if c.zone_calls[z] == 0 {
                    continue;
                }
                log_info!(
                    "  zone {}: {} calls, {} us; {} cache misses of {} accesses per connection, {} hits",
                    name,
                    u64::from(c.zone_calls[z]) / n,
                    c.zone_cycles[z] / mhz / n,
                    c.zone_misses[z] / n,
                    c.zone_accesses[z] / n,
                    Permille(c.zone_accesses[z], c.zone_misses[z])
                );
            }
            c.zone_calls = [0; ZONES];
            c.zone_cycles = [0; ZONES];
            c.zone_accesses = [0; ZONES];
            c.zone_misses = [0; ZONES];
        });
    }
}
#[cfg(feature = "profile-cache")]
use cache::{StageCache, report_zones};
#[cfg(feature = "profile-cache")]
pub use cache::{start_cycles, zone};

/// Without `profile-cache` the zones and cache counts compile to nothing.
#[cfg(not(feature = "profile-cache"))]
mod cache_off {
    use super::Zone;

    pub struct ZoneGuard;

    impl ZoneGuard {
        #[inline(always)]
        pub fn end(self) {}
    }

    #[inline(always)]
    pub fn zone(_: Zone) -> ZoneGuard {
        ZoneGuard
    }

    pub fn start_cycles() {}

    pub struct StageCache;

    impl StageCache {
        pub const fn new() -> Self {
            StageCache
        }

        #[inline(always)]
        pub fn charge(&mut self, _: usize) {}

        pub fn get(&self, _: usize) -> (u64, u64) {
            (0, 0)
        }

        pub fn start(&mut self) {}
    }

    pub fn report_zones(_: u64) {}
}
#[cfg(not(feature = "profile-cache"))]
use cache_off::{StageCache, report_zones};
#[cfg(not(feature = "profile-cache"))]
pub use cache_off::{start_cycles, zone};

/// Stages of a connection.
#[derive(Clone, Copy)]
pub enum Stage {
    /// From the end of the previous connection to the next selection
    /// (host time).
    Idle,
    /// Selection latched to BSY asserted and SEL released.
    Respond,
    /// Before the first REQ of a phase: ACK wait, phase lines, delays,
    /// state machine setup.
    Enter,
    /// The handshakes of a phase.
    Transfer(Phase),
    /// Engine and logical unit between bus operations.
    Engine,
    /// Bus free delay and release.
    Release,
    /// A synchronous burst, from its start to its last ACK.
    Burst,
    /// Encoding bytes into FIFO words.
    Encode,
    /// Decoding received FIFO words into bytes.
    Decode,
}

const STAGES: usize = 14;

impl Stage {
    fn index(self) -> usize {
        match self {
            Stage::Idle => 0,
            Stage::Respond => 1,
            Stage::Enter => 2,
            Stage::Transfer(Phase::MessageOut) => 3,
            Stage::Transfer(Phase::Command) => 4,
            Stage::Transfer(Phase::DataIn) => 5,
            Stage::Transfer(Phase::DataOut) => 6,
            Stage::Transfer(Phase::Status) => 7,
            Stage::Transfer(Phase::MessageIn) => 8,
            Stage::Engine => 9,
            Stage::Release => 10,
            Stage::Burst => 11,
            Stage::Encode => 12,
            Stage::Decode => 13,
        }
    }
}

const NAMES: [&str; STAGES] = [
    "idle", "respond", "enter", "msg-out", "command", "data-in", "data-out", "status", "msg-in",
    "engine", "release", "burst", "encode", "decode",
];

/// Accumulated microseconds and bytes per stage, and in builds with
/// `profile-cache` the flash cache counts.
pub struct Profile {
    us: [u64; STAGES],
    bytes: [u64; STAGES],
    /// Flash cache counts, for the stages that do not overlap.
    cache: StageCache,
    connections: u32,
    /// Microseconds the PHY spent inside the current `run`.
    run_phy_us: u64,
    /// Engine time before each phase, indexed like the transfer stages.
    gap_us: [u64; STAGES],
    /// End of the last bus operation of the current connection.
    last_end: Option<Instant>,
    /// Start of this profile.
    since: Instant,
}

impl Profile {
    pub const fn new() -> Self {
        Profile {
            us: [0; STAGES],
            bytes: [0; STAGES],
            cache: StageCache::new(),
            connections: 0,
            run_phy_us: 0,
            gap_us: [0; STAGES],
            last_end: None,
            since: Instant::from_ticks(0),
        }
    }

    /// The flash cache's counts since the last stage boundary go to `stage`.
    #[inline(always)]
    fn charge(&mut self, stage: Stage) {
        self.cache.charge(stage.index());
    }
    /// A bus operation of `phase` starts: the time since the previous one
    /// ended was spent in the engine before it.
    pub fn op_start(&mut self, phase: Phase) {
        self.charge(Stage::Engine);
        if let Some(end) = self.last_end {
            self.gap_us[Stage::Transfer(phase).index()] += (Instant::now() - end).as_micros();
        }
    }

    /// A bus operation ended.
    pub fn op_end(&mut self) {
        self.last_end = Some(Instant::now());
    }

    /// Adds the time since `since` to `stage` without counting it as PHY
    /// time of the connection (it overlaps other stages).
    pub fn add_untimed(&mut self, stage: Stage, since: Instant, bytes: usize) {
        self.us[stage.index()] += (Instant::now() - since).as_micros();
        self.bytes[stage.index()] += bytes as u64;
    }

    /// Adds the time since `since` to `stage`.
    pub fn add(&mut self, stage: Stage, since: Instant, bytes: usize) -> Instant {
        let now = Instant::now();
        let us = (now - since).as_micros();
        self.us[stage.index()] += us;
        self.bytes[stage.index()] += bytes as u64;
        self.charge(stage);
        if matches!(stage, Stage::Enter | Stage::Transfer(_) | Stage::Release) {
            self.run_phy_us += us;
        }
        now
    }

    /// Ends a connection whose `run` started at `run_start`: the part of it
    /// the PHY did not spend counts as engine time.
    pub fn end_connection(&mut self, run_start: Instant) -> Instant {
        let now = Instant::now();
        let run_us = (now - run_start).as_micros();
        self.us[Stage::Engine.index()] += run_us.saturating_sub(self.run_phy_us);
        self.charge(Stage::Engine);
        self.run_phy_us = 0;
        self.last_end = None;
        self.connections = self.connections.saturating_add(1);
        now
    }

    /// Logs the profile and starts a new one (BCF-84).
    #[inline(never)]
    pub fn report(&mut self) {
        let counted = counting();
        self.charge(Stage::Idle);
        let ms = (Instant::now() - self.since).as_millis();
        let n = u64::from(self.connections.max(1));
        let total: u64 = self.us[..Stage::Burst.index()].iter().sum();
        log_info!(
            "Profile over {}.{:03} s: {} connections, {} us each",
            ms / 1000,
            ms % 1000,
            self.connections,
            total / n
        );
        if counted {
            let (accesses, misses) = (0..STAGES).fold((0, 0), |(a, m), i| {
                let (ai, mi) = self.cache.get(i);
                (a + ai, m + mi)
            });
            log_info!(
                "  flash cache: {} accesses, {} misses, {} hits",
                accesses,
                misses,
                Permille(accesses, misses)
            );
        }
        for (i, name) in NAMES.iter().enumerate() {
            let (us, bytes) = (self.us[i], self.bytes[i]);
            let (acc, miss) = self.cache.get(i);
            if us == 0 && acc == 0 {
                continue;
            }
            let kbs = (bytes * 1000).checked_div(us).unwrap_or(0);
            if acc == 0 {
                log_info!(
                    "  {}: {} us, {} B, {} kB/s per connection",
                    name,
                    us / n,
                    bytes / n,
                    kbs
                );
                continue;
            }
            log_info!(
                "  {}: {} us, {} B, {} kB/s; {} cache misses of {} accesses per connection, {} hits",
                name,
                us / n,
                bytes / n,
                kbs,
                miss / n,
                acc / n,
                Permille(acc, miss)
            );
        }
        for (name, &gap) in NAMES.iter().zip(&self.gap_us) {
            if gap > 0 {
                log_info!("  engine before {}: {} us per connection", name, gap / n);
            }
        }
        if counted {
            report_zones(n);
        }
        *self = Profile::new();
        self.since = Instant::now();
        let cache = CACHE_NEXT.load(Ordering::Relaxed);
        COUNTING.store(cache, Ordering::Relaxed);
        if cache {
            self.cache.start();
        }
    }
}

/// A hit rate in percent with one decimal, from accesses and misses.
struct Permille(u64, u64);

impl core::fmt::Display for Permille {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Permille(acc, miss) = *self;
        match (acc.saturating_sub(miss) * 1000).checked_div(acc) {
            Some(p) => write!(f, "{}.{}%", p / 10, p % 10),
            None => f.write_str("-"),
        }
    }
}
