//! The DaynaPORT SCSI/Link (NET-17 to NET-24) with the WiFi vendor
//! commands (NET-30 to NET-37).

use scsi_core::inquiry::{Capabilities, StandardInquiry};
use scsi_core::sense::{Sense, SenseKey, asc};
use scsi_core::{Asc, Cdb};
use scsi_target::{BusError, CommandError, CommandSet, Context, DataPhase, LogicalUnit};
use spork_disk::{Buffer, Delay};

use crate::scan::{ENTRY_BYTES, Entry};

const RECEIVE: u8 = 0x08;
const MAC_ADDRESS: u8 = 0x09;
const SEND: u8 = 0x0A;
const ADD_MULTICAST: u8 = 0x0D;
const ENABLE: u8 = 0x0E;
const WIFI: u8 = 0x1C;
const SET_MAC: u8 = 0x40;

const INQUIRY: u8 = 0x12;
const REQUEST_SENSE: u8 = 0x03;
const RESERVE: u8 = 0x16;
const RELEASE: u8 = 0x17;

const WIFI_SCAN: u8 = 0x01;
const WIFI_COMPLETE: u8 = 0x02;
const WIFI_RESULTS: u8 = 0x03;
const WIFI_INFO: u8 = 0x04;
const WIFI_JOIN: u8 = 0x05;

/// Longest frame a host sends (NET-19).
pub(crate) const SEND_MAX: usize = 1520;
/// A blind-mode READ stops before another packet would pass the
/// allocation by this much, and after this many bytes (NET-18).
const PACKET_ROOM: usize = 1530;
const READ_MAX: usize = 3060;
/// Pauses within a READ's DATA IN phase (NET-18).
const HEADER_PAUSE_US: u32 = 75;
const PACKET_PAUSE_US: u32 = 300;
/// How long a SEND waits for room in the transmit queue.
const SEND_WAIT_US: u32 = 20_000;
const SEND_POLL_US: u32 = 100;
/// JOIN's parameter list (NET-36).
const JOIN_BYTES: usize = 130;

/// The WiFi link as the device sees it: the queues of received and sent
/// frames, the scan and the join.
pub trait Link {
    /// The effective MAC address (NET-9).
    fn mac(&self) -> [u8; 6];
    /// Enables or disables reception; enabling empties the queue (NET-23).
    fn set_enabled(&mut self, on: bool);
    /// Received frames waiting.
    fn queued(&self) -> usize;
    /// The oldest received frame, with its CRC (NET-15).
    fn front(&self) -> Option<&[u8]>;
    /// Drops the oldest received frame.
    fn pop(&mut self);
    /// Queues a frame for sending (NET-16); `false` while the queue is
    /// full.
    fn send(&mut self, frame: &[u8]) -> bool;
    /// Adds a multicast address to the receive filter (NET-22).
    fn add_multicast(&mut self, mac: [u8; 6]);
    /// Starts a scan, clearing the result list: 1, or a negative error
    /// (NET-31).
    fn scan_start(&mut self) -> i8;
    fn scan_running(&self) -> bool;
    /// The answer to SCAN RESULTS for allocation `size` into `out`
    /// (NET-33); returns its length.
    fn scan_results(&self, size: usize, out: &mut [u8]) -> usize;
    /// The current association (NET-35).
    fn info(&self) -> Entry;
    /// Starts a join (NET-36).
    fn join(&mut self, ssid: &[u8], key: &[u8], channel: u8);
}

/// Events of the device for the log.
pub trait Events {
    /// A parity error during a SEND's DATA OUT (NET-19).
    fn parity(&mut self, _id: u8) {}
    /// A frame the host sent found the transmit queue full.
    fn send_dropped(&mut self, _id: u8) {}
    /// The host enabled or disabled the interface (NET-23).
    fn enabled(&mut self, _id: u8, _on: bool) {}
    /// The host asked to join a network (NET-36).
    fn join(&mut self, _id: u8, _ssid: &[u8]) {}
}

/// No events.
pub struct NoEvents;
impl Events for NoEvents {}

pub(crate) fn check(a: Asc) -> CommandError {
    CommandError::Check(Sense::new(SenseKey::IllegalRequest, a))
}

pub(crate) fn ok_or_parity(r: Result<(), BusError>, parity: &mut bool) -> Result<(), CommandError> {
    match r {
        Ok(()) => Ok(()),
        Err(BusError::Parity) => {
            *parity = true;
            Ok(())
        }
        Err(e) => Err(CommandError::Bus(e)),
    }
}

