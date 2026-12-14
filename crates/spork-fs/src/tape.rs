//! The tape personality's view of the card (TAP-30 to TAP-37): tape image
//! files that grow as data is appended and are cut at the head, and the
//! tape files of a tape, a single image file or a folder.

use heapless::Vec;
use spork_disk::{ImageStore, StoreError};
use spork_tape::{FolderError, NAME_MAX, TapeFolder, TapeImage};

use crate::block::BlockDevice;
use crate::dir::DirEntry;
use crate::error::Error;
use crate::file::File;
use crate::volume::Volume;

/// Longest folder path of a folder tape.
pub const TAPE_PATH_MAX: usize = 128;

/// A tape image file on the card, mapped to at most `N` extents.
pub struct TapeFileStore<D: BlockDevice, const N: usize> {
    dev: D,
    vol: Volume,
    entry: DirEntry,
    file: File<N>,
}

impl<D: BlockDevice, const N: usize> TapeFileStore<D, N> {
    /// Opens the file `entry` describes.
    pub async fn open(vol: &Volume, mut dev: D, entry: DirEntry) -> Result<Self, Error<D::Error>> {
        let file = File::open(vol, &mut dev, &entry).await?;
        Ok(TapeFileStore {
            dev,
            vol: *vol,
            entry,
            file,
        })
    }

    pub fn file(&self) -> &File<N> {
        &self.file
    }

    pub fn entry(&self) -> &DirEntry {
        &self.entry
    }

    /// Grows the file to `size` without writing: the clusters added hold
    /// what the card had there until they are written.
    pub async fn reserve(&mut self, size: u64) -> Result<(), Error<D::Error>> {
        if size <= self.entry.size {
            return Ok(());
        }
        self.file
            .grow(&self.vol, &mut self.dev, &mut self.entry, size)
            .await
    }

    /// Ends a file written in place: the clusters behind `len` are freed
    /// and the directory entry records `len`, also when the card held
    /// another size meanwhile ([`Volume::record_size`]).
    pub async fn finish(&mut self, len: u64) -> Result<(), Error<D::Error>> {
        if len < self.entry.size {
            self.resize(len).await?;
        }
        self.vol
            .record_size(&mut self.dev, &self.entry, self.entry.size)
            .await
    }

    /// Sets the file's size and maps it again.
    async fn resize(&mut self, size: u64) -> Result<(), Error<D::Error>> {
        let r = self
            .vol
            .set_size(&mut self.dev, &mut self.entry, size)
            .await;
        // The entry holds what the card has, also after a failure.
        self.file = File::open(&self.vol, &mut self.dev, &self.entry).await?;
        r
    }
}

impl<D: BlockDevice, const N: usize> ImageStore for TapeFileStore<D, N> {
    fn size(&self) -> u64 {
        self.entry.size
    }

    fn read_only(&self) -> bool {
        self.file.read_only()
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        self.file
            .read(&mut self.dev, offset, buf)
            .await
            .map_err(|e| match e {
                Error::OutOfRange => StoreError::Seek,
                _ => StoreError::Read,
            })
    }

    /// Writes `data` at `offset`; a write reaching beyond the end grows
    /// the file first and fills a gap behind the old end with zeros.
    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        let end = offset
            .checked_add(data.len() as u64)
            .ok_or(StoreError::Seek)?;
        let old = self.entry.size;
        if end > old {
            if self.read_only() {
                return Err(StoreError::Write);
            }
            self.file
                .grow(&self.vol, &mut self.dev, &mut self.entry, end)
                .await
                .map_err(|_| StoreError::Write)?;
            let mut at = old;
            let zeros = [0u8; 512];
            while at < offset {
                let n = (offset - at).min(zeros.len() as u64) as usize;
                self.file
                    .write(&mut self.dev, at, &zeros[..n])
                    .await
                    .map_err(|_| StoreError::Write)?;
                at += n as u64;
            }
        }
        self.file
            .write(&mut self.dev, offset, data)
            .await
            .map_err(|_| StoreError::Write)
    }

    async fn flush(&mut self) -> Result<(), StoreError> {
        self.dev.flush().await.map_err(|_| StoreError::Write)
    }
}

impl<D: BlockDevice, const N: usize> TapeImage for TapeFileStore<D, N> {
    async fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        if len >= self.entry.size {
            return Ok(());
        }
        self.resize(len).await.map_err(|_| StoreError::Write)
    }
}

/// The tape files of a tape on the card: one image file, or a folder of
/// up to `FILES` tape files (TAP-30), each mapped to at most `N` extents
/// when open.
pub struct CardTape<D: BlockDevice, const N: usize, const FILES: usize> {
    dev: D,
    vol: Volume,
    folder: Option<Vec<u8, TAPE_PATH_MAX>>,
    /// The tape files in tape order.
    files: Vec<DirEntry, FILES>,
    last_name: Vec<u8, NAME_MAX>,
}

/// Lower-case ASCII order of names (TAP-30).
fn name_cmp(a: &[u8], b: &[u8]) -> core::cmp::Ordering {
    a.iter()
        .map(u8::to_ascii_lowercase)
        .cmp(b.iter().map(u8::to_ascii_lowercase))
}

/// A regular file of a folder tape: not hidden, its name starting with a
/// letter or digit (TAP-30); a character outside ASCII counts as a letter.
fn is_tape_file(e: &DirEntry, name: &[u8]) -> bool {
    !e.attributes.is_dir()
        && !e.attributes.hidden()
        && name
            .first()
            .is_some_and(|&b| b >= 0x80 || b.is_ascii_alphanumeric())
}

