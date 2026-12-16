//! Random commands through the engine for host tests of device
//! personalities: a [`FuzzPhy`] that serves a CDB, messages and DATA OUT
//! bytes from queues and ends a phase it has no bytes for with a bus
//! timeout, a CDB and DATA OUT generator, and [`Session`], which runs
//! commands against one target and checks that each ends with a single
//! status byte and that a CHECK CONDITION leaves consistent sense data.

use std::collections::VecDeque;
use std::vec;
use std::vec::Vec;

use scsi_core::message;
use spork_fuzz::{Rng, mutate};

use crate::{BusDelays, BusError, LogicalUnit, Phase, Selection, Target, TargetPhy};

/// DATA IN bytes one connection accepts; a longer transfer ends with a
/// bus timeout.
pub const DATA_IN_MAX: usize = 4 << 20;
/// DATA IN bytes kept for checks and as DATA OUT of later commands.
pub const DATA_IN_KEPT: usize = 64 << 10;

/// Initiator side of one connection, fed from queues.
#[derive(Default, Debug)]
pub struct FuzzPhy {
    pub cdb: VecDeque<u8>,
    pub messages: VecDeque<u8>,
    pub data_out: VecDeque<u8>,
    /// The PHY call with this number (receive or send, from 0) fails with
    /// this error.
    pub fail_at: Option<(usize, BusError)>,
    calls: usize,
    /// A bus error was returned to the target.
    pub bus_error: bool,
    /// Phase and error of the injected failure.
    pub failed_in: Option<(Phase, BusError)>,
    pub status: Vec<u8>,
    pub messages_in: Vec<u8>,
    /// The first [`DATA_IN_KEPT`] bytes of DATA IN.
    pub data_in: Vec<u8>,
    /// All DATA IN bytes, up to [`DATA_IN_MAX`].
    pub data_in_len: usize,
    pub data_out_taken: usize,
    pub released: bool,
}

impl FuzzPhy {
    /// Counts a PHY call and fails it when it is the one of `fail_at`. A
    /// parity error only fails a receive: the target checks parity of the
    /// bytes the initiator sends.
    fn call(&mut self, phase: Phase, receive: bool) -> Result<(), BusError> {
        let n = self.calls;
        self.calls += 1;
        match self.fail_at {
            Some((at, e)) if at == n && (receive || e != BusError::Parity) => {
                self.bus_error = true;
                self.failed_in = Some((phase, e));
                Err(e)
            }
            _ => Ok(()),
        }
    }
}

impl TargetPhy for FuzzPhy {
    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<(), BusError> {
        self.call(phase, true)?;
        let queue = match phase {
            Phase::Command => &mut self.cdb,
            Phase::MessageOut => &mut self.messages,
            Phase::DataOut => &mut self.data_out,
            _ => panic!("target receives in {phase:?}"),
        };
        if queue.len() < buf.len() {
            queue.clear();
            self.bus_error = true;
            return Err(BusError::Timeout);
        }
        for b in buf.iter_mut() {
            *b = queue.pop_front().unwrap();
        }
        if phase == Phase::DataOut {
            self.data_out_taken += buf.len();
        }
        Ok(())
    }

    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<(), BusError> {
        self.call(phase, false)?;
        match phase {
            Phase::Status => self.status.extend_from_slice(data),
            Phase::MessageIn => self.messages_in.extend_from_slice(data),
            Phase::DataIn => {
                // The initiator gives up on a transfer beyond its buffer.
                if self.data_in_len + data.len() > DATA_IN_MAX {
                    self.bus_error = true;
                    return Err(BusError::Timeout);
                }
                self.data_in_len += data.len();
                let keep = DATA_IN_KEPT
                    .saturating_sub(self.data_in.len())
                    .min(data.len());
                self.data_in.extend_from_slice(&data[..keep]);
            }
            _ => panic!("target sends in {phase:?}"),
        }
        Ok(())
    }

    fn atn(&self) -> bool {
        !self.messages.is_empty()
    }

    fn set_transfer_mode(&mut self, _period: u8, _offset: u8, _width: u8) {}

    fn set_delays(&mut self, _delays: BusDelays) {}

    async fn release(&mut self) {
        self.released = true;
    }
}

