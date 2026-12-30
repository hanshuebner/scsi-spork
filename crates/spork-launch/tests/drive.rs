//! The generated volume as a FAT driver sees it (`spork-fs`), the
//! padding of file data and the change cycles.

use embassy_futures::block_on;
use spork_fs::{BlockDevice, File, NAME_BUF_LEN, Volume};
use spork_launch::*;
use spork_msc::Sense;

/// The volume of `layout`, each file's data rendered by `source`.
struct Drive<'a> {
    layout: Layout,
    source: &'a dyn Fn(Kind) -> Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct Never;

impl BlockDevice for Drive<'_> {
    type Error = Never;

    fn sectors(&self) -> u64 {
        u64::from(TOTAL_SECTORS)
    }

    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Never> {
        for (i, chunk) in buf.chunks_mut(SECTOR).enumerate() {
            let b: &mut [u8; SECTOR] = chunk.try_into().unwrap();
            if let Sector::File { kind, offset, size } =
                self.layout.sector(lba as u32 + i as u32, b)
            {
                let data = (self.source)(kind);
                let mut s = Sink::window(b, offset);
                s.bytes(&data);
                let n = s.len();
                pad(b, offset, n, size);
            }
        }
        Ok(())
    }

    async fn write(&mut self, _: u64, _: &[u8]) -> Result<(), Never> {
        unreachable!("the drive is read-only")
    }
}

fn text(kind: Kind) -> Vec<u8> {
    match kind {
        Kind::Readme => b"scsi-spork\r\n".to_vec(),
        Kind::Open => b"<!doctype html>\r\n".to_vec(),
        Kind::Status => (0..40)
            .flat_map(|i| format!("line {i}\r\n").into_bytes())
            .collect(),
        Kind::Board => b"[wifi]\r\nssid = \"\"\r\n".to_vec(),
        Kind::CardToml => vec![b'x'; 1500],
        Kind::CardIni => b"[SCSI]\r\n".to_vec(),
        Kind::LogTail => vec![b'l'; 700],
    }
}

fn spec(kind: Kind, size: u32) -> Spec {
    Spec {
        kind,
        size,
        stamp: idle_stamp(0x5B91, 3),
    }
}

fn all() -> Vec<Spec> {
    [
        Kind::Readme,
        Kind::Open,
        Kind::Status,
        Kind::Board,
        Kind::CardToml,
        Kind::LogTail,
    ]
    .into_iter()
    .map(|k| {
        let n = text(k).len() as u32;
        spec(k, if k == Kind::Status { n + 256 } else { n })
    })
    .collect()
}

fn list(drive: &mut Drive<'_>) -> (Volume, Vec<(String, spork_fs::DirEntry)>) {
    let vol = block_on(Volume::mount(&mut *drive)).unwrap();
    let dir = block_on(vol.open_dir(&mut *drive, b"/")).unwrap();
    let mut it = dir.iter();
    let mut name = [0u8; NAME_BUF_LEN];
    let mut out = Vec::new();
    while let Some(e) = block_on(it.next(&vol, &mut *drive, &mut name)).unwrap() {
        out.push((String::from_utf8(name[..e.name_len].to_vec()).unwrap(), e));
    }
    (vol, out)
}

fn read(drive: &mut Drive<'_>, vol: &Volume, e: &spork_fs::DirEntry) -> Vec<u8> {
    let f: File<4> = block_on(File::open(vol, &mut *drive, e)).unwrap();
    let mut buf = vec![0u8; f.size() as usize];
    block_on(f.read(&mut *drive, 0, &mut buf)).unwrap();
    buf
}

#[test]
fn usb_4_usb_6_volume_lists_the_files_in_order_with_their_names() {
    let mut d = Drive {
        layout: Layout::new(serial(0x1234, 3), idle_stamp(0x5B91, 3), &all()),
        source: &text,
    };
    let (vol, files) = list(&mut d);
    assert_eq!(vol.fs_type(), spork_fs::FsType::Fat12);
    assert_eq!(vol.size_bytes(), 1 << 20);
    let names: Vec<_> = files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "README.TXT",
            "OPEN-SPORK.html",
            "STATUS.TXT",
            "spork-board.toml",
            "spork.toml",
            "LOG-TAIL.TXT"
        ]
    );
    for (_, e) in &files {
        assert!(e.attributes.read_only());
    }
    let mut b = [0u8; SECTOR];
    d.layout.sector(0, &mut b);
    assert_eq!(&b[39..43], &0x0003_1234u32.to_le_bytes());
    assert_eq!(&b[43..54], b"SPORK      ");
    assert_eq!(&b[54..62], b"FAT12   ");
}

