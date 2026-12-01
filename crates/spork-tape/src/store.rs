//! Image access the tape personality needs from the platform: tape image
//! files on top of [`ImageStore`], the folder of a folder tape, and the
//! disks of the same device that COPY transfers to and from.

use spork_disk::{ImageStore, StoreError};

/// Longest tape file name a folder tape accepts (FAT long file names).
pub const NAME_MAX: usize = 255;

/// A tape image file: a byte-addressed [`ImageStore`] that grows when data
/// is written at or beyond its end and that can be cut (TAP-35, TAP-44).
///
/// A write beyond the current end extends the file; the gap reads as zero.
pub trait TapeImage: ImageStore {
    /// Cuts the file to `len` bytes.
    async fn truncate(&mut self, len: u64) -> Result<(), StoreError>;

    /// Writes buffered data to the SD card (TAP-52, TAP-61).
    async fn flush(&mut self) -> Result<(), StoreError>;
}

/// Why a folder operation failed (TAP-36, TAP-37).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum FolderError {
    /// A tape file could not be found or opened.
    Open,
    /// A new tape file could not be created or a file not deleted.
    Create,
}

/// The tape files of a tape, in tape order.
///
/// A folder tape (TAP-30) holds one file per tape file, ordered by
/// case-insensitive name; [`SingleFile`] presents a single image file as a
/// tape with one tape file. The tape keeps one file open at a time and
/// returns it with [`TapeFolder::close`] before opening another, so the
/// folder sees every size change.
pub trait TapeFolder {
    type File: TapeImage;

    /// A folder tape: new tape files are created behind the last one
    /// (TAP-34) and filemarks beyond the first are stored as empty files
    /// (TAP-52).
    fn is_folder(&self) -> bool;

    /// Number of tape files.
    fn count(&self) -> usize;

    /// Size in bytes of tape file `index` while it is closed.
    fn size(&self, index: usize) -> u64;

    /// Writes the name of tape file `index` into `out` and returns its
    /// length.
    fn name(&self, index: usize, out: &mut [u8; NAME_MAX]) -> usize;

    async fn open(&mut self, index: usize) -> Result<Self::File, FolderError>;

    /// Returns tape file `index`, opened before.
    async fn close(&mut self, index: usize, file: Self::File);

    /// Creates an empty tape file named `name` behind the last one.
    async fn create(&mut self, name: &[u8]) -> Result<(), FolderError>;

    /// Deletes the tape files behind `index` (TAP-35).
    async fn remove_after(&mut self, index: usize) -> Result<(), FolderError>;
}

/// A single image file as a tape with one tape file.
pub struct SingleFile<S> {
    file: Option<S>,
    size: u64,
}

impl<S: TapeImage> SingleFile<S> {
    pub fn new(file: S) -> Self {
        let size = file.size();
        Self {
            file: Some(file),
            size,
        }
    }

    /// The image file, when the tape does not hold it open.
    pub fn file(&self) -> Option<&S> {
        self.file.as_ref()
    }

    pub fn into_inner(self) -> Option<S> {
        self.file
    }
}

impl<S: TapeImage> TapeFolder for SingleFile<S> {
    type File = S;

    fn is_folder(&self) -> bool {
        false
    }

    fn count(&self) -> usize {
        1
    }

    fn size(&self, _index: usize) -> u64 {
        self.file.as_ref().map_or(self.size, |f| f.size())
    }

    fn name(&self, _index: usize, _out: &mut [u8; NAME_MAX]) -> usize {
        0
    }

    async fn open(&mut self, index: usize) -> Result<S, FolderError> {
        match index {
            0 => self.file.take().ok_or(FolderError::Open),
            _ => Err(FolderError::Open),
        }
    }

    async fn close(&mut self, _index: usize, file: S) {
        self.size = file.size();
        self.file = Some(file);
    }

    async fn create(&mut self, _name: &[u8]) -> Result<(), FolderError> {
        Err(FolderError::Create)
    }

    async fn remove_after(&mut self, _index: usize) -> Result<(), FolderError> {
        Ok(())
    }
}

/// A disk of the same device as seen by COPY (TAP-83).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct CopyDisk {
    /// Live block size of the disk.
    pub block_size: u32,
    /// Capacity in blocks of `block_size`.
    pub blocks: u64,
    pub read_only: bool,
}

/// The other targets of this device, for COPY between a disk and the tape
/// (TAP-80 to TAP-87).
pub trait CopyPeers {
    /// The disk at SCSI ID `id`, LUN 0: a fixed, removable, optical,
    /// floppy, MO or Zip target with an open image; `None` otherwise.
    fn disk(&mut self, id: u8) -> Option<CopyDisk>;

    /// Reads from the image of the disk at `id`, byte-addressed.
    async fn read(&mut self, id: u8, offset: u64, buf: &mut [u8]) -> Result<(), StoreError>;

    /// Writes to the image of the disk at `id`, byte-addressed.
    async fn write(&mut self, id: u8, offset: u64, data: &[u8]) -> Result<(), StoreError>;

    /// Flushes the disk image after a copy onto it and invalidates the
    /// disk's read cache (TAP-86).
    async fn finish_write(&mut self, id: u8) -> Result<(), StoreError>;

    /// Called between the chunks of a copy, to service the watchdog
    /// (TAP-87).
    fn keep_alive(&mut self) {}
}

/// A device without disks: every COPY segment fails the address check.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoPeers;

impl CopyPeers for NoPeers {
    fn disk(&mut self, _id: u8) -> Option<CopyDisk> {
        None
    }

    async fn read(&mut self, _id: u8, _offset: u64, _buf: &mut [u8]) -> Result<(), StoreError> {
        Err(StoreError::Read)
    }

    async fn write(&mut self, _id: u8, _offset: u64, _data: &[u8]) -> Result<(), StoreError> {
        Err(StoreError::Write)
    }

    async fn finish_write(&mut self, _id: u8) -> Result<(), StoreError> {
        Ok(())
    }
}
