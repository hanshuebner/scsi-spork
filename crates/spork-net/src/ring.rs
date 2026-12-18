//! A ring of Ethernet frames between the two cores: one side puts frames
//! in, the other takes them out, without a lock (single producer, single
//! consumer). The WiFi link on core 1 fills the receive ring and empties
//! the transmit ring; the SCSI bus on core 0 does the opposite.
//!
//! Only loads and stores of the counters are used, which the RP2040 has
//! too.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::crc::crc32;

/// Bytes a slot holds: the longest frame a host sends (NET-19) and the
/// longest received frame with its CRC (NET-15).
pub const SLOT: usize = 1520;

/// Received frames longer than this are dropped (NET-15).
pub const RECEIVED_MAX: usize = 1516;

/// Received frames shorter than this are padded with zeros (NET-15).
const MIN_FRAME: usize = 60;

struct Slot {
    len: u16,
    data: [u8; SLOT],
}

/// What [`Ring::push_received`] did with a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Push {
    Queued,
    /// The ring is full; the frames in it stay (NET-15).
    Full,
    /// Longer than [`RECEIVED_MAX`] (NET-15).
    TooLong,
    /// The interface is disabled (NET-23).
    Disabled,
}

/// `N` frames, each up to [`SLOT`] bytes.
pub struct Ring<const N: usize> {
    slots: UnsafeCell<[Slot; N]>,
    /// Frames put in so far; only the producer writes it.
    head: AtomicU32,
    /// Frames taken out so far; only the consumer writes it.
    tail: AtomicU32,
    /// Frames dropped because the ring was full.
    dropped: AtomicU32,
    /// The consumer takes frames (NET-23); the producer drops them
    /// otherwise.
    enabled: AtomicBool,
}

// SAFETY: a slot is written by the producer only while it is outside
// `tail..head`, and read by the consumer only while it is inside; the
// counters' release stores and acquire loads order the slot's bytes.
unsafe impl<const N: usize> Sync for Ring<N> {}

impl<const N: usize> Default for Ring<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Ring<N> {
    pub const fn new() -> Self {
        Ring {
            slots: UnsafeCell::new(
                [const {
                    Slot {
                        len: 0,
                        data: [0; SLOT],
                    }
                }; N],
            ),
            head: AtomicU32::new(0),
            tail: AtomicU32::new(0),
            dropped: AtomicU32::new(0),
            enabled: AtomicBool::new(false),
        }
    }

    fn slot(&self, n: u32) -> *mut Slot {
        // SAFETY: the index is below N.
        unsafe { (*self.slots.get()).as_mut_ptr().add(n as usize % N) }
    }

