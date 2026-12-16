//! MODE SENSE and MODE SELECT framework through the engine
//! (docs/requirements/target-core.md section 14).

use scsi_core::inquiry::{Capabilities, StandardInquiry, device_type};
use scsi_core::sense::asc;
use scsi_core::{Cdb, Sense, SenseKey, message};
use scsi_target::mock::{
    Initiator, check_mode_page_lengths, mode_round_trip, select, select_from, take_parity_errors,
};
use scsi_target::mode::{ModeGeometry, ModeOptions, ModeParameters, ModeSelect};
use scsi_target::{
    BusDelays, CommandError, Context, CoreQuirks, DataPhase, LogicalUnit, ParityError, Phase,
    Target, TargetConfig,
};

struct Unit {
    block_size: u32,
    options: ModeOptions,
    device_page: bool,
    /// Page 05h reports its own changeable and default values.
    page_controls: bool,
    reject_page_0e: bool,
    /// The unit refuses this density code as a whole-list check.
    reject_density: Option<u8>,
    /// Block length 0 selects variable-block mode, as on a tape.
    variable_blocks: bool,
    applied: u32,
}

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
            product: b"MODE",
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
            medium_type: 0x1E,
            device_specific: 0x80,
            density: 0,
            block_size: self.block_size,
            blocks: 0x0123_4567 * 512 / u64::from(self.block_size.max(1)),
            geometry: Some(ModeGeometry {
                heads: 16,
                sectors_per_track: 63,
            }),
            notch_page: true,
            variable_blocks: self.variable_blocks,
            options: self.options,
        })
    }

    fn mode_page(&self, _ctx: &Context, code: u8, out: &mut [u8]) -> usize {
        if self.device_page && code == 0x05 {
            out[..4].copy_from_slice(&[0x05, 0x02, 0xAB, 0xCD]);
            4
        } else {
            0
        }
    }

    fn mode_page_for(&self, ctx: &Context, code: u8, pc: u8, out: &mut [u8]) -> usize {
        let len = self.mode_page(ctx, code, out);
        if self.page_controls && len > 0 {
            match pc {
                1 => out[2..4].copy_from_slice(&[0xFF, 0x00]),
                2 | 3 => out[2..4].copy_from_slice(&[0x11, 0x22]),
                _ => {}
            }
        } else if pc == 1 && len > 2 {
            out[2..len].fill(0);
        }
        len
    }

    fn check_mode_page(&self, page: &[u8]) -> Result<(), Sense> {
        if self.reject_page_0e && page[0] & 0x3F == 0x0E {
            Err(Sense::new(
                SenseKey::IllegalRequest,
                asc::INVALID_FIELD_IN_PARAMETER_LIST,
            ))
        } else {
            Ok(())
        }
    }

    fn check_mode_select(&self, select: &ModeSelect<'_>) -> Result<(), Sense> {
        match (select.density, self.reject_density) {
            (Some(d), Some(r)) if d == r => Err(Sense::new(
                SenseKey::IllegalRequest,
                asc::INVALID_FIELD_IN_PARAMETER_LIST,
            )),
            _ => Ok(()),
        }
    }

    fn apply_mode_select(&mut self, select: &ModeSelect<'_>) {
        self.applied += 1;
        if let Some(size) = select.block_size {
            self.block_size = size;
        }
    }
}

fn unit() -> Unit {
    Unit {
        block_size: 512,
        options: ModeOptions::default(),
        device_page: false,
        page_controls: false,
        reject_page_0e: false,
        reject_density: None,
        variable_blocks: false,
        applied: 0,
    }
}

fn target_with(u: Unit, unit_attention: bool) -> Target<Unit> {
    Target::new(
        TargetConfig {
            id: 2,
            sync: None,
            scsi2: true,
            report_unit_attention: unit_attention,
            delays: BusDelays::default(),
        },
        u,
    )
}

fn target(u: Unit) -> Target<Unit> {
    target_with(u, false)
}

