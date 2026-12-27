//! Images on the SD card: the shared card handle, the transfer buffer all
//! disks share, the image types, and loading `bluescsi.ini` and the
//! images at start-up (CFG-002, CFG-060).

use core::cell::RefCell;
use core::sync::atomic::{AtomicU32, Ordering};

use spork_disk::{Buffer, ImageStore, StoreError};
use spork_fs::{BlockDevice, FileStore, RawStore};
use spork_sd::{BusError, Error};

use crate::ram_image::RamImage;
use crate::sd_card::SdCard;
use crate::sdio::Sdio;

/// Extents a disk image file may have.
pub const EXTENTS: usize = 32;

/// The card slot: an initialized card, or the bus while no card answers.
pub enum CardState {
    Ready(SdCard<'static>),
    Absent(Option<Sdio<'static>>),
}

/// The card, shared by every image on it.
pub type SharedCard = RefCell<CardState>;

/// What image access reports while no card is in the slot.
const NO_CARD: spork_sd::Error = spork_sd::Error::Bus(spork_sd::BusError::Timeout);

/// A handle to the shared card. Images use the card one command at a
/// time, from the one task that runs the SCSI targets.
#[derive(Clone, Copy)]
pub struct SdHandle(pub &'static SharedCard);

impl BlockDevice for SdHandle {
    type Error = spork_sd::Error;

    fn sectors(&self) -> u64 {
        match &*self.0.borrow() {
            CardState::Ready(card) => card.sectors(),
            CardState::Absent(_) => 0,
        }
    }

    #[allow(
        clippy::await_holding_refcell_ref,
        reason = "one task uses the card, one command at a time"
    )]
    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Self::Error> {
        let _z = crate::profile::zone(crate::profile::Zone::CardRead);
        let r = match &mut *self.0.borrow_mut() {
            CardState::Ready(card) => card.read(lba, buf).await,
            CardState::Absent(_) => Err(NO_CARD),
        };
        if let Err(e) = r {
            crate::textlog::log_warn!(
                "SD read of {} sectors at {} failed: {:?}",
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
        let mut continued = false;
        let r = match &mut *self.0.borrow_mut() {
            CardState::Ready(card) => {
                continued = card.0.open_write() == Some(lba);
                // A write with a refused block is written once more, as a
                // new write (PLT-059).
                let mut repeated = false;
                loop {
                    let r = card.write(lba, data).await;
                    let Err(e @ Error::Bus(BusError::WriteRejected(_))) = r else {
                        break r;
                    };
                    if repeated {
                        break r;
                    }
                    repeated = true;
                    crate::textlog::log_warn!(
                        "SD write of {} sectors at {} repeated after {:?}",
                        data.len() / 512,
                        lba,
                        e
                    );
                }
            }
            CardState::Absent(_) => Err(NO_CARD),
        };
        if let Err(e) = r {
            // The error names the step that failed: the start command's
            // status, the block's DMA, the CRC status token, the busy wait.
            crate::textlog::log_warn!(
                "SD write of {} sectors at {} ({}) failed: {:?}",
                data.len() / 512,
                lba,
                if continued {
                    "continuing the open write"
                } else {
                    "new write"
                },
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
        let r = match &mut *self.0.borrow_mut() {
            CardState::Ready(card) => card.flush().await,
            CardState::Absent(_) => Err(NO_CARD),
        };
        if let Err(e) = r {
            crate::textlog::log_warn!("SD flush failed: {:?}", e);
        }
        r
    }
}

/// Bytes the disks move per data phase call: large pieces keep the bus
/// streaming across the calls.
#[cfg(feature = "rp2040")]
pub const TRANSFER: usize = 16384;
#[cfg(feature = "rp2350")]
pub const TRANSFER: usize = 32768;

/// The buffers that are idle while the bus is free, in one region: the
/// PHY's chunk buffers, then the disks' transfer buffer. Between commands
/// (start-up, card insertion) the whole region is scratch space: the ini
/// text and the stack of settings and discovery.
const CHUNK_BYTES: usize = core::mem::size_of::<crate::phy::ChunkBuffers>();
pub const SCRATCH: usize = CHUNK_BYTES + TRANSFER;

static mut IDLE: [u32; SCRATCH / 4] = [0; SCRATCH / 4];

fn idle() -> *mut u8 {
    (&raw mut IDLE).cast::<u8>()
}

/// The idle buffers' start and length, for the firmware update's
/// installer once the bus has stopped for good (PLT-115).
pub fn idle_region() -> (*mut u8, usize) {
    (idle(), SCRATCH)
}

/// A place for a `T` at the first aligned byte of `buf`, and the bytes
/// after it; `None` when `buf` is too short. For work areas in the idle
/// region, which keep large values out of the stack frames (SCF-91).
pub fn carve<T>(buf: &mut [u8]) -> Option<(*mut T, &mut [u8])> {
    let at = buf.as_ptr().align_offset(core::mem::align_of::<T>());
    let end = at.checked_add(core::mem::size_of::<T>())?;
    if end > buf.len() {
        return None;
    }
    let (head, rest) = buf.split_at_mut(end);
    Some((head[at..].as_mut_ptr().cast::<T>(), rest))
}

/// The PHY's chunk buffers at the start of the idle region.
///
/// # Safety
///
/// Called once; the PHY uses them only while a bus phase runs.
pub unsafe fn phy_words() -> crate::phy::Words {
    // SAFETY: the region starts with room for the chunk buffers, aligned
    // for words; the caller hands them to the PHY alone.
    unsafe {
        crate::phy::Words::new(core::ptr::NonNull::new_unchecked(
            idle().cast::<crate::phy::ChunkBuffers>(),
        ))
    }
}

/// Counts the borrows of the transfer buffer: a disk keeps read-ahead data
/// in it while the count stays at the value of its own last borrow
/// (DSK-99). Only the targets task borrows the buffer.
static GENERATION: AtomicU32 = AtomicU32::new(0);

/// Counts one more borrow of the transfer buffer.
fn borrowed() {
    GENERATION.store(
        GENERATION.load(Ordering::Relaxed).wrapping_add(1),
        Ordering::Relaxed,
    );
}

/// The transfer buffer of all disks and tapes.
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
    /// The whole idle region (PHY chunk buffers and transfer buffer) as
    /// scratch space between commands.
    ///
    /// # Safety
    ///
    /// No disk runs a command and the PHY runs no bus phase while the
    /// returned slice is in use.
    pub unsafe fn scratch() -> &'static mut [u8] {
        borrowed();
        // SAFETY: the caller keeps the disks idle (see above).
        unsafe { core::slice::from_raw_parts_mut(idle(), SCRATCH) }
    }
}

impl SharedBuffer {
    /// The disks' transfer buffer as scratch space between commands; its
    /// read-ahead data is dropped.
    ///
    /// # Safety
    ///
    /// No disk runs a command while the returned slice is in use.
    pub unsafe fn transfer_scratch() -> &'static mut [u8] {
        borrowed();
        // SAFETY: the caller keeps the disks idle (see above).
        unsafe { core::slice::from_raw_parts_mut(idle().add(CHUNK_BYTES), TRANSFER) }
    }
}

impl SharedBuffer {
    /// The PHY's chunk buffers as scratch space while no bus phase runs;
    /// the transfer buffer behind them keeps its contents.
    ///
    /// # Safety
    ///
    /// The PHY runs no bus phase while the returned slice is in use.
    pub unsafe fn chunk_scratch() -> &'static mut [u8] {
        // SAFETY: the caller keeps the PHY idle (see above).
        unsafe { core::slice::from_raw_parts_mut(idle(), CHUNK_BYTES) }
    }
}

impl Buffer for SharedBuffer {
    fn bytes(&mut self) -> &mut [u8] {
        borrowed();
        // SAFETY: commands run one at a time (see `new`), so only the disk
        // running a command holds this reference.
        unsafe { core::slice::from_raw_parts_mut(idle().add(CHUNK_BYTES), TRANSFER) }
    }

