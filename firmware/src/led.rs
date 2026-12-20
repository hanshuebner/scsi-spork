//! The status LED (PLT-080 to PLT-083b): the board's LED GPIO
//! (`board::current::LED_GPIO`, GPIO25 of a module without WiFi on the v2
//! Desktop), driven by core 0; CYW43 GPIO 0 on wireless modules,
//! driven by core 1 through the WiFi driver while core 0 only records
//! the state (PLT-081). The patterns and levels come from `spork_led`.

use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};

use embassy_rp::Peri;
use embassy_rp::gpio::Flex;
use embassy_time::{Duration, Instant};
use spork_led::{Drive, Led, Mode, Pattern};

use crate::web::CsCell;

use crate::board::current::{LED_ACTIVE_LOW, LED_GPIO, LedPin};

/// The LED's SIO bank and bit.
const BANK: usize = (LED_GPIO / 32) as usize;
const BIT: u32 = 1 << (LED_GPIO % 32);

/// How often in ms core 1 looks at the state, and the shortest time
/// between two changes of the CYW43 LED (PLT-081).
const HOLD_MS: u32 = 20;

/// The LED's state, and for core 1 the level it set last (2 before the
/// first) and when.
struct State {
    led: Led,
    shown: u8,
    set_at: u32,
}

static STATE: CsCell<State> = CsCell::new(State {
    led: Led::new(),
    shown: 2,
    set_at: 0,
});

/// Where the LED is: [`NONE`], [`GPIO`] or [`CYW43`].
static OUT: AtomicU8 = AtomicU8::new(NONE);
const NONE: u8 = 0;
const GPIO: u8 = 1;
const CYW43: u8 = 2;

/// How core 0 shows activity on GPIO25 at once: [`DIRECT_NORMAL`],
/// [`DIRECT_INVERTED`], or 0 while a pattern runs or the LED is off.
static DIRECT: AtomicU8 = AtomicU8::new(0);
const DIRECT_NORMAL: u8 = 1;
const DIRECT_INVERTED: u8 = 2;

/// A target is selected (PLT-082).
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// A selection began since core 1 last looked (PLT-081).
static SEEN: AtomicBool = AtomicBool::new(false);

/// `EjectBlinkTimes` (upper half) and `EjectBlinkPeriod` per ID (DSK-80).
static EJECT: [AtomicU32; 8] = [const { AtomicU32::new(20 << 16 | 50) }; 8];

/// The LED's millisecond clock; read under the state's lock.
#[inline(never)]
fn now_ms() -> u32 {
    (Instant::now().as_ticks() / (embassy_time::TICK_HZ / 1000)) as u32
}

/// The LED is GPIO25 (a module without WiFi), which the firmware update's
/// installer drives itself (PLT-115).
pub fn on_gpio() -> bool {
    OUT.load(Relaxed) == GPIO
}

/// GPIO25 is the LED: a module without WiFi.
pub fn attach_gpio(pin: Peri<'_, LedPin>) {
    // The pin stays an SIO GPIO for the firmware's lifetime; its output
    // enable and level are set through the SIO in [`poll`] and [`active`].
    core::mem::forget(Flex::new(pin));
    OUT.store(GPIO, Relaxed);
    step(Op::Look { no_card: false });
}

/// CYW43 GPIO 0 is the LED: a wireless module whose chip runs.
pub fn attach_cyw43() {
    OUT.store(CYW43, Relaxed);
}

/// A look at or a change of the LED's state.
enum Op {
    /// Core 0 between commands; blink code 5 repeats while no card
    /// answers (PLT-083a).
    Look {
        no_card: bool,
    },
    Mode(Mode),
    Show(Pattern),
    Queue(Pattern),
}

/// Applies `op` and drives GPIO25; returns the
/// milliseconds until the output changes next and until the running and
/// queued patterns end.
#[inline(never)]
fn step(op: Op) -> (u32, u32) {
    let (drive, wait, remaining, direct) = STATE.with(|s| {
        let now = now_ms();
        match op {
            Op::Look { no_card } => {
                if no_card && !s.led.running(now) {
                    s.led.show(Pattern::code(5), now);
                }
            }
            Op::Mode(m) => s.led.set_mode(m),
            Op::Show(p) => s.led.show(p, now),
            Op::Queue(p) => s.led.queue(p, now),
        }
        let (drive, wait) = s.led.output(ACTIVE.load(Relaxed), now);
        // A pattern runs while a change is due.
        let direct = match s.led.mode() {
            _ if wait != u32::MAX => 0,
            Mode::Normal => DIRECT_NORMAL,
            Mode::Inverted => DIRECT_INVERTED,
            Mode::Off => 0,
        };
        (drive, wait, s.led.remaining(now), direct)
    });
    if OUT.load(Relaxed) == GPIO {
        let oe = embassy_rp::pac::SIO.gpio_oe(BANK);
        match drive {
            Drive::Level(high) => {
                set(high);
                oe.value_set().write_value(BIT);
            }
            Drive::Release => oe.value_clr().write_value(BIT),
        }
        DIRECT.store(direct, Relaxed);
    }
    (wait, remaining)
}