/// The DaynaPORT at one ID, with its link `L`, the transfer buffer `B`
/// (at least 1520 bytes) and the pauses of `T`.
pub struct DaynaPort<L: Link, B: Buffer, T: Delay, E: Events = NoEvents> {
    pub(crate) id: u8,
    pub(crate) link: L,
    pub(crate) buf: B,
    pub(crate) delay: T,
    pub(crate) events: E,
}

impl<L: Link, B: Buffer, T: Delay, E: Events> DaynaPort<L, B, T, E> {
    pub fn new(id: u8, link: L, buf: B, delay: T, events: E) -> Self {
        DaynaPort {
            id,
            link,
            buf,
            delay,
            events,
        }
    }

    pub fn link(&mut self) -> &mut L {
        &mut self.link
    }

    /// READ(6): received packets (NET-18).
    async fn receive<D: DataPhase>(&mut self, b: &[u8], data: &mut D) -> Result<(), CommandError> {
        let alloc = usize::from(u16::from_be_bytes([b[3], b[4]]));
        if alloc == 1 {
            return Err(check(asc::INVALID_FIELD_IN_CDB));
        }
        if self.link.queued() == 0 {
            data.data_in(&[0; 6][..alloc.min(6)]).await?;
            return Ok(());
        }
        let blind = b[5] & 0x40 != 0;
        let mut total = 0usize;
        while let Some(frame) = self.link.front() {
            let len = frame.len();
            let after = total + 6 + len;
            let more =
                blind && self.link.queued() > 1 && after + PACKET_ROOM <= alloc && after < READ_MAX;
            let mut head = [0u8; 6];
            head[..2].copy_from_slice(&(len as u16).to_be_bytes());
            head[5] = if more { 0x10 } else { 0 };
            if total > 0 {
                self.delay.delay_us(PACKET_PAUSE_US).await;
            }
            data.data_in(&head[..alloc.saturating_sub(total).min(6)])
                .await?;
            self.delay.delay_us(HEADER_PAUSE_US).await;
            // The packet goes out of the queue's slot; a host that asked
            // for less gets the part that fits.
            let fits = alloc.saturating_sub(total + 6).min(len);
            if let Some(frame) = self.link.front() {
                data.data_in(&frame[..fits]).await?;
            }
            self.link.pop();
            total = after;
            if !more {
                break;
            }
        }
        Ok(())
    }

    /// Receives `len` bytes into the transfer buffer and queues them as a
    /// frame (NET-19).
    pub(crate) async fn send_one<D: DataPhase>(
        &mut self,
        data: &mut D,
        len: usize,
        parity: &mut bool,
    ) -> Result<(), CommandError> {
        let len = len.min(SEND_MAX);
        let buf = &mut self.buf.bytes()[..len];
        ok_or_parity(data.data_out(buf).await, parity)?;
        let mut waited = 0;
        while !self.link.send(&self.buf.bytes()[..len]) {
            if waited >= SEND_WAIT_US {
                self.events.send_dropped(self.id);
                break;
            }
            self.delay.delay_us(SEND_POLL_US).await;
            waited += SEND_POLL_US;
        }
        Ok(())
    }

    /// WRITE(6): packets from the host (NET-19).
    async fn send<D: DataPhase>(&mut self, b: &[u8], data: &mut D) -> Result<(), CommandError> {
        let mut parity = false;
        if b[5] == 0 {
            let len = usize::from(u16::from_be_bytes([b[3], b[4]]));
            data.expect_data_out(len.min(SEND_MAX));
            self.send_one(data, len, &mut parity).await?;
        } else {
            loop {
                let mut pre = [0u8; 4];
                ok_or_parity(data.data_out(&mut pre).await, &mut parity)?;
                let len = usize::from(u16::from_be_bytes([pre[0], pre[1]]));
                if len == 0 {
                    break;
                }
                self.send_one(data, len, &mut parity).await?;
            }
        }
        if parity {
            self.events.parity(self.id);
        }
        Ok(())
    }

    /// Receives `len` bytes of a parameter list into the transfer buffer.
    pub(crate) async fn parameters<D: DataPhase>(
        &mut self,
        data: &mut D,
        len: usize,
    ) -> Result<&[u8], CommandError> {
        let len = len.min(self.buf.bytes().len());
        let mut parity = false;
        ok_or_parity(
            data.data_out(&mut self.buf.bytes()[..len]).await,
            &mut parity,
        )?;
        Ok(&self.buf.bytes()[..len])
    }

