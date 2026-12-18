//! The Amiga network device (NET-40 to NET-44): the DaynaPORT's link and
//! WiFi vendor commands with its own READ, WRITE and batch transfers.

use scsi_core::Cdb;
use scsi_core::inquiry::{Capabilities, StandardInquiry};
use scsi_core::sense::{Sense, asc};
use scsi_target::{CommandError, CommandSet, Context, DataPhase, LogicalUnit};
use spork_disk::{Buffer, Delay};

use crate::dayna::{DaynaPort, Events, Link, SEND_MAX, check, ok_or_parity};

const READ: u8 = 0x08;
const WRITE: u8 = 0x0A;
const ADD_MULTICAST: u8 = 0x0D;
const ENABLE: u8 = 0x0E;
const MODE_SENSE: u8 = 0x1A;
const VENDOR: u8 = 0x1C;

const ALTERNATE_READ: u8 = 0x08;
const MAC_ADDRESS: u8 = 0x09;
const LIMITS: u8 = 0x0B;

/// A READ's allocation below this is refused (NET-41).
const READ_MIN: usize = 1520;
/// Shortest length a non-batch READ's header names (NET-41).
const LENGTH_MIN: usize = 64;
/// Pause between a non-batch READ's header and its packet (NET-41).
const HEADER_PAUSE_US: u32 = 80;
/// Packets per batch the device announces (NET-44).
const BATCH_PACKETS: u16 = 16;
/// The alternate read's padding: at least this many bytes, then steps
/// of [`PAD_STEP`] (NET-42).
const PAD_MIN: usize = 90;
const PAD_STEP: usize = 24;
/// The CRC each queued frame carries (NET-15), which batch transfers
/// leave out (NET-41).
const CRC: usize = 4;
/// Bytes of the firmware identification in INQUIRY bytes 36 to 55
/// (TGT-97).
const TAIL: usize = 20;

fn be16(b: &[u8]) -> usize {
    usize::from(u16::from_be_bytes([b[0], b[1]]))
}

/// The Amiga network device at one ID.
pub struct AmigaNet<L: Link, B: Buffer, T: Delay, E: Events> {
    net: DaynaPort<L, B, T, E>,
    /// The firmware identification of TGT-97, zero-padded.
    tail: [u8; TAIL],
}

impl<L: Link, B: Buffer, T: Delay, E: Events> AmigaNet<L, B, T, E> {
    /// `firmware_id`: the identification of TGT-97 (`spork <board>
    /// <yymmdd>`).
    pub fn new(id: u8, link: L, buf: B, delay: T, events: E, firmware_id: &[u8]) -> Self {
        let mut tail = [0u8; TAIL];
        let n = firmware_id.len().min(TAIL);
        tail[..n].copy_from_slice(&firmware_id[..n]);
        AmigaNet {
            net: DaynaPort::new(id, link, buf, delay, events),
            tail,
        }
    }

    pub fn link(&mut self) -> &mut L {
        self.net.link()
    }

    /// The data of a READ into the transfer buffer: its length, and for a
    /// non-batch READ the header's length (NET-41).
    fn read_data(&mut self, batch: bool, size: usize) -> (usize, usize) {
        let net = &mut self.net;
        let room = net.buf.bytes().len();
        if batch {
            if net.link.queued() == 0 {
                net.buf.bytes()[..4].fill(0);
                return (4, 4);
            }
            let (mut used, mut count) = (4usize, 0u16);
            while let Some(f) = net.link.front() {
                let len = f.len().saturating_sub(CRC);
                if size.saturating_sub(used) <= len + 2 || used + 2 + len > room {
                    break;
                }
                let out = net.buf.bytes();
                out[used..used + 2].copy_from_slice(&(len as u16).to_be_bytes());
                if let Some(f) = net.link.front() {
                    out[used + 2..used + 2 + len].copy_from_slice(&f[..len]);
                }
                net.link.pop();
                used += 2 + len;
                count += 1;
            }
            let more = u8::from(net.link.queued() > 0);
            let out = net.buf.bytes();
            out[..2].copy_from_slice(&count.to_be_bytes());
            out[2] = more;
            out[3] = 0;
            return (used, 4);
        }
        let Some(f) = net.link.front() else {
            net.buf.bytes()[..6].fill(0);
            return (6, 6);
        };
        let len = f.len().max(LENGTH_MIN).min(size - 6).min(room - 6);
        let more = net.link.queued() > 1;
        let out = net.buf.bytes();
        out[..6].copy_from_slice(&[0; 6]);
        out[..2].copy_from_slice(&(len as u16).to_be_bytes());
        out[5] = if more { 0x10 } else { 0 };
        out[6..6 + len].fill(0);
        if let Some(f) = net.link.front() {
            let n = f.len().min(len);
            out[6..6 + n].copy_from_slice(&f[..n]);
        }
        net.link.pop();
        (6 + len, 6)
    }

