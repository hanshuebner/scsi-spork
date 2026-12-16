//! Target engine against a scripted initiator. Test names carry the
//! requirement IDs they cover (docs/requirements/target-core.md).

use std::collections::VecDeque;

use embassy_futures::block_on;
use scsi_core::inquiry::{Capabilities, StandardInquiry, device_type};
use scsi_core::sense::asc;
use scsi_core::{Cdb, Sense, SenseKey, message, opcode};
use scsi_target::{
    BusDelays, BusError, CommandError, Context, CoreQuirks, DataPhase, LogicalUnit, Phase,
    Selection, SyncLimits, Target, TargetConfig, TargetPhy,
};

/// Initiator side: bytes it will send, tagged with their phase, and a log
/// of everything the target sent.
#[derive(Default)]
struct Initiator {
    to_target: VecDeque<(Phase, u8)>,
    from_target: Vec<(Phase, Vec<u8>)>,
    mode: (u8, u8, u8),
    delays: Option<BusDelays>,
    released: bool,
}

impl Initiator {
    fn send(mut self, phase: Phase, bytes: &[u8]) -> Self {
        self.to_target.extend(bytes.iter().map(|&b| (phase, b)));
        self
    }

    fn sent(&self, phase: Phase) -> Vec<Vec<u8>> {
        self.from_target
            .iter()
            .filter(|(p, _)| *p == phase)
            .map(|(_, d)| d.clone())
            .collect()
    }

    fn status(&self) -> Vec<u8> {
        self.sent(Phase::Status).concat()
    }
}

impl TargetPhy for Initiator {
    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<(), BusError> {
        for b in buf.iter_mut() {
            match self.to_target.pop_front() {
                Some((p, v)) if p == phase => *b = v,
                Some((p, _)) => panic!("target asked for {phase:?}, initiator has {p:?}"),
                None => return Err(BusError::Timeout),
            }
        }
        Ok(())
    }

    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<(), BusError> {
        self.from_target.push((phase, data.to_vec()));
        Ok(())
    }

    fn atn(&self) -> bool {
        matches!(self.to_target.front(), Some((Phase::MessageOut, _)))
    }

    fn set_transfer_mode(&mut self, period: u8, offset: u8, width: u8) {
        self.mode = (period, offset, width);
    }

    fn set_delays(&mut self, delays: BusDelays) {
        self.delays = Some(delays);
    }

    async fn release(&mut self) {
        self.released = true;
    }
}

/// A small disk: 16 blocks of 512 bytes, block n filled with byte n.
struct Disk {
    ready: bool,
    resets: u32,
}

impl LogicalUnit for Disk {
    fn inquiry(&self) -> StandardInquiry<'_> {
        StandardInquiry {
            device_type: if OPTICAL.with(|o| o.get()) {
                device_type::OPTICAL_MEMORY
            } else {
                device_type::DIRECT_ACCESS
            },
            removable: false,
            device_type_modifier: 0,
            version: 2,
            response_format: 2,
            capabilities: Capabilities {
                synchronous: true,
                linked: true,
                ..Default::default()
            },
            vendor: b"SPORK",
            product: b"TESTDISK",
            revision: b"0.1",
            vendor_specific: if LONG_INQUIRY.with(|l| l.get()) {
                &[0x55; 230]
            } else {
                &[]
            },
            additional_length: None,
        }
    }

    fn ready(&mut self) -> Result<(), Sense> {
        if self.ready {
            Ok(())
        } else {
            Err(Sense::new(SenseKey::NotReady, asc::MEDIUM_NOT_PRESENT))
        }
    }

    async fn execute<D: DataPhase>(
        &mut self,
        _ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        match cdb.opcode() {
            opcode::READ_6 => {
                self.ready()?;
                let r = cdb.rw6();
                if r.lba + u64::from(r.blocks) > 16 {
                    return Err(Sense::new(SenseKey::IllegalRequest, asc::LBA_OUT_OF_RANGE).into());
                }
                for lba in r.lba..r.lba + u64::from(r.blocks) {
                    data.data_in(&[lba as u8; 512]).await?;
                }
                Ok(())
            }
            _ => Err(CommandError::Unsupported),
        }
    }

    fn reset(&mut self) {
        self.resets += 1;
    }
}

fn config() -> TargetConfig {
    TargetConfig {
        id: 3,
        sync: Some(SyncLimits {
            min_period: 25,
            max_offset: 15,
            max_width_exponent: 0,
        }),
        scsi2: true,
        report_unit_attention: false,
        delays: BusDelays::default(),
    }
}

fn target() -> Target<Disk> {
    Target::new(
        config(),
        Disk {
            ready: true,
            resets: 0,
        },
    )
}

fn select(t: &mut Target<Disk>, ini: Initiator) -> Initiator {
    let atn = matches!(ini.to_target.front(), Some((Phase::MessageOut, _)));
    let mut ini = ini;
    let _ = block_on(t.run(
        &mut ini,
        Selection {
            target: 3,
            initiator: Some(7),
            atn,
        },
    ));
    assert!(ini.released, "target must go bus free");
    ini
}

const INQUIRY_36: [u8; 6] = [0x12, 0, 0, 0, 36, 0];

thread_local! {
    /// The test unit's INQUIRY data runs to 266 bytes (vendor-specific
    /// bytes 36 to 265).
    static LONG_INQUIRY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The test unit reports itself as an optical memory device.
    static OPTICAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[test]
fn tgt_99_tgt_123_vms_quirk_serves_allocation_255_as_254() {
    LONG_INQUIRY.with(|l| l.set(true));
    let inquiry_255 = [0x12, 0, 0, 0, 255, 0];
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &inquiry_255),
    );
    assert_eq!(ini.sent(Phase::DataIn)[0].len(), 255);
    let mut t = target();
    t.set_vms_quirk(true);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &inquiry_255),
    );
    assert_eq!(ini.sent(Phase::DataIn)[0].len(), 254);
    // Other allocation lengths stay as they are.
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x12, 0, 0, 0, 200, 0]),
    );
    assert_eq!(ini.sent(Phase::DataIn)[0].len(), 200);
}
#[test]
fn tgt_55_queue_tags_rejected_unless_as400_quirk() {
    for kind in [0x20, 0x21, 0x22] {
        let mut t = target();
        let ini = select(
            &mut t,
            Initiator::default()
                .send(Phase::MessageOut, &[message::identify(0, false), kind, 5])
                .send(Phase::Command, &TUR),
        );
        assert_eq!(ini.sent(Phase::MessageIn)[0], [0x07]);
        assert_eq!(ini.sent(Phase::Status), [[0x00]]);

        t.set_as400_quirk(true);
        let ini = select(
            &mut t,
            Initiator::default()
                .send(Phase::MessageOut, &[message::identify(0, false), kind, 5])
                .send(Phase::Command, &TUR),
        );
        assert_eq!(ini.sent(Phase::MessageIn), [[0x00]]);
        assert_eq!(ini.sent(Phase::Status), [[0x00]]);
    }
}

const TUR: [u8; 6] = [0, 0, 0, 0, 0, 0];
const REQUEST_SENSE_18: [u8; 6] = [0x03, 0, 0, 0, 18, 0];

#[test]
fn tgt_97_inquiry_standard_data() {
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &INQUIRY_36),
    );
    let d = &ini.sent(Phase::DataIn)[0];
    assert_eq!(d.len(), 36);
    assert_eq!(&d[8..16], b"SPORK   ");
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(ini.sent(Phase::MessageIn), vec![vec![0x00]]);
}

