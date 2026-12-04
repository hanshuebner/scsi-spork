//! COPY and COPY AND VERIFY: the tape as copy manager between itself and
//! a disk of the same device (TAP-80 to TAP-87, TAP-105, TAP-106).
//!
//! The target holds the bus for the whole COPY (TAP-107, OQ-TAP-1).
//!
//! A copy runs over the head of the raw tape with a byte offset into the
//! tape block in front of the head. Disk data goes to or comes from the
//! tape from that offset on; whole tape blocks move the head. With the
//! TDC 3820 catenate bit the offset carries the bytes of a partly
//! transferred tape block into the next segment (TAP-106).

use scsi_core::sense::asc;
use scsi_core::{Asc, Cdb, Sense, SenseKey, opcode};
use scsi_target::{CommandError, DataPhase};
use spork_disk::{Buffer, Delay, StoreError};

use crate::raw::RawError;
use crate::store::{CopyDisk, CopyPeers, TapeFolder};
use crate::tape::{
    CopyDetail, TDC3820_BLOCK, Tape, filemark_sense, overflow_sense, raw_sense, raw_write_sense,
    sense_info,
};

/// Longest parameter list: header and 256 segment descriptors (TAP-81).
pub const MAX_PARAMETER_LIST: usize = 4 + 256 * SEGMENT_LEN;
const HEADER_LEN: usize = 4;
const SEGMENT_LEN: usize = 12;

/// Disk block sizes the TDC 3820 copies (TAP-105).
const TDC3820_DISK_BLOCKS: [u32; 5] = [256, 512, 1024, 2048, 4096];

/// Offset of the failing device's status byte in TDC 3820 sense data
/// (TAP-104, TAP-106).
const DEVICE_STATUS_OFFSET: u8 = 30;
/// CHECK CONDITION, the status of the failing device.
const CHECK_CONDITION: u8 = 0x02;

/// Which device of a segment failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// A parameter error, reported by the copy manager itself.
    Parameters,
    Tape,
    Disk,
}

/// A failed segment: the sense the generic tape reports (TAP-85, TAP-86),
/// and the sense the failing device would report for the equivalent READ
/// or WRITE (TAP-106).
#[derive(Clone, Copy, Debug)]
struct Fail {
    side: Side,
    generic: Sense,
    device: Sense,
}

impl Fail {
    fn parameters(a: Asc) -> Fail {
        let s = Sense::new(SenseKey::IllegalRequest, a);
        Fail {
            side: Side::Parameters,
            generic: s,
            device: s,
        }
    }

    fn copy_aborted(side: Side, a: Asc, device: Sense) -> Fail {
        Fail {
            side,
            generic: Sense::new(SenseKey::CopyAborted, a),
            device,
        }
    }

    /// A tape-side failure the generic tape reports with the device's own
    /// sense (capacity, write protection).
    fn tape_direct(device: Sense) -> Fail {
        Fail {
            side: Side::Tape,
            generic: device,
            device,
        }
    }

    fn disk_range() -> Fail {
        Fail::copy_aborted(
            Side::Disk,
            asc::LBA_OUT_OF_RANGE,
            Sense::new(SenseKey::IllegalRequest, asc::LBA_OUT_OF_RANGE),
        )
    }

    fn disk_read(e: StoreError, lba: u64) -> Fail {
        let a = match e {
            StoreError::Seek => asc::NO_SEEK_COMPLETE,
            _ => asc::UNRECOVERED_READ_ERROR,
        };
        Fail::copy_aborted(
            Side::Disk,
            asc::UNRECOVERED_READ_ERROR,
            sense_info(SenseKey::MediumError, a, lba as i64),
        )
    }

