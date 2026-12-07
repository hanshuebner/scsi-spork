//! The transfer agreements of every SCSI ID, kept in RAM that start-up
//! leaves alone, so that a firmware restart without a bus reset (a
//! firmware update, a restart from the web page or the console, a
//! watchdog reset) carries over what the initiators still hold (TGT-42a).
//! After power-up the CRC does not match and nothing carries over.
//!
//! Core 0's main loop is the one user.

use core::mem::MaybeUninit;

use scsi_target::{AGREEMENT_SLOTS, Agreements};
use spork_config::board_flash::crc32;

const MAGIC: u32 = 0x5350_4147;
/// No agreement with any initiator, or no slot.
const NONE: u8 = 0xFF;

#[repr(C)]
#[derive(Clone, Copy)]
struct Saved {
    magic: u32,
    crc: u32,
    /// Per SCSI ID 0 to 7: the slot that negotiated last, or [`NONE`].
    agreed_by: [u8; 8],
    /// Per SCSI ID and initiator slot: period, offset, width exponent.
    modes: [[[u8; 3]; AGREEMENT_SLOTS]; 8],
}

impl Saved {
    fn bytes(&self) -> &[u8] {
        // SAFETY: `Saved` is `repr(C)` of integers, with no padding (the
        // two words, then byte arrays).
        unsafe {
            core::slice::from_raw_parts(
                (&raw const self.agreed_by).cast::<u8>(),
                8 + 8 * AGREEMENT_SLOTS * 3,
            )
        }
    }

    fn valid(&self) -> bool {
        self.magic == MAGIC && self.crc == crc32(self.bytes())
    }

    fn seal(&mut self) {
        self.magic = MAGIC;
        self.crc = crc32(self.bytes());
    }
}

// TGT-42b: at a fixed address in every firmware version (`PERSIST` in
// memory/rp2040.x and memory/rp2350.x).
#[unsafe(link_section = ".persist.agreements")]
static mut SAVED: MaybeUninit<Saved> = MaybeUninit::uninit();

fn saved() -> &'static mut Saved {
    // SAFETY: core 0's main loop is the one user, and every bit pattern is
    // a valid `Saved`; `valid` tells a written record from leftover RAM.
    unsafe { &mut *(&raw mut SAVED).cast::<Saved>() }
}

/// The agreements an initiator still holds with `id`, from before a
/// restart; `None` after power-up or when no initiator negotiated.
pub fn restore(id: u8) -> Option<Agreements> {
    let s = saved();
    let i = usize::from(id);
    if i >= 8 || !s.valid() {
        return None;
    }
    let a = Agreements {
        modes: s.modes[i],
        agreed_by: (s.agreed_by[i] != NONE).then_some(s.agreed_by[i]),
    };
    (a != Agreements::default()).then_some(a)
}

/// Records the agreements of `id` after a connection.
pub fn save(id: u8, a: &Agreements) {
    let i = usize::from(id);
    if i >= 8 {
        return;
    }
    let s = saved();
    if !s.valid() {
        clear();
    }
    let by = a.agreed_by.unwrap_or(NONE);
    if s.modes[i] != a.modes || s.agreed_by[i] != by {
        s.modes[i] = a.modes;
        s.agreed_by[i] = by;
        s.seal();
    }
}

/// A selection of the IDs in `ids` timed out: none of them has a target
/// now. The initiator starts over asynchronous with them, so their kept
/// agreements end (TGT-42c).
pub fn forget(ids: u8) {
    let s = saved();
    if !s.valid() {
        return;
    }
    let mut changed = false;
    for i in (0..8).filter(|&i| ids & 1 << i != 0) {
        if s.agreed_by[i] != NONE || s.modes[i] != [[0; 3]; AGREEMENT_SLOTS] {
            s.agreed_by[i] = NONE;
            s.modes[i] = [[0; 3]; AGREEMENT_SLOTS];
            changed = true;
        }
    }
    if changed {
        s.seal();
    }
}

/// A bus reset ends every agreement (TGT-42).
pub fn clear() {
    let s = saved();
    s.agreed_by = [NONE; 8];
    s.modes = [[[0; 3]; AGREEMENT_SLOTS]; 8];
    s.seal();
}