#[test]
fn tgt_95_inquiry_allocation_zero_transfers_nothing_in_scsi1_mode() {
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &[0x12, 0, 0, 0, 0, 0]),
    );
    assert!(ini.sent(Phase::DataIn).is_empty());
    assert_eq!(ini.status(), [0x00]);
    // SCSI-2-disabled mode (selection with ATN, EnableSCSI2 = No).
    let mut c = config();
    c.scsi2 = false;
    let ini = select(
        &mut Target::new(
            c,
            Disk {
                ready: true,
                resets: 0,
            },
        ),
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(0, false)])
            .send(Phase::Command, &[0x12, 0, 0, 0, 0, 0]),
    );
    assert!(ini.sent(Phase::DataIn).is_empty());
    assert_eq!(ini.status(), [0x00]);
}

#[test]
fn tgt_95_inquiry_allocation_zero_transfers_nothing_in_scsi2_mode() {
    let ini = select(
        &mut target(),
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(0, false)])
            .send(Phase::Command, &[0x12, 0, 0, 0, 0, 0]),
    );
    assert!(ini.sent(Phase::DataIn).is_empty());
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(ini.sent(Phase::MessageIn), vec![vec![0x00]]);
}

#[test]
fn tgt_101_inquiry_unsupported_lun() {
    let ini = select(
        &mut target(),
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(1, false)])
            .send(Phase::Command, &INQUIRY_36),
    );
    assert_eq!(ini.sent(Phase::DataIn)[0][0], 0x7F);
}

#[test]
fn tgt_96_inquiry_page_without_evpd() {
    let mut t = target();
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x12, 0, 0x80, 0, 36, 0]),
    );
    assert_eq!(ini.status(), [0x02]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    let s = &ini.sent(Phase::DataIn)[0];
    assert_eq!((s[2], s[12]), (0x05, 0x24));
}

#[test]
fn tgt_75_77_80_not_ready_then_request_sense() {
    let mut t = Target::new(
        config(),
        Disk {
            ready: false,
            resets: 0,
        },
    );
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(ini.status(), [0x02]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    let s = &ini.sent(Phase::DataIn)[0];
    assert_eq!(s.len(), 18);
    assert_eq!(
        (s[0], s[2], s[7], s[12], s[13]),
        (0x70, 0x02, 10, 0x3A, 0x00)
    );
    // REQUEST SENSE consumed the sense data.
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    assert_eq!(ini.sent(Phase::DataIn)[0][2], 0x00);
}

#[test]
fn tgt_77_sense_is_per_initiator_and_cleared_by_next_command() {
    let mut t = Target::new(
        config(),
        Disk {
            ready: false,
            resets: 0,
        },
    );
    select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    // Another initiator sees no sense data.
    let mut other = Initiator::default().send(Phase::Command, &REQUEST_SENSE_18);
    let _ = block_on(t.run(
        &mut other,
        Selection {
            target: 3,
            initiator: Some(6),
            atn: false,
        },
    ));
    assert_eq!(other.sent(Phase::DataIn)[0][2], 0x00);
    // A successful command from the first initiator clears its sense data.
    select(
        &mut t,
        Initiator::default().send(Phase::Command, &INQUIRY_36),
    );
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    assert_eq!(ini.sent(Phase::DataIn)[0][2], 0x00);
}

#[test]
fn tgt_78_request_sense_allocation_zero() {
    // SCSI-1 host (no ATN): 0 means 4 bytes.
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &[0x03, 0, 0, 0, 0, 0]),
    );
    assert_eq!(ini.sent(Phase::DataIn)[0].len(), 4);
    // SCSI-2-disabled mode (ATN, EnableSCSI2 = No) is SCSI-1 mode: 4 bytes.
    let mut c = config();
    c.scsi2 = false;
    let ini = select(
        &mut Target::new(
            c,
            Disk {
                ready: true,
                resets: 0,
            },
        ),
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(0, true)])
            .send(Phase::Command, &[0x03, 0, 0, 0, 0, 0]),
    );
    assert_eq!(ini.sent(Phase::DataIn)[0].len(), 4);
    // SCSI-2 host (selection with ATN): 0 means no data.
    let ini = select(
        &mut target(),
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(0, true)])
            .send(Phase::Command, &[0x03, 0, 0, 0, 0, 0]),
    );
    assert!(ini.sent(Phase::DataIn).is_empty());
    assert_eq!(ini.status(), [0x00]);
}

#[test]
fn tgt_87_qrk_301_unit_attention_suppressed_by_quirk() {
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &TUR),
    );
    assert_eq!(ini.status(), [0x00]);

    let mut t = Target::new(
        TargetConfig {
            report_unit_attention: true,
            ..config()
        },
        Disk {
            ready: true,
            resets: 0,
        },
    );
    // INQUIRY does not report it (TGT-74).
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &INQUIRY_36),
    );
    assert_eq!(ini.status(), [0x00]);
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(ini.status(), [0x02]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    let s = &ini.sent(Phase::DataIn)[0];
    assert_eq!((s[2], s[12], s[13]), (0x06, 0x29, 0x00));
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(ini.status(), [0x00]);
}

#[test]
fn tgt_73_lun_not_supported() {
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &[0x00, 0x20, 0, 0, 0, 0]),
    );
    assert_eq!(ini.status(), [0x02]);
}

#[test]
fn tgt_36_37_sdtr() {
    let mut t = target();
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(0, true)])
            .send(Phase::MessageOut, &message::sdtr(12, 31))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.sent(Phase::MessageIn)[0], message::sdtr(25, 15));
    assert_eq!(t.transfer_mode(), (25, 15, 0));

    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(0, true)])
            .send(Phase::MessageOut, &message::sdtr(100, 8))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.sent(Phase::MessageIn)[0], message::sdtr(100, 0));
    assert_eq!(t.transfer_mode().1, 0);
}

#[test]
fn tgt_36_async_only_target() {
    let mut t = Target::new(
        TargetConfig {
            sync: None,
            ..config()
        },
        Disk {
            ready: true,
            resets: 0,
        },
    );
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.sent(Phase::MessageIn)[0], message::sdtr(25, 0));
}

#[test]
fn tgt_40_sdtr_reply_rejected_reverts_to_async() {
    let mut t = target();
    select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::MessageOut, &[message::code::MESSAGE_REJECT])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(t.transfer_mode().1, 0);
}

#[test]
fn tgt_43_44_wdtr_on_narrow_target() {
    let mut t = target();
    select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::Command, &TUR),
    );
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::wdtr(1))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.sent(Phase::MessageIn)[0], message::wdtr(0));
    assert_eq!(t.transfer_mode(), (0, 0, 0));
}

#[test]
fn tgt_51_unknown_message_rejected() {
    let ini = select(
        &mut target(),
        Initiator::default()
            .send(Phase::MessageOut, &[message::code::CLEAR_QUEUE])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(
        ini.sent(Phase::MessageIn)[0],
        vec![message::code::MESSAGE_REJECT]
    );
    assert_eq!(ini.status(), [0x00]);
}

#[test]
fn tgt_51_abort_goes_bus_free_without_status() {
    let mut t = target();
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::MessageOut, &[message::code::ABORT]),
    );
    assert!(ini.status().is_empty());
    assert_eq!(t.unit().resets, 1);
}

