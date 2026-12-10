//! Raw tapes: tape files of fixed-size blocks, each ended by a filemark,
//! in a single image file or a folder of files (TAP-30 to TAP-37).
//!
//! The head is at block `b` of tape file `f`; `f` equal to the number of
//! tape files means behind the last filemark, which is end of data. A
//! tape whose only tape file is empty is blank: it holds no filemark
//! (TAP-32).
//!
//! A tape file whose size is not a whole number of blocks ends in a short
//! block that reads as if padded with zeros (OQ-TAP-2).

use spork_disk::{ImageStore, StoreError};

use crate::name::next_name;
use crate::store::{FolderError, NAME_MAX, TapeFolder, TapeImage};

/// Why a raw tape operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum RawError {
    Store(StoreError),
    Folder(FolderError),
    /// The name of a new tape file would be too long (TAP-36).
    NameTooLong,
}

impl From<StoreError> for RawError {
    fn from(e: StoreError) -> Self {
        RawError::Store(e)
    }
}

impl From<FolderError> for RawError {
    fn from(e: FolderError) -> Self {
        RawError::Folder(e)
    }
}

/// What stopped a motion over blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Stop {
    /// All requested blocks were passed.
    Count,
    /// A filemark was passed (forward: head behind it; reverse: head in
    /// front of it).
    Filemark,
    EndOfData,
    BeginningOfTape,
    /// A record image is damaged at the head.
    Damage,
    /// The head reached early warning, reported with REW (TAP-96).
    EarlyWarning,
}

pub struct RawTape<F: TapeFolder> {
    folder: F,
    /// The open tape file and its index.
    open: Option<(usize, F::File)>,
    f: usize,
    b: u64,
}

impl<F: TapeFolder> RawTape<F> {
    /// Opens a raw tape at beginning of tape; an empty folder tape gets an
    /// empty file `tape.000` (TAP-31).
    pub async fn open(folder: F) -> Result<Self, (F, RawError)> {
        let mut slot = Some(folder);
        match Self::open_in(&mut slot).await {
            Ok(raw) => Ok(raw),
            Err(e) => match slot {
                Some(folder) => Err((folder, e)),
                None => unreachable!("the folder stays in the slot on failure"),
            },
        }
    }

    /// [`RawTape::open`] of the folder in `slot`, which it takes when the
    /// tape opens and leaves there otherwise; no copy of the folder in the
    /// future.
    pub async fn open_in(slot: &mut Option<F>) -> Result<Self, RawError> {
        let Some(folder) = slot.as_mut() else {
            return Err(RawError::Folder(FolderError::Open));
        };
        if folder.count() == 0 {
            folder.create(b"tape.000").await?;
        }
        let file = folder.open(0).await?;
        match slot.take() {
            Some(folder) => Ok(Self {
                folder,
                open: Some((0, file)),
                f: 0,
                b: 0,
            }),
            None => Err(RawError::Folder(FolderError::Open)),
        }
    }

    /// Closes the open tape file and returns the folder.
    pub async fn close(mut self) -> F {
        if let Some((i, file)) = self.open.take() {
            self.folder.close(i, file).await;
        }
        self.folder
    }

    pub fn folder(&self) -> &F {
        &self.folder
    }

    pub fn count(&self) -> usize {
        self.folder.count()
    }

    /// Tape file index and block of the head.
    pub fn head(&self) -> (usize, u64) {
        (self.f, self.b)
    }

    pub fn read_only(&self) -> bool {
        self.open.as_ref().is_some_and(|(_, f)| f.read_only())
    }

    pub fn size(&self, i: usize) -> u64 {
        match &self.open {
            Some((o, file)) if *o == i => file.size(),
            _ => self.folder.size(i),
        }
    }

    pub fn blocks(&self, i: usize, bs: u32) -> u64 {
        self.size(i).div_ceil(u64::from(bs))
    }

    pub fn is_blank(&self) -> bool {
        self.count() == 1 && self.size(0) == 0
    }

