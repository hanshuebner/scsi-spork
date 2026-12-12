//! The text log (PLT-LOG): a RAM ring buffer of CRLF-terminated lines
//! (PLT-070), the line prefix and the number formats of PLT-071, and the
//! debug switch with its per-target mask (PLT-074), and when the lines go
//! to `log.txt` in which steps ([`schedule`], PLT-073).
//!
//! Library crates log through [`hook::emit`] (feature `hook`), which
//! calls `spork_log`, a function the firmware defines; their log macros
//! use defmt format strings, which [`defmt_style`] renders as text.

#![no_std]

#[cfg(test)]
extern crate std;

pub mod defmt_style;
mod format;
#[cfg(feature = "hook")]
pub mod hook;
mod line;
mod ring;
pub mod schedule;
pub mod supply;

use core::sync::atomic::{AtomicBool, AtomicU16, Ordering};

pub use format::{Bytes, Hex8, Hex32, Text};
pub use line::{Line, prefix};
pub use ring::{Ring, Unread};

/// Severity of a log line. Debug lines are written only with debug on
/// (PLT-074); the others are normal lines (PLT-071).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Debug,
    Info,
    Warn,
}

/// `Debug = Yes` (PLT-074).
static DEBUG: AtomicBool = AtomicBool::new(false);
/// `[log] time-of-day` (PLT-071).
static TIME_OF_DAY: AtomicBool = AtomicBool::new(false);

/// Sets `[log] time-of-day`: every line gets the prefix of [`prefix`]
/// with the local time (PLT-071).
pub fn set_time_of_day(on: bool) {
    TIME_OF_DAY.store(on, Ordering::Relaxed);
}

/// `[log] time-of-day` is on.
#[inline(always)]
pub fn time_of_day() -> bool {
    TIME_OF_DAY.load(Ordering::Relaxed)
}
/// `DebugLogMask`: the target IDs whose debug lines are logged.
static MASK: AtomicU16 = AtomicU16::new(0xFFFF);
/// Debug lines are logged now: debug is on and no target is selected, or
/// the selected target's bit is in the mask.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Sets debug logging and the target mask (PLT-074); no target is
/// selected afterwards.
pub fn configure(debug: bool, mask: u16) {
    DEBUG.store(debug, Ordering::Relaxed);
    MASK.store(mask, Ordering::Relaxed);
    ACTIVE.store(debug, Ordering::Relaxed);
}

/// Turns debug logging over (the console's `d` key, PLT-074), keeping
/// the target mask; the new state.
pub fn toggle_debug() -> bool {
    let on = !DEBUG.load(Ordering::Relaxed);
    DEBUG.store(on, Ordering::Relaxed);
    ACTIVE.store(on, Ordering::Relaxed);
    on
}

/// Debug logging is on (`Debug = Yes`), whatever target is selected.
#[inline(always)]
pub fn debug_on() -> bool {
    DEBUG.load(Ordering::Relaxed)
}

/// Marks the target selected now, `None` when the bus is free: debug
/// lines while a target is selected are logged only when its bit is in
/// `DebugLogMask` (PLT-074).
#[inline(always)]
pub fn select(target: Option<u8>) {
    if !DEBUG.load(Ordering::Relaxed) {
        return;
    }
    let active = match target {
        None => true,
        Some(id) => MASK.load(Ordering::Relaxed) & (1 << (id & 15)) != 0,
    };
    ACTIVE.store(active, Ordering::Relaxed);
}

/// Debug lines are logged now (see [`select`]): one load, for the check
/// on the command path.
#[inline(always)]
pub fn debug_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_074_debug_mask_applies_while_a_target_is_selected() {
        configure(true, 0b0000_1000);
        assert!(debug_active());
        select(Some(3));
        assert!(debug_active());
        select(Some(4));
        assert!(!debug_active());
        select(None);
        assert!(debug_active());
        configure(false, 0xFF);
        select(Some(3));
        assert!(!debug_active());
        assert!(!debug_on());
        assert!(toggle_debug());
        assert!(debug_on() && debug_active());
        select(Some(9));
        assert!(!debug_active());
        assert!(!toggle_debug());
        assert!(!debug_on() && !debug_active());
    }
}