/// Operation codes worth trying more often than the rest: the generic,
/// direct-access, sequential-access and CD-ROM commands and the vendor
/// range.
pub const OPCODES: &[u8] = &[
    0x00, 0x01, 0x03, 0x04, 0x05, 0x07, 0x08, 0x0A, 0x0B, 0x0F, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15,
    0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x23, 0x25, 0x28, 0x2A, 0x2B, 0x2C, 0x2E,
    0x2F, 0x34, 0x35, 0x36, 0x37, 0x39, 0x3A, 0x3B, 0x3C, 0x3E, 0x3F, 0x41, 0x42, 0x43, 0x44, 0x45,
    0x46, 0x47, 0x48, 0x49, 0x4A, 0x4B, 0x4C, 0x4D, 0x4E, 0x51, 0x52, 0x53, 0x55, 0x56, 0x57, 0x5A,
    0x5B, 0x5C, 0x83, 0x88, 0x8A, 0x8E, 0x8F, 0x9E, 0xA0, 0xA3, 0xA5, 0xA8, 0xAA, 0xAC, 0xAE, 0xAF,
    0xB8, 0xB9, 0xBA, 0xBB, 0xBD, 0xBE, 0xC0, 0xC1, 0xC2, 0xC3, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD0,
    0xD1, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE0, 0xE6, 0xEE, 0xF0, 0xFF,
];

/// CDB length of a group (SCSI-2 7.2); vendor groups get a random length.
fn group_len(rng: &mut Rng, op: u8) -> usize {
    match op >> 5 {
        0 => 6,
        1 | 2 => 10,
        4 => 16,
        5 => 12,
        _ => *rng.pick(&[6, 10, 12, 16]),
    }
}

/// A random CDB: an operation code from [`OPCODES`] or any byte, fields
/// biased toward edge values, with `hints` (capacity, block counts)
/// written as 1 to 4 byte big-endian numbers at random places.
pub fn cdb(rng: &mut Rng, hints: &[u64]) -> Vec<u8> {
    let op = if rng.one_in(5) {
        rng.u8()
    } else {
        *rng.pick(OPCODES)
    };
    let len = group_len(rng, op);
    let mut c = vec![0u8; len];
    c[0] = op;
    for b in &mut c[1..] {
        *b = match rng.below(10) {
            0..=4 => 0,
            5 => 0xFF,
            6 => rng.below(4) as u8,
            _ => rng.u8(),
        };
    }
    // LUN bits of byte 1 stay clear most of the time.
    if !rng.one_in(8) {
        c[1] &= 0x1F;
    }
    // The control byte: link and flag bits now and then.
    c[len - 1] = if rng.one_in(10) { rng.u8() } else { 0 };
    for _ in 0..rng.below(3) {
        let v = if !hints.is_empty() && rng.bool() {
            let h = *rng.pick(hints);
            match rng.below(4) {
                0 => h.wrapping_sub(1),
                1 => h.wrapping_add(1),
                2 => h.wrapping_sub(rng.below(16)),
                _ => h,
            }
        } else {
            rng.number()
        };
        let width = rng.range(1, 4) as usize;
        if len > width + 1 {
            let at = rng.range(1, (len - width - 1) as u64) as usize;
            c[at..at + width].copy_from_slice(&v.to_be_bytes()[8 - width..]);
        }
    }
    c
}

/// Results of one command.
#[derive(Debug)]
pub struct Outcome {
    pub cdb: Vec<u8>,
    pub phy: FuzzPhy,
    pub result: Result<(), BusError>,
    /// Only an IDENTIFY went out, no bus error was injected.
    pub clean: bool,
}

/// Commands against one target from random initiators, with checks.
pub struct Session {
    /// SCSI ID of the target.
    pub id: u8,
    /// Numbers for [`cdb`]: capacity, block size, lengths.
    pub hints: Vec<u64>,
    /// DATA IN of earlier commands, mutated into DATA OUT.
    corpus: Vec<Vec<u8>>,
    /// Commands run.
    pub commands: u64,
    /// The unit answers REQUEST SENSE in a quirk format (Xebec, OMTI:
    /// TGT-84, TGT-85), not in fixed format.
    pub quirk_sense: bool,
}

impl Session {
    pub fn new(id: u8, hints: Vec<u64>) -> Self {
        Session {
            id,
            hints,
            corpus: Vec::new(),
            commands: 0,
            quirk_sense: false,
        }
    }

