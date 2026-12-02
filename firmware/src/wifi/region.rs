//! The RAM of the WiFi link: one block that the driver state, the network
//! stack and the socket buffers are placed in at start-up. On the RP2040
//! it is the 64 KiB region WiFi shares with the RAM disk (BCF-48), so its
//! use is counted and logged (OQ-WEB-13).

use core::mem::{align_of, size_of};

pub struct Region {
    base: *mut u8,
    len: usize,
    used: usize,
}

// SAFETY: the region owns its memory; it moves to core 1 once, before
// core 1 places anything in it.
unsafe impl Send for Region {}

impl Region {
    /// A region over `mem`, which nothing else uses from now on.
    pub fn new(mem: &'static mut [u8]) -> Self {
        Self {
            base: mem.as_mut_ptr(),
            len: mem.len(),
            used: 0,
        }
    }

    /// Places the value `f` returns in the region. Panics when the region
    /// is full, which the RAM figures of OQ-WEB-13 rule out.
    pub fn take<T>(&mut self, f: impl FnOnce() -> T) -> &'static mut T {
        let at = self.base as usize + self.used;
        let start = at.next_multiple_of(align_of::<T>()) - self.base as usize;
        let end = start + size_of::<T>();
        assert!(end <= self.len, "WiFi region full");
        self.used = end;
        // SAFETY: [start, end) lies in the region, is aligned for T and
        // overlaps no earlier placement; the region lives for 'static.
        unsafe {
            let p = self.base.add(start).cast::<T>();
            p.write(f());
            &mut *p
        }
    }

    /// Bytes placed so far, with alignment padding.
    pub fn used(&self) -> usize {
        self.used
    }

    pub fn len(&self) -> usize {
        self.len
    }
}
