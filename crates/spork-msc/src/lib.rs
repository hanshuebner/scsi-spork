//! USB mass storage, bulk-only transport (PLT-103 to PLT-106, USB-2,
//! USB-3): the command block wrapper (CBW), the command status wrapper
//! (CSW) and the SCSI commands a card reader answers.
//!
//! [`Msc::command`] decides what a command does and fills the reply of a
//! command that returns data; the caller moves the data over USB and
//! reads or writes the blocks of [`Plan::Read`] and [`Plan::Write`],
//! then asks [`Msc::finish`] for the status. Nothing here does I/O, so
//! the firmware's USB class and the host tests share it.

#![no_std]

/// Most LUNs a device presents.
pub const MAX_LUNS: usize = 8;
/// Bytes of a command block wrapper.
pub const CBW_LEN: usize = 31;
/// Bytes of a command status wrapper.
pub const CSW_LEN: usize = 13;
/// Bytes [`Msc::command`] may write into the reply buffer.
pub const REPLY_MAX: usize = 36;

const CBW_SIGNATURE: u32 = 0x4342_5355;
const CSW_SIGNATURE: u32 = 0x5342_5355;

/// A command block wrapper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Cbw {
    pub tag: u32,
    /// Bytes the host expects to move (dCBWDataTransferLength).
    pub length: u32,
    /// The data moves to the host.
    pub to_host: bool,
    pub lun: u8,
    pub cb: [u8; 16],
}

impl Cbw {
    /// The wrapper in `b`; `None` when it is not a valid one (wrong
    /// length or signature, a command block length of 0 or over 16).
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() != CBW_LEN || u32::from_le_bytes(b[0..4].try_into().ok()?) != CBW_SIGNATURE {
            return None;
        }
        let cb_len = usize::from(b[14] & 0x1F);
        if cb_len == 0 || cb_len > 16 {
            return None;
        }
        let mut cb = [0u8; 16];
        cb[..cb_len].copy_from_slice(&b[15..15 + cb_len]);
        Some(Cbw {
            tag: u32::from_le_bytes(b[4..8].try_into().ok()?),
            length: u32::from_le_bytes(b[8..12].try_into().ok()?),
            to_host: b[12] & 0x80 != 0,
            lun: b[13] & 0x0F,
            cb,
        })
    }
}

/// The status of a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Status {
    Passed = 0,
    Failed = 1,
    PhaseError = 2,
}

/// The command status wrapper for `tag`.
pub fn csw(tag: u32, residue: u32, status: Status) -> [u8; CSW_LEN] {
    let mut c = [0u8; CSW_LEN];
    c[0..4].copy_from_slice(&CSW_SIGNATURE.to_le_bytes());
    c[4..8].copy_from_slice(&tag.to_le_bytes());
    c[8..12].copy_from_slice(&residue.to_le_bytes());
    c[12] = status as u8;
    c
}

/// A LUN as the device presents it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Lun {
    pub block_size: u32,
    pub blocks: u64,
    pub read_only: bool,
}

/// Blocks to move for a READ or WRITE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Blocks {
    pub lun: u8,
    pub lba: u64,
    pub count: u32,
    pub block_size: u32,
}

impl Blocks {
    pub fn bytes(&self) -> u64 {
        u64::from(self.count) * u64::from(self.block_size)
    }
}

/// What a command does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Plan {
    /// No data; the status follows.
    NoData,
    /// The first bytes of the reply buffer go to the host.
    DataIn(usize),
    /// The blocks are read and sent to the host.
    Read(Blocks),
    /// The blocks come from the host and are written.
    Write(Blocks),
    /// The command fails without data; the sense is set.
    Fail,
}

impl Plan {
    /// Bytes the device moves and whether they go to the host.
    pub fn data(&self) -> (u64, bool) {
        match self {
            Plan::NoData | Plan::Fail => (0, false),
            Plan::DataIn(n) => (*n as u64, true),
            Plan::Read(b) => (b.bytes(), true),
            Plan::Write(b) => (b.bytes(), false),
        }
    }
}

