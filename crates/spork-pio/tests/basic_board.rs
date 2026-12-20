//! The Basic board's pin table and helpers
//! (docs/hardware/basic-board-requirements.md, HWB-n; HW-n of
//! new-board-requirements.md).

use scsi_core::bus;
use spork_pio::basic::*;

#[test]
fn hw_11_hwb_5_bus_gpios_share_the_first_pio_window() {
    let bus = [
        TGT_DIR, IO, CD, MSG, REQ, ACK, ATN, INI_DIR, RST_IN, SEL_IN, BSY_IN, RST_OUT, SEL_OUT,
        BSY_OUT, ARB_EN, DB_DIR,
    ];
    let mut mask = 0u32;
    for (n, &pin) in bus.iter().enumerate() {
        assert_eq!(usize::from(pin), n, "control lines in pin order");
        mask |= 1 << pin;
    }
    mask |= DATA_MASK;
    assert_eq!(mask, BUS_PINS);
    const { assert!(BUS_PINS < 1 << 31) };
    assert_eq!((DATA_BASE, DATA_COUNT), (16, 9), "DB0-DB7, DBP consecutive");
}

#[test]
fn hwb_5_levels_take_db0_to_dbp_from_gpio_16() {
    let gpio = u32::from(bus::to_levels(0x5A)) << 16 | 0xFE00_FFFF;
    assert_eq!(levels(gpio), bus::to_levels(0x5A));
    assert_eq!(levels(!DATA_MASK), 0);
}

#[test]
fn hwb_1_hw_15_arbitration_address_on_gpio_34_to_36() {
    for id in 0..8u8 {
        let (bits, mask) = arb_address(id);
        assert_eq!(mask, 0b111 << 2, "GPIO 34-36 in bank 1");
        assert_eq!(bits >> 2, u32::from(id));
    }
}

#[test]
fn hwb_3_hw_12_safe_levels_receive_and_release_everything() {
    // Directions and the ID driver enable low, the open-drain drivers high.
    for pin in [TGT_DIR, INI_DIR, DB_DIR, ARB_EN] {
        assert_ne!(SAFE_OUTPUTS & 1 << pin, 0);
        assert_eq!(SAFE_HIGH & 1 << pin, 0, "GPIO {pin} low");
    }
    for pin in [RST_OUT, SEL_OUT, BSY_OUT] {
        assert_ne!(SAFE_OUTPUTS & SAFE_HIGH & 1 << pin, 0, "GPIO {pin} high");
    }
    assert_eq!(SAFE_OUTPUTS & DATA_MASK, 0, "data pins stay inputs");
}

#[test]
fn hw_3_clock_stays_within_the_fixed_core_supply() {
    assert_eq!(CORE_MV, 1117);
    assert!(clock_allowed(150_000_000));
    for hz in [175_000_000, 200_400_000, 250_000_000] {
        assert!(!clock_allowed(hz), "{hz}");
    }
}

#[test]
fn hw_15a_reselection_word_has_both_ids_and_odd_parity() {
    for t in 0..8u8 {
        for i in (0..8u8).filter(|&i| i != t) {
            let w = arbitration::word(t, i);
            let levels = (w & u32::from(bus::WORD_MASK)) as u16;
            assert_eq!(bus::from_levels(levels), Some(1 << t | 1 << i));
            assert_eq!(w >> 9, 0x1FF, "all nine data pins as outputs");
        }
    }
}