    fn disk_write(e: StoreError, lba: u64) -> Fail {
        let a = match e {
            StoreError::Seek => asc::NO_SEEK_COMPLETE,
            StoreError::Read => asc::UNRECOVERED_READ_ERROR,
            StoreError::Write => asc::WRITE_ERROR_AUTO_REALLOCATION_FAILED,
        };
        Fail::copy_aborted(
            Side::Disk,
            asc::WRITE_ERROR_AUTO_REALLOCATION_FAILED,
            sense_info(SenseKey::MediumError, a, lba as i64),
        )
    }

    /// A tape image failure while copying (TAP-85, TAP-86).
    fn tape_io(e: RawError, reading: bool) -> Fail {
        let generic = match e {
            RawError::Store(StoreError::Seek) => asc::NO_SEEK_COMPLETE,
            _ if reading => asc::UNRECOVERED_READ_ERROR,
            _ => asc::WRITE_ERROR_AUTO_REALLOCATION_FAILED,
        };
        let device = match e {
            RawError::Store(_) if reading => {
                Sense::new(SenseKey::MediumError, asc::UNRECOVERED_READ_ERROR)
            }
            RawError::Store(StoreError::Seek) => {
                Sense::new(SenseKey::MediumError, asc::NO_SEEK_COMPLETE)
            }
            RawError::Store(_) => Sense::new(SenseKey::MediumError, asc::WRITE_ERROR),
            e if reading => raw_sense(e, 0),
            e => raw_write_sense(e, 0),
        };
        match e {
            RawError::NameTooLong => Fail::tape_direct(overflow_sense(0)),
            _ => Fail::copy_aborted(Side::Tape, generic, device),
        }
    }
}

/// One segment descriptor (TAP-82).
#[derive(Clone, Copy, Debug)]
struct Segment {
    source: (u8, u8),
    destination: (u8, u8),
    catenate: bool,
    stream_block: u32,
    blocks: u32,
    lba: u32,
}

impl Segment {
    fn parse(d: &[u8]) -> Segment {
        let be32 = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        Segment {
            source: (d[0] >> 5, d[0] & 0x07),
            destination: (d[1] >> 5, d[1] & 0x07),
            catenate: d[0] & 0x08 != 0,
            stream_block: u32::from(u16::from_be_bytes([d[2], d[3]])),
            blocks: be32(&d[4..8]),
            lba: be32(&d[8..12]),
        }
    }
}

/// The internally generated tape sense of TAP-106 (manual section 8.8).
fn internal_tape_sense(s: &Sense) -> [u8; 18] {
    let mut b = [0u8; 18];
    b[0] = 0x70;
    b[2] = (s.key as u8)
        | if s.filemark { 0x80 } else { 0 }
        | if s.eom { 0x40 } else { 0 }
        | if s.ili { 0x20 } else { 0 };
    b[7] = 0x07;
    b[12] = s.asc.asc;
    b[13] = s.asc.ascq;
    b
}

/// Copy direction and the transfer state carried between segments.
struct Run {
    backup: bool,
    pad: bool,
    /// Bytes of the tape block in front of the head already transferred.
    offset: u64,
}

/// Bytes copied per step: the buffer behind the parameter list, in whole
/// 512-byte units.
fn chunk(buf: &mut [u8]) -> &mut [u8] {
    let n = (buf.len() - MAX_PARAMETER_LIST) / 512 * 512;
    &mut buf[MAX_PARAMETER_LIST..MAX_PARAMETER_LIST + n]
}

