//! A simulated card behind [`SdBus`] for the host tests: it answers with
//! real frames and CRCs and keeps its sectors in memory.

extern crate std;

use std::vec::Vec;

use crate::card::{BusError, SdBus};
use crate::cmd::{Resp, frame};
use crate::crc::crc7;

pub struct SimCard {
    pub sectors: Vec<[u8; 512]>,
    pub high_capacity: bool,
    pub supports_high_speed: bool,
    /// ACMD41 answers busy this many times.
    pub busy_polls: u32,
    /// CMD8 goes unanswered in this many rounds.
    pub cmd8_silent: u32,
    /// CMD55 answers with another command's index this many times.
    pub cmd55_wrong_index: u32,
    pub log: Vec<(u8, u32)>,
    /// Waits: the number of commands before each and its milliseconds.
    pub delays: Vec<(usize, u32)>,
    /// Answers that failed their checks, with their command index.
    pub wrong: Vec<(u8, [u8; 6])>,
    pub clock: u32,
    pub high_speed: bool,
    pub wide: bool,
    pub selected: bool,
    pub ready: bool,
    app: bool,
    /// Corrupt the CRC of the next data block read.
    pub corrupt_next_block: bool,
    /// The next written data fails with this error and leaves the card
    /// out of its write.
    pub fail_next_write: Option<BusError>,
    /// The write after a failed one fails with this error too.
    pub fail_write_after: Option<BusError>,
    /// The card is programming (state prg) for this many status answers
    /// after a failed write.
    pub prg_after_fail: u32,
    prg_polls: u32,
    /// CMD12 after a CMD18 that read the last sector reports OUT_OF_RANGE,
    /// as a card that read on past its end does (PLT-060a).
    pub stop_past_end: bool,
    /// Every CMD12 reports OUT_OF_RANGE.
    pub stop_out_of_range: bool,
    end_reached: bool,
    /// The sector the open multi-block write goes on at.
    writing: Option<usize>,
}

const RCA: u32 = 0x1234;

impl SimCard {
    pub fn new(sectors: usize, high_capacity: bool) -> SimCard {
        SimCard {
            sectors: (0..sectors).map(|i| [i as u8; 512]).collect(),
            high_capacity,
            supports_high_speed: true,
            busy_polls: 3,
            cmd8_silent: 0,
            cmd55_wrong_index: 0,
            log: Vec::new(),
            delays: Vec::new(),
            wrong: Vec::new(),
            clock: 0,
            high_speed: false,
            wide: false,
            selected: false,
            ready: false,
            app: false,
            corrupt_next_block: false,
            fail_next_write: None,
            fail_write_after: None,
            prg_after_fail: 0,
            prg_polls: 0,
            stop_past_end: false,
            stop_out_of_range: false,
            end_reached: false,
            writing: None,
        }
    }

    fn status(&self) -> u32 {
        let state = if self.prg_polls > 0 {
            7
        } else if self.selected {
            4
        } else {
            3
        };
        (state << 9) | (1 << 8) | if self.app { 1 << 5 } else { 0 }
    }

    fn r48(index: u8, field: u32, crc: bool) -> [u8; 17] {
        let mut f = frame(index, field);
        f[0] &= 0x3F;
        f[5] = if crc { (crc7(&f[..5]) << 1) | 1 } else { 0xFF };
        if !crc {
            f[0] = 0x3F;
        }
        let mut out = [0u8; 17];
        out[..6].copy_from_slice(&f);
        out
    }

    fn r136(reg: [u8; 15]) -> [u8; 17] {
        let mut out = [0u8; 17];
        out[0] = 0x3F;
        out[1..16].copy_from_slice(&reg);
        out[16] = (crc7(&reg) << 1) | 1;
        out
    }

    fn cid() -> [u8; 15] {
        [
            0x03, b'S', b'D', b'S', b'I', b'M', b'0', b'1', 0x10, 0, 0, 0, 7, 0x01, 0x7A,
        ]
    }

