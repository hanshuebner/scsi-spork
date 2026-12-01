//! FAT12, FAT16, FAT32 and exFAT volumes on a 512-byte-sector block device
//! (`docs/requirements/platform-config-initiator.md`, PLT-055, PLT-056,
//! CFG-062, CFG-080, CFG-081).
//!
//! - [`BlockDevice`]: the card, implemented by the firmware's SD driver.
//! - [`Volume::mount`]: partition detection (MBR, GPT) and boot sector
//!   validation; the volume type and size for the PLT-056 log.
//! - [`Dir`] and [`DirIter`]: directory entries in on-disk order with long
//!   names, attributes, size and first cluster.
//! - [`File`]: a file mapped to its extents, read and written at byte
//!   offsets within its size.
//! - [`Volume::create_file`], [`Volume::zero_fill`],
//!   [`Volume::set_valid_size`], [`Volume::remove`]: new files with long
//!   names, preallocated contiguously where possible, and removal
//!   (CFG-071, CFG-101, CFG-105). Directories grow by a cluster when full.
//! - [`CardFs`], [`FileStore`], [`RawStore`]: the adapters to image
//!   discovery (`spork_config::discovery::Fs`) and to the disk personality
//!   (`spork_disk::ImageStore`).
//!
//! Existing files keep their size: writes stay within it. New entries
//! carry the timestamp 1980-01-01 00:00. exFAT name hashes use the
//! volume's up-case table.
//!
//! Names are UTF-8. Path lookup compares names with ASCII case folding:
//! `hd10.img` finds `HD10.IMG`, while letters outside ASCII match only
//! with the same case.

#![cfg_attr(not(test), no_std)]
#![allow(async_fn_in_trait)]

mod adapters;
mod alloc;
mod block;
mod create;
mod dir;
mod error;
mod file;
mod io;
mod partition;
mod volume;

pub use adapters::{CardFs, CardHooks, FileStore, RawStore};
pub use block::{BlockDevice, SECTOR_SIZE};
pub use create::Created;
pub use dir::{Attributes, Dir, DirEntry, DirIter, NAME_BUF_LEN};
pub use error::Error;
pub use file::{Extent, File};
pub use partition::{Partition, Scheme};
pub use volume::{FsType, Volume};