/// A SCSI-2 host: selection with ATN and IDENTIFY.
fn scsi2() -> Initiator {
    Initiator::default().send(Phase::MessageOut, &[message::identify(0, false)])
}

fn sense_of(t: &mut Target<Unit>) -> (u8, u8, u8) {
    let ini = select(t, Initiator::default().command(&[0x03, 0, 0, 0, 18, 0]));
    let s = ini.data_in();
    (s[2] & 0x0F, s[12], s[13])
}

/// Page codes of a MODE SENSE(6) response without block descriptor.
fn page_codes(d: &[u8], start: usize) -> Vec<u8> {
    let mut codes = Vec::new();
    let mut i = start;
    while i < d.len() {
        codes.push(d[i] & 0x3F);
        i += 2 + usize::from(d[i + 1]);
    }
    codes
}

#[test]
fn tgt_132_tgt_134_header_and_block_descriptor() {
    let ini = select(
        &mut target(unit()),
        scsi2().command(&[0x1A, 0, 0x01, 0, 255, 0]),
    );
    let d = ini.data_in();
    assert_eq!(d.len(), 4 + 8 + 12);
    assert_eq!(&d[..4], &[23, 0x1E, 0x80, 8]);
    assert_eq!(&d[4..12], &[0, 0, 0, 0, 0, 0, 0x02, 0x00]);
    assert_eq!(&d[12..15], &[0x01, 0x0A, 0x26]);
    assert_eq!(ini.status(), [0x00]);
}

#[test]
fn tgt_132_mode_sense_10_header() {
    let ini = select(
        &mut target(unit()),
        scsi2().command(&[0x5A, 0x08, 0x01, 0, 0, 0, 0, 0, 255, 0]),
    );
    let d = ini.data_in();
    assert_eq!(d.len(), 8 + 12);
    assert_eq!(&d[..8], &[0, 18, 0x1E, 0x80, 0, 0, 0, 0]);
}

#[test]
fn tgt_136_dsk_91_all_pages_order_scsi2() {
    let mut u = unit();
    u.device_page = true;
    u.options = ModeOptions {
        apple: true,
        pc98: false,
        ..ModeOptions::default()
    };
    let ini = select(
        &mut target(u),
        scsi2().command(&[0x1A, 0x08, 0x3F, 0, 255, 0]),
    );
    let d = ini.data_in();
    assert_eq!(
        page_codes(&d, 4),
        vec![
            0x01, 0x02, 0x03, 0x04, 0x05, 0x07, 0x08, 0x0A, 0x0C, 0x30, 0x00
        ]
    );
    assert_eq!(usize::from(d[0]) + 1, d.len());
}

#[test]
fn tgt_136_scsi1_host_gets_short_pages_and_no_scsi2_pages() {
    let ini = select(
        &mut target(unit()),
        Initiator::default().command(&[0x1A, 0x08, 0x3F, 0, 255, 0]),
    );
    let d = ini.data_in();
    assert_eq!(page_codes(&d, 4), vec![0x01, 0x02, 0x03, 0x04, 0x00]);
    assert_eq!(&d[4..12], &[0x01, 0x06, 0x26, 0, 0, 0, 0, 0xFF]);
    assert_eq!(&d[12..14], &[0x02, 0x0A]);
    // Page 04h in its 20-byte SCSI-1 form.
    assert_eq!(&d[48..50], &[0x04, 0x12]);
    // Page 08h requested directly from a SCSI-1 host is unavailable.
    let mut t = target(unit());
    let ini = select(
        &mut t,
        Initiator::default().command(&[0x1A, 0x08, 0x08, 0, 255, 0]),
    );
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00));
}