    /// Frames waiting.
    pub fn len(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        head.wrapping_sub(self.tail.load(Ordering::Relaxed)) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Frames dropped because the ring was full, since the start.
    pub fn dropped(&self) -> u32 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    // ---- producer ----

    /// Puts in a frame of `len` bytes that `fill` writes; `false` when the
    /// ring is full (counted) or `len` exceeds a slot. Producer only.
    pub fn push_with(&self, len: usize, fill: impl FnOnce(&mut [u8])) -> bool {
        if len > SLOT {
            return false;
        }
        let head = self.head.load(Ordering::Relaxed);
        if head.wrapping_sub(self.tail.load(Ordering::Acquire)) as usize >= N {
            self.dropped.fetch_add_relaxed();
            return false;
        }
        // SAFETY: the slot at `head` is outside `tail..head`; the consumer
        // does not read it until the store below.
        let slot = unsafe { &mut *self.slot(head) };
        fill(&mut slot.data[..len]);
        slot.len = len as u16;
        self.head.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// Puts in a frame as sent (NET-16). Producer only.
    pub fn push(&self, frame: &[u8]) -> bool {
        self.push_with(frame.len(), |d| d.copy_from_slice(frame))
    }

    /// Puts in a received frame while the interface is enabled: padded
    /// with zeros to 60 bytes, followed by its CRC-32, least significant
    /// byte first (NET-15). Producer only.
    pub fn push_received(&self, frame: &[u8]) -> Push {
        if !self.enabled() {
            return Push::Disabled;
        }
        if frame.len() > RECEIVED_MAX {
            return Push::TooLong;
        }
        let body = frame.len().max(MIN_FRAME);
        let queued = self.push_with(body + 4, |d| {
            d[..frame.len()].copy_from_slice(frame);
            d[frame.len()..body].fill(0);
            let crc = crc32(&d[..body]);
            d[body..].copy_from_slice(&crc.to_le_bytes());
        });
        if queued { Push::Queued } else { Push::Full }
    }

    // ---- consumer ----

    /// The oldest frame, which stays in the ring until [`pop`](Ring::pop).
    /// Consumer only.
    pub fn front(&self) -> Option<&[u8]> {
        let tail = self.tail.load(Ordering::Relaxed);
        if self.head.load(Ordering::Acquire) == tail {
            return None;
        }
        // SAFETY: the slot at `tail` is inside `tail..head`; the producer
        // does not write it until `pop` moves `tail` past it.
        let slot = unsafe { &*self.slot(tail) };
        Some(&slot.data[..usize::from(slot.len)])
    }

    /// Drops the oldest frame. Consumer only.
    pub fn pop(&self) {
        let tail = self.tail.load(Ordering::Relaxed);
        if self.head.load(Ordering::Acquire) != tail {
            self.tail.store(tail.wrapping_add(1), Ordering::Release);
        }
    }

    /// Enables or disables reception; enabling empties the ring (NET-23).
    /// Consumer only.
    pub fn set_enabled(&self, on: bool) {
        if on {
            self.tail
                .store(self.head.load(Ordering::Acquire), Ordering::Release);
        }
        self.enabled.store(on, Ordering::Relaxed);
    }
}

/// An increment by load and store: only the producer counts drops.
trait AddRelaxed {
    fn fetch_add_relaxed(&self);
}

impl AddRelaxed for AtomicU32 {
    fn fetch_add_relaxed(&self) {
        self.store(
            self.load(Ordering::Relaxed).wrapping_add(1),
            Ordering::Relaxed,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_15_short_frame_padded_to_60_with_crc() {
        let r: Ring<4> = Ring::new();
        r.set_enabled(true);
        assert_eq!(r.push_received(&[0xAA; 14]), Push::Queued);
        let f = r.front().unwrap();
        assert_eq!(f.len(), 64);
        assert_eq!(&f[..14], &[0xAA; 14]);
        assert!(f[14..60].iter().all(|&b| b == 0));
        assert_eq!(f[60..], crc32(&f[..60]).to_le_bytes());
    }

    #[test]
    fn net_15_long_frame_dropped() {
        let r: Ring<4> = Ring::new();
        r.set_enabled(true);
        assert_eq!(r.push_received(&[0; 1517]), Push::TooLong);
        assert_eq!(r.push_received(&[0; 1516]), Push::Queued);
        assert_eq!(r.front().unwrap().len(), 1520);
    }

    #[test]
    fn net_15_full_ring_keeps_its_frames_and_counts_the_drop() {
        let r: Ring<2> = Ring::new();
        r.set_enabled(true);
        assert_eq!(r.push_received(&[1; 60]), Push::Queued);
        assert_eq!(r.push_received(&[2; 60]), Push::Queued);
        assert_eq!(r.push_received(&[3; 60]), Push::Full);
        assert_eq!(r.dropped(), 1);
        assert_eq!(r.front().unwrap()[0], 1);
        r.pop();
        assert_eq!(r.front().unwrap()[0], 2);
        r.pop();
        assert!(r.front().is_none());
        assert_eq!(r.push_received(&[4; 60]), Push::Queued);
        assert_eq!(r.front().unwrap()[0], 4);
    }

    #[test]
    fn net_23_disabled_drops_and_enable_empties() {
        let r: Ring<4> = Ring::new();
        assert_eq!(r.push_received(&[1; 60]), Push::Disabled);
        r.set_enabled(true);
        r.push_received(&[1; 60]);
        r.push_received(&[2; 60]);
        r.set_enabled(true);
        assert!(r.is_empty());
    }

    #[test]
    fn net_16_sent_frame_unchanged() {
        let r: Ring<2> = Ring::new();
        assert!(r.push(&[7; 42]));
        assert_eq!(r.front().unwrap(), &[7; 42]);
        assert!(!r.push(&[0; SLOT + 1]));
    }
}
