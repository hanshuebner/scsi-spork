//! Selection decoding and timing (docs/requirements/target-core.md,
//! sections 3 and 4).

use scsi_target::{HostMode, SELECTION_DELAY_AUTO, Selection, selection_delay_us};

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
fn tgt_16_highest_other_bit_wins() {
    let s = Selection::decode(1 << 1 | 1 << 3 | 1 << 6, false, &[3]).unwrap();
    assert_eq!(s.initiator, Some(6));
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
fn tgt_13_auto_selection_delay_follows_host_mode() {
    assert_eq!(selection_delay_us(SELECTION_DELAY_AUTO, None), 1000);
    assert_eq!(
        selection_delay_us(SELECTION_DELAY_AUTO, Some(HostMode::Scsi1)),
        1000
    );
    assert_eq!(
        selection_delay_us(SELECTION_DELAY_AUTO, Some(HostMode::Scsi2)),
        0
    );
}

#[test]
fn tgt_13_configured_selection_delay_in_milliseconds() {
    assert_eq!(selection_delay_us(0, None), 0);
    assert_eq!(selection_delay_us(3, Some(HostMode::Scsi2)), 3000);
}