    /// DATA OUT bytes for `cdb`: none, a random length, the parameter list
    /// or transfer length the CDB names, or a mutated DATA IN of an earlier
    /// command (MODE SENSE data for MODE SELECT).
    fn data_out(&mut self, rng: &mut Rng, cdb: &[u8]) -> Vec<u8> {
        let named = match cdb.len() {
            6 => usize::from(cdb[4]),
            10 => usize::from(u16::from_be_bytes([cdb[7], cdb[8]])),
            12 => u32::from_be_bytes([cdb[6], cdb[7], cdb[8], cdb[9]]) as usize,
            _ => u32::from_be_bytes([cdb[10], cdb[11], cdb[12], cdb[13]]) as usize,
        };
        match rng.below(6) {
            0 => Vec::new(),
            1 => {
                let n = rng.len(600);
                rng.bytes(n)
            }
            2 | 3 if !self.corpus.is_empty() => {
                let mut d = rng.pick(&self.corpus).clone();
                if !rng.one_in(3) {
                    mutate(rng, &mut d, &[&[0], &[0xFF], &[0x80]], 64 * 1024);
                }
                d
            }
            _ => {
                let unit = *rng.pick(&[1usize, 1, 512, 2048, 2352]);
                let n = named.saturating_mul(unit).min(256 * 1024);
                let mut d = vec![0u8; n];
                if rng.bool() {
                    for b in &mut d {
                        *b = rng.u8();
                    }
                }
                d
            }
        }
    }

    /// Runs one random command from a random initiator.
    pub fn random_command<L: LogicalUnit>(&mut self, t: &mut Target<L>, rng: &mut Rng) -> Outcome {
        let cdb = cdb(rng, &self.hints);
        let data = self.data_out(rng, &cdb);
        let initiator = loop {
            let i = rng.below(8) as u8;
            if i != self.id {
                break i;
            }
        };
        let mut phy = FuzzPhy::default();
        let atn = !rng.one_in(8);
        let mut clean = true;
        if atn {
            let lun = if rng.one_in(16) {
                rng.below(8) as u8
            } else {
                0
            };
            phy.messages.push_back(message::identify(lun, rng.bool()));
            if rng.one_in(10) {
                clean = false;
                let n = rng.len(8);
                phy.messages.extend(rng.bytes(n));
            }
        }
        if rng.one_in(30) {
            clean = false;
            let e = *rng.pick(&[BusError::Parity, BusError::Timeout, BusError::Reset]);
            phy.fail_at = Some((rng.below(6) as usize, e));
        }
        // Truncated CDBs now and then.
        let sent = if rng.one_in(40) {
            clean = false;
            rng.index(cdb.len())
        } else {
            cdb.len()
        };
        phy.cdb.extend(&cdb[..sent]);
        phy.data_out.extend(&data);
        let out = self.run(t, initiator, atn, cdb, phy, clean);
        if out.phy.data_in.len() > 4 && out.phy.data_in.len() <= 4096 && rng.one_in(2) {
            if self.corpus.len() >= 32 {
                let i = rng.index(32);
                self.corpus[i] = out.phy.data_in.clone();
            } else {
                self.corpus.push(out.phy.data_in.clone());
            }
        }
        out
    }

    /// Runs `cdb` with `phy` from `initiator` and checks the outcome.
    pub fn run<L: LogicalUnit>(
        &mut self,
        t: &mut Target<L>,
        initiator: u8,
        atn: bool,
        cdb: Vec<u8>,
        mut phy: FuzzPhy,
        clean: bool,
    ) -> Outcome {
        self.commands += 1;
        if std::env::var_os("SPORK_FUZZ_TRACE").is_some() {
            std::eprintln!(
                "fuzz: from {initiator} CDB {cdb:02X?}, {} bytes DATA OUT",
                phy.data_out.len()
            );
        }
        let sel = Selection {
            target: t.id(),
            initiator: Some(initiator),
            atn,
        };
        let result = embassy_futures::block_on(t.run(&mut phy, sel));
        let out = Outcome {
            cdb,
            phy,
            result,
            clean,
        };
        self.check(t, initiator, &out);
        out
    }