#[test]
fn tgt_136_dsk_92_page_03_and_04_content() {
    let ini = select(
        &mut target(unit()),
        scsi2().command(&[0x1A, 0x08, 0x03, 0, 255, 0]),
    );
    let p = &ini.data_in()[4..];
    assert_eq!(p.len(), 24);
    assert_eq!(&p[..2], &[0x03, 0x16]);
    assert_eq!(&p[10..16], &[0, 63, 0x02, 0x00, 0x00, 0x01]);
    assert_eq!(p[20], 0x80);

    let ini = select(
        &mut target(unit()),
        scsi2().command(&[0x1A, 0x08, 0x04, 0, 255, 0]),
    );
    let p = &ini.data_in()[4..];
    // 0x01234567 blocks / (16 × 63) = 18 937 = 0x49F9 cylinders.
    let cyl = [0x00, 0x49, 0xF9];
    assert_eq!(&p[..2], &[0x04, 0x16]);
    assert_eq!(&p[2..5], &cyl);
    assert_eq!(p[5], 16);
    assert_eq!(&p[6..9], &cyl);
    assert_eq!(&p[9..12], &cyl);
    assert_eq!(&p[12..14], &[0x00, 0x01]);
    assert_eq!(&p[20..22], &[0x15, 0x18]);
}

#[test]
fn tgt_135_dsk_90_changeable_values() {
    let mut u = unit();
    u.options.apple = true;
    let ini = select(
        &mut target(u),
        scsi2().command(&[0x1A, 0x08, 0x7F, 0, 255, 0]),
    );
    let d = ini.data_in();
    let mut i = 4;
    while i < d.len() {
        let len = 2 + usize::from(d[i + 1]);
        let body = &d[i + 2..i + len];
        if d[i] & 0x3F == 0x03 {
            assert_eq!(&body[10..12], &[0xFF, 0xFF]);
            assert!(body[..10].iter().chain(&body[12..]).all(|&b| b == 0));
        } else {
            assert!(body.iter().all(|&b| b == 0), "page {:02X}", d[i]);
        }
        i += len;
    }
    // Page 00h is among them.
    assert_eq!(*page_codes(&d, 4).last().unwrap(), 0x00);
}

#[test]
fn tgt_135_qrk_402_default_and_saved_values() {
    // Standard: PC = 2 returns the default values, PC = 3 fails with
    // SAVING PARAMETERS NOT SUPPORTED.
    let mut t = target(unit());
    let ini = select(&mut t, scsi2().command(&[0x1A, 0x08, 0x81, 0, 255, 0]));
    assert_eq!(&ini.data_in()[4..7], &[0x01, 0x0A, 0x26]);
    let ini = select(&mut t, scsi2().command(&[0x1A, 0x08, 0xC1, 0, 255, 0]));
    assert_eq!(ini.status(), [0x02]);
    assert!(ini.data_in().is_empty());
    assert_eq!(sense_of(&mut t), (0x05, 0x39, 0x00));
    // Quirk: both report the current values.
    let mut t = target(unit());
    t.set_quirks(CoreQuirks {
        mode_saved_current: true,
        ..CoreQuirks::default()
    });
    for pc in [0x80, 0xC0] {
        let ini = select(&mut t, scsi2().command(&[0x1A, 0x08, pc | 0x01, 0, 255, 0]));
        assert_eq!(&ini.data_in()[4..7], &[0x01, 0x0A, 0x26]);
    }
}

/// The unit's default values (PC = 2) are its power-on values.
#[test]
fn tgt_135_default_values_are_power_on_values() {
    let mut t = target(unit());
    let ini = select(
        &mut t,
        mode_select6(&[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00]),
    );
    assert_eq!(ini.status(), [0x00]);
    // The test unit keeps no power-on values of its own, so the framework
    // reports the current block size for PC = 2.
    let ini = select(&mut t, scsi2().command(&[0x1A, 0, 0x81, 0, 255, 0]));
    assert_eq!(&ini.data_in()[9..12], &[0, 0x04, 0x00]);
}

#[test]
fn tgt_136_page_00_reports_unit_attention_setting() {
    let ini = select(
        &mut target(unit()),
        scsi2().command(&[0x1A, 0x08, 0x00, 0, 255, 0]),
    );
    assert_eq!(&ini.data_in()[4..], &[0x00, 0x02, 0x90, 0x00]);
    let mut t = target_with(unit(), true);
    // Consume the power-on unit attention.
    select(&mut t, scsi2().command(&[0, 0, 0, 0, 0, 0]));
    let ini = select(&mut t, scsi2().command(&[0x1A, 0x08, 0x00, 0, 255, 0]));
    assert_eq!(&ini.data_in()[4..], &[0x00, 0x02, 0x80, 0x00]);
}

