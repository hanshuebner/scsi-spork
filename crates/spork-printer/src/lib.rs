//! Printer personality (`docs/requirements/tape-printer-network.md`
//! section 2): the Apple Personal LaserWriter SC protocol, every command
//! of a page recorded into a spool file on the card (PRN-1 to PRN-13).

#![no_std]
#![allow(async_fn_in_trait)]

use scsi_core::inquiry::{Capabilities, StandardInquiry};
use scsi_core::sense::{Sense, SenseKey, asc};
use scsi_core::{Cdb, opcode};
use scsi_target::{BusError, CommandError, Context, DataPhase, LogicalUnit};
use spork_disk::Buffer;

/// INQUIRY bytes 36–43 of the printer (PRN-2).
const INQUIRY_TAIL: [u8; 8] = [0x00, 0x00, 0x00, 0xFE, 0x20, 0x27, 0x20, 0xFF];

/// The printer's commands (PRN-5 to PRN-8).
const FORMAT: u8 = 0x04;
const BAND: u8 = 0x05;
const SETUP: u8 = 0x06;
const PRINT: u8 = 0x0A;

/// A spool file left without band data this long is dropped at the next
/// record (PRN-9).
const STALE_MS: u64 = 10_000;

/// A spool operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct SpoolError;

/// The spool directories on the card (PRN-1, PRN-4). One file is open at
/// a time for all printer targets (PRN-12).
pub trait Spool {
    /// The first free sequence number of spool directory `/PR<dir>`: one
    /// more than the highest `print_*` name in it, or 0 (PRN-4). Creates
    /// the directory when it is missing (PRN-1).
    async fn next_number(&mut self, dir: u8) -> Result<u32, SpoolError>;
    /// Creates `/PR<dir>/print_<number:04>.bin` and keeps it open.
    async fn create(&mut self, dir: u8, number: u32) -> Result<(), SpoolError>;
    /// Appends to the open file.
    async fn append(&mut self, data: &[u8]) -> Result<(), SpoolError>;
    /// Flushes and closes the open file (PRN-13).
    async fn close(&mut self) -> Result<(), SpoolError>;
    /// Closes and deletes the open file (PRN-9).
    async fn delete(&mut self) -> Result<(), SpoolError>;
    /// The printer target whose file is open, if any (PRN-12).
    fn owner(&self) -> Option<u8>;
    fn set_owner(&mut self, id: Option<u8>);
    /// Milliseconds of a monotonic clock.
    fn now_ms(&self) -> u64;
}

/// Events of the printer for the log.
pub trait Events {
    /// A page setup with both offsets 0 named this paper (PRN-6).
    fn paper(&mut self, _id: u8, _name: &'static str) {}
    /// A page was printed into `/PR<dir>/print_<number>.bin`.
    fn printed(&mut self, _id: u8, _number: u32) {}
    /// Writing the spool file failed.
    fn spool_failed(&mut self, _id: u8) {}
}

/// No events.
pub struct NoEvents;
impl Events for NoEvents {}

/// The paper of a page setup with both offsets 0 (PRN-6).
pub fn paper(width: u16, height: u16) -> &'static str {
    match (width, height) {
        (2400, 3175) => "US Letter",
        (2000, 3750) => "US Legal",
        (2400, 3375) => "A4",
        (2000, 2825) => "B5",
        (1136, 2725) => "#10 envelope",
        _ => "Custom",
    }
}

/// The printer at one ID, recording into `S` through the transfer
/// buffer `B`.
pub struct Printer<S: Spool, B: Buffer, E: Events = NoEvents> {
    id: u8,
    /// The spool directory's ID character (`/PRA` for ID 10, PRN-1).
    dir: u8,
    spool: S,
    buf: B,
    events: E,
    /// The number of the file this target opened last.
    number: Option<u32>,
    /// Band data went into the open file (PRN-8, PRN-9).
    bands: bool,
    last_write_ms: u64,
}

impl<S: Spool, B: Buffer, E: Events> Printer<S, B, E> {
    pub fn new(id: u8, spool: S, buf: B, events: E) -> Self {
        Printer {
            id,
            dir: char::from_digit(u32::from(id), 36).map_or(b'0', |c| c.to_ascii_uppercase() as u8),
            spool,
            buf,
            events,
            number: None,
            bands: false,
            last_write_ms: 0,
        }
    }

    pub fn spool(&mut self) -> &mut S {
        &mut self.spool
    }

    fn mine(&self) -> bool {
        self.spool.owner() == Some(self.id)
    }

    /// Opens a file for the next record: takes the slot from another
    /// printer (PRN-12), drops a stale file without band data (PRN-9).
    async fn open(&mut self) -> Result<(), SpoolError> {
        let now = self.spool.now_ms();
        if self.mine() && !self.bands && now.saturating_sub(self.last_write_ms) > STALE_MS {
            self.spool.delete().await?;
            self.spool.set_owner(None);
        }
        if self.mine() {
            return Ok(());
        }
        if self.spool.owner().is_some() {
            self.spool.close().await?;
            self.spool.set_owner(None);
        }
        // The directory decides the number each time: after a change of
        // printing target, or a dropped file, numbering goes on from what
        // is there (PRN-4, PRN-9).
        let n = self.spool.next_number(self.dir).await?;
        self.spool.create(self.dir, n).await?;
        self.spool.set_owner(Some(self.id));
        self.number = Some(n);
        self.bands = false;
        Ok(())
    }

