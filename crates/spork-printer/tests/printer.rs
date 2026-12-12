//! The printer through the target engine. Test names carry the
//! requirement IDs they cover (docs/requirements/tape-printer-network.md).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use scsi_target::mock::{Initiator, select};
use scsi_target::{BusDelays, Target, TargetConfig};
use spork_printer::{Events, Printer, Spool, SpoolError};

/// The card's spool directories in memory, with a settable clock.
#[derive(Clone, Default)]
struct Mem {
    files: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
    open: Rc<RefCell<Option<String>>>,
    owner: Rc<RefCell<Option<u8>>>,
    now: Rc<RefCell<u64>>,
}

impl Mem {
    fn file(&self, name: &str) -> Vec<u8> {
        self.files
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or_else(|| panic!("no {name}; files {:?}", self.names()))
    }

    fn names(&self) -> Vec<String> {
        self.files.borrow().keys().cloned().collect()
    }
}

impl Spool for Mem {
    async fn next_number(&mut self, dir: u8) -> Result<u32, SpoolError> {
        let prefix = format!("/PR{}/print_", dir as char);
        Ok(self
            .files
            .borrow()
            .keys()
            .filter_map(|n| n.strip_prefix(&prefix)?.get(..4)?.parse::<u32>().ok())
            .max()
            .map_or(0, |m| m + 1))
    }

    async fn create(&mut self, dir: u8, number: u32) -> Result<(), SpoolError> {
        let name = format!("/PR{}/print_{number:04}.bin", dir as char);
        self.files.borrow_mut().insert(name.clone(), Vec::new());
        *self.open.borrow_mut() = Some(name);
        Ok(())
    }

    async fn append(&mut self, data: &[u8]) -> Result<(), SpoolError> {
        let open = self.open.borrow().clone().ok_or(SpoolError)?;
        self.files
            .borrow_mut()
            .get_mut(&open)
            .unwrap()
            .extend_from_slice(data);
        Ok(())
    }

    async fn close(&mut self) -> Result<(), SpoolError> {
        *self.open.borrow_mut() = None;
        Ok(())
    }

    async fn delete(&mut self) -> Result<(), SpoolError> {
        if let Some(n) = self.open.borrow_mut().take() {
            self.files.borrow_mut().remove(&n);
        }
        Ok(())
    }

    fn owner(&self) -> Option<u8> {
        *self.owner.borrow()
    }

    fn set_owner(&mut self, id: Option<u8>) {
        *self.owner.borrow_mut() = id;
    }

    fn now_ms(&self) -> u64 {
        *self.now.borrow()
    }
}

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Events for Log {
    fn paper(&mut self, id: u8, name: &'static str) {
        self.0.borrow_mut().push(format!("{id} paper {name}"));
    }

    fn printed(&mut self, id: u8, number: u32) {
        self.0.borrow_mut().push(format!("{id} printed {number}"));
    }
}

type TestPrinter = Printer<Mem, [u8; 512], Log>;

fn printer(id: u8, spool: Mem, log: Log) -> Target<TestPrinter> {
    Target::new(
        TargetConfig {
            id,
            sync: None,
            scsi2: false,
            report_unit_attention: false,
            delays: BusDelays::default(),
        },
        Printer::new(id, spool, [0u8; 512], log),
    )
}

fn run(t: &mut Target<TestPrinter>, cdb: &[u8], out: &[u8]) -> Initiator {
    select(t, Initiator::default().command(cdb).data(out))
}

fn record(cdb: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut v = cdb[..6].to_vec();
    v.extend((payload.len() as u32).to_be_bytes());
    v.extend(payload);
    v
}

fn band(x1: u16, y1: u16, x2: u16, y2: u16) -> (Vec<u8>, Vec<u8>) {
    let mut h = Vec::new();
    for v in [x1, y1, x2, y2] {
        h.extend(v.to_be_bytes());
    }
    h.extend([0, 0]);
    let mask_len = if x2 > x1 && y2 > y1 {
        usize::from(x2 - x1).div_ceil(8) * usize::from(y2 - y1)
    } else {
        0
    };
    let mask: Vec<u8> = (0..mask_len).map(|i| (i * 7) as u8).collect();
    (h, mask)
}

#[test]
fn prn_2_inquiry() {
    let mut t = printer(5, Mem::default(), Log::default());
    let ini = run(&mut t, &[0x12, 0, 0, 0, 44, 0], &[]);
    let d = ini.data_in();
    assert_eq!(d.len(), 44);
    assert_eq!((d[0], d[2], d[3], d[4]), (0x02, 0, 0, 0x1F));
    assert_eq!(&d[8..16], b"APPLE   ");
    assert_eq!(&d[16..32], b"PERSONAL LASER  ");
    assert_eq!(&d[32..36], b"1.00");
    assert_eq!(
        &d[36..44],
        &[0x00, 0x00, 0x00, 0xFE, 0x20, 0x27, 0x20, 0xFF]
    );
}