#[test]
fn tgt_136_page_38_only_when_requested() {
    let ini = select(
        &mut target(unit()),
        scsi2().command(&[0x1A, 0x08, 0x38, 0, 255, 0]),
    );
    let p = &ini.data_in()[4..];
    assert_eq!(p.len(), 16);
    assert_eq!(&p[..2], &[0x38, 0x0E]);
    let ini = select(
        &mut target(unit()),
        scsi2().command(&[0x1A, 0x08, 0x3F, 0, 255, 0]),
    );
    assert!(!page_codes(&ini.data_in(), 4).contains(&0x38));
}

#[test]
fn tgt_136_apple_page_and_no_page_31h() {
    let mut u = unit();
    u.options.apple = true;
    let mut t = target(u);
    let ini = select(&mut t, scsi2().command(&[0x1A, 0x08, 0x30, 0, 255, 0]));
    assert_eq!(&ini.data_in()[4..], b"\x30\x16APPLE COMPUTER, INC   ");
    // Page 31h is not provided.
    let ini = select(&mut t, scsi2().command(&[0x1A, 0x08, 0x31, 0, 255, 0]));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00));
    let ini = select(&mut t, scsi2().command(&[0x1A, 0x08, 0x3F, 0, 255, 0]));
    assert!(!page_codes(&ini.data_in(), 4).contains(&0x31));
    // Without the quirk, page 30h is unavailable.
    let mut t = target(unit());
    select(&mut t, scsi2().command(&[0x1A, 0x08, 0x30, 0, 255, 0]));
    assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00));
}

#[test]
fn tgt_128_tgt_129_tgt_130_pc9801_55() {
    let mut u = unit();
    u.device_page = true;
    u.options = ModeOptions {
        apple: false,
        pc98: true,
        ..ModeOptions::default()
    };
    let mut t = target(u);
    let ini = select(
        &mut t,
        Initiator::default().command(&[0x1A, 0, 0x3F, 0, 255, 0]),
    );
    let d = ini.data_in();
    // Block count = capacity, clamped to FFFFFFh.
    assert_eq!(&d[4..12], &[0, 0xFF, 0xFF, 0xFF, 0, 0, 0x02, 0x00]);
    assert_eq!(page_codes(&d, 12), vec![0x01, 0x03, 0x04, 0x05]);
    // Page 03h: tracks per zone = heads, interleave 0.
    let p3 = &d[20..44];
    assert_eq!(&p3[2..4], &[0, 16]);
    assert_eq!(&p3[14..16], &[0, 0]);
    // Pages 00h and 02h are unavailable.
    for page in [0x00, 0x02] {
        let ini = select(
            &mut t,
            Initiator::default().command(&[0x1A, 0x08, page, 0, 255, 0]),
        );
        assert_eq!(ini.status(), [0x02]);
    }
}

#[test]
fn tgt_131_subpage_and_unknown_page_rejected() {
    let mut t = target(unit());
    let ini = select(&mut t, scsi2().command(&[0x1A, 0, 0x01, 0x01, 255, 0]));
    assert_eq!(ini.status(), [0x02]);
    assert!(ini.data_in().is_empty());
    assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00));
    let ini = select(&mut t, scsi2().command(&[0x1A, 0, 0x1B, 0, 255, 0]));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00));
}

#[test]
fn tgt_138_allocation_length_truncates() {
    let ini = select(
        &mut target(unit()),
        scsi2().command(&[0x1A, 0, 0x3F, 0, 7, 0]),
    );
    let d = ini.data_in();
    assert_eq!(d.len(), 7);
    assert!(d[0] > 7);
    let ini = select(
        &mut target(unit()),
        scsi2().command(&[0x1A, 0, 0x3F, 0, 0, 0]),
    );
    assert!(ini.data_in().is_empty());
    assert_eq!(ini.status(), [0x00]);
}

