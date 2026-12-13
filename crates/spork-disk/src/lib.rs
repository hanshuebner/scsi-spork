//! Direct-access device personality (`docs/requirements/block-and-optical.md`
//! sections 1–8): fixed disk, removable disk, floppy, magneto-optical and
//! Iomega Zip 100 on top of an [`ImageStore`].
//!
//! The crate also holds the pure parts of image handling: geometry
//! (DSK-48 to DSK-52), VHD footer validation (DSK-35 to DSK-39) and the Mac
//! image check (DSK-47).

#![no_std]
#![allow(async_fn_in_trait)]

pub mod disk;
pub mod eject;
pub mod geometry;
pub mod mac;
pub mod overlay;
pub mod sasi;
pub mod store;
pub mod vhd;

pub use disk::{Buffer, Disk, DiskConfig, Events, PREFETCH_MAX, out_of_range, rel_adr};
pub use geometry::{FloppyFormat, Geometry};
pub use sasi::{HostGeometry, SasiController};
pub use store::{Delay, ImageStore, NoDelay, StoreError};