    fn generation(&self) -> u32 {
        GENERATION.load(Ordering::Relaxed)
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
    /// Card sectors; `true` refuses writes.
    Raw(RawStore<SdHandle>, bool),
    /// The ROM drive in the flash (DSK-45).
    Rom(crate::romdrive::RomImage),
    /// A dynamic VHD, read through its block table (DSK-36b).
    Vhd(spork_disk::vhd::DynamicVhd<FileStore<SdHandle, EXTENTS>>),
    /// An image with its overlay (DSK-100).
    Overlay(crate::overlays::OverlayImage),
    /// An image whose overlay cannot be used: write-protected (DSK-103).
    Protected(crate::overlays::Base),
}

impl ImageStore for Image {
    fn size(&self) -> u64 {
        match self {
            Image::Ram(i) => i.size(),
            Image::File(i) => i.size(),
            Image::Raw(i, _) => i.size(),
            Image::Rom(i) => i.size(),
            Image::Vhd(i) => i.size(),
            Image::Overlay(i) => i.get().size(),
            Image::Protected(i) => i.size(),
        }
    }

    fn read_only(&self) -> bool {
        match self {
            Image::Ram(i) => i.read_only(),
            Image::File(i) => i.read_only(),
            Image::Raw(i, ro) => *ro || i.read_only(),
            Image::Rom(i) => i.read_only(),
            Image::Vhd(i) => i.read_only(),
            Image::Overlay(_) => false,
            Image::Protected(_) => true,
        }
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        let _z = crate::profile::zone(crate::profile::Zone::ImageRead);
        match self {
            Image::Ram(i) => i.read(offset, buf).await,
            Image::File(i) => i.read(offset, buf).await,
            Image::Raw(i, _) => i.read(offset, buf).await,
            Image::Rom(i) => i.read(offset, buf).await,
            // Out of line: its code stays in the flash on the RP2350
            // (memory/rp2350.x), next to the hot paths' RAM code.
            Image::Vhd(i) => crate::OutOfLine::new(i.read(offset, buf)).await,
            Image::Overlay(i) => crate::OutOfLine::new(i.overlay().read(offset, buf)).await,
            Image::Protected(i) => crate::OutOfLine::new(i.read(offset, buf)).await,
        }
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        match self {
            Image::Ram(i) => i.write(offset, data).await,
            Image::File(i) => i.write(offset, data).await,
            Image::Raw(i, _) => i.write(offset, data).await,
            Image::Rom(i) => i.write(offset, data).await,
            Image::Vhd(i) => i.write(offset, data).await,
            Image::Overlay(i) => crate::OutOfLine::new(i.overlay().write(offset, data)).await,
            Image::Protected(_) => Err(StoreError::Write),
        }
    }

    /// DSK-99b: plain files fill the buffer from the card in its order;
    /// overlays and VHD images patch it afterwards, and the RAM and ROM
    /// drives have nothing to wait for.
    fn read_progress(&self) -> Option<&'static core::sync::atomic::AtomicUsize> {
        match self {
            Image::File(_) | Image::Raw(..) => Some(&crate::sdio::READ_MARK),
            _ => None,
        }
    }

    async fn flush(&mut self) -> Result<(), StoreError> {
        match self {
            Image::Ram(i) => i.flush().await,
            Image::File(i) => i.flush().await,
            Image::Raw(i, _) => i.flush().await,
            Image::Rom(i) => i.flush().await,
            Image::Vhd(i) => i.flush().await,
            Image::Overlay(i) => crate::OutOfLine::new(i.overlay().flush()).await,
            Image::Protected(i) => crate::OutOfLine::new(i.flush()).await,
        }
    }
}
