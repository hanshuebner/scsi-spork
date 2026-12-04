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
//! - Core 1 counts a heartbeat ([`beat`]) from a timer task of its thread
//!   executor and records progress marks ([`mark`]) at its key points
//!   into the record, with the time of each. [`stage`] on core 0 enters
//!   the boot loader with kind 4 when the heartbeat has stood still for
//!   2 s.
//! - The record names the core that panicked or faulted (SIO CPUID).
//!
//! Marks: 1 core 1 entry, 2 main task, 3 USB task start, 4 region task
//! waits, 5 region task starts its use, 6 heartbeat task; 0x100 + k before
//! and 0x200 + k after a poll of region job k (for the USB link: 0 NCM
//! runner, 1 network stack, 2 DHCP, 3 mDNS, 4 and 5 HTTP workers, 6 link
//! watch), 0x300 + bits 4 to 11 of the worker's buffer address when an
//! HTTP worker accepted a connection.

use core::fmt::Write;
use core::mem::MaybeUninit;
use core::sync::atomic::Ordering;

use portable_atomic::AtomicU32;

const WATCHDOG: usize = 0x4005_8000;
const PSM_WDSEL: usize = 0x4001_0008;
const MAGIC: u32 = 0x5350_4B44;

/// What the reader finds at `CRASH`: `magic`, `kind` (1 panic, 2 fault,
/// 3 hang of core 0, 4 core 1 stalled, 5 core 1 stalled with its stacked
/// PC and LR), `stage`, `pc`, `lr`, `line`, the
/// file and message texts, then `core` (the core that panicked or
/// faulted), core 1's heartbeat count, the uptime in ms when core 0 saw
/// it last advance, the index of the next mark, and the last 16 marks of
/// core 1, each `mark << 20 | ms & 0xfffff`.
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
    pub core: u32,
    pub beat: u32,
    pub beat_seen_ms: u32,
    pub mark_at: u32,
    pub marks: [u32; 16],
    /// The last mark of core 1's interrupt handlers (0x400 and up).
    pub irq: u32,
}

const SIO_CPUID: usize = 0xd000_0000;

fn cpuid() -> u32 {
    // SAFETY: SIO CPUID is a read-only register.
    unsafe { reg(SIO_CPUID).read_volatile() }
}

/// The low 32 bits of the milliseconds since boot, as the crash record
/// keeps them; the watchdog compares them with `wrapping_sub`, which
/// holds across the wrap after 49.7 days.
fn now_ms() -> u32 {
    embassy_time::Instant::now().as_millis() as u32
}

/// Core 1's heartbeat: one more tick of its thread executor.
pub fn beat() {
    // SAFETY: only core 1 writes the count; a torn read cannot happen on
    // a word.
    unsafe {
        let c = crash();
        (*c).beat = (*c).beat.wrapping_add(1);
    }
}

/// Records progress mark `n` of core 1 with the time; marks from 0x400
/// on, of interrupt handlers, go to `irq` alone.
pub fn mark(n: u32) {
    if n >= 0x400 {
        // SAFETY: only core 1's handlers write the field.
        unsafe { (*crash()).irq = n << 20 | (now_ms() & 0xf_ffff) };
        return;
    }
    // SAFETY: only core 1 writes the marks; interrupts are off so its
    // interrupt executor does not interleave.
    cortex_m::interrupt::free(|_| unsafe {
        let c = crash();
        let i = ((*c).mark_at as usize) % 16;
        (*c).marks[i] = n << 20 | (now_ms() & 0xf_ffff);
        (*c).mark_at = (*c).mark_at.wrapping_add(1);
    })
}

/// Core 1's heartbeat count core 0 saw last, and when it changed.
static LAST_BEAT: AtomicU32 = AtomicU32::new(0);
static LAST_BEAT_MS: AtomicU32 = AtomicU32::new(0);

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
        (*c).core = 0;
        (*c).beat = 0;
        (*c).beat_seen_ms = 0;
        (*c).mark_at = 0;
        (*c).marks = [0; 16];
        (*c).irq = 0;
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

/// Records start-up progress and feeds the watchdog while core 1's
/// heartbeat advances; after 2 s without one it enters the boot loader.
pub fn stage(n: u32) {
    // SAFETY: the record's stage is written only by core 0.
    unsafe {
        let c = crash();
        (*c).stage = n;
        // Core 1 panicked or faulted and waits in the boot loader's entry
        // for the watchdog reset, which feeding would hold off.
        if (&raw const (*c).magic).read_volatile() == MAGIC {
            reg(WATCHDOG).write_volatile(0);
            bootsel();
        }
        let beat = (&raw const (*c).beat).read_volatile();
        let now = now_ms();
        if beat != LAST_BEAT.load(Ordering::Relaxed) || beat == 0 {
            LAST_BEAT.store(beat, Ordering::Relaxed);
            LAST_BEAT_MS.store(now, Ordering::Relaxed);
            (*c).beat_seen_ms = now;
        } else if now.wrapping_sub(LAST_BEAT_MS.load(Ordering::Relaxed)) > 2000 {
            reg(WATCHDOG).write_volatile(0);
            (*c).magic = MAGIC;
            (*c).kind = 4;
            (*c).core = 0;
            sample_core1();
            bootsel();
        }
    }
    feed();
}

const SYSCFG_PROC1_NMI_MASK: usize = 0x4000_4004;
const SIO_FIFO_ST: usize = 0xd000_0050;
const SIO_FIFO_WR: usize = 0xd000_0054;
/// SIO_IRQ_PROC1: core 1's FIFO interrupt.
const IRQ_SIO_PROC1: u32 = 16;

/// Makes core 1's FIFO interrupt its NMI and writes the FIFO, so core 1
/// enters `NonMaskableInt` even with interrupts masked, records where it
/// stood (kind 5) and enters the boot loader. Returns after 50 ms when
/// core 1 does not answer.
fn sample_core1() {
    // SAFETY: register writes; core 1's NMI handler only writes the record.
    unsafe {
        reg(SYSCFG_PROC1_NMI_MASK).write_volatile(1 << IRQ_SIO_PROC1);
        if reg(SIO_FIFO_ST).read_volatile() & 2 != 0 {
            reg(SIO_FIFO_WR).write_volatile(0x5350_4B4E);
        }
        cortex_m::asm::sev();
    }
    cortex_m::asm::delay(10_000_000);
}

core::arch::global_asm!(
    ".section .text.NonMaskableInt,\"ax\",%progbits",
    ".global NonMaskableInt",
    ".thumb_func",
    "NonMaskableInt:",
    "mrs r0, msp",
    "ldr r1, =spork_nmi",
    "bx r1",
);

/// Core 1 in its NMI (`sample_core1`): the stacked PC and LR of where it
/// stood go to the record.
///
/// # Safety
///
/// Called only by `NonMaskableInt` with the stack pointer at the
/// exception frame.
#[unsafe(no_mangle)]
unsafe extern "C" fn spork_nmi(frame: *const u32) -> ! {
    // SAFETY: the frame is the hardware-stacked one: r0-r3, r12, lr, pc,
    // xPSR.
    unsafe {
        let c = crash();
        (*c).kind = 5;
        (*c).core = cpuid();
        (*c).lr = frame.add(5).read_volatile();
        (*c).pc = frame.add(6).read_volatile();
    }
    bootsel()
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
        (*c).core = cpuid();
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
        (*c).core = cpuid();
        (*c).pc = ef.pc();
        (*c).lr = ef.lr();
    }
    bootsel()
}
