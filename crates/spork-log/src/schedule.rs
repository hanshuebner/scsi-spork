//! When pending log lines go to `log.txt` and in which steps (PLT-073,
//! PLT-073a). The firmware asks for the next step while the bus is free,
//! performs it, and looks for a selection before asking again.

/// Lines that have waited this long are written, or once they fill a
/// quarter of the ring (PLT-073).
pub const PENDING_MS: u64 = 1000;
/// Without a command for this long, pending lines are written and the
/// directory entry records the file size (PLT-073).
pub const IDLE_MS: u64 = 2000;
/// A file size the directory entry has not recorded for this long is
/// recorded also while commands keep arriving (PLT-073).
pub const RECORD_MS: u64 = 5000;
/// Bytes of a card sector, the most log text one step writes.
pub const SECTOR: u64 = 512;

/// The state of `log.txt` that decides the next step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileState {
    /// Bytes of log text in the file.
    pub written: u64,
    /// The size the directory entry records.
    pub recorded: u64,
    /// Bytes of a cluster of the volume.
    pub cluster_bytes: u64,
    /// Bytes of the ring not yet in the file.
    pub unwritten: u64,
    /// Bytes the ring holds (PLT-070).
    pub ring_bytes: u64,
    /// `[log] file-size`: the file rotates before it passes this size
    /// (PLT-072); 0 for no limit.
    pub limit: u64,
    /// While the pending text would take the file past `limit`: the
    /// bytes of it that still go into this file, up to the last line end
    /// within the limit (or the end of the line the file ends in);
    /// `u64::MAX` while all of it fits.
    pub fit: u64,
}

impl FileState {
    /// Bytes the file's clusters hold.
    fn capacity(&self) -> u64 {
        self.recorded.div_ceil(self.cluster_bytes) * self.cluster_bytes
    }
}

/// One step of writing the log (PLT-073a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Link the next cluster to the file and record `size` in the
    /// directory entry.
    Grow { size: u64 },
    /// Write the sector holding file offset `at`, with `len` more bytes
    /// of the ring behind the `at % SECTOR` bytes already there.
    Write { at: u64, len: u64 },
    /// Record the bytes written in the directory entry.
    Record,
    /// The next file operation of a rotation (PLT-072, [`rotation`]):
    /// the pending text would take the file past its limit.
    Rotate,
}

/// Since when lines have been pending and when the last command ended,
/// in milliseconds since boot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Schedule {
    pending_since: Option<u64>,
    last_command: u64,
    unrecorded_since: Option<u64>,
}

impl Schedule {
    pub const fn new() -> Self {
        Self {
            pending_since: None,
            last_command: 0,
            unrecorded_since: None,
        }
    }

    /// A line went into the ring at `now`.
    pub fn line_added(&mut self, now: u64) {
        self.pending_since.get_or_insert(now);
    }

    /// The file holds every line of the ring.
    pub fn caught_up(&mut self) {
        self.pending_since = None;
    }

    /// A step ended at `now`, leaving the file as `file` describes.
    pub fn performed(&mut self, now: u64, file: &FileState) {
        if file.recorded == file.written {
            self.unrecorded_since = None;
        } else {
            self.unrecorded_since.get_or_insert(now);
        }
    }

    /// When the size in the directory entry falls due: after 2 s without
    /// a command, or 5 s after the first text past it was written.
    fn record_at(&self) -> u64 {
        let idle = self.last_command.saturating_add(IDLE_MS);
        self.unrecorded_since
            .map_or(idle, |t| idle.min(t.saturating_add(RECORD_MS)))
    }

    /// A connection ended at `now`.
    pub fn command_ended(&mut self, now: u64) {
        self.last_command = now;
    }

    fn idle(&self, now: u64) -> bool {
        now >= self.last_command.saturating_add(IDLE_MS)
    }

    fn lines_due(&self, now: u64, file: &FileState) -> bool {
        self.idle(now)
            || self
                .pending_since
                .is_some_and(|t| now >= t.saturating_add(PENDING_MS))
            || file.unwritten >= file.ring_bytes / 4
    }

    /// The step due at `now`, if any.
    pub fn next(&self, now: u64, file: &FileState) -> Option<Step> {
        if file.unwritten > 0 {
            return self.lines_due(now, file).then(|| step(file));
        }
        (file.recorded != file.written && now >= self.record_at()).then_some(Step::Record)
    }