#[test]
fn tgt_52_bus_device_reset() {
    let mut t = Target::new(
        TargetConfig {
            report_unit_attention: true,
            ..config()
        },
        Disk {
            ready: true,
            resets: 0,
        },
    );
    // Consume the power-on unit attention.
    select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    select(
        &mut t,
        Initiator::default().send(Phase::MessageOut, &[message::code::BUS_DEVICE_RESET]),
    );
    select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    let s = &ini.sent(Phase::DataIn)[0];
    assert_eq!((s[2], s[12], s[13]), (0x06, 0x29, 0x00));
}

#[test]
fn tgt_69_flag_without_link() {
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &[0, 0, 0, 0, 0, 0x02]),
    );
    assert_eq!(ini.status(), [0x02]);
}

#[test]
fn tgt_70_linked_commands() {
    let ini = select(
        &mut target(),
        Initiator::default()
            .send(Phase::Command, &[0, 0, 0, 0, 0, 0x03])
            .send(Phase::Command, &[0, 0, 0, 0, 0, 0x01])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.status(), [0x10, 0x10, 0x00]);
    assert_eq!(
        ini.sent(Phase::MessageIn),
        vec![vec![0x0B], vec![0x0A], vec![0x00]]
    );
}

#[test]
fn read_through_logical_unit() {
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &[0x08, 0, 0, 2, 3, 0]),
    );
    let blocks = ini.sent(Phase::DataIn);
    assert_eq!(blocks.len(), 3);
    assert!(blocks[2].iter().all(|&b| b == 4));
    assert_eq!(ini.status(), [0x00]);
}

#[test]
fn bus_reset_during_command_leaves_unit_attention() {
    struct Resetting(Initiator);
    impl TargetPhy for Resetting {
        async fn receive(&mut self, _: Phase, _: &mut [u8]) -> Result<(), BusError> {
            Err(BusError::Reset)
        }
        async fn send(&mut self, p: Phase, d: &[u8]) -> Result<(), BusError> {
            TargetPhy::send(&mut self.0, p, d).await
        }
        fn atn(&self) -> bool {
            false
        }
        fn set_transfer_mode(&mut self, p: u8, o: u8, w: u8) {
            self.0.set_transfer_mode(p, o, w)
        }
        fn set_delays(&mut self, d: BusDelays) {
            self.0.set_delays(d)
        }
        async fn release(&mut self) {
            self.0.release().await
        }
    }
    let mut t = Target::new(
        TargetConfig {
            report_unit_attention: true,
            ..config()
        },
        Disk {
            ready: true,
            resets: 0,
        },
    );
    select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    let mut phy = Resetting(Initiator::default());
    let result = block_on(t.run(
        &mut phy,
        Selection {
            target: 3,
            initiator: Some(7),
            atn: false,
        },
    ));
    assert_eq!(result, Err(BusError::Reset));
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(ini.status(), [0x02]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    assert_eq!(&ini.sent(Phase::DataIn)[0][12..14], [0x29, 0x00]);
}

#[test]
fn tgt_23_tgt_24_tgt_8_scsi1_host_gets_automatic_delays() {
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &TUR),
    );
    assert_eq!(
        ini.delays,
        Some(BusDelays {
            bus_free: 2,
            phase_change: 100,
            data_phase: 400,
            ..BusDelays::default()
        })
    );
}

#[test]
fn tgt_23_tgt_24_tgt_8_scsi2_host_gets_no_delays() {
    let ini = select(
        &mut target(),
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(0, false)])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.delays, Some(BusDelays::default()));
}

#[test]
fn tgt_23_tgt_24_tgt_8_configured_delays_apply_to_every_host() {
    let configured = BusDelays {
        bus_free: 7,
        phase_change: 0,
        data_phase: 900,
        ..BusDelays::default()
    };
    let mut t = Target::new(
        TargetConfig {
            delays: configured,
            ..config()
        },
        Disk {
            ready: true,
            resets: 0,
        },
    );
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(0, false)])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.delays, Some(configured));
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(
        ini.delays,
        Some(BusDelays {
            bus_free: 7,
            phase_change: 100,
            data_phase: 900,
            ..BusDelays::default()
        })
    );
}

#[test]
fn tgt_73_unknown_opcode_reports_invalid_command_when_ready() {
    let mut t = target();
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x06, 0, 0, 0, 0, 0]),
    );
    assert_eq!(ini.status(), [0x02]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    let sense = &ini.sent(Phase::DataIn)[0];
    assert_eq!((sense[2] & 0x0F, sense[12]), (0x05, 0x20));
}

#[test]
fn tgt_73_tgt_75_unknown_opcode_reports_not_ready_first() {
    let mut t = Target::new(
        config(),
        Disk {
            ready: false,
            resets: 0,
        },
    );
    select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x06, 0, 0, 0, 0, 0]),
    );
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    let sense = &ini.sent(Phase::DataIn)[0];
    assert_eq!((sense[2] & 0x0F, sense[12]), (0x02, 0x3A));
}

#[test]
fn web_84_activity_counts_commands_checks_and_data() {
    let mut t = target();
    select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x08, 0, 0, 0, 2, 0]),
    );
    // READ(6) past the end ends in CHECK CONDITION.
    select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x08, 0, 0, 15, 2, 0]),
    );
    let a = t.activity();
    assert_eq!(a.commands, 3);
    assert_eq!(a.checks, 1);
    // ILLEGAL REQUEST is a refused request, not a fault.
    assert_eq!(a.faults, 0);
    assert_eq!(a.last_opcode, 0x08);
    assert_eq!(a.bytes_in, 1024);
    assert_eq!(a.bytes_out, 0);
    // The activity outlives a bus reset.
    t.bus_reset();
    assert_eq!(t.activity().commands, 3);
}

#[test]
fn web_80_initiators_seen() {
    let mut t = target();
    select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(t.activity().initiators, 1 << 7);
}

#[test]
fn web_83_agreement_names_its_initiator() {
    let mut t = target();
    select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(t.agreed_by(), None);
    select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &[message::identify(0, true)])
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(t.agreed_by(), Some(7));
    assert_eq!(t.transfer_mode(), (25, 15, 0));
    t.bus_reset();
    assert_eq!(t.agreed_by(), None);
}

fn select_from(t: &mut Target<Disk>, id: Option<u8>, ini: Initiator) -> Initiator {
    let atn = matches!(ini.to_target.front(), Some((Phase::MessageOut, _)));
    let mut ini = ini;
    let _ = block_on(t.run(
        &mut ini,
        Selection {
            target: 3,
            initiator: id,
            atn,
        },
    ));
    ini
}

fn ua_target(quirks: CoreQuirks) -> Target<Disk> {
    let mut t = Target::new(
        TargetConfig {
            report_unit_attention: true,
            ..config()
        },
        Disk {
            ready: true,
            resets: 0,
        },
    );
    t.set_quirks(quirks);
    t
}

