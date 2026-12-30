//! The log and LED the imaging reports to (INI-033, INI-060, INI-061).

use core::fmt::Arguments;

use crate::probe::{Identity, Kind, NotReady, Target};

/// What a probe found on an ID, for a view of the bus (WEB-176).
#[derive(Clone, Copy, Debug)]
pub enum Seen<'a> {
    NoResponse,
    NotReady,
    /// Nothing on LUN 0.
    NoDevice,
    /// A device type the initiator does not image (INI-035).
    Unsupported(u8),
    /// A command of the probe failed.
    Failed,
    Found(&'a Target),
    /// A device that answers and is not ready (INI-005).
    Waiting(&'a Identity, Kind, NotReady, (u64, u32)),
}

/// How an imaging job ended (WEB-176).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobEnd {
    /// Every sector read or skipped; `bad` were skipped.
    Done { bad: u64 },
    /// Stopped on request (INI-006); the image was deleted on request.
    Stopped { deleted: bool },
    /// The device or the card failed, or a removable medium changed.
    Failed,
}

/// Where the initiator's messages and progress go.
pub trait Log {
    /// A user-facing log line, without line end.
    fn info(&mut self, line: Arguments<'_>);
    /// A line for debug logging only.
    fn debug(&mut self, line: Arguments<'_>);
    /// Copy progress for the LED (INI-060): `done` of `total` units.
    fn progress(&mut self, _done: u64, _total: u64) {}
    /// The LED during a probe (INI-031): on while probing.
    fn probing(&mut self, _on: bool) {}
    /// A probe of `id` ended (WEB-176).
    fn seen(&mut self, _id: u8, _seen: Seen<'_>) {}
    /// Imaging of `id` into `name` starts: `total` units of `unit` bytes;
    /// a tape has `total` 0 (WEB-176).
    fn job(&mut self, _id: u8, _name: &str, _total: u64, _unit: u32) {}
    /// The imaging of `id` ended (WEB-176).
    fn job_done(&mut self, _id: u8, _end: JobEnd) {}
    /// A stop of the running job was asked for (INI-006).
    fn stop_requested(&mut self) -> bool {
        false
    }
    /// The image of the stopped job is to be deleted (INI-006).
    fn discard_requested(&mut self) -> bool {
        false
    }
}

/// A log that drops everything.
pub struct NoLog;

impl Log for NoLog {
    fn info(&mut self, _: Arguments<'_>) {}
    fn debug(&mut self, _: Arguments<'_>) {}
}
