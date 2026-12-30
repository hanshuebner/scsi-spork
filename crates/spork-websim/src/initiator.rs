//! Initiator mode as the web page sees it (WEB-176 to WEB-179): a disk at
//! ID 4 and a tape at ID 3, copied at a simulated 4 MiB/s.

use std::fmt::Write as _;
use std::time::Instant;

/// Simulated copy speed.
const RATE: u64 = 4 << 20;
/// Sectors of the disk at ID 4.
const DISK_SECTORS: u64 = 131_072;
/// Bytes on the tape at ID 3.
const TAPE_BYTES: u64 = 65_536;
/// The devices show this long after the start.
const SCAN_MS: u64 = 1500;

struct Job {
    id: u8,
    name: String,
    started: u64,
    ended: Option<(u64, &'static str)>,
}

pub struct Initiator {
    pub auto: bool,
    start: Instant,
    scanned: bool,
    /// The units stopped on request (WEB-177a).
    stopped: [bool; 8],
    job: Option<Job>,
    pub free: u64,
    /// The clock stands still here (`--initiator-at`).
    frozen: Option<u64>,
}

impl Initiator {
    pub fn new(auto: bool, frozen: Option<u64>) -> Initiator {
        let mut i = Initiator {
            auto,
            start: Instant::now(),
            scanned: false,
            stopped: [false; 8],
            job: None,
            free: 3 << 30,
            frozen,
        };
        if auto {
            i.job = Some(Job {
                id: 4,
                name: "HD40_imaged.hda".into(),
                started: SCAN_MS,
                ended: None,
            });
        }
        i
    }

    fn now(&self) -> u64 {
        self.frozen
            .unwrap_or_else(|| self.start.elapsed().as_millis() as u64)
    }

    fn total(id: u8) -> (u64, u32) {
        if id == 3 { (0, 1) } else { (DISK_SECTORS, 512) }
    }

    /// Bytes done of `j` at `now`, and the end it reached.
    fn progress(j: &Job, now: u64) -> (u64, Option<(u64, &'static str)>) {
        if let Some((at, how)) = j.ended {
            return (Self::bytes_at(j, at), Some((at, how)));
        }
        let all = if j.id == 3 {
            TAPE_BYTES
        } else {
            DISK_SECTORS * 512
        };
        let b = Self::bytes_at(j, now);
        if b >= all {
            let at = j.started + all * 1000 / RATE;
            return (all, Some((at, "done")));
        }
        (b, None)
    }

    fn bytes_at(j: &Job, at: u64) -> u64 {
        let all = if j.id == 3 {
            TAPE_BYTES
        } else {
            DISK_SECTORS * 512
        };
        (at.saturating_sub(j.started) * RATE / 1000).min(all) / 512 * 512
    }

    fn settle(&mut self) {
        let now = self.now();
        self.scanned |= now >= SCAN_MS;
        if let Some(j) = self.job.as_mut()
            && j.ended.is_none()
            && let (_, Some(end)) = Self::progress(j, now)
        {
            j.ended = Some(end);
        }
    }

    pub fn busy(&mut self) -> bool {
        self.settle();
        self.job.as_ref().is_some_and(|j| j.ended.is_none())
    }

    /// `POST /api/initiator/image`.
    pub fn image(&mut self, id: u8, name: &str) -> Result<(), &'static str> {
        if self.busy() {
            return Err("a copy runs");
        }
        if !matches!(id, 3 | 4) || !self.scanned {
            return Err("no device to image at that ID");
        }
        let bad = name.is_empty()
            || name.len() > 64
            || name.ends_with(['.', ' '])
            || name
                .chars()
                .any(|c| (c as u32) < 0x20 || "\"*/:<>?\\|".contains(c));
        if bad {
            return Err("not a valid file name (up to 64 bytes)");
        }
        let now = self.now();
        self.stopped[usize::from(id)] = false;
        self.job = Some(Job {
            id,
            name: name.into(),
            started: now,
            ended: None,
        });
        Ok(())
    }

    /// `POST /api/initiator/unit`.
    pub fn unit(&mut self, id: u8, start: bool) -> Result<(), &'static str> {
        if self.auto || self.busy() {
            return Err("a copy runs, or the board images automatically");
        }
        if !matches!(id, 3 | 4) || !self.scanned {
            return Err("no device at that ID");
        }
        self.stopped[usize::from(id)] = !start;
        Ok(())
    }

    /// `POST /api/initiator/stop`.
    pub fn stop(&mut self, delete: bool) -> bool {
        self.settle();
        let now = self.now();
        match self.job.as_mut() {
            Some(j) if j.ended.is_none() => {
                j.ended = Some((now, if delete { "deleted" } else { "stopped" }));
                true
            }
            _ => false,
        }
    }

    /// `GET /api/initiator`, as the firmware writes it.
    pub fn json(&mut self) -> String {
        self.settle();
        let now = self.now();
        let mut w = String::new();
        let _ = write!(
            w,
            "{{\"active\":true,\"auto\":{},\"initiator_id\":7,\"free\":{},\"now_ms\":{now},\"devs\":[",
            self.auto, self.free
        );
        let state = |id: usize| if self.stopped[id] { "stopped" } else { "found" };
        for id in 0u8..8 {
            if id > 0 {
                w.push(',');
            }
            let found = self.scanned && matches!(id, 3 | 4);
            if !self.scanned || id == 7 {
                let _ = write!(w, "{{\"id\":{id},\"state\":\"unprobed\"}}");
            } else if !found {
                let _ = write!(w, "{{\"id\":{id},\"state\":\"none\"}}");
            } else if id == 3 {
                let _ = write!(
                    w,
                    "{{\"id\":3,\"state\":\"{}\",\"type\":1,\"vendor\":\"ARCHIVE\",\"product\":\"Python 25501\",\"kind\":\"tape\",\"sectors\":0,\"sector_size\":512,\"name\":\"TP30_imaged.tap\",\"ext\":\".tap\"}}",
                    state(3)
                );
            } else {
                let _ = write!(
                    w,
                    "{{\"id\":4,\"state\":\"{}\",\"type\":0,\"vendor\":\"QUANTUM\",\"product\":\"FIREBALL1080S\",\"kind\":\"disk\",\"sectors\":{},\"sector_size\":512,\"name\":\"HD40_imaged.hda\",\"ext\":\".hda\"}}",
                    state(4),
                    if self.stopped[4] { 0 } else { DISK_SECTORS }
                );
            }
        }
        w.push_str("],\"job\":");
        match &self.job {
            None => w.push_str("null"),
            Some(j) => {
                let (b, end) = Self::progress(j, now);
                let (total, unit) = Self::total(j.id);
                let _ = write!(w, "{{\"id\":{},\"name\":", j.id);
                spork_web::json::string(&mut w, j.name.as_bytes());
                let _ = write!(
                    w,
                    ",\"total\":{total},\"unit\":{unit},\"done\":{},\"bad\":0,\"started_ms\":{},\"ended_ms\":{},\"end\":\"{}\"}}",
                    b / u64::from(unit),
                    j.started,
                    end.map_or(0, |e| e.0),
                    end.map_or("running", |e| e.1)
                );
            }
        }
        w.push('}');
        w
    }
}