impl<D: BlockDevice, const N: usize, const FILES: usize> CardTape<D, N, FILES> {
    /// A tape of the single image file `entry`.
    pub fn single(vol: &Volume, dev: D, entry: DirEntry) -> Self {
        let mut files = Vec::new();
        let _ = files.push(entry);
        CardTape {
            dev,
            vol: *vol,
            folder: None,
            files,
            last_name: Vec::new(),
        }
    }

    /// The folder tape at `path`: its tape files ordered by
    /// case-insensitive name. [`Error::TooFragmented`] with the count when
    /// it holds more than `FILES` tape files.
    pub async fn folder(vol: &Volume, mut dev: D, path: &[u8]) -> Result<Self, Error<D::Error>> {
        let folder = Vec::from_slice(path).map_err(|_| Error::NameTooLong)?;
        let dir = vol.open_dir(&mut dev, path).await?;
        let mut files = Vec::new();
        // Selection by repeated passes keeps two names in memory: the
        // last one taken and the best candidate of this pass.
        let mut last: Vec<u8, NAME_MAX> = Vec::new();
        let mut taken = 0u32;
        loop {
            let mut best: Option<(DirEntry, Vec<u8, NAME_MAX>)> = None;
            let mut it = dir.iter();
            let mut name = [0u8; NAME_MAX];
            loop {
                let e = match it.next(vol, &mut dev, &mut name).await {
                    Ok(Some(e)) => e,
                    Ok(None) => break,
                    Err(Error::NameTooLong) => continue,
                    Err(e) => return Err(e),
                };
                let n = &name[..e.name_len];
                if !is_tape_file(&e, n)
                    || (taken > 0 && name_cmp(n, &last).is_le())
                    || best.as_ref().is_some_and(|(_, b)| name_cmp(n, b).is_ge())
                {
                    continue;
                }
                best = Some((e, Vec::from_slice(n).unwrap_or_default()));
            }
            let Some((e, n)) = best else { break };
            taken += 1;
            // Beyond `FILES`, the files are only counted for the error.
            let _ = files.push(e);
            last = n;
        }
        if taken as usize > FILES {
            return Err(Error::TooFragmented { fragments: taken });
        }
        Ok(CardTape {
            dev,
            vol: *vol,
            folder: Some(folder),
            files,
            last_name: last,
        })
    }
}

impl<D: BlockDevice + Clone, const N: usize, const FILES: usize> TapeFolder
    for CardTape<D, N, FILES>
{
    type File = TapeFileStore<D, N>;

    fn is_folder(&self) -> bool {
        self.folder.is_some()
    }

    fn count(&self) -> usize {
        self.files.len()
    }

    fn size(&self, index: usize) -> u64 {
        self.files.get(index).map_or(0, |e| e.size)
    }

    fn last_name(&self, out: &mut [u8; NAME_MAX]) -> usize {
        out[..self.last_name.len()].copy_from_slice(&self.last_name);
        self.last_name.len()
    }

    async fn open(&mut self, index: usize) -> Result<Self::File, FolderError> {
        let entry = *self.files.get(index).ok_or(FolderError::Open)?;
        TapeFileStore::open(&self.vol, self.dev.clone(), entry)
            .await
            .map_err(|_| FolderError::Open)
    }

    async fn close(&mut self, index: usize, file: Self::File) {
        if let Some(e) = self.files.get_mut(index) {
            *e = file.entry;
        }
    }

    async fn create(&mut self, name: &[u8]) -> Result<(), FolderError> {
        let Some(folder) = &self.folder else {
            return Err(FolderError::Create);
        };
        if self.files.is_full() || name.len() > NAME_MAX {
            return Err(FolderError::Create);
        }
        let created = self
            .vol
            .create_file(&mut self.dev, folder, name, 0)
            .await
            .map_err(|_| FolderError::Create)?;
        let _ = self.files.push(created.entry);
        self.last_name.clear();
        let _ = self.last_name.extend_from_slice(name);
        Ok(())
    }

    async fn remove_after(&mut self, index: usize) -> Result<(), FolderError> {
        while self.files.len() > index + 1 {
            let e = self.files[self.files.len() - 1];
            self.vol
                .remove_entry(&mut self.dev, &e)
                .await
                .map_err(|_| FolderError::Create)?;
            self.files.pop();
            if let Some(last) = self.files.last().copied() {
                self.last_name = self.name_of(&last).await.ok_or(FolderError::Open)?;
            }
        }
        Ok(())
    }
}

impl<D: BlockDevice, const N: usize, const FILES: usize> CardTape<D, N, FILES> {
    /// The name of the tape file `e` in the folder.
    async fn name_of(&mut self, e: &DirEntry) -> Option<Vec<u8, NAME_MAX>> {
        let dir = self
            .vol
            .open_dir(&mut self.dev, self.folder.as_ref()?)
            .await
            .ok()?;
        let mut it = dir.iter();
        let mut name = [0u8; NAME_MAX];
        loop {
            match it.next(&self.vol, &mut self.dev, &mut name).await {
                Ok(Some(f)) if f.loc == e.loc => return Vec::from_slice(&name[..f.name_len]).ok(),
                Ok(Some(_)) | Err(Error::NameTooLong) => {}
                _ => return None,
            }
        }
    }
}