/// Sense key, ASC and ASCQ of REQUEST SENSE from `id`.
fn sense_from(t: &mut Target<Disk>, id: Option<u8>) -> (u8, u8, u8) {
    let ini = select_from(
        t,
        id,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    let s = &ini.sent(Phase::DataIn)[0];
    (s[2] & 0x0F, s[12], s[13])
}

fn tur_from(t: &mut Target<Disk>, id: Option<u8>) -> Vec<u8> {
    select_from(t, id, Initiator::default().send(Phase::Command, &TUR)).status()
}

#[test]
fn tgt_86_tgt_87_unit_attention_per_initiator() {
    let mut t = ua_target(CoreQuirks::default());
    assert_eq!(tur_from(&mut t, Some(7)), [0x02]);
    assert_eq!(sense_from(&mut t, Some(7)), (0x06, 0x29, 0x00));
    assert_eq!(tur_from(&mut t, Some(7)), [0x00]);
    // Initiator 6 and the unidentified initiator still have theirs.
    assert_eq!(tur_from(&mut t, Some(6)), [0x02]);
    assert_eq!(tur_from(&mut t, None), [0x02]);
    assert_eq!(tur_from(&mut t, Some(6)), [0x00]);
}

#[test]
fn tgt_86_qrk_302_reset_ascq() {
    for (quirk, power_on, bus_reset, bdr) in [(false, 0x00, 0x00, 0x00), (true, 0x01, 0x02, 0x03)] {
        let mut t = ua_target(CoreQuirks {
            reset_ascq: quirk,
            ..CoreQuirks::default()
        });
        tur_from(&mut t, Some(7));
        assert_eq!(sense_from(&mut t, Some(7)), (0x06, 0x29, power_on));
        t.bus_reset();
        tur_from(&mut t, Some(7));
        assert_eq!(sense_from(&mut t, Some(7)), (0x06, 0x29, bus_reset));
        select(
            &mut t,
            Initiator::default().send(Phase::MessageOut, &[message::code::BUS_DEVICE_RESET]),
        );
        tur_from(&mut t, Some(7));
        assert_eq!(sense_from(&mut t, Some(7)), (0x06, 0x29, bdr));
    }
}

#[test]
fn tgt_18_qrk_301_selection_without_atn_drops_unit_attention_under_quirk() {
    // Standard: kept and reported.
    let mut t = ua_target(CoreQuirks::default());
    assert_eq!(tur_from(&mut t, Some(7)), [0x02]);
    // Quirk (`EnableUnitAttention` = No): never reported, dropped on a
    // selection without ATN.
    let mut t = target();
    assert_eq!(tur_from(&mut t, Some(7)), [0x00]);
}

#[test]
fn tgt_73_tgt_79_unsupported_lun_before_unit_attention() {
    let mut t = ua_target(CoreQuirks::default());
    for opcode in [0x00, 0xE0] {
        let ini = select_from(
            &mut t,
            Some(7),
            Initiator::default().send(Phase::Command, &[opcode, 0x20, 0, 0, 0, 0]),
        );
        assert_eq!(ini.status(), [0x02]);
        // REQUEST SENSE to LUN 1 reports 5/25/00 ...
        let ini = select_from(
            &mut t,
            Some(7),
            Initiator::default().send(Phase::Command, &[0x03, 0x20, 0, 0, 18, 0]),
        );
        let s = &ini.sent(Phase::DataIn)[0];
        assert_eq!((s[2], s[12]), (0x05, 0x25));
    }
    // ... and LUN 0's unit attention is still pending.
    assert_eq!(tur_from(&mut t, Some(7)), [0x02]);
    assert_eq!(sense_from(&mut t, Some(7)), (0x06, 0x29, 0x00));
}

#[test]
fn tgt_79_request_sense_to_other_lun_keeps_lun_0_sense() {
    let mut t = Target::new(
        config(),
        Disk {
            ready: false,
            resets: 0,
        },
    );
    assert_eq!(tur_from(&mut t, Some(7)), [0x02]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x03, 0x20, 0, 0, 18, 0]),
    );
    let s = &ini.sent(Phase::DataIn)[0];
    assert_eq!((s[2], s[12]), (0x05, 0x25));
    assert_eq!(sense_from(&mut t, Some(7)), (0x02, 0x3A, 0x00));
}

#[test]
fn tgt_42_agreements_per_initiator() {
    let mut t = target();
    let ini = select_from(
        &mut t,
        Some(7),
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.mode, (25, 15, 0));
    // Initiator 6 never negotiated: asynchronous.
    let ini = select_from(
        &mut t,
        Some(6),
        Initiator::default().send(Phase::Command, &TUR),
    );
    assert_eq!(ini.mode, (0, 0, 0));
    let ini = select_from(
        &mut t,
        None,
        Initiator::default().send(Phase::Command, &TUR),
    );
    assert_eq!(ini.mode, (0, 0, 0));
    // Initiator 7 keeps its agreement.
    let ini = select_from(
        &mut t,
        Some(7),
        Initiator::default().send(Phase::Command, &TUR),
    );
    assert_eq!(ini.mode, (25, 15, 0));
    assert_eq!(t.transfer_mode_with(Some(6)), (0, 0, 0));
}

#[test]
fn tgt_42a_restored_agreements_carry_over_a_restart() {
    let mut t = target();
    select_from(
        &mut t,
        Some(7),
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::Command, &TUR),
    );
    let saved = t.agreements();
    assert_eq!(saved.modes[7], [25, 15, 0]);
    assert_eq!(saved.agreed_by, Some(7));
    // A new target after the restart, as the firmware builds it.
    let mut t = target();
    t.restore_agreements(&saved);
    let ini = select_from(
        &mut t,
        Some(7),
        Initiator::default().send(Phase::Command, &TUR),
    );
    assert_eq!(ini.mode, (25, 15, 0));
    assert_eq!(t.transfer_mode(), (25, 15, 0));
    assert_eq!(t.transfer_mode_with(Some(6)), (0, 0, 0));
    // A bus reset ends them as before.
    t.bus_reset();
    assert_eq!(t.agreements(), scsi_target::Agreements::default());
}

#[test]
fn tgt_39_repeated_sdtr_is_answered() {
    let mut t = target();
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(
        ini.sent(Phase::MessageIn)[..2],
        [
            message::sdtr(25, 15).to_vec(),
            message::sdtr(25, 15).to_vec()
        ]
    );
    assert_eq!(t.transfer_mode(), (25, 15, 0));
}

#[test]
fn tgt_40_sdtr_reply_parity_error_resends_and_reinstates() {
    let mut t = target();
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::MessageOut, &[message::code::MESSAGE_PARITY_ERROR])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.sent(Phase::MessageIn).len(), 3);
    assert_eq!(ini.sent(Phase::MessageIn)[1], message::sdtr(25, 15));
    assert_eq!(t.transfer_mode(), (25, 15, 0));
    // Three parity errors: two retransmissions, then asynchronous.
    let mut t = target();
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::MessageOut, &[0x09, 0x09, 0x09])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.sent(Phase::MessageIn).len(), 4);
    assert_eq!(t.transfer_mode().1, 0);
    assert_eq!(ini.status(), [0x00]);
}

fn wide_target() -> Target<Disk> {
    let mut c = config();
    c.sync = c.sync.map(|s| SyncLimits {
        max_width_exponent: 1,
        ..s
    });
    Target::new(
        c,
        Disk {
            ready: true,
            resets: 0,
        },
    )
}

