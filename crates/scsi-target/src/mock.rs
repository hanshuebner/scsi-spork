//! A scripted initiator implementing [`TargetPhy`], for host tests of the
//! engine and of device personalities (feature `mock`).

pub mod fuzz;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::vec;
use std::vec::Vec;

use crate::{BusDelays, BusError, LogicalUnit, ParityError, Phase, Selection, Target, TargetPhy};

std::thread_local! {
    static PARITY_ERRORS: RefCell<Vec<ParityError>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn record_parity_error(e: ParityError) {
    PARITY_ERRORS.with_borrow_mut(|v| v.push(e));
}

/// The parity errors logged on this thread since the last call.
pub fn take_parity_errors() -> Vec<ParityError> {
    PARITY_ERRORS.take()
}

/// Initiator side: bytes it will send, tagged with their phase, and a log
/// of everything the target sent.
#[derive(Default)]
pub struct Initiator {
    pub to_target: VecDeque<(Phase, u8)>,
    pub from_target: Vec<(Phase, Vec<u8>)>,
    pub mode: (u8, u8, u8),
    pub delays: Option<BusDelays>,
    pub released: bool,
    /// The DATA OUT receive that ends with byte `n` of all DATA OUT bytes
    /// (counted from 0) reports a parity error after filling its buffer.
    pub data_out_parity_error_at: Option<usize>,
    data_out_count: usize,
    /// As `data_out_parity_error_at`, for the COMMAND bytes.
    pub command_parity_error_at: Option<usize>,
    command_count: usize,
    parity_error_at: usize,
}

impl Initiator {
    /// Queues `bytes` for the target in `phase`.
    pub fn send(mut self, phase: Phase, bytes: &[u8]) -> Self {
        self.to_target.extend(bytes.iter().map(|&b| (phase, b)));
        self
    }

    /// Queues a command; a leading MESSAGE OUT IDENTIFY makes the
    /// selection a SCSI-2 one (ATN asserted).
    pub fn command(self, cdb: &[u8]) -> Self {
        self.send(Phase::Command, cdb)
    }

    /// Queues DATA OUT bytes.
    pub fn data(self, bytes: &[u8]) -> Self {
        self.send(Phase::DataOut, bytes)
    }

    /// Everything the target sent in `phase`, one entry per transfer.
    pub fn sent(&self, phase: Phase) -> Vec<Vec<u8>> {
        self.from_target
            .iter()
            .filter(|(p, _)| *p == phase)
            .map(|(_, d)| d.clone())
            .collect()
    }

    /// All DATA IN bytes, concatenated.
    pub fn data_in(&self) -> Vec<u8> {
        self.sent(Phase::DataIn).concat()
    }

    /// The status bytes sent.
    pub fn status(&self) -> Vec<u8> {
        self.sent(Phase::Status).concat()
    }
}

impl TargetPhy for Initiator {
    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<(), BusError> {
        let mut parity = None;
        for (i, b) in buf.iter_mut().enumerate() {
            match self.to_target.pop_front() {
                Some((p, v)) if p == phase => *b = v,
                Some((p, _)) => panic!("target asked for {phase:?}, initiator has {p:?}"),
                None => return Err(BusError::Timeout),
            }
            let (bad, count) = match phase {
                Phase::DataOut => (self.data_out_parity_error_at, &mut self.data_out_count),
                Phase::Command => (self.command_parity_error_at, &mut self.command_count),
                _ => continue,
            };
            if bad == Some(*count) {
                parity = Some(i);
            }
            *count += 1;
        }
        if let Some(i) = parity {
            self.parity_error_at = i;
            Err(BusError::Parity)
        } else {
            Ok(())
        }
    }

    fn parity_error_at(&self) -> usize {
        self.parity_error_at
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

/// Runs one selection of `target` by initiator 7, with ATN when the
/// script starts with MESSAGE OUT, and returns the initiator.
pub fn select<L: LogicalUnit>(target: &mut Target<L>, ini: Initiator) -> Initiator {
    select_from(target, 7, ini)
}

/// As [`select`], from initiator `id`.
pub fn select_from<L: LogicalUnit>(
    target: &mut Target<L>,
    id: u8,
    mut ini: Initiator,
) -> Initiator {
    let atn = ini.atn();
    let sel = Selection {
        target: target.id(),
        initiator: Some(id),
        atn,
    };
    let _ = embassy_futures::block_on(target.run(&mut ini, sel));
    assert!(ini.released, "target must go bus free");
    ini
}

/// A MODE SENSE(6) or (10) CDB with allocation length 255 or 4095.
pub fn mode_sense_cdb(ten: bool, dbd: bool, pc: u8, page: u8) -> Vec<u8> {
    let b1 = if dbd { 0x08 } else { 0 };
    let b2 = pc << 6 | page;
    if ten {
        vec![0x5A, b1, b2, 0, 0, 0, 0, 0x0F, 0xFF, 0]
    } else {
        vec![0x1A, b1, b2, 0, 255, 0]
    }
}

/// The pages of a MODE SENSE response, each including its 2-byte header.
/// Panics unless the header's mode data length matches the bytes received
/// and the pages after the block descriptors fill the rest exactly, each
/// `page[1] + 2` bytes long (TGT-171).
pub fn mode_pages(ten: bool, data: &[u8]) -> Vec<Vec<u8>> {
    let (header, total, bd) = if ten {
        (
            8,
            usize::from(u16::from_be_bytes([data[0], data[1]])) + 2,
            usize::from(u16::from_be_bytes([data[6], data[7]])),
        )
    } else {
        (4, usize::from(data[0]) + 1, usize::from(data[3]))
    };
    assert_eq!(total, data.len(), "mode data length vs bytes sent");
    let mut pages = Vec::new();
    let mut i = header + bd;
    while i < data.len() {
        assert!(i + 2 <= data.len(), "page header cut off at byte {i}");
        let end = i + 2 + usize::from(data[i + 1]);
        assert!(
            end <= data.len(),
            "page {:02X}h declares {} bytes, {} follow",
            data[i] & 0x3F,
            data[i + 1],
            data.len() - i - 2
        );
        pages.push(data[i..end].to_vec());
        i = end;
    }
    pages
}

/// Runs MODE SENSE(6) and (10), with and without DBD, for every page
/// control and every page code, on a fresh initiator from `host` each.
/// Every response that ends GOOD must frame its pages exactly
/// ([`mode_pages`]); a single page is answered with that page alone, and
/// each page of an all-pages (3Fh) response equals the page requested on
/// its own. Returns the number of pages checked.
pub fn check_mode_page_lengths<L: LogicalUnit>(
    target: &mut Target<L>,
    host: impl Fn() -> Initiator,
) -> usize {
    let mut checked = 0;
    for ten in [false, true] {
        for dbd in [false, true] {
            for pc in 0..4 {
                let mut single = std::collections::BTreeMap::new();
                for page in 0..0x3F {
                    let ini = select(target, host().command(&mode_sense_cdb(ten, dbd, pc, page)));
                    if ini.status() != [0x00] {
                        continue;
                    }
                    let pages = mode_pages(ten, &ini.data_in());
                    assert_eq!(pages.len(), 1, "page {page:02X}h pc {pc} ten {ten}");
                    assert_eq!(pages[0][0] & 0x3F, page);
                    single.insert(page, pages.into_iter().next().unwrap());
                    checked += 1;
                }
                let ini = select(target, host().command(&mode_sense_cdb(ten, dbd, pc, 0x3F)));
                // Saved values without saved pages fail for every page
                // (TGT-135).
                if pc == 3 && ini.status() != [0x00] && single.is_empty() {
                    continue;
                }
                assert_eq!(ini.status(), [0x00], "page 3Fh pc {pc} ten {ten}");
                for p in mode_pages(ten, &ini.data_in()) {
                    let code = p[0] & 0x3F;
                    assert_eq!(single.get(&code), Some(&p), "page {code:02X}h in 3Fh");
                    checked += 1;
                }
            }
        }
    }
    checked
}

/// Sends the current values of `page` from MODE SENSE back with MODE
/// SELECT of the same size, PF set and the mode data length zeroed
/// (SCSI-2 8.3.3), and returns the MODE SELECT status with the sense key
/// and ASC of a failure.
pub fn mode_round_trip<L: LogicalUnit>(
    target: &mut Target<L>,
    host: impl Fn() -> Initiator,
    ten: bool,
    dbd: bool,
    page: u8,
) -> (u8, u8, u8) {
    let ini = select(target, host().command(&mode_sense_cdb(ten, dbd, 0, page)));
    assert_eq!(ini.status(), [0x00], "MODE SENSE page {page:02X}h");
    let mut list = ini.data_in();
    let len = list.len();
    let cdb = if ten {
        list[0..2].fill(0);
        let l = (len as u16).to_be_bytes();
        vec![0x55, 0x10, 0, 0, 0, 0, 0, l[0], l[1], 0]
    } else {
        list[0] = 0;
        vec![0x15, 0x10, 0, 0, len as u8, 0]
    };
    let ini = select(target, host().command(&cdb).data(&list));
    let status = ini.status()[0];
    if status == 0x00 {
        return (status, 0, 0);
    }
    let ini = select(target, host().command(&[0x03, 0, 0, 0, 18, 0]));
    let s = ini.data_in();
    (status, s[2] & 0x0F, s[12])
}