/// Sense key, additional sense code and qualifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Sense {
    pub key: u8,
    pub asc: u8,
    pub ascq: u8,
}

impl Sense {
    pub const NONE: Sense = Sense {
        key: 0,
        asc: 0,
        ascq: 0,
    };
    pub const NOT_PRESENT: Sense = Sense {
        key: 0x02,
        asc: 0x3A,
        ascq: 0x00,
    };
    pub const READ_ERROR: Sense = Sense {
        key: 0x03,
        asc: 0x11,
        ascq: 0x00,
    };
    pub const WRITE_ERROR: Sense = Sense {
        key: 0x03,
        asc: 0x0C,
        ascq: 0x00,
    };
    pub const BAD_OPCODE: Sense = Sense {
        key: 0x05,
        asc: 0x20,
        ascq: 0x00,
    };
    pub const BAD_LBA: Sense = Sense {
        key: 0x05,
        asc: 0x21,
        ascq: 0x00,
    };
    pub const BAD_FIELD: Sense = Sense {
        key: 0x05,
        asc: 0x24,
        ascq: 0x00,
    };
    pub const BAD_LUN: Sense = Sense {
        key: 0x05,
        asc: 0x25,
        ascq: 0x00,
    };
    pub const PROTECTED: Sense = Sense {
        key: 0x07,
        asc: 0x27,
        ascq: 0x00,
    };
}

/// The identity INQUIRY returns (PLT-106, USB-2).
#[derive(Clone, Copy, Debug)]
pub struct Identity {
    /// 8 bytes, padded with spaces.
    pub vendor: &'static [u8],
    /// 16 bytes, padded with spaces.
    pub product: &'static [u8],
    /// 4 bytes, padded with spaces.
    pub revision: &'static [u8],
    /// The medium is removable (RMB).
    pub removable: bool,
}

/// The LUNs of a device and their state.
/// `N`: the most LUNs, [`MAX_LUNS`] for a card reader, 1 for the launch
/// drive (USB-51).
pub struct Msc<const N: usize = MAX_LUNS> {
    luns: [Lun; N],
    count: u8,
    ejected: u8,
    sense: [Sense; N],
    identity: Identity,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn padded(out: &mut [u8], text: &[u8]) {
    out.fill(b' ');
    let n = text.len().min(out.len());
    out[..n].copy_from_slice(&text[..n]);
}

impl<const N: usize> Msc<N> {
    /// A device with `luns` (at most `N`).
    pub fn new(luns: &[Lun], identity: Identity) -> Self {
        let none = Lun {
            block_size: 512,
            blocks: 0,
            read_only: true,
        };
        let mut l = [none; N];
        let count = luns.len().min(N);
        l[..count].copy_from_slice(&luns[..count]);
        Msc {
            luns: l,
            count: count as u8,
            ejected: 0,
            sense: [Sense::NONE; N],
            identity,
        }
    }

    /// The answer to GET MAX LUN: the highest LUN number.
    pub fn max_lun(&self) -> u8 {
        self.count.saturating_sub(1)
    }

    /// The host ejected every LUN (PLT-106: the mode ends).
    pub fn all_ejected(&self) -> bool {
        self.count > 0 && self.ejected.count_ones() == u32::from(self.count)
    }

    /// The pending sense of `lun`.
    pub fn sense(&self, lun: u8) -> Sense {
        self.sense
            .get(usize::from(lun))
            .copied()
            .unwrap_or(Sense::NONE)
    }

    /// Fails the command at `lun` with `s`, which REQUEST SENSE then
    /// reports: the launch drive's change cycle (USB-32) and sectors that
    /// did not arrive in time (USB-50).
    pub fn reject(&mut self, lun: u8, s: Sense) -> Plan {
        self.fail(lun, s)
    }

