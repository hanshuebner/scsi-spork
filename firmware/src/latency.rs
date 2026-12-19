//! How long core 0 stays away from waiting for a selection, for the
//! debug probe and the status JSON. An initiator gives up a selection
//! after 250 ms (SCSI-2's recommended selection timeout), so every stretch
//! of the main loop between two waits for a selection stays well below
//! that.
//!
//! The counting starts when the first connection ends: PLT-161 covers the
//! time between connections, and start-up work (with the start-up log
//! draining over RTT while a probe captures it) comes before.
//!
//! [`SPORK_SELECTION_GAP`]: word 0 is the longest stretch since then in
//! microseconds, word 1 the [`Step`] that took longest in it (0 when none
//! ran), word 2 the number of stretches over [`LONG`]. Writing 0 to word 0
//! over the probe starts a new measurement. [`SPORK_STEP_MAX`] holds the
//! longest single run of each [`Step`] in microseconds, indexed by its
//! value.

use core::sync::atomic::Ordering;

use embassy_time::Instant;
use portable_atomic::AtomicU32;

/// A stretch away from selection longer than this is counted.
pub const LONG: u64 = 100_000;

/// Longest stretch away from selection, its slowest step, the count of
/// long stretches (see the module documentation).
#[unsafe(no_mangle)]
pub static SPORK_SELECTION_GAP: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

/// Longest single run of each [`Step`] in microseconds.
#[unsafe(no_mangle)]
pub static SPORK_STEP_MAX: [AtomicU32; STEPS] = [const { AtomicU32::new(0) }; STEPS];

/// Work of the main loop between two waits for a selection.
#[derive(Clone, Copy)]
pub enum Step {
    /// The bus reset procedure (TGT-32).
    BusReset = 1,
    /// The card slot check (PLT-058).
    SlotCheck,
    /// A web interface job.
    WebJob,
    /// A console line command.
    LineCommand,
    /// Writing log lines to the card (PLT-073).
    LogFlush,
    /// Saving the board configuration (BCF-6).
    Save,
    /// Its export to the card (BCF-61).
    Export,
    /// Read-ahead (DSK-99).
    ReadAhead,
    /// Free space and blank images (WEB-161, WEB-163).
    Background,
    /// A sector of CD audio (PLT-143).
    #[cfg(feature = "rp2350")]
    Audio,
}

#[cfg(feature = "rp2040")]
const STEPS: usize = 10;
#[cfg(feature = "rp2350")]
const STEPS: usize = 11;

/// The stretch of the main loop since it last waited for a selection.
pub struct Away {
    /// A connection has ended since start-up.
    counting: bool,
    since: Instant,
    /// The longest step of the stretch and its [`Step`] value, 0 before
    /// one ran.
    slowest: (u32, u32),
}

impl Away {
    pub fn new() -> Self {
        Self {
            counting: false,
            since: Instant::now(),
            slowest: (0, 0),
        }
    }

    /// Records that `step` ran from `t` until now.
    pub fn done(&mut self, step: Step, t: Instant) {
        if !self.counting {
            return;
        }
        let us = t.elapsed().as_micros().min(u64::from(u32::MAX)) as u32;
        SPORK_STEP_MAX[step as usize].fetch_max(us, Ordering::Relaxed);
        if us >= self.slowest.0 {
            self.slowest = (us, step as u32);
        }
    }

    /// The main loop waits for a selection again: records the stretch.
    pub fn waiting(&mut self) {
        if !self.counting {
            return;
        }
        let us = self.since.elapsed().as_micros().min(u64::from(u32::MAX)) as u32;
        if SPORK_SELECTION_GAP[0].fetch_max(us, Ordering::Relaxed) < us {
            SPORK_SELECTION_GAP[1].store(self.slowest.1, Ordering::Relaxed);
        }
        if u64::from(us) > LONG {
            SPORK_SELECTION_GAP[2].fetch_add(1, Ordering::Relaxed);
        }
        self.slowest = (0, 0);
    }

    /// The main loop stopped waiting for a selection: a new stretch
    /// begins.
    pub fn back(&mut self) {
        self.since = Instant::now();
        self.slowest = (0, 0);
    }

    /// A connection ended: a new stretch begins, and from the first one on
    /// the stretches count.
    pub fn connection_ended(&mut self) {
        self.counting = true;
        self.since = Instant::now();
    }
}

/// The longest stretch away from selection since the first connection
/// ended, in microseconds.
pub fn longest_us() -> u32 {
    SPORK_SELECTION_GAP[0].load(Ordering::Relaxed)
}
