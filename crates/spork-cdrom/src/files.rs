//! The data files of a mounted CD and the disc description the unit
//! mounts.

use spork_disk::{ImageStore, StoreError};

use crate::cue::CueSheet;

/// The data files of one CD: a single image (`.iso`, `.bin`), or the
/// files a cue sheet references, numbered in `FILE` statement order
/// (CDR-3).
///
/// The unit keeps one file open at a time and returns it with
/// [`CdFiles::close`] before opening another.
pub trait CdFiles {
    type File: ImageStore;

    /// Size in bytes of file `index`.
    fn size(&self, index: usize) -> u64;

    async fn open(&mut self, index: usize) -> Result<Self::File, StoreError>;

    /// Returns file `index`, opened before.
    async fn close(&mut self, index: usize, file: Self::File);
}

/// A single image file as the only data file of a CD.
pub struct SingleImage<S> {
    file: Option<S>,
    size: u64,
}

impl<S: ImageStore> SingleImage<S> {
    pub fn new(file: S) -> Self {
        let size = file.size();
        Self {
            file: Some(file),
            size,
        }
    }

    /// The image, when the unit does not hold it open.
    pub fn file(&self) -> Option<&S> {
        self.file.as_ref()
    }

    pub fn into_inner(self) -> Option<S> {
        self.file
    }
}

impl<S: ImageStore> CdFiles for SingleImage<S> {
    type File = S;

    fn size(&self, _index: usize) -> u64 {
        self.size
    }

    async fn open(&mut self, index: usize) -> Result<S, StoreError> {
        match index {
            0 => self.file.take().ok_or(StoreError::Read),
            _ => Err(StoreError::Read),
        }
    }

    async fn close(&mut self, _index: usize, file: S) {
        self.file = Some(file);
    }
}

/// How the sectors of a disc lie in its files.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum Layout {
    /// One data track of Mode 1 sectors of the current block size in file
    /// 0 (CDR-1, CDR-9).
    Plain,
    /// Tracks from a cue sheet (CDR-2 to CDR-8).
    Cue(CueSheet),
}

/// A CD for the unit to mount: its data files and their layout.
pub struct Disc<F> {
    pub files: F,
    pub layout: Layout,
}

impl<F: CdFiles> Disc<F> {
    /// An image without a cue sheet.
    pub fn plain(files: F) -> Self {
        Self {
            files,
            layout: Layout::Plain,
        }
    }

    /// The files of `sheet`.
    pub fn cue(files: F, sheet: CueSheet) -> Self {
        Self {
            files,
            layout: Layout::Cue(sheet),
        }
    }
}
