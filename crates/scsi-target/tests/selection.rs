//! Selection decoding and timing (docs/requirements/target-core.md,
//! sections 3 and 4).

use scsi_core::bus;
use scsi_target::{HostMode, SELECTION_DELAY_AUTO, Selection, selection_delay_us, selection_valid};

#[test]
fn tgt_10_selection_of_an_unconfigured_id_is_ignored() {
    assert_eq!(Selection::decode(1 << 2 | 1 << 7, true, &[3, 5]), None);
}

#[test]
fn tgt_16_initiator_is_the_other_data_bit() {
    assert_eq!(
        Selection::decode(1 << 3 | 1 << 7, true, &[3]),
        Some(Selection {
            target: 3,
            initiator: Some(7),
            atn: true,
        })
    );
}

#[test]
fn tgt_16a_more_than_two_id_bits_get_no_answer() {
    assert_eq!(
        Selection::decode(1 << 1 | 1 << 3 | 1 << 6, false, &[3]),
        None
    );
}

#[test]
fn tgt_12_tgt_16a_selection_checked_before_bsy() {
    let levels = bus::to_levels(1 << 3 | 1 << 7);
    assert!(selection_valid(true, levels, 3, true));
    // SEL released, or the target's bit gone: the selection was aborted.
    assert!(!selection_valid(false, levels, 3, true));
    assert!(!selection_valid(true, bus::to_levels(1 << 7), 3, true));
    // Three ID bits.
    assert!(!selection_valid(
        true,
        bus::to_levels(1 << 3 | 1 << 6 | 1 << 7),
        3,
        true
    ));
    // Bad parity, checked only with EnableParity.
    let bad = levels ^ 0x100;
    assert!(!selection_valid(true, bad, 3, true));
    assert!(selection_valid(true, bad, 3, false));
}

#[test]
fn tgt_11_tgt_16_single_initiator_selection_is_unidentified() {
    let s = Selection::decode(1 << 0, false, &[0]).unwrap();
    assert_eq!((s.target, s.initiator), (0, None));
}

#[test]
fn tgt_4_first_configured_slot_answers() {
    // Slots list ID 5 before ID 2; both bits are on the bus.
    let s = Selection::decode(1 << 2 | 1 << 5, false, &[5, 2]).unwrap();
    assert_eq!((s.target, s.initiator), (5, Some(2)));
}

#[test]
fn tgt_1_wide_ids_decode() {
    let s = Selection::decode(1 << 12 | 1 << 15, true, &[12]).unwrap();
    assert_eq!((s.target, s.initiator), (12, Some(15)));
}

#[test]
fn tgt_13_qrk_202_auto_selection_delay() {
    // Standard: no delay.
    for mode in [None, Some(HostMode::Scsi1), Some(HostMode::Scsi2)] {
        assert_eq!(
            selection_delay_us(SELECTION_DELAY_AUTO, mode, false, false),
            0
        );
    }
    // Quirk: 1 ms unless the last host was a SCSI-2 one.
    assert_eq!(
        selection_delay_us(SELECTION_DELAY_AUTO, None, true, false),
        1000
    );
    assert_eq!(
        selection_delay_us(SELECTION_DELAY_AUTO, Some(HostMode::Scsi1), true, false),
        1000
    );
    assert_eq!(
        selection_delay_us(SELECTION_DELAY_AUTO, Some(HostMode::Scsi2), true, false),
        0
    );
}

#[test]
fn tgt_13_configured_selection_delay_in_milliseconds() {
    assert_eq!(selection_delay_us(0, None, true, false), 0);
    assert_eq!(
        selection_delay_us(3, Some(HostMode::Scsi2), false, false),
        3000
    );
}

#[test]
fn qrk_103_tgt_120_xebec_selection_delay_is_1_ms() {
    // Standard: the setting decides.
    assert_eq!(selection_delay_us(0, None, false, false), 0);
    // Quirk: 1 ms for every setting and host mode.
    for setting in [0, 3, SELECTION_DELAY_AUTO] {
        for mode in [None, Some(HostMode::Scsi1), Some(HostMode::Scsi2)] {
            assert_eq!(selection_delay_us(setting, mode, false, true), 1000);
        }
    }
}
