//! Sequential-access device personality
//! (`docs/requirements/tape-printer-network-toolbox.md` section 1): raw
//! tapes in a single image file or a folder of tape files, SIMH TAP and
//! TPC record images, the Tandberg TDC 3820 personality, COPY between
//! the tape and a disk of the same device, and the volume that follows an
//! unload.

#![no_std]
#![allow(async_fn_in_trait)]

mod copy;
pub mod name;
pub mod raw;
pub mod record;
pub mod store;
pub mod tape;
pub mod volume;

pub use copy::MAX_PARAMETER_LIST;
pub use name::{Extension, next_name};
pub use record::{Format, Framing};
pub use store::{
    CopyDisk, CopyPeers, FolderError, NAME_MAX, NoPeers, SingleFile, TapeFolder, TapeImage,
};
pub use tape::{Events, Personality, TDC3820_DENSITY, TDC3820_IDENTITY, Tape, TapeConfig};
pub use volume::{NextVolume, next_volume};