#[test]
fn usb_6_short_names_of_the_long_names() {
    let d = Layout::new(
        0,
        Stamp::default(),
        &[
            spec(Kind::Open, 1),
            spec(Kind::Board, 1),
            spec(Kind::CardIni, 1),
        ],
    );
    let mut b = [0u8; SECTOR];
    d.sector(13, &mut b);
    let shorts: Vec<_> = b
        .chunks(32)
        .filter(|e| e[0] != 0 && e[11] != 0x0F)
        .map(|e| String::from_utf8(e[..11].to_vec()).unwrap())
        .collect();
    assert_eq!(
        shorts,
        ["SPORK      ", "OPEN-S~1HTM", "SPORK-~1TOM", "BLUESC~1INI"]
    );
}

#[test]
fn usb_30_usb_8_file_data_is_padded_to_the_snapshot_size() {
    let mut d = Drive {
        layout: Layout::new(0, Stamp::default(), &all()),
        source: &text,
    };
    let (vol, files) = list(&mut d);
    for (name, e) in &files {
        let data = read(&mut d, &vol, e);
        let kind = d
            .layout
            .files()
            .find(|f| f.kind.name() == name)
            .unwrap()
            .kind;
        let src = text(kind);
        assert_eq!(&data[..src.len()], &src[..], "{name}");
        if kind == Kind::Status {
            assert_eq!(data.len(), src.len() + 256);
            assert!(data[src.len()..data.len() - 2].iter().all(|&b| b == b' '));
            assert_eq!(&data[data.len() - 2..], b"\r\n");
        } else {
            assert_eq!(data.len(), src.len(), "{name}");
        }
    }
}

#[test]
fn usb_30_a_longer_source_is_cut_at_the_snapshot_size() {
    let longer = |k: Kind| {
        let mut t = text(k);
        t.extend_from_slice(&[b'+'; 900]);
        t
    };
    let mut d = Drive {
        layout: Layout::new(0, Stamp::default(), &all()),
        source: &longer,
    };
    let (vol, files) = list(&mut d);
    let (_, log) = files.iter().find(|(n, _)| n == "LOG-TAIL.TXT").unwrap();
    assert_eq!(read(&mut d, &vol, log), vec![b'l'; 700]);
    // Bytes past the size in the last cluster are zero.
    let e = *d.layout.file(Kind::LogTail).unwrap();
    let mut b = [0u8; SECTOR];
    let lba = (0..TOTAL_SECTORS)
        .rev()
        .find(|&l| {
            matches!(
                d.layout.sector(l, &mut b),
                Sector::File {
                    kind: Kind::LogTail,
                    ..
                }
            )
        })
        .unwrap();
    let Sector::File { offset, size, .. } = d.layout.sector(lba, &mut b) else {
        unreachable!()
    };
    let mut s = Sink::window(&mut b, offset);
    s.bytes(&longer(Kind::LogTail));
    let n = s.len();
    pad(&mut b, offset, n, size);
    assert_eq!(size, e.size);
    assert!(b[(size - offset) as usize..].iter().all(|&x| x == 0));
}

#[test]
fn usb_8_padding_of_one_byte_ends_the_line() {
    let mut b = [b'a'; SECTOR];
    pad(&mut b, 0, 9, 10);
    assert_eq!(&b[..10], b"aaaaaaaaa\n");
    let mut b = [b'a'; SECTOR];
    pad(&mut b, 0, 5, 10);
    assert_eq!(&b[..10], b"aaaaa   \r\n");
}

#[test]
fn usb_7_stamps_without_a_valid_time_count_the_snapshots() {
    let s = idle_stamp(0x5B91, 3);
    assert_eq!(
        s,
        Stamp {
            date: 0x5B91,
            time: 3
        }
    );
    // 2 s times 1830 = 1 h 1 min.
    assert_eq!(idle_stamp(1, 1830).time, (1 << 11) | (1 << 5));
    // Modulo one day.
    assert_eq!(idle_stamp(1, 43_200).time, 0);
}