fn mode_select6(list: &[u8]) -> Initiator {
    scsi2()
        .command(&[0x15, 0x10, 0, 0, list.len() as u8, 0])
        .data(list)
}

fn page3(bytes_per_sector: u16, len: u8) -> Vec<u8> {
    let mut p = vec![0u8; 2 + usize::from(len)];
    p[0] = 0x03;
    p[1] = len;
    if p.len() >= 14 {
        p[12..14].copy_from_slice(&bytes_per_sector.to_be_bytes());
    }
    p
}

#[test]
fn tgt_139_zero_length_has_no_data_phase() {
    let mut t = target(unit());
    let ini = select(&mut t, scsi2().command(&[0x15, 0x10, 0, 0, 0, 0]));
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(t.unit().applied, 0);
}

#[test]
fn tgt_142_dsk_94_block_descriptor_sets_block_size() {
    let mut t = target(unit());
    let ini = select(
        &mut t,
        mode_select6(&[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00]),
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(t.unit().block_size, 1024);
    let ini = select(&mut t, scsi2().command(&[0x1A, 0, 0x01, 0, 255, 0]));
    assert_eq!(&ini.data_in()[9..12], &[0, 0x04, 0x00]);
}

#[test]
fn tgt_142_dsk_94_block_size_out_of_range() {
    for size in [32u32, 9000] {
        let mut t = target(unit());
        let b = size.to_be_bytes();
        let ini = select(
            &mut t,
            mode_select6(&[0, 0, 0, 8, 0, 0, 0, 0, 0, b[1], b[2], b[3]]),
        );
        assert_eq!(ini.status(), [0x02]);
        assert_eq!(t.unit().block_size, 512);
        assert_eq!(sense_of(&mut t), (0x05, 0x26, 0x00));
    }
}

#[test]
fn tgt_140_dsk_93_length_errors() {
    for list in [
        vec![0u8, 0, 0],
        vec![0, 0, 0, 8, 0, 0, 0, 0],
        vec![0, 0, 0, 0, 0x01, 0x0A, 0, 0],
        vec![0, 0, 0, 0, 0x08],
    ] {
        let mut t = target(unit());
        let ini = select(&mut t, mode_select6(&list));
        assert_eq!(ini.status(), [0x02], "{list:?}");
        assert_eq!(sense_of(&mut t), (0x05, 0x1A, 0x00));
    }
}

/// Page 03h with the current values from MODE SENSE and the bytes per
/// sector set.
fn current_page3(t: &mut Target<Unit>, bytes_per_sector: u16) -> Vec<u8> {
    let ini = select(t, scsi2().command(&[0x1A, 0x08, 0x03, 0, 255, 0]));
    let mut p = ini.data_in()[4..].to_vec();
    p[12..14].copy_from_slice(&bytes_per_sector.to_be_bytes());
    p
}

#[test]
fn tgt_143_dsk_95_page_03_sets_block_size() {
    let mut t = target(unit());
    let mut list = vec![0u8, 0, 0, 0];
    list.extend(current_page3(&mut t, 256));
    let ini = select(&mut t, mode_select6(&list));
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(t.unit().block_size, 256);
}

#[test]
fn tgt_143_dsk_95_page_03_invalid() {
    for page in [page3(512, 0x14), page3(16384, 0x16)] {
        let mut t = target(unit());
        let mut list = vec![0u8, 0, 0, 0];
        list.extend(page);
        select(&mut t, mode_select6(&list));
        assert_eq!(sense_of(&mut t), (0x05, 0x26, 0x00));
    }
}

#[test]
fn tgt_139_failed_select_changes_nothing() {
    // A valid block descriptor followed by an invalid page 03h.
    let mut t = target(unit());
    let mut list = vec![0u8, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00];
    list.extend(page3(1, 0x16));
    let ini = select(&mut t, mode_select6(&list));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(t.unit().block_size, 512);
    assert_eq!(t.unit().applied, 0);
    // A page the unit rejects after a valid page 03h.
    let mut u = unit();
    u.reject_page_0e = true;
    let mut t = target(u);
    let mut list = vec![0u8, 0, 0, 0];
    list.extend(page3(1024, 0x16));
    list.extend([0x0E, 0x02, 0, 0]);
    select(&mut t, mode_select6(&list));
    assert_eq!(t.unit().block_size, 512);
    assert_eq!(sense_of(&mut t), (0x05, 0x26, 0x00));
}

#[test]
fn tgt_139_unit_check_rejects_whole_list() {
    let mut u = unit();
    u.reject_density = Some(0x42);
    let mut t = target(u);
    let ini = select(
        &mut t,
        mode_select6(&[0, 0, 0, 8, 0x42, 0, 0, 0, 0, 0, 0x04, 0x00]),
    );
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(t.unit().block_size, 512);
    assert_eq!(t.unit().applied, 0);
    assert_eq!(sense_of(&mut t), (0x05, 0x26, 0x00));
    let ini = select(
        &mut t,
        mode_select6(&[0, 0, 0, 8, 0x41, 0, 0, 0, 0, 0, 0x04, 0x00]),
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(t.unit().block_size, 1024);
}

#[test]
fn tgt_143_qrk_401_page_length_unsupported_page_and_fixed_fields() {
    let lenient = CoreQuirks {
        lenient_mode_select: true,
        ..CoreQuirks::default()
    };
    // Page 08h with a length the target does not report, page 00h ends
    // parsing.
    let mut short = vec![0u8, 0, 0, 0, 0x08, 0x02, 0x01, 0x00];
    short.extend([0x00, 0xFF, 0x12]);
    // Page 31h, which the target does not report.
    let unsupported = vec![0u8, 0, 0, 0, 0x31, 0x02, 0, 0];
    // Page 08h with its reported length and a field that is not
    // changeable.
    let mut fixed = vec![0u8, 0, 0, 0, 0x08, 0x0A];
    fixed.extend([0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    for list in [short, unsupported, fixed] {
        let mut t = target(unit());
        let ini = select(&mut t, mode_select6(&list));
        assert_eq!(ini.status(), [0x02], "{list:02X?}");
        assert_eq!(t.unit().applied, 0);
        assert_eq!(sense_of(&mut t), (0x05, 0x26, 0x00));
        // The quirk accepts and ignores them.
        let mut t = target(unit());
        t.set_quirks(lenient);
        let ini = select(&mut t, mode_select6(&list));
        assert_eq!(ini.status(), [0x00], "{list:02X?}");
        assert_eq!(t.unit().applied, 1);
    }
    // Page 08h unchanged passes; PS (bit 7) is not compared.
    let mut t = target(unit());
    let list = [0u8, 0, 0, 0, 0x88, 0x0A, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(select(&mut t, mode_select6(&list)).status(), [0x00]);
}

#[test]
fn tgt_140_qrk_401_save_pages_rejected() {
    let list = [0u8, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00];
    let mut t = target(unit());
    let ini = select(
        &mut t,
        scsi2()
            .command(&[0x15, 0x11, 0, 0, list.len() as u8, 0])
            .data(&list),
    );
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(t.unit().block_size, 512);
    assert_eq!(sense_of(&mut t), (0x05, 0x24, 0x00));
    let mut t = target(unit());
    t.set_quirks(CoreQuirks {
        lenient_mode_select: true,
        ..CoreQuirks::default()
    });
    let ini = select(
        &mut t,
        scsi2()
            .command(&[0x15, 0x11, 0, 0, list.len() as u8, 0])
            .data(&list),
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(t.unit().block_size, 1024);
}

#[test]
fn tgt_87a_mode_select_change_posts_unit_attention_to_other_initiators() {
    let mut t = target_with(unit(), true);
    // Clear the power-on unit attention of initiators 6 and 7.
    for id in [6, 7] {
        select_from(&mut t, id, scsi2().command(&[0, 0, 0, 0, 0, 0]));
    }
    // An unchanged round trip posts nothing.
    assert_eq!(mode_round_trip(&mut t, scsi2, false, true, 0x3F), (0, 0, 0));
    let ini = select_from(&mut t, 6, scsi2().command(&[0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.status(), [0x00]);
    // A new block size does, for the other initiator only.
    let ini = select(
        &mut t,
        mode_select6(&[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00]),
    );
    assert_eq!(ini.status(), [0x00]);
    let ini = select(&mut t, scsi2().command(&[0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.status(), [0x00]);
    let ini = select_from(&mut t, 6, scsi2().command(&[0, 0, 0, 0, 0, 0]));
    assert_eq!(ini.status(), [0x02]);
    let ini = select_from(&mut t, 6, scsi2().command(&[0x03, 0, 0, 0, 18, 0]));
    let s = ini.data_in();
    assert_eq!((s[2] & 0x0F, s[12], s[13]), (0x06, 0x2A, 0x01));
}

#[test]
fn tgt_139_mode_select_10() {
    let mut t = target(unit());
    let list = [0u8, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x08, 0x00];
    let ini = select(
        &mut t,
        scsi2()
            .command(&[0x55, 0x10, 0, 0, 0, 0, 0, 0, list.len() as u8, 0])
            .data(&list),
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(t.unit().block_size, 2048);
}

#[test]
fn tgt_147_parity_error_in_mode_select_data() {
    let mut t = target(unit());
    let mut ini = mode_select6(&[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00]);
    ini.data_out_parity_error_at = Some(3);
    let ini = select(&mut t, ini);
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(t.unit().block_size, 512);
    assert_eq!(sense_of(&mut t), (0x0B, 0x47, 0x00));
}

/// Every option combination of the test unit: quirk pages, a device page
/// and a variable-block (tape-like) unit.
fn variants() -> Vec<Unit> {
    let mut v = Vec::new();
    for bits in 0..16u8 {
        let mut u = unit();
        u.options = ModeOptions {
            apple: bits & 1 != 0,
            pc98: bits & 2 != 0,
            ..ModeOptions::default()
        };
        u.device_page = bits & 4 != 0;
        if bits & 8 != 0 {
            u.variable_blocks = true;
            u.block_size = 0;
        }
        v.push(u);
    }
    v
}

#[test]
fn tgt_171_every_page_matches_its_length() {
    for u in variants() {
        let mut t = target(u);
        assert!(check_mode_page_lengths(&mut t, scsi2) > 0);
        assert!(check_mode_page_lengths(&mut t, Initiator::default) > 0);
    }
}

#[test]
fn tgt_172_mode_sense_data_round_trips_through_mode_select() {
    for u in variants() {
        let pc98 = u.options.pc98;
        let mut t = target(u);
        for host in [scsi2 as fn() -> Initiator, Initiator::default] {
            for ten in [false, true] {
                for dbd in [false, true] {
                    for page in [0x01, 0x03, 0x04, 0x3F] {
                        assert_eq!(
                            mode_round_trip(&mut t, host, ten, dbd, page),
                            (0x00, 0, 0),
                            "page {page:02X}h ten {ten} dbd {dbd} pc98 {pc98}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn tgt_142_tgt_172_variable_block_page_03_round_trip_keeps_variable_mode() {
    let mut u = unit();
    u.variable_blocks = true;
    u.block_size = 0;
    let mut t = target(u);
    assert_eq!(
        mode_round_trip(&mut t, scsi2, false, false, 0x03),
        (0, 0, 0)
    );
    assert_eq!(t.unit().block_size, 0);
    // Page 03h alone with 0 bytes per sector selects nothing.
    assert_eq!(mode_round_trip(&mut t, scsi2, false, true, 0x03), (0, 0, 0));
    assert_eq!(t.unit().block_size, 0);
}

#[test]
fn tgt_135_device_page_reports_its_own_page_controls() {
    let mut u = unit();
    u.device_page = true;
    let mut t = target(u);
    let page = |t: &mut Target<Unit>, pc: u8| {
        let ini = select(t, scsi2().command(&[0x1A, 0x08, pc << 6 | 0x05, 0, 255, 0]));
        ini.data_in()[4..].to_vec()
    };
    // The default hook zeroes the changeable values.
    assert_eq!(page(&mut t, 1), [0x05, 0x02, 0x00, 0x00]);
    assert_eq!(page(&mut t, 2), [0x05, 0x02, 0xAB, 0xCD]);
    t.unit_mut().page_controls = true;
    assert_eq!(page(&mut t, 0), [0x05, 0x02, 0xAB, 0xCD]);
    assert_eq!(page(&mut t, 1), [0x05, 0x02, 0xFF, 0x00]);
    assert_eq!(page(&mut t, 2), [0x05, 0x02, 0x11, 0x22]);
}

#[test]
fn tgt_66_tgt_147a_parity_error_in_the_cdb() {
    // The bad byte, and the CDB bytes the target still takes.
    for (bad, taken) in [(0, 1), (1, 6), (5, 6), (6, 10), (9, 10)] {
        let mut t = target(unit());
        take_parity_errors();
        let mut ini = Initiator::default().command(&[0x28, 0x20, 0, 0, 0, 1, 0, 0, 1, 0]);
        ini.command_parity_error_at = Some(bad);
        let ini = select(&mut t, ini);
        assert_eq!(ini.status(), [0x02], "byte {bad}");
        assert_eq!(ini.sent(Phase::MessageIn), [[0x00]], "byte {bad}");
        assert_eq!(ini.to_target.len(), 10 - taken, "byte {bad}");
        let len = if bad == 0 { 6 } else { 10 };
        let lines: Vec<String> = take_parity_errors().iter().map(|e| e.to_string()).collect();
        assert_eq!(
            lines,
            [format!(
                "Parity error at ID {} from initiator 7: Command, byte {bad} of {len}",
                t.id()
            )]
        );
        assert_eq!(sense_of(&mut t), (0x0B, 0x47, 0x00), "byte {bad}");
    }
}

#[test]
fn tgt_147a_parity_error_in_data_out_names_the_command() {
    let mut t = target(unit());
    take_parity_errors();
    let mut ini = mode_select6(&[0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0x04, 0x00]);
    ini.data_out_parity_error_at = Some(3);
    select(&mut t, ini);
    let e = take_parity_errors();
    assert_eq!(e.len(), 1);
    assert_eq!(
        (e[0].phase, e[0].command, e[0].offset, e[0].length),
        (Phase::DataOut, Some((0x15, None)), 3, 12)
    );
}

#[test]
fn tgt_147a_log_line() {
    let e = ParityError {
        id: 0,
        initiator: None,
        phase: Phase::DataOut,
        command: Some((0x0A, Some(96))),
        offset: 700,
        length: 1024,
    };
    assert_eq!(
        e.to_string(),
        "Parity error at ID 0 from an unknown initiator: DataOut, command 0Ah block 96, byte 700 of 1024"
    );
}

#[test]
fn tgt_30a_stall_line_while_receiving_shows_the_data_bus() {
    let s = scsi_target::Stall {
        id: 0,
        phase: Phase::Command,
        done: Some(2),
        length: 6,
        req: true,
        ack: false,
        atn: false,
        data: Some(0x08),
    };
    assert_eq!(
        s.to_string(),
        "No progress for 5 s at ID 0: Command, after 2 of 6 bytes; REQ asserted, ACK released, ATN released, data bus 08h"
    );
}

#[test]
fn tgt_30a_stall_line_without_byte_count() {
    let s = scsi_target::Stall {
        id: 1,
        phase: Phase::DataIn,
        done: None,
        length: 4096,
        req: false,
        ack: true,
        atn: true,
        data: None,
    };
    assert_eq!(
        s.to_string(),
        "No progress for 5 s at ID 1: DataIn, 4096-byte transfer; REQ released, ACK asserted, ATN asserted"
    );
}