    pub fn rewind(&mut self) {
        self.f = 0;
        self.b = 0;
    }

    /// Logical position of the head: blocks and filemarks in front of it
    /// (TAP-33).
    pub fn position(&self, bs: u32) -> u64 {
        let files: u64 = (0..self.f.min(self.count()))
            .map(|i| self.blocks(i, bs) + 1)
            .sum();
        files + self.b
    }

    /// Data bytes between beginning of tape and the head (TAP-51).
    pub fn data_before_head(&self, bs: u32) -> u64 {
        let files: u64 = (0..self.f.min(self.count())).map(|i| self.size(i)).sum();
        let within = if self.f < self.count() {
            (self.b * u64::from(bs)).min(self.size(self.f))
        } else {
            0
        };
        files + within
    }

    /// Blocks between the head and the end of the current tape file; 0 at
    /// end of data.
    pub fn blocks_left(&self, bs: u32) -> u64 {
        if self.at_end_of_data(bs) {
            0
        } else {
            self.blocks(self.f, bs) - self.b
        }
    }

    pub fn at_end_of_data(&self, bs: u32) -> bool {
        self.f >= self.count() || (self.is_blank() && self.blocks(0, bs) == 0)
    }

    /// Makes tape file `i` the open one.
    async fn select(&mut self, i: usize) -> Result<&mut F::File, RawError> {
        if self.open.as_ref().is_none_or(|(o, _)| *o != i) {
            if let Some((o, file)) = self.open.take() {
                self.folder.close(o, file).await;
            }
            let file = self.folder.open(i).await?;
            self.open = Some((i, file));
        }
        Ok(&mut self.open.as_mut().expect("opened").1)
    }

    /// Reads `buf.len()` bytes of the current tape file from block offset
    /// `byte` of the head's block on; bytes beyond the end of the file
    /// read as zero.
    pub async fn read_at_head(
        &mut self,
        bs: u32,
        byte: u64,
        buf: &mut [u8],
    ) -> Result<(), RawError> {
        let off = self.b * u64::from(bs) + byte;
        let f = self.f;
        let file = self.select(f).await?;
        let size = file.size();
        let n = size.saturating_sub(off).min(buf.len() as u64) as usize;
        if n > 0 {
            file.read(off, &mut buf[..n]).await?;
        }
        buf[n..].fill(0);
        Ok(())
    }

    /// Writes `data` into the current tape file from block offset `byte`
    /// of the head's block on.
    pub async fn write_at_head(&mut self, bs: u32, byte: u64, data: &[u8]) -> Result<(), RawError> {
        let off = self.b * u64::from(bs) + byte;
        let f = self.f;
        self.select(f).await?.write(off, data).await?;
        Ok(())
    }

    pub async fn flush(&mut self) -> Result<(), RawError> {
        if let Some((_, file)) = self.open.as_mut() {
            file.flush().await?;
        }
        Ok(())
    }

    /// Moves forward over up to `max` blocks of the current tape file; at
    /// its end the head passes the filemark.
    pub fn forward(&mut self, max: u64, bs: u32) -> (u64, Stop) {
        if self.at_end_of_data(bs) {
            return (0, Stop::EndOfData);
        }
        let left = self.blocks(self.f, bs) - self.b;
        let n = left.min(max);
        self.b += n;
        if n == max {
            (n, Stop::Count)
        } else {
            self.f += 1;
            self.b = 0;
            (n, Stop::Filemark)
        }
    }

    /// Moves backward over up to `max` blocks; a filemark stops the motion
    /// with the head in front of it.
    pub fn backward(&mut self, max: u64, bs: u32) -> (u64, Stop) {
        if self.is_blank() {
            self.rewind();
            return (0, Stop::BeginningOfTape);
        }
        let n = self.b.min(max);
        self.b -= n;
        if n == max {
            return (n, Stop::Count);
        }
        if self.f == 0 {
            return (n, Stop::BeginningOfTape);
        }
        self.f -= 1;
        self.b = self.blocks(self.f, bs);
        (n, Stop::Filemark)
    }

