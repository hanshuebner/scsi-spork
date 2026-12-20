//! Helpers shared by the PIO program tests.

use pio_sim::{Loaded, Pio, SmConfig};
use spork_pio::{Shift, SmProgram};

fn shift(s: Shift) -> pio_sim::Shift {
    pio_sim::Shift {
        threshold: s.threshold,
        right: s.right,
        auto: s.auto,
    }
}

/// Loads `p` and builds the state machine configuration from its settings,
/// as the firmware does.
pub fn load(pio: &mut Pio, p: &SmProgram) -> (Loaded, SmConfig) {
    let l = pio.load(&p.program);
    let mut c = l.config();
    if let Some((base, count)) = p.out_pins {
        c.out_base = base;
        c.out_count = count;
    }
    c.in_base = p.in_base;
    c.side_set_base = p.side_set_base.unwrap_or(0);
    c.jmp_pin = p.jmp_pin.unwrap_or(0);
    if let Some((base, count)) = p.set_pins {
        c.set_base = base;
        c.set_count = count;
    }
    c.shift_in = shift(p.shift_in);
    c.shift_out = shift(p.shift_out);
    c.join_tx = p.join_tx;
    (l, c)
}