#[test]
fn prn_3_to_prn_8_a_page_is_one_spool_file() {
    let spool = Mem::default();
    let log = Log::default();
    let mut t = printer(5, spool.clone(), log.clone());
    let setup = [0x06, 0, 0, 0, 8, 0];
    let page: Vec<u8> = [0u16, 0, 2400, 3375]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect();
    assert_eq!(run(&mut t, &setup, &page).status(), [0]);
    let format = [0x04, 0, 0, 0, 3, 0];
    assert_eq!(run(&mut t, &format, &[1, 2, 3]).status(), [0]);
    // A band whose mask spans several transfer buffers.
    let (h, mask) = band(16, 100, 2416, 102);
    let mut out = h.clone();
    out.extend(&mask);
    let band_cdb = [0x05, 0, 0, 0, 0, 0];
    assert_eq!(run(&mut t, &band_cdb, &out).status(), [0]);
    let print = [0x0A, 0, 0, 0, 0, 0x80];
    assert_eq!(run(&mut t, &print, &[]).status(), [0]);

    let mut expected = record(&setup, &page);
    expected.extend(record(&format, &[1, 2, 3]));
    let mut payload = h.clone();
    payload.extend(&mask);
    expected.extend(record(&band_cdb, &payload));
    expected.extend(record(&print, &[]));
    assert_eq!(spool.file("/PR5/print_0000.bin"), expected);
    assert_eq!(*log.0.borrow(), ["5 paper A4", "5 printed 0"]);
    // The next page goes into the next file.
    run(&mut t, &format, &[9, 9, 9]);
    run(&mut t, &band_cdb, &out);
    run(&mut t, &print, &[]);
    assert_eq!(
        spool.names(),
        ["/PR5/print_0000.bin", "/PR5/print_0001.bin"]
    );
}

#[test]
fn prn_4_numbers_continue_after_existing_files() {
    let spool = Mem::default();
    spool
        .files
        .borrow_mut()
        .insert("/PR5/print_0041.bin".into(), vec![]);
    spool
        .files
        .borrow_mut()
        .insert("/PR5/PRINT_0007.bin".into(), vec![]);
    let mut t = printer(5, spool.clone(), Log::default());
    run(&mut t, &[0x04, 0, 0, 0, 0, 0], &[]);
    assert!(spool.names().contains(&"/PR5/print_0042.bin".to_string()));
}

#[test]
fn prn_7_empty_band_has_no_mask() {
    let spool = Mem::default();
    let mut t = printer(5, spool.clone(), Log::default());
    let (h, mask) = band(100, 10, 50, 20);
    assert!(mask.is_empty());
    assert_eq!(run(&mut t, &[0x05, 0, 0, 0, 0, 0], &h).status(), [0]);
    assert_eq!(
        spool.file("/PR5/print_0000.bin"),
        record(&[5, 0, 0, 0, 0, 0], &h)
    );
}

#[test]
fn prn_8_print_without_bands_does_nothing() {
    let spool = Mem::default();
    let mut t = printer(5, spool.clone(), Log::default());
    assert_eq!(run(&mut t, &[0x0A, 0, 0, 0, 0, 0x80], &[]).status(), [0]);
    assert!(spool.names().is_empty());
}

#[test]
fn prn_9_trailing_setup_is_dropped_after_10_s() {
    let spool = Mem::default();
    let mut t = printer(5, spool.clone(), Log::default());
    let (h, mask) = band(0, 0, 8, 1);
    let mut out = h;
    out.extend(mask);
    run(&mut t, &[0x05, 0, 0, 0, 0, 0], &out);
    run(&mut t, &[0x0A, 0, 0, 0, 0, 0x80], &[]);
    // The driver's trailing SETUP opens print_0001 without band data.
    run(&mut t, &[0x06, 0, 0, 0, 2, 0], &[1, 2]);
    assert_eq!(spool.names().len(), 2);
    *spool.now.borrow_mut() = 11_000;
    // The next record drops it and reuses its number.
    run(&mut t, &[0x04, 0, 0, 0, 0, 0], &[]);
    assert_eq!(
        spool.names(),
        ["/PR5/print_0000.bin", "/PR5/print_0001.bin"]
    );
    assert_eq!(
        spool.file("/PR5/print_0001.bin"),
        record(&[4, 0, 0, 0, 0, 0], &[])
    );
}

#[test]
fn prn_10_disk_commands_are_refused() {
    let mut t = printer(5, Mem::default(), Log::default());
    for cdb in [
        vec![0x08, 0, 0, 0, 1, 0],
        vec![0x28, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        vec![0x2A, 0, 0, 0, 0, 0, 0, 0, 1, 0],
        vec![0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    ] {
        assert_eq!(run(&mut t, &cdb, &[]).status(), [2], "{cdb:02x?}");
        let s = run(&mut t, &[0x03, 0, 0, 0, 18, 0], &[]).data_in();
        assert_eq!((s[2] & 0x0F, s[12], s[13]), (0x05, 0x20, 0x00));
    }
    assert_eq!(run(&mut t, &[0x00, 0, 0, 0, 0, 0], &[]).status(), [0]);
}

#[test]
fn prn_12_one_spool_slot_for_all_printers() {
    let spool = Mem::default();
    let mut a = printer(5, spool.clone(), Log::default());
    let mut b = printer(6, spool.clone(), Log::default());
    run(&mut a, &[0x04, 0, 0, 0, 1, 0], &[1]);
    run(&mut b, &[0x04, 0, 0, 0, 1, 0], &[2]);
    // B's record closed A's file; A's next record opens a new one.
    run(&mut a, &[0x04, 0, 0, 0, 1, 0], &[3]);
    assert_eq!(
        spool.file("/PR5/print_0000.bin"),
        record(&[4, 0, 0, 0, 1, 0], &[1])
    );
    assert_eq!(
        spool.file("/PR6/print_0000.bin"),
        record(&[4, 0, 0, 0, 1, 0], &[2])
    );
    assert!(spool.names().contains(&"/PR5/print_0000.bin".to_string()));
}
