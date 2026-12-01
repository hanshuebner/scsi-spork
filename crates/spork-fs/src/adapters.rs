//! Adapters to image discovery (`spork_config::discovery::Fs`) and to the
//! disk personality (`spork_disk::ImageStore`).

use heapless::Vec;
use spork_config::discovery::{EntryInfo, Fs, NotFound, PATH_MAX};
use spork_config::image_name::CreateCommand;
use spork_disk::{ImageStore, StoreError};

use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::dir::{DirIter, NAME_BUF_LEN};
use crate::error::Error;
use crate::file::File;
use crate::io::{self, SectorMap};
use crate::volume::Volume;

/// Directory positions kept between [`Fs::entry`] calls: discovery walks
/// one directory while it looks into another (a `.cue` check).
const CURSORS: usize = 2;

struct Cursor {
    dir: Vec<u8, PATH_MAX>,
    /// Index of the entry `iter` returns next.
    next: usize,
    iter: DirIter,
    /// Use stamp for replacing the least recently used cursor.
    used: u32,
}

/// A mounted volume as image discovery reads it.
///
/// [`Fs::entry`] runs the directory read to completion with
/// `embassy_futures::block_on`, so discovery, which is synchronous, polls
/// the device driver's futures in a loop. Consecutive indices of one
/// directory continue from a kept position, so a listing reads each
/// directory sector once.
///
/// Files are not created or deleted: [`Fs::create_image`] returns `false`
/// (discovery logs the create command as failed) and [`Fs::clear_rom`]
/// leaves the `CLEAR_ROM` file in place and only records the request,
/// which [`CardFs::clear_rom_requested`] reports so the caller erases the
/// ROM drive header.
pub struct CardFs<D: BlockDevice> {
    dev: D,
    vol: Volume,
    cursors: [Option<Cursor>; CURSORS],
    stamp: u32,
    clear_rom: bool,
}

impl<D: BlockDevice> CardFs<D> {
    pub fn new(dev: D, vol: Volume) -> Self {
        CardFs {
            dev,
            vol,
            cursors: [const { None }; CURSORS],
            stamp: 0,
            clear_rom: false,
        }
    }

    pub fn volume(&self) -> &Volume {
        &self.vol
    }

    pub fn device(&mut self) -> &mut D {
        &mut self.dev
    }

    pub fn into_inner(self) -> D {
        self.dev
    }

    /// Discovery found a `CLEAR_ROM` file (CFG-071).
    pub fn clear_rom_requested(&self) -> bool {
        self.clear_rom
    }

    async fn entry_async(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut spork_config::discovery::Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        self.stamp = self.stamp.wrapping_add(1);
        let found = self.cursors.iter().position(|c| {
            c.as_ref()
                .is_some_and(|c| c.next == index && c.dir.as_slice() == dir)
        });
        let slot = match found {
            Some(slot) => slot,
            None => {
                let d = self
                    .vol
                    .open_dir(&mut self.dev, dir)
                    .await
                    .map_err(|_| NotFound)?;
                let mut cursor = Cursor {
                    dir: Vec::from_slice(dir).unwrap_or_default(),
                    next: 0,
                    iter: d.iter(),
                    used: 0,
                };
                while cursor.next < index {
                    if step(&self.vol, &mut self.dev, &mut cursor, name)
                        .await
                        .is_none()
                    {
                        return Ok(None);
                    }
                }
                let slot = (0..CURSORS)
                    .min_by_key(|&i| self.cursors[i].as_ref().map_or(0, |c| c.used))
                    .unwrap_or(0);
                // A directory path longer than the cursor's path buffer is
                // read without a kept position.
                if cursor.dir.as_slice() != dir {
                    return Ok(step(&self.vol, &mut self.dev, &mut cursor, name).await);
                }
                self.cursors[slot] = Some(cursor);
                slot
            }
        };
        let Some(cursor) = self.cursors[slot].as_mut() else {
            return Ok(None);
        };
        cursor.used = self.stamp;
        Ok(step(&self.vol, &mut self.dev, cursor, name).await)
    }
}

/// The next entry of `cursor` whose name fits `name` (255 bytes); a
/// device error ends the listing.
async fn step<D: BlockDevice>(
    vol: &Volume,
    dev: &mut D,
    cursor: &mut Cursor,
    name: &mut spork_config::discovery::Name,
) -> Option<EntryInfo> {
    let mut buf = [0u8; NAME_BUF_LEN];
    loop {
        match cursor.iter.next(vol, dev, &mut buf).await {
            Ok(Some(e)) => {
                name.clear();
                if name.extend_from_slice(&buf[..e.name_len]).is_err() {
                    continue;
                }
                cursor.next += 1;
                return Some(EntryInfo {
                    is_dir: e.attributes.is_dir(),
                    hidden: e.attributes.hidden(),
                    size: e.size,
                });
            }
            Err(Error::NameTooLong) => {}
            Ok(None) | Err(_) => return None,
        }
    }
}

