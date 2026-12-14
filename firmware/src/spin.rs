//! Busy waits counted in CPU cycles.
//!
//! `cortex_m::asm::delay(n)` runs its loop (`subs`, then a taken `bne`)
//! `n` times. On both chips one pass takes 3 cycles, measured on the rig
//! on 2026-12-14: 1,000,000 passes took 15.0 ms at 200 MHz (RP2040) and
//! 20.0 ms at 150 MHz (RP2350). Counted as cycles, every wait ran three
//! times as long as asked; a selection delay of 1 ms took 3 ms.

/// CPU cycles one pass of the delay loop takes.
const LOOP_CYCLES: u32 = 3;

/// Waits at least `n` CPU cycles.
#[inline(always)]
pub fn cycles(n: u32) {
    cortex_m::asm::delay(n.div_ceil(LOOP_CYCLES));
}
