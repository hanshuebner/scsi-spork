//! The main stack: on the RP2350 a hardware limit at the end of the
//! static data, so an overflow faults instead of overwriting it, and on
//! both chips a fill pattern to log how deep the stack went.

const FILL: u32 = 0x5741_434B;

unsafe extern "C" {
    static __euninit: u32;
}

fn bottom() -> *mut u32 {
    (&raw const __euninit).cast_mut()
}

/// Sets MSPLIM to the end of the static data (RP2350) and fills the
/// unused stack below the current frame.
pub fn guard() {
    let bottom = bottom();
    // SAFETY: the stack runs from the top of RAM down to the end of the
    // static data; the words filled lie between that end and 256 bytes
    // below the current stack pointer, which no frame uses yet.
    unsafe {
        #[cfg(feature = "rp2350")]
        cortex_m::register::msplim::write(bottom as u32);
        let sp = cortex_m::register::msp::read() as *mut u32;
        let mut p = bottom;
        while p < sp.sub(64) {
            p.write_volatile(FILL);
            p = p.add(1);
        }
    }
}

/// Bytes of stack never used since [`guard`].
pub fn unused() -> usize {
    let mut p = bottom();
    let mut n = 0;
    // SAFETY: reads the filled region from its bottom up to the first word
    // a frame has written.
    unsafe {
        while p.read_volatile() == FILL {
            p = p.add(1);
            n += 4;
        }
    }
    n
}

/// Runs `f` on the stack `region` (its stack limit set to the region's
/// bottom) and returns its result. For work that needs more stack than
/// the main stack has, at a time `region` is otherwise unused.
#[cfg(feature = "rp2350")]
pub fn on_stack<R>(region: &mut [u8], f: impl FnOnce() -> R) -> R {
    let mut f = Some(f);
    let mut result = None;
    let mut call = || result = Some((f.take().expect("called once"))());
    let mut call: &mut dyn FnMut() = &mut call;

    extern "C" fn trampoline(ctx: *mut &mut dyn FnMut()) {
        // SAFETY: `ctx` points at `call` in the frame of `on_stack`, which
        // outlives this call.
        unsafe { (*ctx)() }
    }

    let range = region.as_mut_ptr_range();
    let bottom = (range.start as usize + 7) & !7;
    let top = range.end as usize & !7;
    let limit = cortex_m::register::msplim::read();
    // SAFETY: the stack moves to `region`, which the caller does not use
    // while `f` runs; r4 (callee-saved) keeps the old stack pointer across
    // the call, the caller-saved registers are clobbered, and the limit
    // follows the stack.
    unsafe {
        cortex_m::register::msplim::write(bottom as u32);
        core::arch::asm!(
            "mov r4, sp",
            "mov sp, {top}",
            "blx {f}",
            "mov sp, r4",
            top = in(reg) top,
            f = in(reg) trampoline as extern "C" fn(*mut &mut dyn FnMut()),
            inout("r0") &raw mut call => _,
            out("r1") _,
            out("r2") _,
            out("r3") _,
            out("r4") _,
            out("r12") _,
            out("lr") _,
            out("d0") _,
            out("d1") _,
            out("d2") _,
            out("d3") _,
            out("d4") _,
            out("d5") _,
            out("d6") _,
            out("d7") _,
        );
        cortex_m::register::msplim::write(limit);
    }
    result.expect("ran")
}

/// [`on_stack`] on the RP2040 (Cortex-M0+: no stack limit register, no
/// floating-point registers): the start-up's card load runs on the RAM
/// region of BCF-48 before the region goes to its use (PLT-057b).
#[cfg(feature = "rp2040")]
pub fn on_stack<R>(region: &mut [u8], f: impl FnOnce() -> R) -> R {
    let mut f = Some(f);
    let mut result = None;
    let mut call = || result = Some((f.take().expect("called once"))());
    let mut call: &mut dyn FnMut() = &mut call;

    extern "C" fn trampoline(ctx: *mut &mut dyn FnMut()) {
        // SAFETY: `ctx` points at `call` in the frame of `on_stack`, which
        // outlives this call.
        unsafe { (*ctx)() }
    }

    let top = region.as_mut_ptr_range().end as usize & !7;
    // SAFETY: the stack moves to `region`, which the caller does not use
    // while `f` runs; r4 (callee-saved) keeps the old stack pointer across
    // the call, and the caller-saved registers are clobbered.
    unsafe {
        core::arch::asm!(
            "mov r4, sp",
            "mov sp, {top}",
            "blx {f}",
            "mov sp, r4",
            top = in(reg) top,
            f = in(reg) trampoline as extern "C" fn(*mut &mut dyn FnMut()),
            inout("r0") &raw mut call => _,
            out("r1") _,
            out("r2") _,
            out("r3") _,
            out("r4") _,
            out("r12") _,
            out("lr") _,
        );
    }
    result.expect("ran")
}

/// Fills `region` with the pattern [`untouched`] looks for.
pub fn fill(region: &mut [u8]) {
    for w in region.chunks_exact_mut(4) {
        w.copy_from_slice(&FILL.to_ne_bytes());
    }
}

/// Bytes at the bottom of `region` still holding the fill pattern.
pub fn untouched(region: &[u8]) -> usize {
    region
        .chunks_exact(4)
        .take_while(|w| *w == FILL.to_ne_bytes())
        .count()
        * 4
}