    fn fail(&mut self, lun: u8, s: Sense) -> Plan {
        if let Some(x) = self.sense.get_mut(usize::from(lun)) {
            *x = s;
        }
        Plan::Fail
    }

    /// What the command of `cbw` does; a reply goes into `reply` (at
    /// least [`REPLY_MAX`] bytes).
    pub fn command(&mut self, cbw: &Cbw, reply: &mut [u8]) -> Plan {
        let cb = &cbw.cb;
        let n = cbw.lun;
        let op = cb[0];
        // INQUIRY and REQUEST SENSE answer at any LUN.
        if op == 0x12 {
            return self.inquiry(n, cb, reply);
        }
        if op == 0x03 {
            let s = self.sense(n);
            if let Some(x) = self.sense.get_mut(usize::from(n)) {
                *x = Sense::NONE;
            }
            let s = if usize::from(n) >= usize::from(self.count) {
                Sense::BAD_LUN
            } else {
                s
            };
            reply[..18].fill(0);
            reply[0] = 0x70;
            reply[2] = s.key;
            reply[7] = 10;
            reply[12] = s.asc;
            reply[13] = s.ascq;
            return Plan::DataIn(18.min(usize::from(cb[4])));
        }
        if n >= self.count {
            return self.fail(n, Sense::BAD_LUN);
        }
        let lun = self.luns[usize::from(n)];
        let ready = self.ejected & (1 << n) == 0;
        let need_ready =
            |s: &mut Self| -> Option<Plan> { (!ready).then(|| s.fail(n, Sense::NOT_PRESENT)) };
        match op {
            // TEST UNIT READY, SYNCHRONIZE CACHE(10), VERIFY(10).
            0x00 | 0x35 | 0x2F => need_ready(self).unwrap_or(Plan::NoData),
            // PREVENT ALLOW MEDIUM REMOVAL.
            0x1E => Plan::NoData,
            // START STOP UNIT: LoEj with Start clear ejects (PLT-106).
            0x1B => {
                let (loej, start) = (cb[4] & 0x02 != 0, cb[4] & 0x01 != 0);
                if loej {
                    if start {
                        self.ejected &= !(1 << n);
                    } else {
                        self.ejected |= 1 << n;
                    }
                }
                Plan::NoData
            }
            // READ CAPACITY(10).
            0x25 => {
                if let Some(p) = need_ready(self) {
                    return p;
                }
                let last = lun.blocks.saturating_sub(1).min(0xFFFF_FFFF) as u32;
                reply[0..4].copy_from_slice(&last.to_be_bytes());
                reply[4..8].copy_from_slice(&lun.block_size.to_be_bytes());
                Plan::DataIn(8)
            }
            // READ FORMAT CAPACITIES.
            0x23 => {
                reply[..12].fill(0);
                reply[3] = 8;
                let blocks = lun.blocks.min(0xFFFF_FFFF) as u32;
                reply[4..8].copy_from_slice(&blocks.to_be_bytes());
                // 2: formatted media; 3: no media present.
                reply[8] = if ready { 2 } else { 3 };
                reply[9..12].copy_from_slice(&lun.block_size.to_be_bytes()[1..]);
                let alloc = usize::from(u16::from_be_bytes([cb[7], cb[8]]));
                Plan::DataIn(12.min(alloc))
            }
            // MODE SENSE(6) and (10): the header alone, with the
            // write-protect bit (USB-3).
            0x1A => {
                reply[..4].fill(0);
                reply[0] = 3;
                reply[2] = if lun.read_only { 0x80 } else { 0 };
                Plan::DataIn(4.min(usize::from(cb[4])))
            }
            0x5A => {
                reply[..8].fill(0);
                reply[1] = 6;
                reply[3] = if lun.read_only { 0x80 } else { 0 };
                Plan::DataIn(8.min(usize::from(u16::from_be_bytes([cb[7], cb[8]]))))
            }
            // READ(10), WRITE(10), READ(12), WRITE(12).
            0x28 | 0x2A | 0xA8 | 0xAA => {
                if let Some(p) = need_ready(self) {
                    return p;
                }
                let lba = u64::from(be32(&cb[2..6]));
                let count = if op & 0x80 != 0 {
                    be32(&cb[6..10])
                } else {
                    u32::from(u16::from_be_bytes([cb[7], cb[8]]))
                };
                if lba + u64::from(count) > lun.blocks {
                    return self.fail(n, Sense::BAD_LBA);
                }
                let b = Blocks {
                    lun: n,
                    lba,
                    count,
                    block_size: lun.block_size,
                };
                if op & 0x0F == 0x08 {
                    Plan::Read(b)
                } else if lun.read_only {
                    self.fail(n, Sense::PROTECTED)
                } else {
                    Plan::Write(b)
                }
            }
            // WRITE AND VERIFY(10), FORMAT UNIT: never on a read-only LUN.
            0x2E | 0x04 if lun.read_only => self.fail(n, Sense::PROTECTED),
            _ => self.fail(n, Sense::BAD_OPCODE),
        }
    }

