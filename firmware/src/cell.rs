//! State that only core 0's main task uses, behind a checked borrow.

use core::cell::RefCell;

/// A value that only core 0 uses, for state reached from several places
/// (the printers' shared spool slot). Every access goes through
/// [`Core0Cell::with`]: a second access while one runs panics instead of
/// creating two `&mut` to the same memory, and an access from core 1 or
/// an interrupt handler on another core panics as well. Unlike
/// [`crate::web::CsCell`] it holds no critical section, so the closure may
/// take milliseconds (card writes) without blocking interrupts.
pub struct Core0Cell<T>(RefCell<T>);

// SAFETY: `with` checks that it runs on core 0, and the RefCell checks
// that accesses on that core do not overlap.
unsafe impl<T> Sync for Core0Cell<T> {}

impl<T> Core0Cell<T> {
    pub const fn new(v: T) -> Self {
        Core0Cell(RefCell::new(v))
    }

    /// Runs `f` on the value. Panics on core 1, and when called again
    /// while `f` runs.
    #[track_caller]
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        assert!(
            embassy_rp::pac::SIO.cpuid().read() == 0,
            "Core0Cell used on core 1"
        );
        f(&mut self.0.borrow_mut())
    }
}

/// A value handed out once, as `&'static mut`, to core 0: for state that
/// holds references to core 0's own state (the targets hold the card),
/// which is not `Send` and so cannot live in a `ConstStaticCell`. Taking
/// it twice, or on core 1, panics. The value is a constant, placed in the
/// static, never moved through the stack.
pub struct Core0Once<T> {
    taken: portable_atomic::AtomicBool,
    value: core::cell::UnsafeCell<T>,
}

// SAFETY: the value is handed out once, on core 0, and only that core
// uses it from then on.
unsafe impl<T> Sync for Core0Once<T> {}

impl<T> Core0Once<T> {
    pub const fn new(v: T) -> Self {
        Core0Once {
            taken: portable_atomic::AtomicBool::new(false),
            value: core::cell::UnsafeCell::new(v),
        }
    }

    /// The value; panics on core 1 and when taken before.
    #[track_caller]
    #[allow(
        clippy::mut_from_ref,
        reason = "handed out once, guarded by the flag, as StaticCell does"
    )]
    pub fn take(&'static self) -> &'static mut T {
        assert!(
            embassy_rp::pac::SIO.cpuid().read() == 0,
            "Core0Once taken on core 1"
        );
        assert!(
            !self.taken.swap(true, portable_atomic::Ordering::Relaxed),
            "Core0Once taken twice"
        );
        // SAFETY: the flag lets this run once, so this is the one
        // reference.
        unsafe { &mut *self.value.get() }
    }
}
