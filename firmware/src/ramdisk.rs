//! A small disk in RAM that exercises every bus phase until the SD card
//! and the disk personality exist: READ, WRITE and READ CAPACITY on
//! [`BLOCKS`] blocks of 512 bytes.

use scsi_core::inquiry::{Capabilities, StandardInquiry, device_type};
use scsi_core::sense::asc;
use scsi_core::{BlockRange, Cdb, Sense, SenseKey, opcode};
use scsi_target::{CommandError, DataPhase, LogicalUnit};

pub const BLOCK: usize = 512;
pub const BLOCKS: usize = 64;

pub struct RamDisk {
    blocks: &'static mut [[u8; BLOCK]; BLOCKS],
}

impl RamDisk {
    pub fn new(blocks: &'static mut [[u8; BLOCK]; BLOCKS]) -> Self {
        Self { blocks }
    }

    fn check(&self, r: BlockRange) -> Result<core::ops::Range<usize>, CommandError> {
        let end = r.lba + u64::from(r.blocks);
        if end > BLOCKS as u64 {
            return Err(Sense::new(SenseKey::IllegalRequest, asc::LBA_OUT_OF_RANGE).into());
        }
        Ok(r.lba as usize..end as usize)
    }
}

impl LogicalUnit for RamDisk {
    fn inquiry(&self) -> StandardInquiry<'_> {
        StandardInquiry {
            device_type: device_type::DIRECT_ACCESS,
            removable: false,
            device_type_modifier: 0,
            version: 2,
            response_format: 2,
            capabilities: Capabilities::default(),
            vendor: b"SPORK",
            product: b"RAMDISK",
            revision: env!("CARGO_PKG_VERSION").as_bytes(),
            vendor_specific: &[],
        }
    }

    fn ready(&mut self) -> Result<(), Sense> {
        Ok(())
    }

    async fn execute<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        match cdb.opcode() {
            opcode::READ_6 | opcode::READ_10 => {
                let r = if cdb.opcode() == opcode::READ_6 {
                    cdb.rw6()
                } else {
                    cdb.rw10()
                };
                for i in self.check(r)? {
                    data.data_in(&self.blocks[i]).await?;
                }
                Ok(())
            }
            opcode::WRITE_6 | opcode::WRITE_10 => {
                let r = if cdb.opcode() == opcode::WRITE_6 {
                    cdb.rw6()
                } else {
                    cdb.rw10()
                };
                for i in self.check(r)? {
                    data.data_out(&mut self.blocks[i]).await?;
                }
                Ok(())
            }
            opcode::READ_CAPACITY_10 => {
                let mut d = [0u8; 8];
                d[..4].copy_from_slice(&(BLOCKS as u32 - 1).to_be_bytes());
                d[4..].copy_from_slice(&(BLOCK as u32).to_be_bytes());
                data.data_in(&d).await?;
                Ok(())
            }
            _ => Err(Sense::new(
                SenseKey::IllegalRequest,
                asc::INVALID_COMMAND_OPERATION_CODE,
            )
            .into()),
        }
    }
}
