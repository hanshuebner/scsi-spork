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

/// What the firmware does around the file operations of [`CardFs`]: the
/// ROM drive header, and the LED, watchdog and log lines of image
/// creation (CFG-101). Every method has an empty default; `()` is the
/// hook set that does nothing.
pub trait CardHooks {
    /// Erases the ROM drive header; called before the `CLEAR_ROM` file is
    /// deleted (CFG-071).
    fn erase_rom_header(&mut self) {}

    /// Image `name` of `size` bytes is allocated in `fragments` runs of
    /// clusters (more than 1: the contiguous preallocation failed) and is
    /// about to be filled with zeros.
    fn create_started(&mut self, name: &[u8], size: u64, fragments: u32) {
        let _ = (name, size, fragments);
    }

    /// `done` of `size` bytes are zero filled; called after each device
    /// write, for the LED toggle and the watchdog.
    fn create_progress(&mut self, done: u64, size: u64) {
        let _ = (done, size);
    }

    /// Creating image `name` ended; on success the command file is gone.
    fn create_finished(&mut self, name: &[u8], ok: bool) {
        let _ = (name, ok);
    }

    /// Kiosk restore of `name` from `name.ori`, `size` bytes, begins
    /// (CFG-105). Each written piece then calls
    /// [`CardHooks::create_progress`], for the LED.
    fn kiosk_started(&mut self, name: &[u8], size: u64) {
        let _ = (name, size);
    }

    /// `done` of `size` bytes restored; called every 10 MB and at the end
    /// (CFG-105).
    fn kiosk_progress(&mut self, done: u64, size: u64) {
        let _ = (done, size);
    }

    /// The pause before a read of the restore is tried again (100 ms,
    /// CFG-105).
    fn kiosk_retry_wait(&mut self) {}

    /// The restore of `name` ended.
    fn kiosk_finished(&mut self, name: &[u8], ok: bool) {
        let _ = (name, ok);
    }
}

impl CardHooks for () {}

/// Longest image name a create command makes: a 255-byte name and `.bin`.
const TARGET_MAX: usize = 259;

/// A mounted volume as image discovery reads and changes it.
///
/// [`Fs::entry`] runs the directory read to completion with
/// `embassy_futures::block_on`, so discovery, which is synchronous, polls
/// the device driver's futures in a loop. Consecutive indices of one
/// directory continue from a kept position, so a listing reads each
/// directory sector once.
///
/// [`Fs::create_image`] creates the image (contiguous where possible),
/// fills it with zeros and deletes the command file (CFG-101).
/// [`Fs::clear_rom`] calls [`CardHooks::erase_rom_header`], deletes the
/// `CLEAR_ROM` file and records the request for
/// [`CardFs::clear_rom_requested`] (CFG-071).
pub struct CardFs<D: BlockDevice, H: CardHooks = ()> {
    pub(crate) dev: D,
    pub(crate) vol: Volume,
    cursors: [Option<Cursor>; CURSORS],
    stamp: u32,
    clear_rom: bool,
    pub(crate) hooks: H,
    pub(crate) fill: Option<&'static mut [u8]>,
}

impl<D: BlockDevice> CardFs<D> {
    pub fn new(dev: D, vol: Volume) -> Self {
        CardFs {
            dev,
            vol,
            cursors: [const { None }; CURSORS],
            stamp: 0,
            clear_rom: false,
            hooks: (),
            fill: None,
        }
    }
}

impl<D: BlockDevice, H: CardHooks> CardFs<D, H> {
    /// The same card with `hooks` for the file operations.
    pub fn with_hooks<H2: CardHooks>(self, hooks: H2) -> CardFs<D, H2> {
        CardFs {
            dev: self.dev,
            vol: self.vol,
            cursors: self.cursors,
            stamp: self.stamp,
            clear_rom: self.clear_rom,
            hooks,
            fill: self.fill,
        }
    }

    /// A buffer for writing zeros into new images; whole sectors of it go
    /// to the device per write, so a larger buffer means multi-block
    /// writes. Without it images are filled one sector per write.
    pub fn with_fill_buffer(mut self, buf: &'static mut [u8]) -> Self {
        self.fill = Some(buf);
        self
    }