    /// The WiFi vendor commands (NET-30 to NET-37).
    pub(crate) async fn wifi<D: DataPhase>(
        &mut self,
        b: &[u8],
        data: &mut D,
    ) -> Result<(), CommandError> {
        let size = usize::from(u16::from_be_bytes([b[3], b[4]]));
        match b[1] {
            WIFI_SCAN => {
                let r = self.link.scan_start();
                data.data_in(&[r as u8][..size.min(1)]).await?;
            }
            WIFI_COMPLETE => {
                let r = u8::from(!self.link.scan_running());
                data.data_in(&[r][..size.min(1)]).await?;
            }
            WIFI_RESULTS => {
                if self.link.scan_running() || size < 2 {
                    return Err(check(asc::INVALID_FIELD_IN_CDB));
                }
                let n = self.link.scan_results(size, self.buf.bytes());
                data.data_in(&self.buf.bytes()[..n.min(size)]).await?;
            }
            WIFI_INFO => {
                let mut out = [0u8; 2 + ENTRY_BYTES];
                out[..2].copy_from_slice(&(ENTRY_BYTES as u16).to_be_bytes());
                out[2..].copy_from_slice(&self.link.info().encode());
                data.data_in(&out[..size.min(out.len())]).await?;
            }
            WIFI_JOIN => {
                if size != JOIN_BYTES {
                    return Err(check(asc::INVALID_FIELD_IN_CDB));
                }
                let p = self.parameters(data, JOIN_BYTES).await?;
                let mut j = [0u8; JOIN_BYTES];
                j.copy_from_slice(p);
                // Each field ends at its first NUL, or after 64 bytes.
                let field =
                    |f: &[u8]| -> usize { f.iter().position(|&c| c == 0).unwrap_or(f.len()) };
                let ssid = &j[..field(&j[..64])];
                let key = &j[64..64 + field(&j[64..128])];
                if ssid.len() > 32 {
                    return Err(check(asc::INVALID_FIELD_IN_PARAMETER_LIST));
                }
                self.events.join(self.id, ssid);
                self.link.join(ssid, key, j[128]);
            }
            _ => {}
        }
        Ok(())
    }
}

impl<L: Link, B: Buffer, T: Delay, E: Events> LogicalUnit for DaynaPort<L, B, T, E> {
    /// NET-17, NET-10: the built-in identity, without the firmware
    /// identification suffix.
    fn inquiry(&self) -> StandardInquiry<'_> {
        StandardInquiry {
            device_type: 0x03,
            removable: false,
            device_type_modifier: 0,
            version: 0x01,
            response_format: 0,
            capabilities: Capabilities::default(),
            vendor: b"Dayna",
            product: b"SCSI/Link",
            revision: b"2.0f",
            vendor_specific: &[],
            additional_length: None,
        }
    }

    fn ready(&mut self) -> Result<(), Sense> {
        Ok(())
    }

    /// INQUIRY, REQUEST SENSE and RESERVE/RELEASE are the engine's; every
    /// other code is the network handler's (NET-17).
    fn command_set(&self, opcode: u8) -> CommandSet {
        match opcode {
            INQUIRY | REQUEST_SENSE | RESERVE | RELEASE => CommandSet::Standard,
            _ => CommandSet::Unit,
        }
    }

    fn vendor_cdb_length(&self, _opcode: u8) -> Option<usize> {
        Some(6)
    }

    async fn execute<D: DataPhase>(
        &mut self,
        _ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let b = cdb.bytes();
        match cdb.opcode() {
            RECEIVE => self.receive(b, data).await,
            SEND => self.send(b, data).await,
            MAC_ADDRESS => {
                let mut out = [0u8; 18];
                out[..6].copy_from_slice(&self.link.mac());
                data.data_in(&out[..usize::from(b[4]).min(18)]).await?;
                Ok(())
            }
            ADD_MULTICAST => {
                let len = usize::from(u16::from_be_bytes([b[3], b[4]]));
                let p = self.parameters(data, len).await?;
                if let Some(m) = p.get(..6).and_then(|m| <[u8; 6]>::try_from(m).ok()) {
                    self.link.add_multicast(m);
                }
                Ok(())
            }
            ENABLE => {
                let on = b[5] & 0x80 != 0;
                self.link.set_enabled(on);
                self.events.enabled(self.id, on);
                Ok(())
            }
            SET_MAC => {
                self.parameters(data, 6).await?;
                Ok(())
            }
            WIFI => self.wifi(b, data).await,
            // NET-21 (0Ch, 80h, 1Ah) and every other code: GOOD without
            // data (NET-17).
            _ => Ok(()),
        }
    }
}
