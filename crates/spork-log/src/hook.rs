//! Log lines of library crates: [`emit`] calls `spork_log`, which the
//! firmware defines with `#[unsafe(no_mangle)]` and this signature.

use core::fmt::Arguments;

use crate::Level;

unsafe extern "Rust" {
    fn spork_log(level: Level, args: Arguments<'_>);
}

/// Hands a line to the firmware's text log.
#[inline(never)]
pub fn emit(level: Level, args: Arguments<'_>) {
    // SAFETY: the firmware defines `spork_log` with this signature.
    unsafe { spork_log(level, args) }
}