#[test]
fn tgt_44a_wdtr_reply_rejected_falls_back_to_8_bit() {
    let mut t = wide_target();
    select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::wdtr(1))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(t.transfer_mode(), (0, 0, 1));
    let mut t = wide_target();
    select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::wdtr(1))
            .send(Phase::MessageOut, &[message::code::MESSAGE_REJECT])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(t.transfer_mode(), (0, 0, 0));
    // MESSAGE PARITY ERROR: resent, and accepted the agreement stands.
    let mut t = wide_target();
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::wdtr(1))
            .send(Phase::MessageOut, &[message::code::MESSAGE_PARITY_ERROR])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.sent(Phase::MessageIn)[1], message::wdtr(1));
    assert_eq!(t.transfer_mode(), (0, 0, 1));
}

/// `t` with `wdtr-keeps-sync` (QRK-204) on or off.
fn wdtr_keeps_sync(mut t: Target<Disk>, on: bool) -> Target<Disk> {
    t.set_quirks(CoreQuirks {
        wdtr_keeps_sync: on,
        ..CoreQuirks::default()
    });
    t
}

/// The dc395x order: SDTR in the first MESSAGE OUT phase, WDTR in a
/// second one of the same connection (here after the CDB).
fn sdtr_then_wdtr_later(width: u8) -> Initiator {
    Initiator::default()
        .send(Phase::MessageOut, &[message::identify(0, true)])
        .send(Phase::MessageOut, &message::sdtr(25, 15))
        .send(Phase::Command, &TUR)
        .send(Phase::MessageOut, &message::wdtr(width))
}

#[test]
fn qrk_204_tgt_44_wdtr_after_sdtr_keeps_sync() {
    let mut t = wdtr_keeps_sync(target(), true);
    let ini = select(&mut t, sdtr_then_wdtr_later(1));
    assert_eq!(
        ini.sent(Phase::MessageIn)[..2],
        [message::sdtr(25, 15).to_vec(), message::wdtr(0).to_vec()]
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(ini.mode, (25, 15, 0));
    assert_eq!(t.transfer_mode(), (25, 15, 0));
    // The next connection starts with the kept agreement.
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(ini.mode, (25, 15, 0));
    // In one MESSAGE OUT phase as well.
    let mut t = wdtr_keeps_sync(target(), true);
    select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::MessageOut, &message::wdtr(0))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(t.transfer_mode(), (25, 15, 0));
}

#[test]
fn qrk_204_tgt_44_wdtr_after_sdtr_removed_resets_sync() {
    let mut t = wdtr_keeps_sync(target(), false);
    let ini = select(&mut t, sdtr_then_wdtr_later(1));
    assert_eq!(ini.sent(Phase::MessageIn)[1], message::wdtr(0));
    assert_eq!(ini.mode, (0, 0, 0));
    assert_eq!(t.transfer_mode(), (0, 0, 0));
}

#[test]
fn qrk_204_tgt_44_wdtr_then_sdtr_ends_synchronous() {
    for on in [false, true] {
        let mut t = wdtr_keeps_sync(target(), on);
        let ini = select(
            &mut t,
            Initiator::default()
                .send(Phase::MessageOut, &message::wdtr(1))
                .send(Phase::MessageOut, &message::sdtr(25, 15))
                .send(Phase::Command, &TUR),
        );
        assert_eq!(ini.mode, (25, 15, 0), "quirk {on}");
        assert_eq!(t.transfer_mode(), (25, 15, 0), "quirk {on}");
    }
}

#[test]
fn qrk_204_tgt_44_wdtr_after_sdtr_of_earlier_connection_resets() {
    let mut t = wdtr_keeps_sync(target(), true);
    select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(t.transfer_mode(), (25, 15, 0));
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::wdtr(1))
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.sent(Phase::MessageIn)[0], message::wdtr(0));
    assert_eq!(t.transfer_mode(), (0, 0, 0));
}

#[test]
fn qrk_204_tgt_44_wdtr_that_changes_the_width_resets() {
    // Narrow to wide.
    let mut t = wdtr_keeps_sync(wide_target(), true);
    let ini = select(&mut t, sdtr_then_wdtr_later(1));
    assert_eq!(ini.sent(Phase::MessageIn)[1], message::wdtr(1));
    assert_eq!(t.transfer_mode(), (0, 0, 1));
    // Wide back to narrow.
    let ini = select(&mut t, sdtr_then_wdtr_later(0));
    assert_eq!(ini.sent(Phase::MessageIn)[1], message::wdtr(0));
    assert_eq!(t.transfer_mode(), (0, 0, 0));
}

#[test]
fn qrk_204_tgt_40_rejected_sdtr_then_wdtr_stays_async() {
    let mut t = wdtr_keeps_sync(target(), true);
    select(
        &mut t,
        Initiator::default()
            .send(Phase::MessageOut, &message::sdtr(25, 15))
            .send(Phase::MessageOut, &[message::code::MESSAGE_REJECT])
            .send(Phase::Command, &TUR)
            .send(Phase::MessageOut, &message::wdtr(1)),
    );
    assert_eq!(t.transfer_mode(), (0, 0, 0));
}

#[test]
fn qrk_204_tgt_44a_wdtr_reply_parity_error_keeps_sync() {
    let mut t = wdtr_keeps_sync(target(), true);
    let ini = select(
        &mut t,
        sdtr_then_wdtr_later(1).send(Phase::MessageOut, &[message::code::MESSAGE_PARITY_ERROR]),
    );
    assert_eq!(ini.sent(Phase::MessageIn)[2], message::wdtr(0));
    assert_eq!(t.transfer_mode(), (25, 15, 0));
}

#[test]
fn tgt_51_target_only_messages_rejected() {
    for m in [vec![message::code::COMMAND_COMPLETE], vec![0x23, 0x01]] {
        let ini = select(
            &mut target(),
            Initiator::default()
                .send(Phase::MessageOut, &m)
                .send(Phase::Command, &TUR),
        );
        assert_eq!(ini.sent(Phase::MessageIn)[0], [0x07], "{m:02X?}");
        assert_eq!(ini.status(), [0x00]);
    }
}

#[test]
fn tgt_51_message_parity_error_out_of_context_goes_bus_free() {
    let ini = select(
        &mut target(),
        Initiator::default()
            .send(Phase::MessageOut, &[message::code::MESSAGE_PARITY_ERROR])
            .send(Phase::Command, &TUR),
    );
    assert!(ini.status().is_empty());
    assert!(ini.sent(Phase::MessageIn).is_empty());
}

#[test]
fn tgt_51a_initiator_detected_error_ends_with_aborted_command() {
    let mut t = target();
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::Command, &[0x08, 0, 0, 2, 1, 0])
            .send(
                Phase::MessageOut,
                &[message::code::INITIATOR_DETECTED_ERROR],
            ),
    );
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_from(&mut t, Some(7)), (0x0B, 0x48, 0x00));
    // The next command is unaffected.
    assert_eq!(tur_from(&mut t, Some(7)), [0x00]);
}

/// Raises ATN only at the ACK of a MESSAGE IN byte.
struct AtnOnMessageIn(Initiator);

impl TargetPhy for AtnOnMessageIn {
    async fn receive(&mut self, p: Phase, b: &mut [u8]) -> Result<(), BusError> {
        self.0.receive(p, b).await
    }
    async fn send(&mut self, p: Phase, d: &[u8]) -> Result<(), BusError> {
        TargetPhy::send(&mut self.0, p, d).await
    }
    fn atn(&self) -> bool {
        self.0.atn() && matches!(self.0.from_target.last(), Some((Phase::MessageIn, _)))
    }
    fn set_transfer_mode(&mut self, p: u8, o: u8, w: u8) {
        self.0.set_transfer_mode(p, o, w)
    }
    fn set_delays(&mut self, d: BusDelays) {
        self.0.set_delays(d)
    }
    async fn release(&mut self) {
        self.0.release().await
    }
}