    fn check<L: LogicalUnit>(&mut self, t: &mut Target<L>, initiator: u8, out: &Outcome) {
        let p = &out.phy;
        let cdb = &out.cdb;
        if out.result != Err(BusError::Reset) {
            assert!(p.released, "CDB {cdb:02X?}: target must go bus free");
        }
        // Linked commands (TGT-63) end with INTERMEDIATE before the next;
        // the CDB length the engine takes for a vendor code may differ from
        // the generator's, so the rest of the bytes form the next command.
        if let Some((_, before)) = p.status.split_last() {
            assert!(
                before.iter().all(|&s| matches!(s, 0x10 | 0x14)),
                "CDB {cdb:02X?}: status bytes {:02X?}",
                p.status
            );
        }
        // TGT-66: so does a parity error in the CDB, which may be a linked
        // command's.
        if p.failed_in == Some((Phase::Command, BusError::Parity)) {
            assert_eq!(out.result, Ok(()), "CDB {cdb:02X?}: COMMAND parity error");
            let last = p.status.last().copied().unwrap_or(0);
            assert!(last & 0x02 != 0, "CDB {cdb:02X?}: COMMAND parity error");
            return;
        }
        // TGT-147: a DATA OUT parity error ends the command with CHECK
        // CONDITION, sense 4/47/00.
        if p.failed_in == Some((Phase::DataOut, BusError::Parity)) {
            assert_eq!(out.result, Ok(()), "CDB {cdb:02X?}: DATA OUT parity error");
            assert_eq!(p.status, [0x02], "CDB {cdb:02X?}: DATA OUT parity error");
            return;
        }
        assert_eq!(
            out.result.is_err(),
            p.bus_error,
            "CDB {cdb:02X?}: run result {:?} vs PHY errors: {p:02X?}",
            out.result
        );
        if !out.clean || p.bus_error {
            return;
        }
        let linked = cdb.last().is_some_and(|c| c & 1 != 0);
        if linked || p.status.len() > 1 {
            return;
        }
        assert_eq!(p.status.len(), 1, "CDB {cdb:02X?}: one status byte");
        let status = p.status[0];
        assert!(
            matches!(status, 0x00 | 0x02 | 0x08 | 0x18),
            "CDB {cdb:02X?}: status {status:02X}"
        );
        assert_eq!(
            p.messages_in.last(),
            Some(&0x00),
            "CDB {cdb:02X?}: COMMAND COMPLETE after status"
        );
        self.check_allocation(cdb, p.data_in_len);
        if status == 0x02 && !self.quirk_sense {
            self.check_sense(t, initiator, cdb);
        }
    }

    /// Commands with an allocation length send no more than it.
    fn check_allocation(&self, cdb: &[u8], len: usize) {
        let alloc = match cdb[0] {
            0x03 if self.quirk_sense => return,
            0x03 | 0x12 | 0x1A => usize::from(cdb[4]),
            0x1C => usize::from(u16::from_be_bytes([cdb[3], cdb[4]])),
            0x5A | 0x4D | 0x43 | 0x42 | 0x46 | 0x4A | 0x51 | 0x52 => {
                usize::from(u16::from_be_bytes([cdb[7], cdb[8]]))
            }
            0xA0 => u32::from_be_bytes([cdb[6], cdb[7], cdb[8], cdb[9]]) as usize,
            _ => return,
        };
        // A SCSI-1 host gets 4 bytes of sense and 256 bytes of INQUIRY
        // data for allocation length 0.
        let alloc = match (cdb[0], alloc) {
            (0x03, 0) => 4,
            (0x12, 0) => 256,
            _ => alloc,
        };
        assert!(
            len <= alloc,
            "CDB {cdb:02X?}: {len} bytes for allocation length {alloc}"
        );
    }

    /// After CHECK CONDITION, REQUEST SENSE from the same initiator
    /// returns fixed-format sense data that names a condition, and
    /// returns it once.
    fn check_sense<L: LogicalUnit>(&mut self, t: &mut Target<L>, initiator: u8, cdb: &[u8]) {
        let mut phy = FuzzPhy::default();
        phy.messages.push_back(message::identify(0, false));
        phy.cdb.extend([0x03, 0, 0, 0, 252, 0]);
        let sel = Selection {
            target: t.id(),
            initiator: Some(initiator),
            atn: true,
        };
        let r = embassy_futures::block_on(t.run(&mut phy, sel));
        assert_eq!(r, Ok(()), "CDB {cdb:02X?}: REQUEST SENSE");
        assert_eq!(phy.status, [0x00], "CDB {cdb:02X?}: REQUEST SENSE status");
        let s = &phy.data_in;
        assert!(s.len() >= 8, "CDB {cdb:02X?}: sense {s:02X?}");
        assert!(
            matches!(s[0] & 0x7F, 0x70 | 0x71),
            "CDB {cdb:02X?}: response code in sense {s:02X?}"
        );
        assert!(
            s.len() >= (8 + usize::from(s[7])).min(252),
            "CDB {cdb:02X?}: additional length beyond the data: {s:02X?}"
        );
        let key = s[2] & 0x0F;
        let flags = s[2] & 0xE0;
        let (asc, ascq) = if s.len() >= 14 {
            (s[12], s[13])
        } else {
            (0, 0)
        };
        assert!(
            key != 0 || flags != 0 || asc != 0 || ascq != 0,
            "CDB {cdb:02X?}: CHECK CONDITION with empty sense {s:02X?}"
        );
    }
}
