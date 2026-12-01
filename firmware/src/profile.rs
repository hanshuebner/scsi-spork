//! Time spent per stage of a connection, accumulated on the board and
//! logged as averages, for tuning the bus path.

use defmt::info;
use embassy_time::Instant;
use scsi_target::Phase;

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

/// Accumulated microseconds and bytes per stage.
pub struct Profile {
    us: [u64; STAGES],
    bytes: [u64; STAGES],
    connections: u32,
    /// Microseconds the PHY spent inside the current `run`.
    run_phy_us: u64,
    /// Engine time before each phase, indexed like the transfer stages.
    gap_us: [u64; STAGES],
    /// End of the last bus operation of the current connection.
    last_end: Option<Instant>,
}

impl Profile {
    pub const fn new() -> Self {
        Profile {
            us: [0; STAGES],
            bytes: [0; STAGES],
            connections: 0,
            run_phy_us: 0,
            gap_us: [0; STAGES],
            last_end: None,
        }
    }

    /// A bus operation of `phase` starts: the time since the previous one
    /// ended was spent in the engine before it.
    pub fn op_start(&mut self, phase: Phase) {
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
        if matches!(stage, Stage::Enter | Stage::Transfer(_) | Stage::Release) {
            self.run_phy_us += us;
        }
        now
    }

    /// Ends a connection whose `run` started at `run_start`: the part of it
    /// the PHY did not spend counts as engine time. Logs the averages every
    /// `every` connections.
    pub fn end_connection(&mut self, run_start: Instant, every: u32) -> Instant {
        let now = Instant::now();
        let run_us = (now - run_start).as_micros();
        self.us[Stage::Engine.index()] += run_us.saturating_sub(self.run_phy_us);
        self.run_phy_us = 0;
        self.last_end = None;
        self.connections += 1;
        if self.connections >= every {
            self.log();
            *self = Profile::new();
        }
        now
    }

    fn log(&self) {
        let n = u64::from(self.connections.max(1));
        let total: u64 = self.us[..Stage::Burst.index()].iter().sum();
        info!("profile over {} connections, {} us each:", n, total / n);
        for ((name, &us), &bytes) in NAMES.iter().zip(&self.us).zip(&self.bytes) {
            if us > 0 {
                let kbs = (bytes * 1000).checked_div(us).unwrap_or(0);
                info!(
                    "  {=str} {} us/conn, {} B/conn, {} kB/s",
                    name,
                    us / n,
                    bytes / n,
                    kbs
                );
            }
        }
        for (name, &gap) in NAMES.iter().zip(&self.gap_us) {
            if gap > 0 {
                info!("  engine before {=str}: {} us/conn", name, gap / n);
            }
        }
    }
}