    /// The next step regardless of time, to write everything at once.
    pub fn next_now(file: &FileState) -> Option<Step> {
        if file.unwritten > 0 {
            Some(step(file))
        } else {
            (file.recorded != file.written).then_some(Step::Record)
        }
    }

    /// When the next step falls due; `None` while nothing waits.
    pub fn deadline(&self, file: &FileState) -> Option<u64> {
        let idle = self.last_command.saturating_add(IDLE_MS);
        if file.unwritten > 0 {
            Some(match self.pending_since {
                Some(t) => idle.min(t.saturating_add(PENDING_MS)),
                None => idle,
            })
        } else {
            (file.recorded != file.written).then_some(self.record_at())
        }
    }
}

/// The step that writes the next sector of pending text, or first links
/// the cluster it goes into.
fn step(file: &FileState) -> Step {
    let at = file.written;
    let mut len = (SECTOR - at % SECTOR).min(file.unwritten);
    if file.limit > 0 && at > 0 {
        len = len.min(file.fit);
        if len == 0 {
            return Step::Rotate;
        }
    }
    if at + len > file.capacity() {
        Step::Grow { size: at + len }
    } else {
        Step::Write { at, len }
    }
}

/// One file operation of a rotation (PLT-072), in [`rotation`]'s order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RotateOp {
    /// Record the size of `log.txt` in its directory entry.
    Record,
    /// Remove `lastlog<n>.txt`.
    Remove(u32),
    /// Rename `lastlog<from>.txt` to `lastlog<from + 1>.txt`; 0 is
    /// `log.txt`.
    Rename(u32),
    /// Start the new, empty `log.txt`.
    Create,
}

/// Operation `i` of a rotation that keeps `keep` older logs; `None`
/// after the last.
pub fn rotation(i: u32, keep: u32) -> Option<RotateOp> {
    let keep = keep.max(1);
    match i {
        0 => Some(RotateOp::Record),
        1 => Some(RotateOp::Remove(keep)),
        // keep - 1 down to 0: lastlog<keep-1> first, log.txt last.
        i if i < keep + 2 => Some(RotateOp::Rename(keep + 1 - i)),
        i if i == keep + 2 => Some(RotateOp::Create),
        _ => None,
    }
}

