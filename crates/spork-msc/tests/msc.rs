use spork_msc::*;

const ID: Identity = Identity {
    vendor: b"SPORK",
    product: b"scsi-spork",
    revision: b"0.1",
    removable: true,
};

fn cbw(lun: u8, to_host: bool, length: u32, cb: &[u8]) -> Cbw {
    let mut b = [0u8; CBW_LEN];
    b[0..4].copy_from_slice(b"USBC");
    b[4..8].copy_from_slice(&7u32.to_le_bytes());
    b[8..12].copy_from_slice(&length.to_le_bytes());
    b[12] = if to_host { 0x80 } else { 0 };
    b[13] = lun;
    b[14] = cb.len() as u8;
    b[15..15 + cb.len()].copy_from_slice(cb);
    Cbw::parse(&b).expect("valid")
}

fn card() -> Msc {
    Msc::<8>::new(
        &[Lun {
            block_size: 512,
            blocks: 1000,
            read_only: false,
        }],
        ID,
    )
}

#[test]
fn plt_106_wrappers_parse_and_status_encodes() {
    let c = cbw(0, true, 36, &[0x12, 0, 0, 0, 36, 0]);
    assert_eq!(
        (c.tag, c.length, c.to_host, c.lun, c.cb[0]),
        (7, 36, true, 0, 0x12)
    );
    let mut bad = [0u8; CBW_LEN];
    bad[0..4].copy_from_slice(b"USBX");
    assert_eq!(Cbw::parse(&bad), None);
    assert_eq!(Cbw::parse(&[0u8; 30]), None);
    let s = csw(7, 4, Status::Failed);
    assert_eq!(&s[0..4], b"USBS");
    assert_eq!(
        (
            u32::from_le_bytes(s[4..8].try_into().unwrap()),
            u32::from_le_bytes(s[8..12].try_into().unwrap()),
            s[12]
        ),
        (7, 4, 1)
    );
}

#[test]
fn plt_106_usb_2_inquiry_names_the_device() {
    let mut m = card();
    let mut r = [0u8; REPLY_MAX];
    assert_eq!(
        m.command(&cbw(0, true, 36, &[0x12, 0, 0, 0, 36, 0]), &mut r),
        Plan::DataIn(36)
    );
    assert_eq!((r[0], r[1]), (0, 0x80));
    assert_eq!(&r[8..16], b"SPORK   ");
    assert_eq!(&r[16..32], b"scsi-spork      ");
    assert_eq!(&r[32..36], b"0.1 ");
    // A LUN that is not there: peripheral qualifier 3.
    m.command(&cbw(3, true, 36, &[0x12, 0, 0, 0, 36, 0]), &mut r);
    assert_eq!(r[0], 0x7F);
}

#[test]
fn plt_105_capacity_and_format_capacities_of_the_card() {
    let mut m = card();
    let mut r = [0u8; REPLY_MAX];
    assert_eq!(
        m.command(&cbw(0, true, 8, &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]), &mut r),
        Plan::DataIn(8)
    );
    assert_eq!(&r[..8], &[0, 0, 3, 0xE7, 0, 0, 2, 0]);
    assert_eq!(
        m.command(
            &cbw(0, true, 252, &[0x23, 0, 0, 0, 0, 0, 0, 0, 252, 0]),
            &mut r
        ),
        Plan::DataIn(12)
    );
    assert_eq!(&r[..12], &[0, 0, 0, 8, 0, 0, 3, 0xE8, 2, 0, 2, 0]);
}

#[test]
fn plt_105_reads_and_writes_name_their_blocks() {
    let mut m = card();
    let mut r = [0u8; REPLY_MAX];
    let read = m.command(
        &cbw(0, true, 4096, &[0x28, 0, 0, 0, 0, 10, 0, 0, 8, 0]),
        &mut r,
    );
    assert_eq!(
        read,
        Plan::Read(Blocks {
            lun: 0,
            lba: 10,
            count: 8,
            block_size: 512
        })
    );
    let w = m.command(
        &cbw(0, false, 512, &[0x2A, 0, 0, 0, 3, 0xE7, 0, 0, 1, 0]),
        &mut r,
    );
    assert_eq!(
        w,
        Plan::Write(Blocks {
            lun: 0,
            lba: 999,
            count: 1,
            block_size: 512
        })
    );
    // Past the end.
    assert_eq!(
        m.command(
            &cbw(0, true, 1024, &[0x28, 0, 0, 0, 3, 0xE7, 0, 0, 2, 0]),
            &mut r
        ),
        Plan::Fail
    );
    assert_eq!(m.sense(0), Sense::BAD_LBA);
    // A failed read sets MEDIUM ERROR.
    assert_eq!(m.finish(0, &read, false), Status::Failed);
    assert_eq!(m.sense(0), Sense::READ_ERROR);
}

