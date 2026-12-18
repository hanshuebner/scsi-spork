//! A network device of either personality (NET-2), as one logical unit.

use scsi_core::Cdb;
use scsi_core::inquiry::StandardInquiry;
use scsi_core::sense::Sense;
use scsi_target::{CommandError, CommandSet, Context, DataPhase, LogicalUnit};
use spork_disk::{Buffer, Delay};

use crate::amiga::AmigaNet;
use crate::dayna::{DaynaPort, Events, Link};

/// The DaynaPORT (`NE`, type 6) or the Amiga network device (`AM`,
/// type 8).
pub enum NetDevice<L: Link, B: Buffer, T: Delay, E: Events> {
    Dayna(DaynaPort<L, B, T, E>),
    Amiga(AmigaNet<L, B, T, E>),
}

impl<L: Link, B: Buffer, T: Delay, E: Events> LogicalUnit for NetDevice<L, B, T, E> {
    fn inquiry(&self) -> StandardInquiry<'_> {
        match self {
            NetDevice::Dayna(d) => d.inquiry(),
            NetDevice::Amiga(a) => a.inquiry(),
        }
    }

    fn ready(&mut self) -> Result<(), Sense> {
        Ok(())
    }

    fn command_set(&self, opcode: u8) -> CommandSet {
        match self {
            NetDevice::Dayna(d) => d.command_set(opcode),
            NetDevice::Amiga(a) => a.command_set(opcode),
        }
    }

    fn vendor_cdb_length(&self, opcode: u8) -> Option<usize> {
        match self {
            NetDevice::Dayna(d) => d.vendor_cdb_length(opcode),
            NetDevice::Amiga(a) => a.vendor_cdb_length(opcode),
        }
    }

    async fn execute<D: DataPhase>(
        &mut self,
        ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        match self {
            NetDevice::Dayna(d) => d.execute(ctx, cdb, data).await,
            NetDevice::Amiga(a) => a.execute(ctx, cdb, data).await,
        }
    }
}