    /// Moves the head in front of the object at logical position `target`
    /// (TAP-54); `false` when end of data comes first, with the head at
    /// end of data.
    pub fn locate(&mut self, target: u64, bs: u32) -> bool {
        self.rewind();
        if self.is_blank() {
            return target == 0;
        }
        let mut at = 0u64;
        for i in 0..self.count() {
            let blocks = self.blocks(i, bs);
            if target <= at + blocks {
                self.f = i;
                self.b = target - at;
                return true;
            }
            at += blocks + 1;
        }
        self.f = self.count();
        self.b = 0;
        target == at
    }

    /// Cuts the tape at the head: truncates the current tape file there
    /// and deletes the files behind it (TAP-35).
    pub async fn cut(&mut self, bs: u32) -> Result<(), RawError> {
        if self.f >= self.count() {
            return Ok(());
        }
        let f = self.f;
        let len = (self.b * u64::from(bs)).min(self.size(f));
        self.select(f).await?.truncate(len).await?;
        if f + 1 < self.count() {
            self.folder.remove_after(f).await?;
        }
        Ok(())
    }

    /// Prepares writing data at the head: a blank tape is written from
    /// beginning of tape; behind the last filemark a folder tape gets a
    /// new tape file and a single-file tape extends its file (TAP-34).
    /// Then cuts at the head (TAP-35).
    pub async fn prepare_write(&mut self, bs: u32) -> Result<(), RawError> {
        if self.is_blank() {
            self.rewind();
        }
        if self.f >= self.count() {
            if self.folder.is_folder() {
                self.create_next().await?;
                self.f = self.count() - 1;
                self.b = 0;
            } else {
                self.f = 0;
                self.b = self.blocks(0, bs);
            }
        }
        self.cut(bs).await
    }

    /// The head is behind the filemark of a single-file tape, where the
    /// tape holds nothing more (TAP-34).
    pub fn behind_single_file(&self) -> bool {
        !self.folder.is_folder() && self.f >= self.count() && !self.is_blank()
    }

    /// Writes up to `count` filemarks at the head (TAP-52) and returns the
    /// number the tape cannot hold: behind the filemark of a single-file
    /// tape, and at beginning of tape, where a single-file tape holds none
    /// and a folder tape a single one (TAP-32). Filemarks it can hold are
    /// written in front of them. With `drop` (QRK-701) the tape is cut and
    /// written as far as it goes, and the rest is left out; without, a
    /// tape that can hold none of them stays as it is.
    pub async fn write_filemarks(
        &mut self,
        count: u64,
        bs: u32,
        drop: bool,
    ) -> Result<u64, RawError> {
        let at_bot = self.is_blank() || (self.f == 0 && self.b == 0);
        let folder = self.folder.is_folder();
        let none_fit = if at_bot {
            !folder || count == 1
        } else {
            self.behind_single_file()
        };
        if none_fit && !drop {
            return Ok(count);
        }
        if at_bot {
            self.rewind();
        }
        self.cut(bs).await?;
        let mut left = count;
        if self.f < self.count() && left > 0 {
            // The end of the current tape file is the first filemark; on a
            // blank tape it is not stored and the tape stays blank.
            self.f += 1;
            self.b = 0;
            left -= 1;
        }
        if !folder {
            return Ok(left);
        }
        while left > 0 {
            self.create_next().await?;
            self.f = self.count();
            self.b = 0;
            left -= 1;
        }
        Ok(0)
    }

    /// Creates the tape file following the last one (TAP-36).
    async fn create_next(&mut self) -> Result<(), RawError> {
        let mut name = [0u8; NAME_MAX];
        let len = self.folder.last_name(&mut name);
        let mut next = [0u8; NAME_MAX];
        let n = next_name(&name[..len], &mut next).ok_or(RawError::NameTooLong)?;
        if let Some((o, file)) = self.open.take() {
            self.folder.close(o, file).await;
        }
        self.folder.create(&next[..n]).await?;
        Ok(())
    }
}
