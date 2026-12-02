//! Diagnostic build (feature `diag-bootsel`, RP2040), for boards without a
//! debug probe: a panic, a fault or a hang of core 0 ends in the UF2 boot
//! loader with the RAM kept, so the crash record [`CRASH`] and the log ring
//! can be read over USB with `picotool save -r <from> <to> file`.
//!
//! - A panic records its location and message, a HardFault the stacked PC
//!   and LR, then both enter the boot loader.
//! - The watchdog runs from [`arm`] with a 6 s timeout; [`stage`] feeds it
//!   and records how far start-up got. When it expires, the reset handler
//!   sees the watchdog's timer reason before the RAM is initialized and
//!   enters the boot loader (`check_after_reset`).

use core::fmt::Write;
use core::mem::MaybeUninit;

const WATCHDOG: usize = 0x4005_8000;
const PSM_WDSEL: usize = 0x4001_0008;
const MAGIC: u32 = 0x5350_4B44;

/// What the reader finds at `CRASH`: `magic`, `kind` (1 panic, 2 fault,
/// 3 hang), `stage`, `pc`, `lr`, `line`, then the file and message texts.
#[repr(C)]
pub struct Crash {
    pub magic: u32,
    pub kind: u32,
    pub stage: u32,
    pub pc: u32,
    pub lr: u32,
    pub line: u32,
    pub file: [u8; 64],
    pub msg: [u8; 160],
}

#[unsafe(link_section = ".uninit.crash")]
pub static mut CRASH: MaybeUninit<Crash> = MaybeUninit::uninit();

fn crash() -> *mut Crash {
    (&raw mut CRASH).cast()
}

/// Enters the boot loader through the ROM's `reset_usb_boot`, looked up
/// without RAM state so it works from the reset handler too.
pub fn bootsel() -> ! {
    // SAFETY: the RP2040 ROM keeps the function table pointer at 0x14 and
    // the lookup function at 0x18 (datasheet 2.8.3); 'U','B' names
    // reset_usb_boot(gpio_mask, disable_interface_mask), which does not
    // return.
    unsafe {
        let table = usize::from(core::ptr::with_exposed_provenance::<u16>(0x14).read_volatile());
        let lookup = usize::from(core::ptr::with_exposed_provenance::<u16>(0x18).read_volatile());
        let lookup: extern "C" fn(*const u16, u32) -> usize = core::mem::transmute(lookup);
        let f = lookup(
            core::ptr::with_exposed_provenance(table),
            u32::from(b'U') | u32::from(b'B') << 8,
        );
        let f: extern "C" fn(u32, u32) -> ! = core::mem::transmute(f);
        f(0, 0)
    }
}

fn reg(addr: usize) -> *mut u32 {
    core::ptr::with_exposed_provenance_mut(addr)
}

/// Called first by the reset handler: after a watchdog timeout the RAM
/// still holds the log and the record, so the board enters the boot loader.
pub fn check_after_reset() {
    // SAFETY: WATCHDOG.REASON is a read-only status register.
    let reason = unsafe { reg(WATCHDOG + 0x08).read_volatile() };
    // SAFETY: SCRATCH0 survives the watchdog reset; [`arm`] sets it, so a
    // timer reset the boot ROM causes (after a UF2 download) does not count.
    let armed = unsafe { reg(WATCHDOG + 0x0c).read_volatile() } == MAGIC;
    // SAFETY: clears the marker for the next start.
    unsafe { reg(WATCHDOG + 0x0c).write_volatile(0) };
    if reason & 1 != 0 && armed {
        // SAFETY: the record lies in .uninit, which start-up does not touch.
        unsafe {
            let c = crash();
            (*c).magic = MAGIC;
            (*c).kind = 3;
        }
        bootsel();
    }
}

/// Starts the watchdog: 6 s, paused while a debugger halts a core, and a
/// timeout resets everything but the oscillators and the RAM.
pub fn arm() {
    // SAFETY: plain register writes to the watchdog and the power-on state
    // machine; nothing else in this build uses the watchdog timer.
    unsafe {
        let c = crash();
        (*c).magic = 0;
        (*c).stage = 0;
        reg(PSM_WDSEL).write_volatile(0x1_f03c);
        reg(WATCHDOG + 0x0c).write_volatile(MAGIC);
        feed();
        reg(WATCHDOG).write_volatile(1 << 30 | 1 << 26 | 1 << 25 | 1 << 24);
    }
}

fn feed() {
    // RP2040-E1: the counter counts down twice per tick, so 12 000 000
    // ticks of 1 µs are 6 s.
    // SAFETY: WATCHDOG.LOAD reloads the counter.
    unsafe { reg(WATCHDOG + 0x04).write_volatile(12_000_000) }
}

/// Records start-up progress and feeds the watchdog.
pub fn stage(n: u32) {
    // SAFETY: the record is written only by core 0.
    unsafe { (*crash()).stage = n }
    feed();
}

struct Buf<'a>(&'a mut [u8], usize);

impl Write for Buf<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &b in s.as_bytes() {
            if self.1 + 1 < self.0.len() {
                self.0[self.1] = b;
                self.1 += 1;
            }
        }
        Ok(())
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    cortex_m::interrupt::disable();
    // SAFETY: stops the watchdog, so it does not reset the boot loader.
    unsafe { reg(WATCHDOG).write_volatile(0) };
    // SAFETY: interrupts are off; the record is plain memory.
    unsafe {
        let c = crash();
        (*c).magic = MAGIC;
        (*c).kind = 1;
        (*c).file = [0; 64];
        (*c).msg = [0; 160];
        if let Some(l) = info.location() {
            (*c).line = l.line();
            let _ = Buf(&mut (*c).file, 0).write_str(l.file());
        }
        let _ = write!(Buf(&mut (*c).msg, 0), "{}", info.message());
    }
    bootsel()
}

#[cortex_m_rt::exception]
unsafe fn HardFault(ef: &cortex_m_rt::ExceptionFrame) -> ! {
    // SAFETY: the fault handler is the only code running; the watchdog
    // stops so it does not reset the boot loader.
    unsafe {
        reg(WATCHDOG).write_volatile(0);
        let c = crash();
        (*c).magic = MAGIC;
        (*c).kind = 2;
        (*c).pc = ef.pc();
        (*c).lr = ef.lr();
    }
    bootsel()
}