    fn csd(&self) -> [u8; 15] {
        let mut csd = [0u8; 15];
        if self.high_capacity {
            // C_SIZE in bits 69..48: sectors / 1024 - 1.
            let c = (self.sectors.len() / 1024).max(1) as u32 - 1;
            csd[0] = 0x40;
            csd[7] = (c >> 16) as u8 & 0x3F;
            csd[8] = (c >> 8) as u8;
            csd[9] = c as u8;
        } else {
            // READ_BL_LEN 9, C_SIZE_MULT 0: (C_SIZE + 1) * 4 sectors.
            let c = (self.sectors.len() / 4) as u32 - 1;
            csd[5] = 0x09;
            csd[6] = (c >> 10) as u8 & 3;
            csd[7] = (c >> 2) as u8;
            csd[8] = (c << 6) as u8;
        }
        csd
    }

    /// The response to a command, `None` when it goes unanswered.
    fn respond(&mut self, frame: &[u8; 6]) -> Option<[u8; 17]> {
        assert_eq!(crc7(&frame[..5]), frame[5] >> 1, "command CRC");
        let index = frame[0] & 0x3F;
        let arg = u32::from_be_bytes([frame[1], frame[2], frame[3], frame[4]]);
        self.log.push((index, arg));
        assert!(
            self.writing.is_none() || index == 12,
            "CMD{index} during an open write"
        );
        if index == 12 {
            self.writing = None;
        }
        let app = core::mem::take(&mut self.app);
        Some(match (app, index) {
            (_, 0) => {
                self.ready = false;
                self.selected = false;
                return None;
            }
            (_, 8) => {
                if self.cmd8_silent > 0 {
                    self.cmd8_silent -= 1;
                    return None;
                }
                Self::r48(8, arg & 0xFFF, true)
            }
            (_, 55) => {
                if self.cmd55_wrong_index > 0 {
                    self.cmd55_wrong_index -= 1;
                    return Some(Self::r48(56, self.status(), true));
                }
                self.app = true;
                Self::r48(55, self.status() | 1 << 5, true)
            }
            (true, 41) => {
                let ready = self.busy_polls == 0;
                self.busy_polls = self.busy_polls.saturating_sub(1);
                self.ready = ready;
                let ccs = if self.high_capacity { 1 << 30 } else { 0 };
                Self::r48(
                    0x3F,
                    0x00FF_8000 | ccs | if ready { 1 << 31 } else { 0 },
                    false,
                )
            }
            (_, 2) => Self::r136(Self::cid()),
            (_, 3) => Self::r48(3, RCA << 16 | 0x0500, true),
            (_, 9) => {
                assert_eq!(arg, RCA << 16);
                Self::r136(self.csd())
            }
            (_, 7) => {
                self.selected = arg == RCA << 16;
                Self::r48(7, self.status(), true)
            }
            (true, 23) => Self::r48(23, self.status(), true),
            (true, 6) => {
                assert_eq!(arg, 2);
                self.wide = true;
                Self::r48(6, self.status(), true)
            }
            (_, 6)
            | (true, 13)
            | (_, 16)
            | (_, 12)
            | (_, 13)
            | (_, 17)
            | (_, 18)
            | (_, 24)
            | (_, 25) => {
                if index == 6 && arg >> 31 == 1 && self.supports_high_speed {
                    self.high_speed = true;
                }
                let mut st = self.status();
                if index == 13 {
                    self.prg_polls = self.prg_polls.saturating_sub(1);
                }
                if index == 12
                    && (self.stop_out_of_range
                        || (self.stop_past_end && core::mem::take(&mut self.end_reached)))
                {
                    st |= 1 << 31;
                }
                if matches!(index, 17 | 18 | 24 | 25) {
                    let lba = if self.high_capacity { arg } else { arg / 512 };
                    if lba as usize >= self.sectors.len() {
                        st |= 1 << 31;
                    }
                }
                Self::r48(index, st, true)
            }
            _ => Self::r48(index, self.status() | 1 << 22, true),
        })
    }