    fn inquiry(&mut self, n: u8, cb: &[u8; 16], reply: &mut [u8]) -> Plan {
        if cb[1] & 0x01 != 0 {
            // No vital product data pages.
            return self.fail(n, Sense::BAD_FIELD);
        }
        reply[..36].fill(0);
        // Peripheral qualifier 3 for a LUN that is not there.
        reply[0] = if usize::from(n) < usize::from(self.count) {
            0x00
        } else {
            0x7F
        };
        reply[1] = if self.identity.removable { 0x80 } else { 0 };
        reply[2] = 0x04;
        reply[3] = 0x02;
        reply[4] = 31;
        padded(&mut reply[8..16], self.identity.vendor);
        padded(&mut reply[16..32], self.identity.product);
        padded(&mut reply[32..36], self.identity.revision);
        Plan::DataIn(36.min(usize::from(u16::from_be_bytes([cb[3], cb[4]]))))
    }

    /// The status after the data phase of `plan` (`ok`: the blocks were
    /// read or written), with the sense of a failed read or write set.
    pub fn finish(&mut self, lun: u8, plan: &Plan, ok: bool) -> Status {
        match (plan, ok) {
            (Plan::Fail, _) => Status::Failed,
            (Plan::Read(_), false) => {
                self.fail(lun, Sense::READ_ERROR);
                Status::Failed
            }
            (Plan::Write(_), false) => {
                self.fail(lun, Sense::WRITE_ERROR);
                Status::Failed
            }
            _ => Status::Passed,
        }
    }
}

/// How the transport moves the data of a command whose host expects
/// `host` bytes in direction `to_host` (the thirteen cases of the
/// bulk-only transport, reduced): the bytes the device moves, padding
/// to the host's length on a short reply, and the status override.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Transfer {
    /// Move `bytes`, then `pad` bytes of zeros (to the host) or discard
    /// `pad` bytes (from the host); the residue is `pad`.
    Move { bytes: u32, pad: u32 },
    /// The phases disagree: discard or send `host` bytes of padding and
    /// answer phase error.
    Phase { pad: u32 },
}

/// The transfer of `plan` for a command block wrapper.
pub fn transfer(cbw: &Cbw, plan: &Plan) -> Transfer {
    let (dev, dev_in) = plan.data();
    let host = cbw.length;
    if dev == 0 {
        return Transfer::Move {
            bytes: 0,
            pad: host,
        };
    }
    if host == 0 || dev_in != cbw.to_host || dev > u64::from(host) {
        return Transfer::Phase { pad: host };
    }
    let dev = dev as u32;
    Transfer::Move {
        bytes: dev,
        pad: host - dev,
    }
}