impl<D: BlockDevice> Fs for CardFs<D> {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut spork_config::discovery::Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        embassy_futures::block_on(self.entry_async(dir, index, name))
    }

    fn create_image(&mut self, _dir: &[u8], _command: &[u8], _cmd: &CreateCommand<'_>) -> bool {
        false
    }

    fn clear_rom(&mut self, _path: &[u8]) {
        self.clear_rom = true;
    }
}

/// An image file as the disk personality's store. `read_only` comes from
/// the file's read-only attribute (CFG-080).
pub struct FileStore<D: BlockDevice, const N: usize> {
    dev: D,
    file: File<N>,
    size: u64,
}

impl<D: BlockDevice, const N: usize> FileStore<D, N> {
    pub fn new(dev: D, file: File<N>) -> Self {
        let size = file.size();
        FileStore { dev, file, size }
    }

    /// Limits the store to the first `size` bytes of the file, as for the
    /// data area of a VHD (DSK-37).
    pub fn with_size(mut self, size: u64) -> Self {
        self.size = size.min(self.file.size());
        self
    }

    pub fn file(&self) -> &File<N> {
        &self.file
    }

    pub fn into_inner(self) -> (D, File<N>) {
        (self.dev, self.file)
    }
}

fn in_range(offset: u64, len: usize, size: u64) -> bool {
    offset
        .checked_add(len as u64)
        .is_some_and(|end| end <= size)
}

impl<D: BlockDevice, const N: usize> ImageStore for FileStore<D, N> {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_only(&self) -> bool {
        self.file.read_only()
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        if !in_range(offset, buf.len(), self.size) {
            return Err(StoreError::Seek);
        }
        self.file
            .read(&mut self.dev, offset, buf)
            .await
            .map_err(|_| StoreError::Read)
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        if !in_range(offset, data.len(), self.size) {
            return Err(StoreError::Seek);
        }
        self.file
            .write(&mut self.dev, offset, data)
            .await
            .map_err(|_| StoreError::Write)
    }
}

/// A range of device sectors as an image (`RAW:<first>:<last>`, CFG-085,
/// and the RAW fallback of CFG-110).
pub struct RawStore<D: BlockDevice> {
    dev: D,
    first: u64,
    sectors: u64,
    clamped: bool,
}

impl<D: BlockDevice> RawStore<D> {
    /// Sectors `first` to `last` inclusive, with `last` clamped to the
    /// device (CFG-085).
    pub fn new(dev: D, first: u64, last: u64) -> Self {
        let total = dev.sectors();
        let end = last.saturating_add(1);
        let clamped = end > total;
        let end = end.min(total);
        RawStore {
            dev,
            first,
            sectors: end.saturating_sub(first),
            clamped,
        }
    }

    /// `last` lay beyond the device and was clamped (CFG-085 log line).
    pub fn clamped(&self) -> bool {
        self.clamped
    }

    /// First device sector and length in sectors.
    pub fn range(&self) -> (u64, u64) {
        (self.first, self.sectors)
    }

    pub fn into_inner(self) -> D {
        self.dev
    }
}

struct Range {
    first: u64,
    sectors: u64,
}

impl SectorMap for Range {
    fn locate(&self, sector: u64) -> Option<(u64, u64)> {
        (sector < self.sectors).then(|| (self.first + sector, self.sectors - sector))
    }
}

impl<D: BlockDevice> ImageStore for RawStore<D> {
    fn size(&self) -> u64 {
        self.sectors * SECTOR_SIZE as u64
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        if !in_range(offset, buf.len(), self.size()) {
            return Err(StoreError::Seek);
        }
        let map = Range {
            first: self.first,
            sectors: self.sectors,
        };
        io::read(&mut self.dev, &map, offset, buf)
            .await
            .map_err(|_| StoreError::Read)
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        if !in_range(offset, data.len(), self.size()) {
            return Err(StoreError::Seek);
        }
        let map = Range {
            first: self.first,
            sectors: self.sectors,
        };
        io::write(&mut self.dev, &map, offset, data)
            .await
            .map_err(|_| StoreError::Write)
    }
}