    fn data(&self, index: u8, arg: u32, n: usize) -> Vec<u8> {
        match index {
            13 => {
                let mut ssr = std::vec![0u8; 64];
                ssr[8] = 4;
                ssr[14] = 0x10;
                ssr
            }
            6 => {
                let mut sw = std::vec![0u8; 64];
                // Group 1 support bits 415..400; function 1 is bit 401.
                if self.supports_high_speed {
                    sw[13] = 0x02 | 0x01;
                } else {
                    sw[13] = 0x01;
                }
                // Bits 379..376: byte 16, low nibble.
                let f = if arg >> 31 == 1 {
                    u8::from(self.supports_high_speed)
                } else {
                    0
                };
                sw[16] = f;
                sw
            }
            _ => {
                let lba = if self.high_capacity {
                    arg as usize
                } else {
                    arg as usize / 512
                };
                (0..n / 512).flat_map(|i| self.sectors[lba + i]).collect()
            }
        }
    }
}

impl SdBus for &mut SimCard {
    fn set_clock(&mut self, hz: u32, high_speed: bool) -> u32 {
        assert!(
            !high_speed || self.high_speed,
            "high-speed timing before the switch"
        );
        let limit = if self.high_speed {
            50_000_000
        } else {
            25_000_000
        };
        assert!(
            hz <= limit || hz <= 400_000,
            "clock {hz} above the card's limit"
        );
        self.clock = hz;
        hz
    }

    async fn delay_ms(&mut self, ms: u32) {
        self.delays.push((self.log.len(), ms));
    }

    fn wrong_answer(&mut self, index: u8, resp: &[u8; 6]) {
        self.wrong.push((index, *resp));
    }

    async fn command(
        &mut self,
        frame: &[u8; 6],
        resp: Resp,
        out: &mut [u8; 17],
    ) -> Result<(), BusError> {
        match self.respond(frame) {
            Some(r) if resp != Resp::None => {
                *out = r;
                Ok(())
            }
            Some(_) | None if resp == Resp::None => Ok(()),
            _ => Err(BusError::Timeout),
        }
    }

    async fn read(
        &mut self,
        frame: &[u8; 6],
        out: &mut [u8; 17],
        buf: &mut [u8],
        _block: usize,
        stop: Option<(&[u8; 6], &mut [u8; 17])>,
    ) -> Result<(), BusError> {
        assert!(self.wide, "data phase on the 1-bit bus");
        *out = self.respond(frame).ok_or(BusError::Timeout)?;
        let st = u32::from_be_bytes([out[1], out[2], out[3], out[4]]);
        if st & 0xFDF9_8008 != 0 {
            return Err(BusError::Timeout);
        }
        let index = frame[0] & 0x3F;
        let arg = u32::from_be_bytes([frame[1], frame[2], frame[3], frame[4]]);
        buf.copy_from_slice(&self.data(index, arg, buf.len()));
        let lba = if self.high_capacity {
            arg as usize
        } else {
            arg as usize / 512
        };
        self.end_reached = index == 18 && lba + buf.len() / 512 == self.sectors.len();
        if let Some((f, o)) = stop {
            *o = self.respond(f).ok_or(BusError::Timeout)?;
        }
        if core::mem::take(&mut self.corrupt_next_block) {
            return Err(BusError::DataCrc);
        }
        Ok(())
    }

    async fn write(
        &mut self,
        start: Option<(&[u8; 6], &mut [u8; 17])>,
        buf: &[u8],
        _block: usize,
        stop: Option<(&[u8; 6], &mut [u8; 17])>,
    ) -> Result<(), BusError> {
        assert!(self.wide, "data phase on the 1-bit bus");
        if let Some((frame, out)) = start {
            *out = self.respond(frame).ok_or(BusError::Timeout)?;
            let arg = u32::from_be_bytes([frame[1], frame[2], frame[3], frame[4]]);
            self.writing = Some(if self.high_capacity {
                arg as usize
            } else {
                arg as usize / 512
            });
        }
        if !buf.is_empty() {
            if let Some(e) = self.fail_next_write.take() {
                self.fail_next_write = self.fail_write_after.take();
                self.writing = None;
                self.prg_polls = self.prg_after_fail;
                return Err(e);
            }
            let lba = self.writing.expect("a write is open");
            for (i, b) in buf.chunks(512).enumerate() {
                self.sectors[lba + i].copy_from_slice(b);
            }
            self.writing = Some(lba + buf.len() / 512);
        }
        if let Some((f, o)) = stop {
            *o = self.respond(f).ok_or(BusError::Timeout)?;
        }
        Ok(())
    }
}