    /// READ(6) and the alternate read 1Ch/08h (NET-41, NET-42).
    async fn read<D: DataPhase>(
        &mut self,
        b: &[u8],
        alternate: bool,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let size = be16(&b[3..5]);
        if size < READ_MIN {
            return Err(check(asc::INVALID_FIELD_IN_CDB));
        }
        let batch = b[2] & 0x40 != 0;
        let (mut n, head) = self.read_data(batch, size);
        if alternate {
            if b[2] & 0xBF == 0xA8 {
                let padded = if n <= PAD_MIN {
                    PAD_MIN
                } else {
                    PAD_MIN + (n - PAD_MIN).div_ceil(PAD_STEP) * PAD_STEP
                };
                let padded = padded.min(size).min(self.net.buf.bytes().len());
                if padded > n {
                    self.net.buf.bytes()[n..padded].fill(0);
                    n = padded;
                }
            }
            data.data_in(&self.net.buf.bytes()[..n]).await?;
        } else if batch || n == head {
            data.data_in(&self.net.buf.bytes()[..n]).await?;
        } else {
            data.data_in(&self.net.buf.bytes()[..head]).await?;
            self.net.delay.delay_us(HEADER_PAUSE_US).await;
            data.data_in(&self.net.buf.bytes()[head..n]).await?;
        }
        Ok(())
    }

    /// Receives and drops `n` bytes.
    async fn drain<D: DataPhase>(
        &mut self,
        data: &mut D,
        mut n: usize,
        parity: &mut bool,
    ) -> Result<(), CommandError> {
        while n > 0 {
            let buf = self.net.buf.bytes();
            let k = n.min(buf.len());
            ok_or_parity(data.data_out(&mut buf[..k]).await, parity)?;
            n -= k;
        }
        Ok(())
    }

    /// WRITE(6) (NET-43).
    async fn write<D: DataPhase>(&mut self, b: &[u8], data: &mut D) -> Result<(), CommandError> {
        let size = be16(&b[3..5]);
        let mut parity = false;
        if b[2] & 0x40 == 0 {
            data.expect_data_out(size);
            if size <= SEND_MAX {
                self.net.send_one(data, size, &mut parity).await?;
            } else {
                self.drain(data, size, &mut parity).await?;
            }
        } else {
            if size < 4 {
                return Err(check(asc::INVALID_FIELD_IN_CDB));
            }
            data.expect_data_out(size);
            let mut left = size;
            let mut two = [0u8; 2];
            ok_or_parity(data.data_out(&mut two).await, &mut parity)?;
            left -= 2;
            for _ in 0..be16(&two) {
                if left < 2 {
                    break;
                }
                ok_or_parity(data.data_out(&mut two).await, &mut parity)?;
                left -= 2;
                let len = be16(&two);
                // An inconsistent length ends the batch; the rest of the
                // data is received and dropped.
                if len == 0 || len > left || len > SEND_MAX {
                    break;
                }
                self.net.send_one(data, len, &mut parity).await?;
                left -= len;
            }
            self.drain(data, left, &mut parity).await?;
        }
        if parity {
            self.net.events.parity(self.net.id);
        }
        Ok(())
    }

    /// The vendor commands (NET-42, NET-44).
    async fn vendor<D: DataPhase>(&mut self, b: &[u8], data: &mut D) -> Result<(), CommandError> {
        let size = be16(&b[3..5]);
        match b[1] {
            ALTERNATE_READ => self.read(b, true, data).await,
            MAC_ADDRESS => {
                let mac = self.net.link.mac();
                data.data_in(&mac[..size.min(6)]).await?;
                Ok(())
            }
            LIMITS => {
                let mut out = [0u8; 12];
                let room = self.net.buf.bytes().len().min(0xFFFC) as u16;
                out[..2].copy_from_slice(&room.to_be_bytes());
                out[2..4].copy_from_slice(&BATCH_PACKETS.to_be_bytes());
                out[6..].copy_from_slice(&self.net.link.mac());
                data.data_in(&out[..size.min(12)]).await?;
                Ok(())
            }
            // 01h to 05h as NET-31 to NET-36, the rest GOOD (NET-37).
            _ => self.net.wifi(b, data).await,
        }
    }
}

impl<L: Link, B: Buffer, T: Delay, E: Events> LogicalUnit for AmigaNet<L, B, T, E> {
    /// NET-40: the built-in identity with the firmware identification.
    fn inquiry(&self) -> StandardInquiry<'_> {
        StandardInquiry {
            device_type: 0x03,
            removable: false,
            device_type_modifier: 0,
            version: 0x01,
            response_format: 0,
            capabilities: Capabilities::default(),
            vendor: b"AmigaNET",
            product: b"SCSI/Link",
            revision: b"1.0f",
            vendor_specific: &self.tail,
            additional_length: None,
        }
    }

    fn ready(&mut self) -> Result<(), Sense> {
        Ok(())
    }

    /// The device's own commands; every other code goes to the generic
    /// handlers (NET-40).
    fn command_set(&self, opcode: u8) -> CommandSet {
        match opcode {
            READ | WRITE | ADD_MULTICAST | ENABLE | MODE_SENSE | VENDOR => CommandSet::Unit,
            _ => CommandSet::Standard,
        }
    }

    async fn execute<D: DataPhase>(
        &mut self,
        _ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let b = cdb.bytes();
        match cdb.opcode() {
            READ => self.read(b, false, data).await,
            WRITE => self.write(b, data).await,
            VENDOR => self.vendor(b, data).await,
            // NET-44: as the DaynaPORT; 0Eh ends GOOD.
            ADD_MULTICAST | ENABLE | MODE_SENSE => self.net.execute(_ctx, cdb, data).await,
            _ => Err(CommandError::Unsupported),
        }
    }
}
