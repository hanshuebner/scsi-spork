//! Speed grades (PLT-040, PLT-041, CFG-140): `[system] speed-grade` of the
//! board configuration sets the system clock right after the board
//! configuration is read, before the PHY, the card, USB and WiFi start,
//! which take the clock as they find it. A `SpeedGrade` on the card is
//! read after the card is mounted and only named in the log (PLT-040a).

use embassy_rp::clocks::{CoreVoltage, PllConfig};
use spork_config::board::{BoardConfig, Hw, Key, Val};

use crate::textlog::{log_info, log_warn};

/// The index in [`GRADES`] of the grade the board runs at, for the card's
/// check; one byte, for the RP2040's main stack.
static APPLIED: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// A grade's clock on this chip; `None` keeps the base clock.
struct Grade {
    names: &'static [&'static str],
    rp2040: Option<u32>,
    rp2350: Option<u32>,
}

/// PLT-041. The 203.2 and 155.25 MHz grades need a PLL reference of
/// 4 MHz, below the datasheets' 5 MHz (OQ-PLT-14), and stay at the base
/// clock; `Custom` reads `bluescsi_timings.ini` from the card, which the
/// board configuration's grade cannot wait for.
const GRADES: [Grade; 6] = [
    Grade {
        names: &["Default"],
        rp2040: None,
        rp2350: None,
    },
    Grade {
        names: &["TurboMax", "A"],
        rp2040: Some(250_000),
        rp2350: Some(250_000),
    },
    Grade {
        names: &["B"],
        rp2040: Some(150_000),
        rp2350: Some(200_400),
    },
    Grade {
        names: &["C"],
        rp2040: Some(133_000),
        rp2350: Some(175_000),
    },
    Grade {
        names: &["WifiRM2"],
        rp2040: Some(150_000),
        rp2350: Some(150_000),
    },
    Grade {
        names: &["AudioSPDIF", "AudioI2S", "Base203", "Base155", "Custom"],
        rp2040: None,
        rp2350: None,
    },
];

/// PLT-045: reference divider, feedback divider and post dividers from
/// the 12 MHz crystal, for a clock in kHz.
fn pll(khz: u32) -> Option<PllConfig> {
    let (refdiv, fbdiv, post_div1, post_div2) = match khz {
        133_000 => (1, 133, 6, 2),
        150_000 => (1, 125, 5, 2),
        175_000 => (2, 175, 6, 1),
        200_000 => (1, 100, 6, 1),
        200_400 => (2, 167, 5, 1),
        250_000 => (1, 125, 6, 1),
        _ => return None,
    };
    Some(PllConfig {
        refdiv,
        fbdiv,
        post_div1,
        post_div2,
    })
}

/// PLT-043: 1.15 V from 200 MHz on the RP2040, 1.20 V above it and above
/// 150 MHz on the RP2350, where the clocks were measured (2026-12-18).
fn voltage(khz: u32) -> CoreVoltage {
    if cfg!(feature = "rp2040") {
        match khz {
            ..200_000 => CoreVoltage::V1_10,
            200_000 => CoreVoltage::V1_15,
            _ => CoreVoltage::V1_20,
        }
    } else if khz > 150_000 {
        CoreVoltage::V1_20
    } else {
        CoreVoltage::V1_10
    }
}

fn find(name: &[u8]) -> Option<&'static Grade> {
    GRADES.iter().find(|g| {
        g.names
            .iter()
            .any(|n| n.as_bytes().eq_ignore_ascii_case(name))
    })
}

/// Applies the board configuration's grade (PLT-040, PLT-041).
#[inline(never)]
pub fn apply(board: &BoardConfig, hw: Hw) {
    let name = match board.value(Key::SpeedGrade, hw) {
        Some(Val::Str(s)) => s,
        _ => return,
    };
    let Some(grade) = find(name) else {
        log_warn!(
            "SpeedGrade \"{}\" doesn't match any speed grade; using Default",
            core::str::from_utf8(name).unwrap_or("?")
        );
        return;
    };
    let canonical = grade.names[0];
    let khz = if cfg!(feature = "rp2040") {
        grade.rp2040
    } else {
        grade.rp2350
    };
    let Some(khz) = khz else {
        if canonical != "Default" {
            log_warn!(
                "SpeedGrade \"{}\" is not available on this board (OQ-PLT-14, CFG-140); \
                 the system clock stays at {} kHz",
                core::str::from_utf8(name).unwrap_or("?"),
                embassy_rp::clocks::clk_sys_freq() / 1000
            );
        }
        return;
    };
    let before = embassy_rp::clocks::clk_sys_freq() / 1000;
    if khz == before {
        set_applied(grade);
        return;
    }
    let Some(p) = pll(khz) else { return };
    match embassy_rp::clocks::reclock_sys(p, voltage(khz)) {
        Ok(hz) => {
            set_applied(grade);
            log_info!(
                "SpeedGrade \"{}\": system clock {} kHz, was {} kHz",
                canonical,
                hz / 1000,
                before
            );
            crate::uartlog::set_baud();
            if cfg!(feature = "rp2350") && hz > spork_pio::PIO_MAX_HZ {
                log_warn!(
                    "SpeedGrade \"{}\": above {} MHz the SCSI state machines run at half \
                     the clock, and the bus is no longer offered Fast-20 (72 ns); \
                     large transfers are slower than at Default",
                    canonical,
                    spork_pio::PIO_MAX_HZ / 1_000_000
                );
            }
        }
        Err(_) => log_warn!(
            "SpeedGrade \"{}\": the system PLL did not take {} kHz",
            canonical,
            khz
        ),
    }
}

fn set_applied(grade: &'static Grade) {
    let i = GRADES
        .iter()
        .position(|g| core::ptr::eq(g, grade))
        .unwrap_or(0);
    APPLIED.store(i as u8, core::sync::atomic::Ordering::Relaxed);
}

/// The card's `SpeedGrade` when it differs from the grade the board runs
/// at: named in the log with the hint to set it on the board (PLT-040a).
#[inline(never)]
pub fn check_card(name: &[u8]) {
    let applied = GRADES[usize::from(APPLIED.load(core::sync::atomic::Ordering::Relaxed))].names[0];
    let card = find(name).map_or("?", |g| g.names[0]);
    if card != applied {
        log_info!(
            "SpeedGrade \"{}\" on the card: the board runs at \"{}\"; set [system] speed-grade \
             in the board configuration to change it",
            core::str::from_utf8(name).unwrap_or("?"),
            applied
        );
    }
}