    /// Appends the record head: the CDB and the payload's length (PRN-3).
    async fn head(&mut self, cdb: &[u8], len: u32) -> Result<(), SpoolError> {
        self.open().await?;
        let mut h = [0u8; 10];
        h[..6].copy_from_slice(&cdb[..6]);
        h[6..].copy_from_slice(&len.to_be_bytes());
        self.spool.append(&h).await?;
        self.last_write_ms = self.spool.now_ms();
        Ok(())
    }

    /// Receives `len` bytes in pieces of the transfer buffer and appends
    /// them; parity errors are ignored (PRN-11).
    async fn payload<D: DataPhase>(
        &mut self,
        data: &mut D,
        mut len: usize,
    ) -> Result<(), CommandError> {
        data.expect_data_out(len);
        while len > 0 {
            let buf = self.buf.bytes();
            let n = len.min(buf.len());
            match data.data_out(&mut buf[..n]).await {
                Ok(()) | Err(BusError::Parity) => {}
                Err(e) => return Err(CommandError::Bus(e)),
            }
            let piece = &self.buf.bytes()[..n];
            if self.spool.append(piece).await.is_err() {
                self.events.spool_failed(self.id);
            }
            len -= n;
        }
        self.last_write_ms = self.spool.now_ms();
        Ok(())
    }

    async fn record<D: DataPhase>(
        &mut self,
        cdb: &[u8],
        data: &mut D,
        len: usize,
    ) -> Result<(), CommandError> {
        if self.head(cdb, len as u32).await.is_err() {
            self.events.spool_failed(self.id);
        }
        self.payload(data, len).await
    }
}

impl<S: Spool, B: Buffer, E: Events> LogicalUnit for Printer<S, B, E> {
    fn inquiry(&self) -> StandardInquiry<'_> {
        StandardInquiry {
            device_type: 0x02,
            removable: false,
            device_type_modifier: 0,
            version: 0,
            response_format: 0,
            capabilities: Capabilities::default(),
            vendor: b"APPLE",
            product: b"PERSONAL LASER",
            revision: b"1.00",
            vendor_specific: &INQUIRY_TAIL,
            additional_length: Some(0x1F),
        }
    }

    fn ready(&mut self) -> Result<(), Sense> {
        Ok(())
    }

    async fn execute<D: DataPhase>(
        &mut self,
        _ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let b = cdb.bytes();
        match cdb.opcode() {
            FORMAT => self.record(b, data, usize::from(b[4])).await,
            SETUP => {
                let len = usize::from(b[4]);
                if len == 8 {
                    // Recorded as any other, and named in the log.
                    if self.head(b, 8).await.is_err() {
                        self.events.spool_failed(self.id);
                    }
                    let mut p = [0u8; 8];
                    match data.data_out(&mut p).await {
                        Ok(()) | Err(BusError::Parity) => {}
                        Err(e) => return Err(CommandError::Bus(e)),
                    }
                    if self.spool.append(&p).await.is_err() {
                        self.events.spool_failed(self.id);
                    }
                    self.last_write_ms = self.spool.now_ms();
                    let w = |i: usize| u16::from_be_bytes([p[i], p[i + 1]]);
                    if w(0) == 0 && w(2) == 0 {
                        self.events.paper(self.id, paper(w(4), w(6)));
                    }
                    Ok(())
                } else {
                    self.record(b, data, len).await
                }
            }
            BAND => {
                // The header, then the mask without a phase change (PRN-7).
                let mut h = [0u8; 10];
                data.expect_data_out(10);
                match data.data_out(&mut h).await {
                    Ok(()) | Err(BusError::Parity) => {}
                    Err(e) => return Err(CommandError::Bus(e)),
                }
                let w = |i: usize| u32::from(u16::from_be_bytes([h[i], h[i + 1]]));
                let (x1, y1, x2, y2) = (w(0), w(2), w(4), w(6));
                let mask = if x2 > x1 && y2 > y1 {
                    (x2 - x1).div_ceil(8) as usize * (y2 - y1) as usize
                } else {
                    0
                };
                if self.head(b, 10 + mask as u32).await.is_err()
                    || self.spool.append(&h).await.is_err()
                {
                    self.events.spool_failed(self.id);
                }
                self.payload(data, mask).await?;
                self.bands = true;
                Ok(())
            }
            PRINT => {
                if self.mine() && self.bands {
                    if self.head(b, 0).await.is_err() {
                        self.events.spool_failed(self.id);
                    }
                    if b[5] & 0x80 != 0 {
                        let _ = self.spool.close().await;
                        self.spool.set_owner(None);
                        if let Some(n) = self.number {
                            self.events.printed(self.id, n);
                        }
                        self.bands = false;
                    }
                }
                Ok(())
            }
            // PRN-10.
            opcode::READ_6 | opcode::READ_10 | opcode::WRITE_10 | opcode::READ_CAPACITY_10 => {
                Err(CommandError::Check(Sense::new(
                    SenseKey::IllegalRequest,
                    asc::INVALID_COMMAND_OPERATION_CODE,
                )))
            }
            _ => Err(CommandError::Unsupported),
        }
    }
}