#[test]
fn tgt_59_command_complete_with_atn_resent_on_parity_error() {
    let mut phy = AtnOnMessageIn(
        Initiator::default()
            .send(Phase::Command, &TUR)
            .send(Phase::MessageOut, &[message::code::MESSAGE_PARITY_ERROR]),
    );
    let sel = Selection {
        target: 3,
        initiator: Some(7),
        atn: false,
    };
    assert_eq!(block_on(target().run(&mut phy, sel)), Ok(()));
    assert_eq!(phy.0.status(), [0x00]);
    assert_eq!(phy.0.sent(Phase::MessageIn), [[0x00], [0x00]]);
    assert!(phy.0.released);
}

#[test]
fn tgt_97_qrk_203_inquiry_features_by_host_mode() {
    let inquiry = |t: &mut Target<Disk>, atn: bool| {
        let mut ini = Initiator::default();
        if atn {
            ini = ini.send(Phase::MessageOut, &[message::identify(0, false)]);
        }
        select(t, ini.send(Phase::Command, &INQUIRY_36)).sent(Phase::DataIn)[0].clone()
    };
    let mut t = target();
    let d = inquiry(&mut t, true);
    assert_eq!((d[2], d[7]), (2, 0x18));
    // SCSI-1 mode: version 1, no feature bits.
    let d = inquiry(&mut t, false);
    assert_eq!((d[2], d[7]), (1, 0x00));
    t.set_quirks(CoreQuirks {
        inquiry_scsi2_features: true,
        ..CoreQuirks::default()
    });
    let d = inquiry(&mut t, false);
    assert_eq!((d[2], d[7]), (2, 0x18));
    // An asynchronous-only ID does not claim Sync.
    let mut t = Target::new(
        TargetConfig {
            sync: None,
            ..config()
        },
        Disk {
            ready: true,
            resets: 0,
        },
    );
    assert_eq!(inquiry(&mut t, true)[7], 0x08);
}

#[test]
fn tgt_63_qrk_801_icd_prefix() {
    let icd_tur = [0x1F, 0, 0, 0, 0, 0, 0];
    // Standard: 1Fh is a reserved operation code.
    let mut t = target();
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &icd_tur[..6]),
    );
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_from(&mut t, Some(7)), (0x05, 0x20, 0x00));
    // Quirk: the prefix is dropped and the CDB follows.
    let mut t = target();
    t.set_quirks(CoreQuirks {
        icd_prefix: true,
        ..CoreQuirks::default()
    });
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &icd_tur));
    assert_eq!(ini.status(), [0x00]);
    assert!(ini.to_target.is_empty());
}

// Host quirk modes of target-core section 13 (QRK-102 to QRK-106).

fn quirk_target(quirks: CoreQuirks) -> Target<Disk> {
    let mut t = target();
    t.set_quirks(quirks);
    t
}

/// A READ(6) of a block past the 16 of the test disk, with `cdb1` as CDB
/// byte 1: ends in CHECK CONDITION.
fn failing_read(cdb1: u8) -> [u8; 6] {
    [0x08, cdb1, 0, 0x20, 1, 0]
}

#[test]
fn qrk_102_tgt_117_omti_status_carries_the_lun() {
    // Standard: the status codes alone.
    let mut t = target();
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(ini.status(), [0x00]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x00, 0x20, 0, 0, 0, 0]),
    );
    assert_eq!(ini.status(), [0x02]);
    // Quirk: the LUN of the command in bits 6-5.
    let mut t = quirk_target(CoreQuirks {
        omti_status_id: true,
        ..CoreQuirks::default()
    });
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(ini.status(), [0x00]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x00, 0x20, 0, 0, 0, 0]),
    );
    assert_eq!(ini.status(), [0x22]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &failing_read(0)),
    );
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(ini.sent(Phase::MessageIn), vec![vec![0x00]]);
}

#[test]
fn qrk_102_tgt_118_omti_link_skips_status_and_message() {
    let quirks = CoreQuirks {
        omti_link: true,
        ..CoreQuirks::default()
    };
    // Standard (TGT-70): INTERMEDIATE and LINKED COMMAND COMPLETE.
    let ini = select(
        &mut target(),
        Initiator::default()
            .send(Phase::Command, &[0, 0, 0, 0, 0, 0x01])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.status(), [0x10, 0x00]);
    // Quirk: the next command follows without status or message.
    let mut t = quirk_target(quirks);
    let ini = select(
        &mut t,
        Initiator::default()
            .send(Phase::Command, &[0, 0, 0, 0, 0, 0x01])
            .send(Phase::Command, &[0, 0, 0, 0, 0, 0x01])
            .send(Phase::Command, &TUR),
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(ini.sent(Phase::MessageIn), vec![vec![0x00]]);
    assert_eq!(t.activity().commands, 3);
    // A linked command that fails ends the chain with its status.
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x08, 0, 0, 0x20, 1, 0x01]),
    );
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(ini.sent(Phase::MessageIn), vec![vec![0x00]]);
    // The control byte of C0h reads as 0: FLAG alone is no error there.
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0xC0, 0, 0, 0, 0, 0x02]),
    );
    let ini2 = select(
        &mut t,
        Initiator::default().send(Phase::Command, &REQUEST_SENSE_18),
    );
    assert_eq!(ini.status(), [0x02]);
    // Invalid command operation code, not invalid field in CDB.
    assert_eq!(ini2.sent(Phase::DataIn)[0][12], 0x20);
}

#[test]
fn qrk_103_tgt_121_xebec_status_byte() {
    let quirks = CoreQuirks {
        xebec_status: true,
        ..CoreQuirks::default()
    };
    let mut t = quirk_target(quirks);
    // GOOD: LUN bits only; CHECK CONDITION: the error bit.
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(ini.status(), [0x00]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &failing_read(0)),
    );
    assert_eq!(ini.status(), [0x02]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0x00, 0x40, 0, 0, 0, 0]),
    );
    assert_eq!(ini.status(), [0x42]);
    assert_eq!(ini.sent(Phase::MessageIn), vec![vec![0x00]]);
    // 10 µs before COMMAND COMPLETE.
    assert_eq!(ini.delays.map(|d| d.complete), Some(10));
    // LINK and FLAG are head step options: no linked command, no FLAG
    // check.
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0, 0, 0, 0, 0, 0x03]),
    );
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(ini.sent(Phase::MessageIn), vec![vec![0x00]]);
    let ini = select(
        &mut t,
        Initiator::default().send(Phase::Command, &[0, 0, 0, 0, 0, 0x02]),
    );
    assert_eq!(ini.status(), [0x00]);
    // Standard: no delay, FLAG without LINK fails (TGT-69).
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &[0, 0, 0, 0, 0, 0x02]),
    );
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(ini.delays.map(|d| d.complete), Some(0));
}