    pub fn hooks(&mut self) -> &mut H {
        &mut self.hooks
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

    /// Moves the entry `from` to `to`, whose folder exists.
    #[inline(never)]
    fn move_entry(
        &mut self,
        from: &[u8],
        to: &[u8],
    ) -> Result<(), spork_config::mode_convert::IoError> {
        use spork_config::mode_convert::IoError;
        let (dir, name) = spork_config::discovery::split_path(to);
        let vol = self.vol;
        let r = embassy_futures::block_on(async {
            let e = vol
                .lookup(&mut self.dev, from)
                .await?
                .ok_or(Error::IsADirectory)?;
            vol.rename_entry(&mut self.dev, dir, &e, name).await?;
            self.dev.flush().await.map_err(Error::Device)
        });
        self.reset_cursors();
        r.map_err(|_| IoError)
    }

    /// Makes the folder `dir` when it does not exist, in a future of its
    /// own so a rename's frame stays small.
    #[inline(never)]
    fn make_missing_dir(&mut self, dir: &[u8]) -> Result<(), Error<D::Error>> {
        let vol = self.vol;
        embassy_futures::block_on(async {
            if matches!(vol.lookup(&mut self.dev, dir).await, Err(Error::NotFound)) {
                let (parent, folder) = spork_config::discovery::split_path(dir);
                vol.make_dir(&mut self.dev, parent, folder).await?;
            }
            Ok(())
        })
    }

    /// Forgets the kept directory positions after entries changed.
    pub(crate) fn reset_cursors(&mut self) {
        self.cursors = [const { None }; CURSORS];
    }

    /// Creates, zero fills and announces the image of a create command;
    /// `false` when the target exists or cannot be made.
    async fn create_async(&mut self, dir: &[u8], command: &[u8], cmd: &CreateCommand<'_>) -> bool {
        let mut target: Vec<u8, TARGET_MAX> = Vec::new();
        if target.extend_from_slice(cmd.name).is_err()
            || (cmd.add_bin && target.extend_from_slice(b".bin").is_err())
        {
            return false;
        }
        let vol = self.vol;
        let created = match vol.create_file(&mut self.dev, dir, &target, cmd.size).await {
            Ok(c) => c,
            Err(_) => return false,
        };
        self.reset_cursors();
        self.hooks
            .create_started(&target, cmd.size, created.fragments);
        let mut entry = created.entry;
        let mut sector = [0u8; SECTOR_SIZE];
        let buf: &mut [u8] = match self.fill.as_deref_mut() {
            Some(b) if b.len() >= SECTOR_SIZE => b,
            _ => &mut sector,
        };
        let hooks = &mut self.hooks;
        let size = cmd.size;
        let filled = vol
            .zero_fill(&mut self.dev, &mut entry, buf, |done| {
                hooks.create_progress(done, size)
            })
            .await;
        let ok = match filled {
            Ok(()) => {
                let mut path: Vec<u8, { PATH_MAX + TARGET_MAX + 1 }> = Vec::new();
                let _ = path.extend_from_slice(dir);
                let _ = path.push(b'/');
                path.extend_from_slice(command).is_ok()
                    && vol.remove(&mut self.dev, &path).await.is_ok()
            }
            Err(_) => {
                // A partly filled image goes, so the command runs again.
                let _ = vol.remove_entry(&mut self.dev, &entry).await;
                false
            }
        };
        self.hooks.create_finished(&target, ok);
        ok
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

impl<D: BlockDevice, H: CardHooks> Fs for CardFs<D, H> {
    fn entry(
        &mut self,
        dir: &[u8],
        index: usize,
        name: &mut spork_config::discovery::Name,
    ) -> Result<Option<EntryInfo>, NotFound> {
        embassy_futures::block_on(self.entry_async(dir, index, name))
    }

    fn create_image(&mut self, dir: &[u8], command: &[u8], cmd: &CreateCommand<'_>) -> bool {
        embassy_futures::block_on(self.create_async(dir, command, cmd))
    }

    fn clear_rom(&mut self, path: &[u8]) {
        self.hooks.erase_rom_header();
        let vol = self.vol;
        let _ = embassy_futures::block_on(vol.remove(&mut self.dev, path));
        self.reset_cursors();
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

    async fn flush(&mut self) -> Result<(), StoreError> {
        self.dev.flush().await.map_err(|_| StoreError::Write)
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

    async fn flush(&mut self) -> Result<(), StoreError> {
        self.dev.flush().await.map_err(|_| StoreError::Write)
    }
}

/// The file operations of a card conversion (SCF-85 to SCF-87): renames
/// of files and directories through [`Volume::rename_entry`], so an
/// interrupted rename leaves two names of the same data, and whole files
/// in a directory. Each runs to completion with `block_on`.
impl<D: BlockDevice, H: CardHooks> spork_config::mode_convert::Files for CardFs<D, H> {
    fn exists(&mut self, path: &[u8]) -> Result<bool, spork_config::mode_convert::IoError> {
        use spork_config::mode_convert::IoError;
        match embassy_futures::block_on(self.vol.lookup(&mut self.dev, path)) {
            Ok(Some(_)) => Ok(true),
            Ok(None) => Ok(true),
            Err(Error::NotFound) => Ok(false),
            Err(_) => Err(IoError),
        }
    }

    fn rename(
        &mut self,
        from: &[u8],
        to: &[u8],
    ) -> Result<(), spork_config::mode_convert::IoError> {
        use spork_config::mode_convert::IoError;
        let (from_dir, _) = spork_config::discovery::split_path(from);
        let (dir, _) = spork_config::discovery::split_path(to);
        // A file moving into its image directory makes the folder first
        // (SCF-85); the folder and the move each take their own frame.
        if dir != from_dir && self.make_missing_dir(dir).is_err() {
            self.reset_cursors();
            return Err(IoError);
        }
        self.move_entry(from, to)
    }

    fn write(
        &mut self,
        path: &[u8],
        data: &[u8],
    ) -> Result<(), spork_config::mode_convert::IoError> {
        use spork_config::mode_convert::IoError;
        let (dir, name) = spork_config::discovery::split_path(path);
        let vol = self.vol;
        let len = data.len() as u64;
        let r = embassy_futures::block_on(async {
            let mut entry = match vol.lookup(&mut self.dev, path).await {
                Ok(Some(mut e)) if !e.attributes.is_dir() => {
                    vol.set_size(&mut self.dev, &mut e, len).await?;
                    e
                }
                Ok(_) => return Err(Error::IsADirectory),
                Err(Error::NotFound) => {
                    vol.create_file_in_free_slots(&mut self.dev, dir, name, len)
                        .await?
                        .entry
                }
                Err(e) => return Err(e),
            };
            vol.set_valid_size(&mut self.dev, &mut entry, len).await?;
            if len > 0 {
                let file: File<4> = File::open(&vol, &mut self.dev, &entry).await?;
                file.write(&mut self.dev, 0, data).await?;
            }
            self.dev.flush().await.map_err(Error::Device)
        });
        self.reset_cursors();
        r.map_err(|_| IoError)
    }

    fn read(
        &mut self,
        path: &[u8],
        buf: &mut [u8],
    ) -> Result<Option<usize>, spork_config::mode_convert::IoError> {
        use spork_config::mode_convert::IoError;
        let vol = self.vol;
        embassy_futures::block_on(async {
            let entry = match vol.lookup(&mut self.dev, path).await {
                Ok(Some(e)) if !e.attributes.is_dir() => e,
                Ok(_) | Err(Error::NotFound) => return Ok(None),
                Err(_) => return Err(IoError),
            };
            let n = (entry.size as usize).min(buf.len());
            let file: File<4> = File::open(&vol, &mut self.dev, &entry)
                .await
                .map_err(|_| IoError)?;
            file.read(&mut self.dev, 0, &mut buf[..n])
                .await
                .map_err(|_| IoError)?;
            Ok(Some(n))
        })
    }

    fn remove(&mut self, path: &[u8]) -> Result<(), spork_config::mode_convert::IoError> {
        let vol = self.vol;
        let r = embassy_futures::block_on(async {
            match vol.remove(&mut self.dev, path).await {
                Ok(()) | Err(Error::NotFound) => self.dev.flush().await.map_err(Error::Device),
                Err(e) => Err(e),
            }
        });
        self.reset_cursors();
        r.map_err(|_| spork_config::mode_convert::IoError)
    }

    fn same_file(
        &mut self,
        a: &[u8],
        b: &[u8],
    ) -> Result<bool, spork_config::mode_convert::IoError> {
        let vol = self.vol;
        let r = embassy_futures::block_on(async {
            let ea = vol.lookup(&mut self.dev, a).await;
            let eb = vol.lookup(&mut self.dev, b).await;
            (ea, eb)
        });
        match r {
            (Ok(Some(x)), Ok(Some(y))) => Ok(x.first_cluster == y.first_cluster && x.loc != y.loc),
            (Err(Error::NotFound), _) | (_, Err(Error::NotFound)) => Ok(false),
            (Ok(_), Ok(_)) => Ok(false),
            _ => Err(spork_config::mode_convert::IoError),
        }
    }

    fn unlink(&mut self, path: &[u8]) -> Result<(), spork_config::mode_convert::IoError> {
        let vol = self.vol;
        let r = embassy_futures::block_on(async {
            vol.unlink(&mut self.dev, path).await?;
            self.dev.flush().await.map_err(Error::Device)
        });
        self.reset_cursors();
        r.map_err(|_| spork_config::mode_convert::IoError)
    }
}