/// The name of older log `n` (PLT-072): `lastlog.txt` for 1,
/// `lastlog<n>.txt` above; `log.txt` for 0.
pub fn log_name(n: u32, out: &mut [u8; 16]) -> &[u8] {
    use core::fmt::Write;
    struct W<'a>(&'a mut [u8; 16], usize);
    impl Write for W<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let end = self.1 + s.len();
            self.0
                .get_mut(self.1..end)
                .ok_or(core::fmt::Error)?
                .copy_from_slice(s.as_bytes());
            self.1 = end;
            Ok(())
        }
    }
    let mut w = W(out, 0);
    let _ = match n {
        0 => w.write_str("log.txt"),
        1 => w.write_str("lastlog.txt"),
        n => write!(w, "lastlog{n}.txt"),
    };
    let len = w.1;
    &out[..len]
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLUSTER: u64 = 4096;
    const RING: u64 = 16 * 1024;

    fn file(written: u64, recorded: u64, unwritten: u64) -> FileState {
        FileState {
            written,
            recorded,
            cluster_bytes: CLUSTER,
            unwritten,
            ring_bytes: RING,
            limit: 0,
            fit: u64::MAX,
        }
    }

    #[test]
    fn plt_072_the_file_ends_at_a_line_end_within_the_limit() {
        let s = after_command(0);
        // 100 bytes left below the limit; the last line end within them
        // is 60 bytes on: those go in, then the rotation.
        let mut f = file(65_436, 65_436, 300);
        f.limit = 65_536;
        f.fit = 60;
        assert_eq!(
            Schedule::next_now(&f),
            Some(Step::Write {
                at: 65_436,
                len: 60
            })
        );
        f.written += 60;
        f.unwritten -= 60;
        f.fit = 0;
        assert_eq!(s.next(10_000, &f), Some(Step::Rotate));
        assert_eq!(Schedule::next_now(&f), Some(Step::Rotate));
        // An empty file takes text whatever the limit.
        let mut e = file(0, 0, 200);
        e.limit = 100;
        e.fit = 0;
        assert_eq!(Schedule::next_now(&e), Some(Step::Grow { size: 200 }));
        // No limit, no rotation.
        assert_eq!(
            Schedule::next_now(&file(1 << 40, 1 << 40, 10)),
            Some(Step::Grow {
                size: (1 << 40) + 10
            })
        );
    }

    #[test]
    fn plt_072_rotation_order() {
        let ops: std::vec::Vec<_> = (0..).map_while(|i| rotation(i, 3)).collect();
        assert_eq!(
            ops,
            [
                RotateOp::Record,
                RotateOp::Remove(3),
                RotateOp::Rename(2),
                RotateOp::Rename(1),
                RotateOp::Rename(0),
                RotateOp::Create
            ]
        );
        let one: std::vec::Vec<_> = (0..).map_while(|i| rotation(i, 1)).collect();
        assert_eq!(
            one,
            [
                RotateOp::Record,
                RotateOp::Remove(1),
                RotateOp::Rename(0),
                RotateOp::Create
            ]
        );
        let mut b = [0u8; 16];
        assert_eq!(log_name(0, &mut b), b"log.txt");
        assert_eq!(log_name(1, &mut b), b"lastlog.txt");
        assert_eq!(log_name(20, &mut b), b"lastlog20.txt");
    }

    fn after_command(at: u64) -> Schedule {
        let mut s = Schedule::new();
        s.command_ended(at);
        s
    }

    #[test]
    fn plt_073_a_quarter_of_the_ring_is_written_at_once() {
        // Debug lines of back-to-back 4 KiB reads fill the 16 KiB ring in
        // about a second; waiting that second lost the oldest of them.
        let mut s = after_command(10_000);
        s.line_added(10_000);
        assert_eq!(s.next(10_100, &file(0, 0, RING / 4 - 1)), None);
        assert_eq!(
            s.next(10_100, &file(0, 0, RING / 4)),
            Some(Step::Grow { size: 512 })
        );
    }

    #[test]
    fn plt_073_lines_wait_one_second_while_commands_arrive() {
        let mut s = after_command(10_000);
        s.line_added(10_100);
        let f = file(100, 100, 50);
        assert_eq!(s.next(10_500, &f), None);
        s.command_ended(10_900);
        assert_eq!(s.next(11_099, &f), None);
        assert_eq!(s.next(11_100, &f), Some(Step::Write { at: 100, len: 50 }));
        assert_eq!(s.deadline(&f), Some(11_100));
    }

    #[test]
    fn plt_073_lines_are_written_after_two_idle_seconds() {
        // Lines without a recorded arrival still go out once the bus idles.
        let s = after_command(5_000);
        let f = file(0, 0, 20);
        assert_eq!(s.deadline(&f), Some(7_000));
        assert_eq!(s.next(6_999, &f), None);
        assert_eq!(s.next(7_000, &f), Some(Step::Grow { size: 20 }));
    }

    #[test]
    fn plt_073_nothing_pending_means_no_step_and_no_deadline() {
        let s = after_command(0);
        let f = file(700, 700, 0);
        assert_eq!(s.next(1_000_000, &f), None);
        assert_eq!(s.deadline(&f), None);
    }

    #[test]
    fn plt_073_size_is_recorded_after_two_seconds_without_a_command() {
        let mut s = after_command(1_000);
        s.line_added(900);
        let f = file(1_200, 1_000, 0);
        assert_eq!(s.next(2_999, &f), None);
        assert_eq!(s.deadline(&f), Some(3_000));
        assert_eq!(s.next(3_000, &f), Some(Step::Record));
    }

    #[test]
    fn plt_073_size_is_recorded_five_seconds_after_a_write_while_a_host_polls() {
        // A VAX polls its tape every second, so 2 s without a command
        // never come; the entry recorded only whole clusters.
        let mut s = after_command(1_000);
        let f = file(1_200, 1_000, 0);
        s.performed(1_500, &f);
        s.command_ended(2_000);
        s.command_ended(3_000);
        s.command_ended(4_000);
        s.command_ended(5_000);
        s.command_ended(6_000);
        assert_eq!(s.deadline(&f), Some(6_500));
        assert_eq!(s.next(6_499, &f), None);
        assert_eq!(s.next(6_500, &f), Some(Step::Record));
        // Later writes keep the time of the first unrecorded one.
        s.performed(3_000, &file(1_700, 1_000, 0));
        assert_eq!(s.deadline(&f), Some(6_500));
        // Once recorded, the next write starts a new wait.
        s.performed(6_500, &file(1_700, 1_700, 0));
        s.performed(7_000, &file(2_000, 1_700, 0));
        s.command_ended(7_500);
        assert_eq!(s.deadline(&file(2_000, 1_700, 0)), Some(9_500));
    }

    #[test]
    fn plt_073_size_is_recorded_when_the_file_needs_another_cluster() {
        let mut s = after_command(10_000);
        s.line_added(8_000);
        // The last sector of the first cluster, then the next cluster.
        let f = file(CLUSTER - 100, 512, 300);
        assert_eq!(
            s.next(10_000, &f),
            Some(Step::Write {
                at: CLUSTER - 100,
                len: 100
            })
        );
        let f = file(CLUSTER, 512, 200);
        assert_eq!(
            s.next(10_000, &f),
            Some(Step::Grow {
                size: CLUSTER + 200
            })
        );
        let f = file(CLUSTER, CLUSTER + 200, 200);
        assert_eq!(
            s.next(10_000, &f),
            Some(Step::Write {
                at: CLUSTER,
                len: 200
            })
        );
    }

    #[test]
    fn plt_073_an_empty_file_gets_its_first_cluster() {
        assert_eq!(
            Schedule::next_now(&file(0, 0, 10)),
            Some(Step::Grow { size: 10 })
        );
    }

    #[test]
    fn plt_073a_a_step_writes_at_most_one_sector() {
        let s = after_command(0);
        // A part-filled sector is completed first.
        let f = file(300, 4096, 5_000);
        assert_eq!(s.next(5_000, &f), Some(Step::Write { at: 300, len: 212 }));
        // Then whole sectors.
        let f = file(512, 4096, 5_000);
        assert_eq!(s.next(5_000, &f), Some(Step::Write { at: 512, len: 512 }));
    }

    #[test]
    fn plt_073a_writing_everything_goes_step_by_step() {
        let mut f = file(100, 100, 3_000);
        let mut steps = 0;
        while let Some(step) = Schedule::next_now(&f) {
            steps += 1;
            match step {
                Step::Grow { size } => f.recorded = size,
                Step::Write { at, len } => {
                    assert_eq!(at, f.written);
                    assert!(at % SECTOR + len <= SECTOR);
                    f.written += len;
                    f.unwritten -= len;
                }
                Step::Record => f.recorded = f.written,
                Step::Rotate => unreachable!("no limit"),
            }
            assert!(steps < 100);
        }
        assert_eq!(f.written, 3_100);
        assert_eq!(f.recorded, 3_100);
        // Seven sectors, five of them whole, and one size record.
        assert_eq!(steps, 8);
    }

    #[test]
    fn plt_072_writing_past_the_limit_rotates_at_line_ends() {
        // Lines of 100 bytes, 10,000 bytes of them, a 4 KiB limit: each
        // file holds whole lines, at most 40 of them, and every byte is
        // written once.
        const LINE: u64 = 100;
        let fit = |f: &FileState| {
            if f.written + f.unwritten <= f.limit {
                u64::MAX
            } else {
                // Line ends of the pending text fall at multiples of LINE
                // from the file's start of this text, as lines go whole.
                let room = f.limit - f.written;
                let pending_start = f.written;
                let done_in_line = pending_start % LINE;
                (room + done_in_line) / LINE * LINE - done_in_line
            }
        };
        let mut f = file(0, 0, 10_000);
        f.limit = 4096;
        let (mut files, mut total, mut op) = (std::vec::Vec::new(), 0, None::<u32>);
        loop {
            f.fit = fit(&f);
            let Some(step) = Schedule::next_now(&f) else {
                break;
            };
            match step {
                Step::Grow { size } => f.recorded = size,
                Step::Write { len, .. } => {
                    f.written += len;
                    f.unwritten -= len;
                    total += len;
                    assert!(f.written <= f.limit);
                }
                Step::Record => f.recorded = f.written,
                Step::Rotate => {
                    let i = op.map_or(0, |i| i + 1);
                    match rotation(i, 2) {
                        Some(RotateOp::Create) => {
                            files.push(f.written);
                            f.written = 0;
                            f.recorded = 0;
                            op = None;
                        }
                        Some(_) => op = Some(i),
                        None => unreachable!(),
                    }
                }
            }
        }
        files.push(f.written);
        assert_eq!(total, 10_000);
        assert_eq!(files, [4000, 4000, 2000]);
        assert!(files.iter().all(|n| n % LINE == 0));
    }

    #[test]
    fn plt_073_a_caught_up_file_waits_for_new_lines() {
        let mut s = after_command(0);
        s.line_added(100);
        s.caught_up();
        s.command_ended(50_000);
        let f = file(10, 10, 5);
        assert_eq!(s.deadline(&f), Some(52_000));
        s.line_added(50_500);
        assert_eq!(s.deadline(&f), Some(51_500));
    }
}
