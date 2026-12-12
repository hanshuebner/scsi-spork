//! The log and LED the imaging reports to (INI-033, INI-060, INI-061).

use core::fmt::Arguments;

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
}

/// A log that drops everything.
pub struct NoLog;

impl Log for NoLog {
    fn info(&mut self, _: Arguments<'_>) {}
    fn debug(&mut self, _: Arguments<'_>) {}
}
