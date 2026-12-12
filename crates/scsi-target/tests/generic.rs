//! REPORT LUNS, RESERVE/RELEASE and SEND/RECEIVE DIAGNOSTIC through the
//! engine (docs/requirements/target-core.md sections 11 and 12).

use scsi_core::inquiry::{Capabilities, StandardInquiry, device_type};
use scsi_core::{Cdb, Sense, message};
use scsi_target::mock::{Initiator, select, select_from};
use scsi_target::mode::{ModeGeometry, ModeOptions, ModeParameters};
use scsi_target::{
    BusDelays, CommandError, Context, DataPhase, LogicalUnit, Phase, SENSE_DATA_MAX, Target,
    TargetConfig,
};

/// A unit with 4 heads, 10 sectors per track, 256-byte blocks and 1000
/// blocks (25 cylinders).
struct Unit;

impl LogicalUnit for Unit {
    fn inquiry(&self) -> StandardInquiry<'_> {
        StandardInquiry {
            device_type: device_type::DIRECT_ACCESS,
            removable: false,
            device_type_modifier: 0,
            version: 2,
            response_format: 2,
            capabilities: Capabilities::default(),
            vendor: b"SPORK",
            product: b"GENERIC",
            revision: b"0.1",
            vendor_specific: &[],
            additional_length: None,
        }
    }

    fn ready(&mut self) -> Result<(), Sense> {
        Ok(())
    }

    async fn execute<D: DataPhase>(
        &mut self,
        _ctx: &Context,
        _cdb: &Cdb<'_>,
        _data: &mut D,
    ) -> Result<(), CommandError> {
        Err(CommandError::Unsupported)
    }

    fn mode_parameters(&self) -> Option<ModeParameters> {
        Some(ModeParameters {
            peripheral_type: 0,
            medium_type: 0,
            device_specific: 0,
            density: 0,
            block_size: 256,
            blocks: 1000,
            geometry: Some(ModeGeometry {
                heads: 4,
                sectors_per_track: 10,
            }),
            notch_page: true,
            variable_blocks: false,
            options: ModeOptions::default(),
        })
    }
}

fn target(unit_attention: bool) -> Target<Unit> {
    Target::new(
        TargetConfig {
            id: 4,
            sync: None,
            scsi2: true,
            report_unit_attention: unit_attention,
            delays: BusDelays::default(),
        },
        Unit,
    )
}

fn cmd(cdb: &[u8]) -> Initiator {
    Initiator::default()
        .send(Phase::MessageOut, &[message::identify(0, false)])
        .command(cdb)
}

fn sense_from(t: &mut Target<Unit>, id: u8) -> (u8, u8, u8) {
    let ini = select_from(t, id, cmd(&[0x03, 0, 0, 0, 18, 0]));
    let s = ini.data_in();
    (s[2] & 0x0F, s[12], s[13])
}

const TUR: [u8; 6] = [0; 6];
const RESERVE: [u8; 6] = [0x16, 0, 0, 0, 0, 0];
const RELEASE: [u8; 6] = [0x17, 0, 0, 0, 0, 0];