#[test]
fn usb_7_with_a_valid_time_a_file_keeps_the_stamp_of_its_last_change() {
    let mut st = Stamps::new();
    let idle = Stamp::default();
    let t1 = Stamp { date: 10, time: 1 };
    let t2 = Stamp { date: 10, time: 2 };
    assert_eq!(st.stamp(Kind::Board, 5, 7, Some(t1), idle), t1);
    assert_eq!(st.stamp(Kind::Board, 5, 7, Some(t2), idle), t1);
    assert_eq!(st.stamp(Kind::Board, 5, 8, Some(t2), idle), t2);
    assert_eq!(st.stamp(Kind::Board, 5, 8, None, idle), idle);
}

#[test]
fn usb_7_the_entries_carry_the_stamps() {
    let st = Stamp {
        date: 0x5B91,
        time: 0x6000,
    };
    let mut d = Drive {
        layout: Layout::new(
            0,
            st,
            &[Spec {
                kind: Kind::Readme,
                size: 12,
                stamp: st,
            }],
        ),
        source: &text,
    };
    let (_, files) = list(&mut d);
    assert_eq!(
        (files[0].1.modified.date, files[0].1.modified.time),
        (st.date, st.time)
    );
}

#[test]
fn usb_15_a_card_file_over_64_kib_is_cut_at_a_line_start() {
    assert_eq!(cut_search_end(65_536), None);
    let size = 100_000;
    let end = cut_search_end(size).unwrap();
    assert_eq!(end + cut_note_len(size), CARD_LIMIT);
    let tail = b"abc\r\ndef\r\nghi";
    assert_eq!(cut_at(tail, end - tail.len() as u32), end - 3);
    let mut s = String::new();
    cut_note(&mut s, size);
    assert_eq!(s, "# (cut: the file on the card is 100000 bytes)\r\n");
}

#[test]
fn usb_4_the_volume_holds_large_files() {
    let big = |k: Kind| match k {
        Kind::CardToml => (0..CARD_LIMIT).map(|i| b'a' + (i % 26) as u8).collect(),
        Kind::LogTail => vec![b'z'; 16 * 1024],
        k => text(k),
    };
    let specs: Vec<_> = [Kind::Readme, Kind::CardToml, Kind::LogTail]
        .into_iter()
        .map(|k| spec(k, big(k).len() as u32))
        .collect();
    let mut d = Drive {
        layout: Layout::new(0, Stamp::default(), &specs),
        source: &big,
    };
    let (vol, files) = list(&mut d);
    for (name, e) in &files {
        let kind = d
            .layout
            .files()
            .find(|f| f.kind.name() == name)
            .unwrap()
            .kind;
        assert_eq!(read(&mut d, &vol, e), big(kind), "{name}");
    }
}

#[test]
fn usb_5_sinks_hash_and_measure() {
    let mut a = Sink::measure();
    a.bytes(b"hello");
    let mut b = Sink::measure();
    b.bytes(b"hellp");
    assert_eq!(a.len(), 5);
    assert_ne!(a.hash(), b.hash());
    let mut out = [0u8; SECTOR];
    let mut w = Sink::window(&mut out, 510);
    w.bytes(&[1; 500]);
    w.bytes(&[2; 20]);
    assert!(!w.full());
    w.bytes(&[3; 600]);
    assert!(w.full());
    assert_eq!(&out[..10], &[2; 10]);
    assert!(out[10..].iter().all(|&b| b == 3));
}

