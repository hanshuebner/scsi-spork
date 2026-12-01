//! Images on the SD card: the shared card handle, the transfer buffer all
//! disks share, the image types, and loading `bluescsi.ini` and the
//! images at start-up (CFG-002, CFG-060).

use core::cell::RefCell;

use spork_disk::{Buffer, ImageStore, StoreError};
use spork_fs::{BlockDevice, FileStore, RawStore};

use crate::ram_image::RamImage;
use crate::sd_card::SdCard;

/// Extents a disk image file may have.
pub const EXTENTS: usize = 32;

/// The card, shared by every image on it.
pub type SharedCard = RefCell<SdCard<'static>>;

/// A handle to the shared card. Images use the card one command at a
/// time, from the one task that runs the SCSI targets.
#[derive(Clone, Copy)]
pub struct SdHandle(pub &'static SharedCard);

impl BlockDevice for SdHandle {
    type Error = spork_sd::Error;

    fn sectors(&self) -> u64 {
        self.0.borrow().sectors()
    }

    #[allow(
        clippy::await_holding_refcell_ref,
        reason = "one task uses the card, one command at a time"
    )]
    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Self::Error> {
        let r = self.0.borrow_mut().read(lba, buf).await;
        if let Err(e) = r {
            defmt::warn!(
                "SD read of {} sectors at {} failed: {}",
                buf.len() / 512,
                lba,
                e
            );
        }
        r
    }

    #[allow(
        clippy::await_holding_refcell_ref,
        reason = "one task uses the card, one command at a time"
    )]
    async fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), Self::Error> {
        let r = self.0.borrow_mut().write(lba, data).await;
        if let Err(e) = r {
            defmt::warn!(
                "SD write of {} sectors at {} failed: {}",
                data.len() / 512,
                lba,
                e
            );
        }
        r
    }

    #[allow(
        clippy::await_holding_refcell_ref,
        reason = "one task uses the card, one command at a time"
    )]
    async fn flush(&mut self) -> Result<(), Self::Error> {
        let r = self.0.borrow_mut().flush().await;
        if let Err(e) = r {
            defmt::warn!("SD flush failed: {}", e);
        }
        r
    }
}

/// Bytes the disks move per data phase call: large pieces keep the bus
/// streaming across the calls.
#[cfg(feature = "rp2040")]
pub const TRANSFER: usize = 8192;
#[cfg(feature = "rp2350")]
pub const TRANSFER: usize = 32768;

static mut TRANSFER_BUF: [u8; TRANSFER] = [0; TRANSFER];

/// The transfer buffer of all disks.
pub struct SharedBuffer(());

impl SharedBuffer {
    /// # Safety
    ///
    /// The disks holding these handles run their commands one at a time.
    pub unsafe fn new() -> Self {
        SharedBuffer(())
    }
}

impl SharedBuffer {
    /// The transfer buffer as scratch space at start-up.
    ///
    /// # Safety
    ///
    /// No disk runs a command while the returned slice is in use.
    pub unsafe fn scratch() -> &'static mut [u8] {
        // SAFETY: the caller keeps the disks idle (see above).
        unsafe { core::slice::from_raw_parts_mut((&raw mut TRANSFER_BUF).cast::<u8>(), TRANSFER) }
    }
}

impl Buffer for SharedBuffer {
    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: commands run one at a time (see `new`), so only the disk
        // running a command holds this reference.
        unsafe { core::slice::from_raw_parts_mut((&raw mut TRANSFER_BUF).cast::<u8>(), TRANSFER) }
    }
}

/// The image behind a disk.
#[allow(
    clippy::large_enum_variant,
    reason = "one image per target, in a static"
)]
pub enum Image {
    Ram(RamImage),
    File(FileStore<SdHandle, EXTENTS>),
    Raw(RawStore<SdHandle>),
}

impl ImageStore for Image {
    fn size(&self) -> u64 {
        match self {
            Image::Ram(i) => i.size(),
            Image::File(i) => i.size(),
            Image::Raw(i) => i.size(),
        }
    }

    fn read_only(&self) -> bool {
        match self {
            Image::Ram(i) => i.read_only(),
            Image::File(i) => i.read_only(),
            Image::Raw(i) => i.read_only(),
        }
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        match self {
            Image::Ram(i) => i.read(offset, buf).await,
            Image::File(i) => i.read(offset, buf).await,
            Image::Raw(i) => i.read(offset, buf).await,
        }
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        match self {
            Image::Ram(i) => i.write(offset, data).await,
            Image::File(i) => i.write(offset, data).await,
            Image::Raw(i) => i.write(offset, data).await,
        }
    }

    async fn flush(&mut self) -> Result<(), StoreError> {
        match self {
            Image::Ram(i) => i.flush().await,
            Image::File(i) => i.flush().await,
            Image::Raw(i) => i.flush().await,
        }
    }
}
