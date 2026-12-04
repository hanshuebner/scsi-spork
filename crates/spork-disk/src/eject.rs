//! Eject buttons (DSK-84, DSK-85, PLT-090 to PLT-093): debouncing and
//! the short and long press of one button, and which targets each button
//! ejects.

use spork_config::DeviceType;

/// A button state holds this long before it counts (PLT-091).
pub const DEBOUNCE_MS: u32 = 50;
/// A press held this long is a long press; it acts when the time has
/// passed (DSK-84).
pub const LONG_MS: u32 = 2000;

/// What a button press asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Press {
    /// Released within [`LONG_MS`]: honours PREVENT MEDIUM REMOVAL.
    Short,
    /// Held for [`LONG_MS`]: ejects a locked medium too.
    Long,
}

/// One button, sampled at irregular times: its debounced state and the
/// press it is in.
#[derive(Clone, Copy, Debug, Default)]
pub struct Button {
    /// The last sample and the time it first read that way.
    raw: bool,
    raw_since: u32,
    /// The debounced state.
    down: bool,
    /// When the debounced press began.
    down_at: u32,
    /// The long press of this press has been reported.
    long_done: bool,
}

impl Button {
    pub const fn new() -> Self {
        Button {
            raw: false,
            raw_since: 0,
            down: false,
            down_at: 0,
            long_done: false,
        }
    }

    /// The debounced state: the button is held.
    pub fn is_down(&self) -> bool {
        self.down
    }

    /// Takes a sample at `now_ms` (a wrapping millisecond clock): `down`
    /// when the button is pressed. A state counts once it has held for
    /// [`DEBOUNCE_MS`]; a short press is reported on release, a long one
    /// when [`LONG_MS`] have passed since the press.
    pub fn sample(&mut self, down: bool, now_ms: u32) -> Option<Press> {
        if down != self.raw {
            self.raw = down;
            self.raw_since = now_ms;
        }
        if self.raw != self.down && now_ms.wrapping_sub(self.raw_since) >= DEBOUNCE_MS {
            self.down = self.raw;
            if self.down {
                self.down_at = self.raw_since;
                self.long_done = false;
            } else if !self.long_done {
                return Some(Press::Short);
            }
        }
        if self.down && !self.long_done && now_ms.wrapping_sub(self.down_at) >= LONG_MS {
            self.long_done = true;
            return Some(Press::Long);
        }
        None
    }
}

/// The device types an eject button acts on (PLT-091, TAP-9).
pub fn ejectable(t: DeviceType) -> bool {
    matches!(
        t,
        DeviceType::Optical
            | DeviceType::Removable
            | DeviceType::MagnetoOptical
            | DeviceType::Floppy
            | DeviceType::Zip100
            | DeviceType::Tape
    )
}

/// The buttons of each ID (bit 0 button 1, bit 1 button 2). `masks` holds
/// the `EjectButton` setting per ID, `ejectable` the IDs with an
/// ejectable target. When no ID has a button set, buttons 1 and 2 go to
/// the first two ejectable IDs in ID order (DSK-85, PLT-092); `true` with
/// the masks then. Fixed disks keep no button (DSK-84).
pub fn assign(masks: [u8; 16], ejectable: u16) -> ([u8; 16], bool) {
    let mut out = [0u8; 16];
    if masks.iter().any(|&m| m & 3 != 0) {
        for (id, (o, m)) in out.iter_mut().zip(masks).enumerate() {
            if ejectable & 1 << id != 0 {
                *o = m & 3;
            }
        }
        return (out, false);
    }
    let mut button = 1u8;
    for (id, o) in out.iter_mut().enumerate() {
        if button > 2 {
            break;
        }
        if ejectable & 1 << id != 0 {
            *o = button;
            button <<= 1;
        }
    }
    (out, true)
}