#[test]
fn usb_3_a_read_only_lun_refuses_writes_and_shows_protection() {
    let mut m = Msc::<8>::new(
        &[Lun {
            block_size: 512,
            blocks: 2048,
            read_only: true,
        }],
        ID,
    );
    let mut r = [0u8; REPLY_MAX];
    assert_eq!(
        m.command(
            &cbw(0, false, 512, &[0x2A, 0, 0, 0, 0, 0, 0, 0, 1, 0]),
            &mut r
        ),
        Plan::Fail
    );
    assert_eq!(m.sense(0), Sense::PROTECTED);
    assert_eq!(
        m.command(&cbw(0, true, 192, &[0x1A, 0, 0x3F, 0, 192, 0]), &mut r),
        Plan::DataIn(4)
    );
    assert_eq!(r[2], 0x80);
    assert_eq!(
        m.command(&cbw(0, false, 0, &[0x04, 0, 0, 0, 0, 0]), &mut r),
        Plan::Fail
    );
    assert_eq!(m.sense(0), Sense::PROTECTED);
}

#[test]
fn plt_106_unknown_commands_fail_with_illegal_request_20() {
    let mut m = card();
    let mut r = [0u8; REPLY_MAX];
    assert_eq!(
        m.command(
            &cbw(0, true, 64, &[0x4A, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            &mut r
        ),
        Plan::Fail
    );
    assert_eq!(
        m.command(&cbw(0, true, 18, &[0x03, 0, 0, 0, 18, 0]), &mut r),
        Plan::DataIn(18)
    );
    assert_eq!((r[0], r[2], r[12], r[13]), (0x70, 0x05, 0x20, 0x00));
    // REQUEST SENSE clears it.
    m.command(&cbw(0, true, 18, &[0x03, 0, 0, 0, 18, 0]), &mut r);
    assert_eq!(r[2], 0);
}

#[test]
fn plt_106_eject_makes_a_lun_not_ready_and_all_ejected_ends_the_mode() {
    let mut m = Msc::<8>::new(
        &[
            Lun {
                block_size: 512,
                blocks: 8,
                read_only: false,
            },
            Lun {
                block_size: 2048,
                blocks: 4,
                read_only: false,
            },
        ],
        ID,
    );
    let mut r = [0u8; REPLY_MAX];
    assert_eq!(m.max_lun(), 1);
    assert_eq!(
        m.command(&cbw(0, false, 0, &[0x1B, 0, 0, 0, 0x02, 0]), &mut r),
        Plan::NoData
    );
    assert_eq!(
        m.command(&cbw(0, false, 0, &[0x00, 0, 0, 0, 0, 0]), &mut r),
        Plan::Fail
    );
    assert_eq!(m.sense(0), Sense::NOT_PRESENT);
    assert!(!m.all_ejected());
    // A plain stop (LoEj clear) is not an eject.
    m.command(&cbw(1, false, 0, &[0x1B, 0, 0, 0, 0x00, 0]), &mut r);
    assert!(!m.all_ejected());
    m.command(&cbw(1, false, 0, &[0x1B, 0, 0, 0, 0x02, 0]), &mut r);
    assert!(m.all_ejected());
    // A load makes it ready again.
    m.command(&cbw(1, false, 0, &[0x1B, 0, 0, 0, 0x03, 0]), &mut r);
    assert!(!m.all_ejected());
}

#[test]
fn plt_106_transfers_follow_the_hosts_length() {
    let c = cbw(0, true, 255, &[0x12, 0, 0, 0, 255, 0]);
    assert_eq!(
        transfer(&c, &Plan::DataIn(36)),
        Transfer::Move {
            bytes: 36,
            pad: 219
        }
    );
    let c = cbw(0, true, 512, &[0x28, 0, 0, 0, 0, 0, 0, 0, 2, 0]);
    let p = Plan::Read(Blocks {
        lun: 0,
        lba: 0,
        count: 2,
        block_size: 512,
    });
    assert_eq!(transfer(&c, &p), Transfer::Phase { pad: 512 });
    let c = cbw(0, false, 1024, &[0x28, 0, 0, 0, 0, 0, 0, 0, 2, 0]);
    assert_eq!(transfer(&c, &p), Transfer::Phase { pad: 1024 });
    let c = cbw(0, false, 0, &[0x00, 0, 0, 0, 0, 0]);
    assert_eq!(
        transfer(&c, &Plan::NoData),
        Transfer::Move { bytes: 0, pad: 0 }
    );
    let c = cbw(0, true, 18, &[0x00, 0, 0, 0, 0, 0]);
    assert_eq!(
        transfer(&c, &Plan::Fail),
        Transfer::Move { bytes: 0, pad: 18 }
    );
}