#[test]
fn qrk_105_tgt_124_x68000_test_unit_ready() {
    let tur_28 = [0x00, 0x28, 0, 0, 0, 0];
    let tur_03 = [0x00, 0x03, 0, 0, 0, 0];
    // Standard: byte 1 carries LUN 1 (28h): LOGICAL UNIT NOT SUPPORTED;
    // 03h is a reserved field of LUN 0 and an ordinary TEST UNIT READY.
    let mut t = ua_target(CoreQuirks::default());
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &tur_28));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_from(&mut t, Some(7)), (0x05, 0x25, 0x00));
    // The unit attention is still pending and comes first for 03h.
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &tur_03));
    assert_eq!(ini.status(), [0x02]);
    // Quirk: both answered before the LUN and unit attention checks.
    let mut t = ua_target(CoreQuirks {
        x68000_tur: true,
        ..CoreQuirks::default()
    });
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &tur_03));
    assert_eq!(ini.status(), [0x00]);
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &tur_28));
    assert_eq!(ini.status(), [0x02]);
    assert_eq!(sense_from(&mut t, Some(7)), (0x00, 0x00, 0x00));
    // Other byte 1 values follow the standard order: the unit attention.
    assert_eq!(tur_from(&mut t, Some(7)), [0x02]);
    assert_eq!(sense_from(&mut t, Some(7)), (0x06, 0x29, 0x00));
}

#[test]
fn qrk_106_tgt_125_ewsd_status_delay() {
    let ini = select(
        &mut target(),
        Initiator::default().send(Phase::Command, &TUR),
    );
    assert_eq!(ini.delays.map(|d| d.status), Some(0));
    let mut t = quirk_target(CoreQuirks {
        ewsd_status_delay: true,
        ..CoreQuirks::default()
    });
    let ini = select(&mut t, Initiator::default().send(Phase::Command, &TUR));
    assert_eq!(ini.delays.map(|d| d.status), Some(1000));
}

#[test]
fn qrk_106_tgt_126_ewsd_one_unit_attention_per_power_cycle() {
    let ewsd = CoreQuirks {
        ewsd_unit_attention: true,
        ..CoreQuirks::default()
    };
    // Standard under `no-unit-attention`: never reported.
    let mut t = target();
    assert_eq!(tur_from(&mut t, Some(7)), [0x00]);
    // Quirk under `no-unit-attention`: one report, kept across a selection
    // without ATN, to the first initiator; none for the others, none
    // after a bus reset.
    let mut t = quirk_target(ewsd);
    assert_eq!(tur_from(&mut t, Some(6)), [0x02]);
    assert_eq!(sense_from(&mut t, Some(6)), (0x06, 0x29, 0x00));
    assert_eq!(tur_from(&mut t, Some(7)), [0x00]);
    t.bus_reset();
    assert_eq!(tur_from(&mut t, Some(6)), [0x00]);
    assert_eq!(tur_from(&mut t, Some(7)), [0x00]);
    // With unit attention reporting on: still one per power cycle.
    let mut t = ua_target(ewsd);
    assert_eq!(tur_from(&mut t, Some(7)), [0x02]);
    assert_eq!(tur_from(&mut t, Some(6)), [0x00]);
    t.bus_reset();
    assert_eq!(tur_from(&mut t, Some(7)), [0x00]);
}

#[test]
fn qrk_106_tgt_126_ewsd_optical_memory_reports_29_00_under_reset_ascq() {
    OPTICAL.with(|o| o.set(true));
    let reset_ascq = CoreQuirks {
        reset_ascq: true,
        ..CoreQuirks::default()
    };
    // `reset-ascq` alone: 29/01 at power-on.
    let mut t = ua_target(reset_ascq);
    tur_from(&mut t, Some(7));
    assert_eq!(sense_from(&mut t, Some(7)), (0x06, 0x29, 0x01));
    // With EWSD an optical memory device starts with 29/00.
    let mut t = ua_target(CoreQuirks {
        ewsd_unit_attention: true,
        ..reset_ascq
    });
    tur_from(&mut t, Some(7));
    assert_eq!(sense_from(&mut t, Some(7)), (0x06, 0x29, 0x00));
    OPTICAL.with(|o| o.set(false));
}

#[test]
fn qrk_106_tgt_127_tgt_82_sense_22_ignores_the_allocation_length() {
    let request = |t: &mut Target<Disk>, alloc: u8| {
        let ini = select(
            t,
            Initiator::default().send(Phase::Command, &[0x03, 0, 0, 0, alloc, 0]),
        );
        ini.sent(Phase::DataIn).concat()
    };
    // Standard: the allocation length bounds the fixed format.
    let mut t = target();
    select(
        &mut t,
        Initiator::default().send(Phase::Command, &failing_read(0)),
    );
    let s = request(&mut t, 8);
    assert_eq!(s.len(), 8);
    assert_eq!(request(&mut t, 252).len(), 18);
    // Quirk: 22 bytes, additional length 0Eh.
    let mut t = quirk_target(CoreQuirks {
        sense_22: true,
        ..CoreQuirks::default()
    });
    select(
        &mut t,
        Initiator::default().send(Phase::Command, &failing_read(0)),
    );
    let s = request(&mut t, 8);
    assert_eq!(s.len(), 22);
    assert_eq!((s[2] & 0x0F, s[7], s[12]), (0x05, 0x0E, 0x21));
    assert!(s[18..].iter().all(|&b| b == 0));
    assert_eq!(request(&mut t, 252).len(), 22);
}

/// Target `id`, ready or not.
fn disk(id: u8, ready: bool) -> Target<Disk> {
    Target::new(TargetConfig { id, ..config() }, Disk { ready, resets: 0 })
}

/// One selection of `a` by initiator 7 without ATN; a command handed on
/// (TGT-68) runs on `b`.
fn select_mapped(a: &mut Target<Disk>, b: &mut Target<Disk>, ini: Initiator) -> (Initiator, bool) {
    let sel = Selection {
        target: a.id(),
        initiator: Some(7),
        atn: false,
    };
    let mut ini = ini;
    assert_eq!(block_on(a.run(&mut ini, sel)), Ok(()));
    let handed = match a.take_handoff() {
        Some(h) => {
            assert_eq!(h.id, b.id());
            assert!(!ini.released, "the connection stays open for the handoff");
            assert_eq!(block_on(b.run_handoff(&mut ini, sel, h)), Ok(()));
            true
        }
        None => false,
    };
    assert!(ini.released, "target must go bus free");
    (ini, handed)
}

#[test]
fn tgt_68_lun_runs_on_the_target_of_its_id() {
    // ID 0 is not ready, ID 1 is: TEST UNIT READY for LUN 1 of ID 0 gets
    // ID 1's GOOD.
    let (mut a, mut b) = (disk(0, false), disk(1, true));
    a.set_lun_map(0b11);
    let tur_lun1 = [0x00, 0x20, 0, 0, 0, 0];
    let (ini, handed) = select_mapped(
        &mut a,
        &mut b,
        Initiator::default().send(Phase::Command, &tur_lun1),
    );
    assert!(handed);
    assert_eq!(ini.status(), [0x00]);
    assert_eq!(b.activity().commands, 1);
    assert_eq!(a.activity().commands, 0);

    // LUN 0 stays on ID 0.
    let (ini, handed) = select_mapped(
        &mut a,
        &mut b,
        Initiator::default().send(Phase::Command, &[0x00, 0, 0, 0, 0, 0]),
    );
    assert!(!handed);
    assert_eq!(ini.status(), [0x02]);
}