#[test]
fn tgt_112_tgt_74_report_luns() {
    let mut t = target(true);
    // Answered despite the pending power-on unit attention.
    let ini = select(&mut t, cmd(&[0xA0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0]));
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(
        ini.data_in(),
        [0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    for c in [
        [0xA0, 0, 1, 0, 0, 0, 0, 0, 0, 16, 0, 0],
        [0xA0, 0, 0, 0, 0, 0, 0, 0, 0, 15, 0, 0],
    ] {
        let ini = select(&mut t, cmd(&c));
        assert_eq!(ini.status(), [0x02]);
        assert!(ini.data_in().is_empty());
    }
}

#[test]
fn tgt_92_tgt_94_reservation_conflict_for_other_initiators() {
    let mut t = target(false);
    assert_eq!(select_from(&mut t, 7, cmd(&RESERVE)).status(), [0x00]);
    assert_eq!(select_from(&mut t, 7, cmd(&TUR)).status(), [0x00]);
    let ini = select_from(&mut t, 6, cmd(&TUR));
    assert_eq!(ini.status(), [0x18]);
    // No sense data with RESERVATION CONFLICT; INQUIRY and REQUEST SENSE
    // still work.
    assert_eq!(sense_from(&mut t, 6), (0, 0, 0));
    assert_eq!(
        select_from(&mut t, 6, cmd(&[0x12, 0, 0, 0, 36, 0])).status(),
        [0x00]
    );
    // Another initiator cannot reserve; its RELEASE is GOOD and changes
    // nothing (TGT-93).
    assert_eq!(select_from(&mut t, 6, cmd(&RESERVE)).status(), [0x18]);
    assert_eq!(select_from(&mut t, 6, cmd(&RELEASE)).status(), [0x00]);
    assert_eq!(select_from(&mut t, 6, cmd(&TUR)).status(), [0x18]);
    // The holder may reserve again and release.
    assert_eq!(select_from(&mut t, 7, cmd(&RESERVE)).status(), [0x00]);
    assert_eq!(select_from(&mut t, 7, cmd(&RELEASE)).status(), [0x00]);
    assert_eq!(select_from(&mut t, 6, cmd(&TUR)).status(), [0x00]);
    // RELEASE without a reservation is GOOD.
    assert_eq!(select_from(&mut t, 6, cmd(&RELEASE)).status(), [0x00]);
}

#[test]
fn tgt_91_tgt_93_third_party_reservation() {
    let mut t = target(false);
    // Initiator 7 reserves for device 2.
    let third = [0x16, 0x10 | (2 << 1), 0, 0, 0, 0];
    assert_eq!(select_from(&mut t, 7, cmd(&third)).status(), [0x00]);
    assert_eq!(select_from(&mut t, 7, cmd(&TUR)).status(), [0x18]);
    assert_eq!(select_from(&mut t, 2, cmd(&TUR)).status(), [0x00]);
    // A third-party release must name the same device.
    let wrong = [0x17, 0x10 | (3 << 1), 0, 0, 0, 0];
    assert_eq!(select_from(&mut t, 7, cmd(&wrong)).status(), [0x00]);
    assert_eq!(select_from(&mut t, 7, cmd(&TUR)).status(), [0x18]);
    let right = [0x17, 0x10 | (2 << 1), 0, 0, 0, 0];
    assert_eq!(select_from(&mut t, 7, cmd(&right)).status(), [0x00]);
    assert_eq!(select_from(&mut t, 7, cmd(&TUR)).status(), [0x00]);
}

#[test]
fn tgt_90_extent_reservation_rejected() {
    let mut t = target(false);
    let ini = select(&mut t, cmd(&[0x16, 0x01, 0, 0, 0, 0]));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_from(&mut t, 7), (0x05, 0x24, 0x00));
}

#[test]
fn tgt_92_bus_reset_and_bus_device_reset_release() {
    let mut t = target(false);
    select_from(&mut t, 7, cmd(&RESERVE));
    t.bus_reset();
    assert_eq!(select_from(&mut t, 6, cmd(&TUR)).status(), [0x00]);
    select_from(&mut t, 7, cmd(&RESERVE));
    select_from(
        &mut t,
        7,
        Initiator::default().send(Phase::MessageOut, &[message::code::BUS_DEVICE_RESET]),
    );
    assert_eq!(select_from(&mut t, 6, cmd(&TUR)).status(), [0x00]);
}

const RECEIVE: [u8; 6] = [0x1C, 0, 0, 0, 64, 0];

fn send_page(page: &[u8]) -> Initiator {
    cmd(&[0x1D, 0x10, 0, 0, page.len() as u8, 0]).data(page)
}

fn translate(supplied: u8, wanted: u8, address: [u8; 8]) -> Vec<u8> {
    let mut p = vec![0x40, 0, 0, 0x0A, supplied, wanted];
    p.extend(address);
    p
}

#[test]
fn tgt_105_tgt_106_supported_pages() {
    let mut t = target(false);
    // Self test: no data phase.
    let ini = select(&mut t, cmd(&[0x1D, 0x04, 0, 0, 0, 0]));
    assert_eq!(ini.status(), [0x00]);
    let ini = select(&mut t, cmd(&RECEIVE));
    assert_eq!(ini.data_in(), [0x00, 0x00, 0x00, 0x02, 0x00, 0x40]);
    select(&mut t, send_page(&[0, 0, 0, 0]));
    let ini = select(&mut t, cmd(&[0x1C, 0, 0, 0, 4, 0]));
    assert_eq!(ini.data_in(), [0x00, 0x00, 0x00, 0x02]);
}

#[test]
fn tgt_106_dsk_78_translate_lba_to_physical() {
    let mut t = target(false);
    // LBA 123 = cylinder 3, head 0, sector 3 with 4 heads × 10 sectors.
    select(
        &mut t,
        send_page(&translate(0, 5, [0, 0, 0, 123, 0, 0, 0, 0])),
    );
    let ini = select(&mut t, cmd(&RECEIVE));
    assert_eq!(
        ini.data_in(),
        [0x40, 0, 0, 0x0A, 0, 5, 0, 0, 3, 0, 0, 0, 0, 3]
    );
    // Bytes from index: sector × block size.
    select(
        &mut t,
        send_page(&translate(0, 4, [0, 0, 0, 137, 0, 0, 0, 0])),
    );
    let ini = select(&mut t, cmd(&RECEIVE));
    // LBA 137 = cylinder 3, head 1, sector 7 → 7 × 256 = 0x700.
    assert_eq!(&ini.data_in()[6..], &[0, 0, 3, 1, 0, 0, 0x07, 0x00]);
    // The stored page stays until the next SEND DIAGNOSTIC.
    let ini = select(&mut t, cmd(&RECEIVE));
    assert_eq!(&ini.data_in()[6..], &[0, 0, 3, 1, 0, 0, 0x07, 0x00]);
}

#[test]
fn tgt_106_translate_physical_to_lba() {
    let mut t = target(false);
    select(
        &mut t,
        send_page(&translate(5, 0, [0, 0, 3, 1, 0, 0, 0, 7])),
    );
    let ini = select(&mut t, cmd(&RECEIVE));
    assert_eq!(&ini.data_in()[6..], &[0, 0, 0, 137, 0, 0, 0, 0]);
    select(
        &mut t,
        send_page(&translate(4, 0, [0, 0, 3, 1, 0, 0, 0x07, 0x00])),
    );
    let ini = select(&mut t, cmd(&RECEIVE));
    assert_eq!(&ini.data_in()[6..10], &[0, 0, 0, 137]);
}

#[test]
fn tgt_105_tgt_106_send_diagnostic_validates_its_page() {
    for page in [
        translate(1, 0, [0; 8]),
        translate(0, 6, [0; 8]),
        translate(0, 5, [0, 0, 0x03, 0xE8, 0, 0, 0, 0]),
        translate(5, 0, [0, 0, 0, 4, 0, 0, 0, 0]),
        vec![0x80, 0, 0, 0],
    ] {
        let mut t = target(false);
        let ini = select(&mut t, send_page(&page));
        assert_eq!(ini.status(), [0x02], "{page:02X?}");
        assert_eq!(sense_from(&mut t, 7), (0x05, 0x26, 0x00));
        // Nothing was stored: RECEIVE reports the supported pages.
        let ini = select(&mut t, cmd(&RECEIVE));
        assert_eq!(ini.status(), [0x00]);
        assert_eq!(ini.data_in(), [0x00, 0x00, 0x00, 0x02, 0x00, 0x40]);
    }
}

#[test]
fn tgt_94_prevent_allow_with_prevent_0_is_exempt_from_reservations() {
    let mut t = target(false);
    assert_eq!(select_from(&mut t, 7, cmd(&RESERVE)).status(), [0x00]);
    // The unit does not implement PREVENT ALLOW: past the reservation
    // check it ends in INVALID COMMAND OPERATION CODE, not in a conflict.
    let allow = select_from(&mut t, 6, cmd(&[0x1E, 0, 0, 0, 0, 0]));
    assert_eq!(allow.status(), [0x02]);
    let prevent = select_from(&mut t, 6, cmd(&[0x1E, 0, 0, 0, 1, 0]));
    assert_eq!(prevent.status(), [0x18]);
}

#[test]
fn tgt_106_stored_page_is_per_initiator_and_truncated() {
    let mut t = target(false);
    select_from(
        &mut t,
        7,
        send_page(&translate(0, 5, [0, 0, 0, 1, 0, 0, 0, 0])),
    );
    let ini = select_from(&mut t, 6, cmd(&RECEIVE));
    assert_eq!(ini.data_in()[5], 0x40);
    let ini = select_from(&mut t, 7, cmd(&[0x1C, 0, 0, 0, 5, 0]));
    assert_eq!(ini.data_in(), [0x40, 0, 0, 0x0A, 0]);
}

#[test]
fn tgt_105_long_parameter_list_is_received() {
    let mut t = target(false);
    let mut page = translate(0, 5, [0, 0, 0, 2, 0, 0, 0, 0]);
    page.extend([0xEE; 200]);
    let ini = select(&mut t, send_page(&page));
    assert_eq!(ini.status(), [0x00]);
    assert!(ini.to_target.is_empty());
    let ini = select(&mut t, cmd(&RECEIVE));
    assert_eq!(&ini.data_in()[6..], &[0, 0, 0, 0, 0, 0, 0, 2]);
}

/// A unit with its own sense data layout: 24 bytes, byte 0 F0h, the
/// initiator ID in byte 20.
struct LongSense;

impl LogicalUnit for LongSense {
    fn inquiry(&self) -> StandardInquiry<'_> {
        Unit.inquiry()
    }

    fn ready(&mut self) -> Result<(), Sense> {
        Ok(())
    }

    async fn execute<D: DataPhase>(
        &mut self,
        _ctx: &Context,
        _cdb: &Cdb<'_>,
        _data: &mut D,
    ) -> Result<(), CommandError> {
        Err(CommandError::Unsupported)
    }

    fn sense_data(
        &mut self,
        ctx: &Context,
        sense: &Sense,
        out: &mut [u8; SENSE_DATA_MAX],
    ) -> Option<usize> {
        out[..18].copy_from_slice(&sense.to_fixed());
        out[0] = 0xF0;
        out[7] = 16;
        out[20] = ctx.initiator.unwrap_or(0xFF);
        Some(24)
    }
}

#[test]
fn tgt_81_unit_encodes_its_sense_data() {
    let mut t = Target::new(
        TargetConfig {
            id: 4,
            sync: None,
            scsi2: true,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        LongSense,
    );
    let ini = select_from(&mut t, 6, cmd(&[0x5F, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.status(), [0x02]);
    let ini = select_from(&mut t, 6, cmd(&[0x03, 0, 0, 0, 255, 0]));
    let s = ini.data_in();
    assert_eq!(s.len(), 24);
    assert_eq!((s[0], s[2], s[7], s[12], s[20]), (0xF0, 0x05, 16, 0x20, 6));
    // The allocation length truncates the unit's data.
    let ini = select_from(&mut t, 6, cmd(&[0x03, 0, 0, 0, 10, 0]));
    assert_eq!(ini.data_in().len(), 10);
}