impl<F: TapeFolder, P: CopyPeers, T: Delay, B: Buffer> Tape<F, P, T, B> {
    /// COPY (18h) and COPY AND VERIFY (3Ah).
    pub(crate) async fn copy<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let pad = cdb.field(1, 1) & 0x01 != 0;
        let len = if cdb.opcode() == opcode::COPY {
            cdb.field(2, 3)
        } else {
            cdb.field(3, 3)
        } as usize;
        if self.framing().is_some() {
            return Err(Sense::new(
                SenseKey::IllegalRequest,
                asc::INVALID_COMMAND_OPERATION_CODE,
            )
            .into());
        }
        if self.raw_mut().is_none() || self.is_ejected() {
            return Err(Sense::new(SenseKey::NotReady, asc::MEDIUM_NOT_PRESENT).into());
        }
        if len == 0 {
            return Ok(());
        }
        if len > MAX_PARAMETER_LIST {
            return Err(
                Sense::new(SenseKey::IllegalRequest, asc::PARAMETER_LIST_LENGTH_ERROR).into(),
            );
        }
        data.data_out(&mut self.buf.bytes()[..len]).await?;
        let tdc = self.tdc();
        let length_error =
            |segment: usize| (segment, Fail::parameters(asc::PARAMETER_LIST_LENGTH_ERROR));
        let checked = (|| {
            if len < HEADER_LEN || (len - HEADER_LEN) % SEGMENT_LEN != 0 {
                return Err(length_error((len.saturating_sub(HEADER_LEN)) / SEGMENT_LEN));
            }
            let buf = self.buf.bytes();
            let header = &buf[..HEADER_LEN];
            let function = header[0] >> 3;
            let invalid = (0, Fail::parameters(asc::INVALID_FIELD_IN_PARAMETER_LIST));
            if function > 1 {
                return Err(invalid);
            }
            let count = (len - HEADER_LEN) / SEGMENT_LEN;
            if count == 0 {
                return Ok((function == 0, 0));
            }
            let last = Segment::parse(&buf[len - SEGMENT_LEN..len]);
            if tdc && last.catenate {
                return Err((count - 1, invalid.1));
            }
            Ok((function == 0, count))
        })();
        let (backup, count) = match checked {
            Ok(v) => v,
            Err((segment, fail)) => return Err(self.report(segment, 0, fail, false)),
        };
        let mut run = Run {
            backup,
            pad,
            offset: 0,
        };
        for i in 0..count {
            let at = HEADER_LEN + i * SEGMENT_LEN;
            let segment = Segment::parse(&self.buf.bytes()[at..at + SEGMENT_LEN]);
            let last = i + 1 == count;
            if let Err((not_copied, fail)) = self.segment(&segment, last, &mut run).await {
                return Err(self.report(i, not_copied, fail, backup));
            }
        }
        Ok(())
    }

    /// The sense of a failed segment: generic (TAP-84 to TAP-86) or with
    /// the TDC 3820 details (TAP-105, TAP-106).
    fn report(
        &mut self,
        segment: usize,
        not_copied: u32,
        fail: Fail,
        backup: bool,
    ) -> CommandError {
        let info = i64::from(not_copied);
        if !self.tdc() {
            // Sense byte 1 holds the segment number (TAP-84).
            let s = fail.generic.with_information(not_copied);
            self.detail = Some(CopyDetail {
                initiator: None,
                sense: s,
                segment: segment.min(255) as u8,
                pointers: [0, 0],
                device: None,
            });
            return s.into();
        }
        let (sense, device, pointers) = match fail.side {
            Side::Parameters => (fail.generic.with_information(not_copied), None, [0, 0]),
            Side::Tape => (
                sense_info(SenseKey::CopyAborted, Asc::new(0x44, 0x00), info),
                Some((internal_tape_sense(&fail.device), 15)),
                if backup {
                    [0, DEVICE_STATUS_OFFSET]
                } else {
                    [DEVICE_STATUS_OFFSET, 0]
                },
            ),
            Side::Disk => (
                sense_info(SenseKey::CopyAborted, asc::NO_ADDITIONAL_SENSE, info),
                Some((fail.device.to_fixed(), Sense::FIXED_LEN)),
                if backup {
                    [DEVICE_STATUS_OFFSET, 0]
                } else {
                    [0, DEVICE_STATUS_OFFSET]
                },
            ),
        };
        self.detail = Some(CopyDetail {
            initiator: None,
            sense,
            segment: segment.min(255) as u8,
            pointers,
            device: device.map(|(bytes, len)| (CHECK_CONDITION, bytes, len)),
        });
        sense.into()
    }

    /// Checks and executes one segment; on failure returns the disk
    /// blocks not copied and the failure (TAP-83 to TAP-86).
    async fn segment(&mut self, s: &Segment, last: bool, run: &mut Run) -> Result<(), (u32, Fail)> {
        let tdc = self.tdc();
        let invalid = |blocks| {
            (
                blocks,
                Fail::parameters(asc::INVALID_FIELD_IN_PARAMETER_LIST),
            )
        };
        let ((tape_id, tape_lun), (disk_id, disk_lun)) = if run.backup {
            (s.destination, s.source)
        } else {
            (s.source, s.destination)
        };
        if tape_id != self.config.id || tape_lun != 0 || disk_lun != 0 || disk_id == tape_id {
            return Err(invalid(s.blocks));
        }
        let Some(disk) = self.peers.disk(disk_id) else {
            return Err(invalid(s.blocks));
        };
        let tape_block = if tdc { TDC3820_BLOCK } else { self.block_len() };
        if s.stream_block != 0 && s.stream_block != tape_block {
            return Err(invalid(s.blocks));
        }
        if tdc && !TDC3820_DISK_BLOCKS.contains(&disk.block_size) {
            return Err((s.blocks, Fail::parameters(asc::NO_ADDITIONAL_SENSE)));
        }
        if s.blocks == 0 {
            return Ok(());
        }
        let tbs = u64::from(tape_block);
        let bytes = u64::from(s.blocks) * u64::from(disk.block_size);
        let total = run.offset + bytes;
        let catenate = tdc && s.catenate && !last;
        if total % tbs != 0 && !catenate && !run.pad {
            return Err(invalid(s.blocks));
        }
        if u64::from(s.lba) + u64::from(s.blocks) > disk.blocks {
            return Err((s.blocks, Fail::disk_range()));
        }
        // Whole tape blocks the head passes, and the bytes carried into
        // the next segment.
        let (advance, carry) = if total % tbs == 0 || !catenate {
            (total.div_ceil(tbs), 0)
        } else {
            (total / tbs, total % tbs)
        };
        if run.backup {
            self.backup(s, disk, disk_id, run, total, advance, carry)
                .await
        } else {
            self.restore(s, disk, disk_id, run, total, advance, carry)
                .await
        }
    }

    /// Disk to tape, function code 00h (TAP-85).
    #[allow(clippy::too_many_arguments)]
    async fn backup(
        &mut self,
        s: &Segment,
        disk: CopyDisk,
        disk_id: u8,
        run: &mut Run,
        total: u64,
        advance: u64,
        carry: u64,
    ) -> Result<(), (u32, Fail)> {
        let blocks = s.blocks;
        let tbs = if self.tdc() {
            TDC3820_BLOCK
        } else {
            self.block_len()
        };
        let limit = self.capacity();
        let (raw, _, _) = self.raw_parts().expect("raw tape");
        if limit != 0 && raw.data_before_head(tbs) + advance * u64::from(tbs) > limit {
            return Err((blocks, Fail::tape_direct(overflow_sense(0))));
        }
        if raw.read_only() {
            return Err((
                blocks,
                Fail::tape_direct(Sense::new(SenseKey::DataProtect, asc::WRITE_PROTECTED)),
            ));
        }
        if run.offset == 0 && raw.behind_single_file() && !self.config.raw_filemarks {
            // A single-file tape ends behind its filemark (TAP-34).
            return Err((blocks, Fail::tape_direct(overflow_sense(0))));
        }
        let (raw, _, _) = self.raw_parts().expect("raw tape");
        if run.offset == 0 {
            raw.prepare_write(tbs)
                .await
                .map_err(|e| (blocks, Fail::tape_io(e, false)))?;
        }
        let dbs = u64::from(disk.block_size);
        let start = u64::from(s.lba) * dbs;
        let bytes = total - run.offset;
        let mut done = 0u64;
        while done < bytes {
            let not_copied = blocks - (done / dbs) as u32;
            let (raw, buf, peers) = self.raw_parts().expect("raw tape");
            let chunk = chunk(buf);
            let n = (bytes - done).min(chunk.len() as u64) as usize;
            peers
                .read(disk_id, start + done, &mut chunk[..n])
                .await
                .map_err(|e| (not_copied, Fail::disk_read(e, (start + done) / dbs)))?;
            raw.write_at_head(tbs, run.offset + done, &chunk[..n])
                .await
                .map_err(|e| (not_copied, Fail::tape_io(e, false)))?;
            peers.keep_alive();
            done += n as u64;
        }
        let (raw, buf, _) = self.raw_parts().expect("raw tape");
        if carry == 0 {
            let padding = advance * u64::from(tbs) - total;
            let zeros = chunk(buf);
            zeros.fill(0);
            let mut at = total;
            while at < total + padding {
                let n = (total + padding - at).min(zeros.len() as u64) as usize;
                raw.write_at_head(tbs, at, &zeros[..n])
                    .await
                    .map_err(|e| (0, Fail::tape_io(e, false)))?;
                at += n as u64;
            }
        }
        raw.forward(advance, tbs);
        run.offset = carry;
        raw.flush()
            .await
            .map_err(|e| (0, Fail::tape_io(e, false)))?;
        Ok(())
    }

    /// Tape to disk, function code 01h (TAP-86).
    #[allow(clippy::too_many_arguments)]
    async fn restore(
        &mut self,
        s: &Segment,
        disk: CopyDisk,
        disk_id: u8,
        run: &mut Run,
        total: u64,
        advance: u64,
        carry: u64,
    ) -> Result<(), (u32, Fail)> {
        let blocks = s.blocks;
        let tbs = if self.tdc() {
            TDC3820_BLOCK
        } else {
            self.block_len()
        };
        if disk.read_only {
            return Err((
                blocks,
                Fail::copy_aborted(
                    Side::Disk,
                    asc::WRITE_PROTECTED,
                    Sense::new(SenseKey::DataProtect, asc::WRITE_PROTECTED),
                ),
            ));
        }
        let (raw, _, _) = self.raw_parts().expect("raw tape");
        let needed = total.div_ceil(u64::from(tbs));
        if needed > raw.blocks_left(tbs) {
            let fail = if raw.at_end_of_data(tbs) {
                Fail::copy_aborted(
                    Side::Tape,
                    asc::END_OF_DATA_DETECTED,
                    Sense::new(SenseKey::BlankCheck, asc::END_OF_DATA_DETECTED),
                )
            } else {
                let mut f = Fail::copy_aborted(
                    Side::Tape,
                    asc::FILEMARK_DETECTED,
                    filemark_sense(SenseKey::NoSense, asc::FILEMARK_DETECTED, 0),
                );
                f.generic.filemark = true;
                f
            };
            return Err((blocks, fail));
        }
        let dbs = u64::from(disk.block_size);
        let start = u64::from(s.lba) * dbs;
        let bytes = total - run.offset;
        let mut done = 0u64;
        while done < bytes {
            let not_copied = blocks - (done / dbs) as u32;
            let (raw, buf, peers) = self.raw_parts().expect("raw tape");
            let chunk = chunk(buf);
            let n = (bytes - done).min(chunk.len() as u64) as usize;
            raw.read_at_head(tbs, run.offset + done, &mut chunk[..n])
                .await
                .map_err(|e| (not_copied, Fail::tape_io(e, true)))?;
            peers
                .write(disk_id, start + done, &chunk[..n])
                .await
                .map_err(|e| (not_copied, Fail::disk_write(e, (start + done) / dbs)))?;
            peers.keep_alive();
            done += n as u64;
        }
        self.peers
            .finish_write(disk_id)
            .await
            .map_err(|e| (0, Fail::disk_write(e, 0)))?;
        let (raw, _, _) = self.raw_parts().expect("raw tape");
        raw.forward(advance, tbs);
        run.offset = carry;
        Ok(())
    }
}