const TUR: [u8; 16] = [0; 16];
const READ10: [u8; 16] = [0x28, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
const INQUIRY: [u8; 16] = [0x12, 0, 0, 0, 36, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const EJECT: [u8; 16] = [0x1B, 0, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

#[test]
fn usb_32_a_change_cycle_reports_absent_then_unit_attention() {
    let mut f = Fresh::new();
    assert_eq!(f.gate(&READ10, 0), Gate::Pass);
    f.mark_due();
    // A read 1 s after the last one starts the cycle only then.
    assert_eq!(f.gate(&READ10, 500), Gate::Pass);
    assert_eq!(f.gate(&TUR, 1200), Gate::Pass);
    assert_eq!(f.gate(&TUR, 1500), Gate::Fail(Sense::NOT_PRESENT));
    assert_eq!(f.gate(&INQUIRY, 1600), Gate::Pass);
    assert_eq!(f.gate(&READ10, 2000), Gate::Fail(Sense::NOT_PRESENT));
    // 2 s and two TEST UNIT READY: the snapshot.
    assert_eq!(f.gate(&TUR, 3200), Gate::Fail(Sense::NOT_PRESENT));
    assert_eq!(f.gate(&TUR, 3500), Gate::Snapshot);
    f.snapped();
    assert_eq!(f.gate(&TUR, 3500), Gate::Fail(MEDIUM_CHANGED));
    assert_eq!(f.gate(&TUR, 3600), Gate::Pass);
    assert!(!f.busy());
}

#[test]
fn usb_32_at_most_one_cycle_per_10_s() {
    let mut f = Fresh::new();
    f.mark_due();
    assert_eq!(f.gate(&TUR, 5000), Gate::Fail(Sense::NOT_PRESENT));
    assert_eq!(f.gate(&TUR, 7000), Gate::Snapshot);
    f.snapped();
    assert_eq!(f.gate(&TUR, 7000), Gate::Fail(MEDIUM_CHANGED));
    f.mark_due();
    assert_eq!(f.gate(&TUR, 9000), Gate::Pass);
    assert_eq!(f.gate(&TUR, 14_999), Gate::Pass);
    assert_eq!(f.gate(&TUR, 15_000), Gate::Fail(Sense::NOT_PRESENT));
}

#[test]
fn usb_32_a_held_cycle_starts_when_it_is_released() {
    let mut f = Fresh::new();
    f.hold(true);
    f.mark_due();
    assert_eq!(f.gate(&TUR, 5000), Gate::Pass);
    assert_eq!(f.gate(&READ10, 60_000), Gate::Pass);
    f.hold(false);
    assert_eq!(f.gate(&TUR, 62_000), Gate::Fail(Sense::NOT_PRESENT));
}

#[test]
fn usb_32_a_read_neither_starts_a_cycle_nor_waits_for_ever_in_one() {
    // macOS sends no TEST UNIT READY while the drive is mounted.
    let mut f = Fresh::new();
    f.mark_due();
    assert_eq!(f.gate(&READ10, 60_000), Gate::Pass);
    assert_eq!(f.gate(&TUR, 62_000), Gate::Fail(Sense::NOT_PRESENT));
    assert_eq!(f.gate(&READ10, 66_000), Gate::Fail(Sense::NOT_PRESENT));
    assert_eq!(f.gate(&READ10, 67_000), Gate::Snapshot);
    f.snapped();
    assert_eq!(f.gate(&READ10, 67_000), Gate::Fail(MEDIUM_CHANGED));
    assert_eq!(f.gate(&READ10, 67_001), Gate::Pass);
}

#[test]
fn usb_33_eject_keeps_the_medium_absent_until_reset() {
    let mut f = Fresh::new();
    assert_eq!(f.gate(&EJECT, 0), Gate::Pass);
    assert_eq!(f.gate(&TUR, 1), Gate::Fail(Sense::NOT_PRESENT));
    f.mark_due();
    assert_eq!(f.gate(&TUR, 20_000), Gate::Fail(Sense::NOT_PRESENT));
    assert_eq!(f.gate(&TUR, 30_000), Gate::Fail(Sense::NOT_PRESENT));
    assert_eq!(f.gate(&INQUIRY, 30_001), Gate::Pass);
    // After a reset the cycle that came due meanwhile brings it back.
    f.reset();
    assert_eq!(f.gate(&TUR, 30_002), Gate::Fail(Sense::NOT_PRESENT));
    assert_eq!(f.gate(&TUR, 32_002), Gate::Snapshot);
    f.snapped();
    assert_eq!(f.gate(&TUR, 32_002), Gate::Fail(MEDIUM_CHANGED));
    assert_eq!(f.gate(&TUR, 32_003), Gate::Pass);
}

#[test]
fn usb_8_crlf_line_ends() {
    use core::fmt::Write as _;
    let mut s = String::new();
    write!(Crlf(&mut s), "a\nb\n").unwrap();
    Crlf(&mut s).write_str("c").unwrap();
    assert_eq!(s, "a\r\nb\r\nc");
}

#[test]
fn usb_12_js_strings_cannot_close_the_script() {
    use core::fmt::Write as _;
    let mut s = String::new();
    write!(JsStr(&mut s), "a \"b\" \\ </script>\r\n\u{1}é").unwrap();
    assert_eq!(s, "a \\\"b\\\" \\\\ \\x3c/script>\\r\\n\\x01é");
}
