//! The block device a volume lives on.

/// Sector size of the device and of every supported volume.
pub const SECTOR_SIZE: usize = 512;

/// A device of 512-byte sectors, such as an SD card.
///
/// `read` and `write` move whole sectors: the buffer length is a multiple
/// of [`SECTOR_SIZE`], and one call covers as many consecutive sectors as
/// the buffer holds. File reads and writes pass large aligned transfers in
/// one call, so the driver can issue multi-block commands (PLT-060). The
/// buffer may start at any address: a file written at arbitrary byte
/// offsets (tape record images) passes slices of the caller's buffer.
pub trait BlockDevice {
    /// Driver error, reported unchanged inside [`crate::Error::Device`].
    type Error: Copy + core::fmt::Debug;

    /// Number of sectors.
    fn sectors(&self) -> u64;

    /// Reads `buf.len() / 512` sectors starting at `lba`.
    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Self::Error>;

    /// Writes `data.len() / 512` sectors starting at `lba`.
    async fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), Self::Error>;

    /// Completes the writes so far; a device may hold a transfer open
    /// across consecutive writes until this.
    async fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl<T: BlockDevice> BlockDevice for &mut T {
    type Error = T::Error;

    fn sectors(&self) -> u64 {
        T::sectors(self)
    }

    async fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), Self::Error> {
        T::read(self, lba, buf).await
    }

    async fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), Self::Error> {
        T::write(self, lba, data).await
    }

    async fn flush(&mut self) -> Result<(), Self::Error> {
        T::flush(self).await
    }
}
