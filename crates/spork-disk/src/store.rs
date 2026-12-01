//! Image access and timing services the disk personality needs from the
//! platform.

/// Why an image access failed (DSK-58).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum StoreError {
    /// Positioning in the image failed.
    Seek,
    /// Reading failed.
    Read,
    /// Writing failed.
    Write,
}

/// The data of one mounted image, addressed in bytes.
///
/// Byte addressing lets block sizes below 512 and block sizes that are not
/// a power of two map onto the image without alignment assumptions (DSK-43,
/// DSK-62). Image formats with a header or footer present only their data
/// area: a VHD exposes the footer's current size from offset 0 (DSK-37).
pub trait ImageStore {
    /// Size of the image data in bytes.
    fn size(&self) -> u64;

    /// The image is write-protected: read-only file, ROM drive (DSK-42,
    /// DSK-63).
    fn read_only(&self) -> bool;

    /// Reads `buf.len()` bytes from `offset`.
    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError>;

    /// Writes `data` at `offset`.
    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError>;

    /// Completes the writes so far on the medium; a store may hold a
    /// transfer open across writes until this.
    async fn flush(&mut self) -> Result<(), StoreError> {
        Ok(())
    }
}

/// Waiting for the timing rules of DSK-61 and DSK-72.
pub trait Delay {
    async fn delay_us(&mut self, us: u32);
}

/// A [`Delay`] that returns at once, for hosts without timing needs.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoDelay;

impl Delay for NoDelay {
    async fn delay_us(&mut self, _us: u32) {}
}
