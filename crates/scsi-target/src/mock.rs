//! A scripted initiator implementing [`TargetPhy`], for host tests of the
//! engine and of device personalities (feature `mock`).

use std::collections::VecDeque;
use std::vec::Vec;

use crate::{BusDelays, BusError, LogicalUnit, Phase, Selection, Target, TargetPhy};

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
        let mut parity = false;
        for b in buf.iter_mut() {
            match self.to_target.pop_front() {
                Some((p, v)) if p == phase => *b = v,
                Some((p, _)) => panic!("target asked for {phase:?}, initiator has {p:?}"),
                None => return Err(BusError::Timeout),
            }
            if phase == Phase::DataOut {
                parity |= self.data_out_parity_error_at == Some(self.data_out_count);
                self.data_out_count += 1;
            }
        }
        if parity {
            Err(BusError::Parity)
        } else {
            Ok(())
        }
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