/// Core 0, between commands: repeats blink code 5 while `no_card`
/// (PLT-083a), drives GPIO25, and returns when to look again.
#[inline(never)]
pub fn poll(no_card: bool) -> Instant {
    let (wait, _) = step(Op::Look { no_card });
    Instant::now() + Duration::from_millis(wait.into())
}

/// Sets the mode from the effective `InvertStatusLED` and
/// `DisableStatusLED` (PLT-083b).
pub fn configure(invert: bool, disable: bool) {
    step(Op::Mode(Mode::of(invert, disable)));
}

/// Sets `EjectBlinkTimes` and `EjectBlinkPeriod` of `id` (DSK-80).
pub fn set_eject(id: usize, times: u32, period_ms: u32) {
    if let Some(e) = EJECT.get(id) {
        e.store(times.min(0xffff) << 16 | period_ms.min(0xffff), Relaxed);
    }
}

/// Starts `p`, replacing a running pattern (PLT-083); returns the
/// milliseconds until it ends.
pub fn show(p: Pattern) -> u32 {
    step(Op::Show(p)).1
}

/// Starts `p` when the running pattern ends (NET-14); returns the
/// milliseconds until both have ended.
pub fn queue(p: Pattern) -> u32 {
    step(Op::Queue(p)).1
}

/// The eject pattern of `id` (DSK-80, CDR-61).
#[inline(never)]
pub fn eject(id: u8) {
    let e = EJECT[usize::from(id) & 7].load(Relaxed);
    show(Pattern::eject(e >> 16, e & 0xffff));
}

/// Blink code 1 at the end of a load, 3 when it found no images
/// (PLT-083a).
#[inline(never)]
pub fn loaded(no_images: bool) {
    show(Pattern::code(if no_images { 3 } else { 1 }));
}

/// Plays blink code 2 to its end (PLT-083a, BCF-71); the device restarts
/// next, so it waits in place.
#[inline(never)]
pub fn reset_code() {
    let end = Instant::now() + Duration::from_millis(show(Pattern::code(2)).into());
    while Instant::now() < end {
        let at = poll(false).min(end);
        while Instant::now() < at {}
    }
}

/// A target is selected or the bus went free (PLT-082). On GPIO25 the
/// level is one SIO write; core 1 finds the selection at its next look.
#[inline(always)]
pub fn active(on: bool) {
    ACTIVE.store(on, Relaxed);
    match DIRECT.load(Relaxed) {
        DIRECT_NORMAL => set(on),
        DIRECT_INVERTED => set(!on),
        _ => {
            if on {
                SEEN.store(true, Relaxed);
            }
        }
    }
}

#[inline(always)]
fn set(on: bool) {
    let out = embassy_rp::pac::SIO.gpio_out(BANK);
    if on != LED_ACTIVE_LOW {
        out.value_set().write_value(BIT);
    } else {
        out.value_clr().write_value(BIT);
    }
}

/// Core 1: the level to set on CYW43 GPIO 0 when it is to change now,
/// else when to look again. Core 1 looks every [`HOLD_MS`] and changes
/// the LED at most that often; a selection that began and ended in
/// between lights the LED for that time (PLT-081).
#[inline(never)]
pub fn look() -> Result<bool, Instant> {
    let looked = STATE.with(|s| {
        let now = now_ms();
        let since = now.wrapping_sub(s.set_at);
        if since < HOLD_MS {
            return Err(HOLD_MS - since);
        }
        let seen = SEEN.load(Relaxed);
        if seen {
            SEEN.store(false, Relaxed);
        }
        let (drive, wait) = s.led.output(ACTIVE.load(Relaxed) || seen, now);
        let high = drive.high();
        if s.shown != u8::from(high) {
            s.shown = u8::from(high);
            s.set_at = now;
            return Ok(high);
        }
        Err(wait.min(HOLD_MS))
    });
    looked.map_err(|ms| Instant::now() + Duration::from_millis(ms.into()))
}