#[test]
fn tgt_68_lun_without_a_target_stays_and_is_not_supported() {
    // No target at ID 2: LUN 2 stays on ID 0 and gets 5/25/00 (TGT-73).
    let (mut a, mut b) = (disk(0, true), disk(1, true));
    a.set_lun_map(0b11);
    let (ini, handed) = select_mapped(
        &mut a,
        &mut b,
        Initiator::default()
            .send(Phase::Command, &[0x00, 0x40, 0, 0, 0, 0])
            .send(Phase::Command, &[0x03, 0x40, 0, 0, 18, 0]),
    );
    assert!(!handed);
    assert_eq!(ini.status(), [0x02]);
    // Off: LUN 1 is not supported either.
    a.set_lun_map(0);
    let (ini, handed) = select_mapped(
        &mut a,
        &mut b,
        Initiator::default().send(Phase::Command, &[0x00, 0x20, 0, 0, 0, 0]),
    );
    assert!(!handed);
    assert_eq!(ini.status(), [0x02]);
}

#[test]
fn tgt_68_identify_lun_and_own_id_map_too() {
    // IDENTIFY with LUN 1 hands on as well.
    let (mut a, mut b) = (disk(0, false), disk(1, true));
    a.set_lun_map(0b11);
    let sel = Selection {
        target: 0,
        initiator: Some(7),
        atn: true,
    };
    let mut ini = Initiator::default()
        .send(Phase::MessageOut, &[0x81])
        .send(Phase::Command, &[0x00, 0, 0, 0, 0, 0]);
    assert_eq!(block_on(a.run(&mut ini, sel)), Ok(()));
    let h = a
        .take_handoff()
        .expect("LUN 1 of the IDENTIFY maps to ID 1");
    assert_eq!(block_on(b.run_handoff(&mut ini, sel, h)), Ok(()));
    assert!(ini.released);
    assert_eq!(ini.status(), [0x00]);

    // LUN 1 of ID 1 is ID 1 itself, as LUN 0.
    let (mut a, mut b) = (disk(1, true), disk(0, true));
    a.set_lun_map(0b11);
    let (ini, handed) = select_mapped(
        &mut a,
        &mut b,
        Initiator::default().send(Phase::Command, &[0x00, 0x20, 0, 0, 0, 0]),
    );
    assert!(!handed);
    assert_eq!(ini.status(), [0x00]);
}

#[test]
fn tgt_2a_a_served_lun_runs_on_its_own_target() {
    // LUN 0 of ID 0 is not ready, its LUN 2 is.
    let (mut a, mut lun2) = (disk(0, false), disk(0, true));
    a.set_luns(0b100);
    let (ini, handed) = select_mapped(
        &mut a,
        &mut lun2,
        Initiator::default().send(Phase::Command, &[0x00, 0x40, 0, 0, 0, 0]),
    );
    assert!(handed);
    assert_eq!(ini.status(), [0x00]);
    // LUN 1 is not served: 5/25/00 on LUN 0's target.
    let (ini, handed) = select_mapped(
        &mut a,
        &mut lun2,
        Initiator::default().send(Phase::Command, &[0x00, 0x20, 0, 0, 0, 0]),
    );
    assert!(!handed);
    assert_eq!(ini.status(), [0x02]);
    // A served LUN of the ID comes before MapLunsToIDs.
    a.set_lun_map(0b101);
    let mut ini = Initiator::default().send(Phase::Command, &[0x00, 0x40, 0, 0, 0, 0]);
    let sel = Selection {
        target: 0,
        initiator: Some(7),
        atn: false,
    };
    assert_eq!(block_on(a.run(&mut ini, sel)), Ok(()));
    let h = a.take_handoff().unwrap();
    assert_eq!((h.id, h.lun), (0, 2));
}

#[test]
fn tgt_112_tgt_2a_report_luns_at_a_served_lun_lists_the_ids_luns() {
    // The LUN's own target carries the ID's LUN bits too; the handed-on
    // command runs there and is not handed on again.
    let (mut a, mut lun2) = (disk(0, true), disk(0, true));
    a.set_luns(0b100);
    lun2.set_lun(2);
    lun2.set_luns(0b100);
    let report = [0xA0, 0x40, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0, 0];
    let (ini, handed) = select_mapped(
        &mut a,
        &mut lun2,
        Initiator::default().send(Phase::Command, &report),
    );
    assert!(handed);
    assert_eq!(ini.status(), [0x00]);
    let d = ini.sent(Phase::DataIn).concat();
    assert_eq!(&d[..4], [0, 0, 0, 16]);
    assert_eq!(&d[8..10], [0, 0]);
    assert_eq!(&d[16..18], [0, 2]);
}

#[test]
fn tgt_112_report_luns_lists_the_served_luns() {
    let mut a = disk(0, true);
    let report = [0xA0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0, 0];
    let ini = select(&mut a, Initiator::default().send(Phase::Command, &report));
    assert_eq!(
        ini.sent(Phase::DataIn).concat(),
        [0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    a.set_luns(0b1010);
    let ini = select(&mut a, Initiator::default().send(Phase::Command, &report));
    let d = ini.sent(Phase::DataIn).concat();
    assert_eq!(d.len(), 32);
    assert_eq!(&d[..4], [0, 0, 0, 24]);
    assert_eq!(d[8..16], [0; 8]);
    assert_eq!(d[16..24], [0, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(d[24..32], [0, 3, 0, 0, 0, 0, 0, 0]);
    // The allocation length shortens the list.
    let short = [0xA0, 0, 0, 0, 0, 0, 0, 0, 0, 20, 0, 0];
    let ini = select(&mut a, Initiator::default().send(Phase::Command, &short));
    assert_eq!(ini.sent(Phase::DataIn).concat().len(), 20);
}

/// Holds ATN asserted for the whole connection, as the Philips P2000C
/// does with the S1410's spare pin 32.
struct AtnHeld(Initiator);

impl TargetPhy for AtnHeld {
    async fn receive(&mut self, p: Phase, b: &mut [u8]) -> Result<(), BusError> {
        self.0.receive(p, b).await
    }
    async fn send(&mut self, p: Phase, d: &[u8]) -> Result<(), BusError> {
        TargetPhy::send(&mut self.0, p, d).await
    }
    fn atn(&self) -> bool {
        true
    }
    fn set_transfer_mode(&mut self, p: u8, o: u8, w: u8) {
        self.0.set_transfer_mode(p, o, w)
    }
    fn set_delays(&mut self, d: BusDelays) {
        self.0.set_delays(d)
    }
    async fn release(&mut self) {
        self.0.release().await
    }
}

#[test]
fn qrk_103_tgt_122a_xebec_no_atn_ignores_atn() {
    let quirks = CoreQuirks {
        xebec_no_atn: true,
        ..CoreQuirks::default()
    };
    let mut t = quirk_target(quirks);
    // The command bytes arrive in COMMAND, and no MESSAGE OUT is asked
    // for; the initiator would fail a MESSAGE OUT request.
    let mut phy = AtnHeld(Initiator::default().send(Phase::Command, &TUR));
    let sel = Selection {
        target: 3,
        initiator: None,
        atn: true,
    };
    assert_eq!(block_on(t.run(&mut phy, sel)), Ok(()));
    assert!(phy.0.released);
    assert_eq!(phy.0.status(), [0x00]);
    assert_eq!(phy.0.sent(Phase::MessageIn), [[0x00]]);
}
