//! The CD-ROM personality's view of the card (CDR-1 to CDR-7): the data
//! files of a disc, and the disc an image path describes: a single image,
//! a `.bin` with the cue sheet of the same name, a cue sheet, or a folder
//! holding one.

use heapless::Vec;
use spork_cdrom::cue::{CueError, CueErrorKind, CueParser, names_image};
use spork_cdrom::{CdFiles, Disc, Layout};
use spork_config::discovery::{PATH_MAX, Path, join, name_cmp, split_path};
use spork_config::image_name::extension;
use spork_disk::StoreError;

use crate::adapters::FileStore;
use crate::block::BlockDevice;
use crate::dir::{Attributes, Chain, DirEntry, Loc, NAME_BUF_LEN};
use crate::error::Error;
use crate::file::File;
use crate::volume::Volume;

/// What a data file of a disc needs to be opened again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileRef {
    size: u64,
    valid_size: u64,
    first_cluster: u32,
    attributes: Attributes,
    contiguous: bool,
}

impl FileRef {
    fn of(e: &DirEntry) -> Self {
        FileRef {
            size: e.size,
            valid_size: e.valid_size,
            first_cluster: e.first_cluster,
            attributes: e.attributes,
            contiguous: e.contiguous,
        }
    }

    /// An entry for [`File::open`], which reads no more than these fields.
    fn entry(&self) -> DirEntry {
        DirEntry {
            attributes: self.attributes,
            size: self.size,
            valid_size: self.valid_size,
            first_cluster: self.first_cluster,
            contiguous: self.contiguous,
            name_len: 0,
            modified: spork_time::UNSET_STAMP,
            loc: Loc {
                chain: Chain::Fixed { lba: 0, sectors: 0 },
                index: 0,
                count: 0,
            },
        }
    }
}

/// The data files of a CD on the card, up to `FILES` (CDR-3), each mapped
/// to at most `N` extents while the unit holds it open.
pub struct CardCd<D: BlockDevice, const N: usize, const FILES: usize> {
    dev: D,
    vol: Volume,
    files: Vec<FileRef, FILES>,
}

impl<D: BlockDevice, const N: usize, const FILES: usize> CardCd<D, N, FILES> {
    /// The single image file `entry` (CDR-1).
    pub fn single(vol: &Volume, dev: D, entry: &DirEntry) -> Self {
        let mut files = Vec::new();
        let _ = files.push(FileRef::of(entry));
        CardCd {
            dev,
            vol: *vol,
            files,
        }
    }

    /// Number of data files.
    pub fn count(&self) -> usize {
        self.files.len()
    }

    /// Any data file carries the read-only attribute.
    pub fn read_only(&self) -> bool {
        self.files.iter().any(|f| f.attributes.read_only())
    }
}

impl<D: BlockDevice + Clone, const N: usize, const FILES: usize> CdFiles for CardCd<D, N, FILES> {
    type File = FileStore<D, N>;

    fn size(&self, index: usize) -> u64 {
        self.files.get(index).map_or(0, |f| f.size)
    }

    async fn open(&mut self, index: usize) -> Result<Self::File, StoreError> {
        let f = self.files.get(index).ok_or(StoreError::Read)?;
        let file = File::open(&self.vol, &mut self.dev, &f.entry())
            .await
            .map_err(|_| StoreError::Read)?;
        Ok(FileStore::new(self.dev.clone(), file))
    }

    async fn close(&mut self, _index: usize, _file: Self::File) {}
}

/// How the disc of an image path was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CdKind {
    /// A single image without a cue sheet (CDR-1).
    Plain,
    /// A `.bin` with the cue sheet `<base>.cue` beside it (CDR-2).
    Pair,
    /// A cue sheet chosen as the image (CDR-3, CFG-091).
    Sheet,
    /// A folder and the first valid cue sheet in it (CDR-3).
    Folder,
}

/// Why a cue sheet was not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CueRejected {
    /// Parsing found an error (CDR-5, CDR-7).
    Sheet(CueError),
    /// The first `FILE` reference does not name the `.bin` (CDR-6).
    Name,
    /// The cue sheet could not be read from the card.
    Read,
}

/// The disc of an image path, how it was found, and the last cue sheet
/// that was passed over on the way.
pub struct OpenedCd<D: BlockDevice, const N: usize, const FILES: usize> {
    pub disc: Disc<CardCd<D, N, FILES>>,
    pub kind: CdKind,
    pub rejected: Option<CueRejected>,
}

/// Why no disc came of an image path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CdError<E> {
    /// The path or a directory could not be read.
    Fs(Error<E>),
    /// A cue sheet chosen as the image, or the only ones of a folder, were
    /// rejected; the last reason.
    Cue(CueRejected),
    /// The folder holds no cue sheet (CDR-3).
    NoCue,
}

/// Bytes of a cue sheet read per piece.
const PIECE: usize = 512;

/// What opening a disc works in: the cue sheet parser, a piece of the
/// sheet, and the disc it builds. Several KiB, so the firmware keeps it in
/// a work area (SCF-91) and the frames of [`open_cd_in`] stay small.
pub struct CdWork<D: BlockDevice, const N: usize, const FILES: usize> {
    parser: CueParser,
    piece: [u8; PIECE],
    /// The disc [`open_cd_in`] opened last.
    pub disc: Option<Disc<CardCd<D, N, FILES>>>,
}

impl<D: BlockDevice, const N: usize, const FILES: usize> CdWork<D, N, FILES> {
    /// Makes the work area at `p` ready, without a disc.
    ///
    /// # Safety
    ///
    /// `p` is valid for writes and aligned for `CdWork`.
    pub unsafe fn init_at(p: *mut Self) {
        use core::ptr::addr_of_mut;
        // SAFETY: the caller's guarantee; each field is written once.
        unsafe {
            CueParser::init_at(addr_of_mut!((*p).parser));
            addr_of_mut!((*p).piece).cast::<u8>().write_bytes(0, PIECE);
            addr_of_mut!((*p).disc).write(None);
        }
    }

    /// The disc of the single image `entry` (CDR-1).
    fn single(&mut self, vol: &Volume, dev: D, entry: &DirEntry) {
        let disc = start(&mut self.disc, vol, dev);
        let _ = disc.files.files.push(FileRef::of(entry));
    }
}

/// Starts the disc in `slot` in place: no files, no cue sheet.
fn start<'a, D: BlockDevice, const N: usize, const FILES: usize>(
    slot: &'a mut Option<Disc<CardCd<D, N, FILES>>>,
    vol: &Volume,
    dev: D,
) -> &'a mut Disc<CardCd<D, N, FILES>> {
    slot.insert(Disc {
        files: CardCd {
            dev,
            vol: *vol,
            files: Vec::new(),
        },
        layout: Layout::Plain,
    })
}

fn is_cue(name: &[u8]) -> bool {
    extension(name).is_some_and(|x| x.eq_ignore_ascii_case(b"cue"))
}

/// [`open_cd_in`] with a work area of its own; the disc comes back by
/// value.
pub async fn open_cd<D: BlockDevice + Clone, const N: usize, const FILES: usize>(
    vol: &Volume,
    dev: D,
    path: &[u8],
) -> Result<OpenedCd<D, N, FILES>, CdError<D::Error>> {
    let mut work = core::mem::MaybeUninit::<CdWork<D, N, FILES>>::uninit();
    // SAFETY: `work` is valid for writes and aligned; `init_at` makes it
    // a valid `CdWork`.
    let work = unsafe {
        CdWork::init_at(work.as_mut_ptr());
        work.assume_init_mut()
    };
    let (kind, rejected) = open_cd_in(work, vol, dev, path).await?;
    let disc = work.disc.take().expect("opened");
    Ok(OpenedCd {
        disc,
        kind,
        rejected,
    })
}

/// The disc at `path` (CDR-1 to CDR-6), built in `work.disc`: a folder is
/// the CD of its first valid cue sheet by name; a `.cue` file is the CD it
/// describes; a `.bin` with a valid `<base>.cue` beside it is the CD of
/// that sheet; any other file, and a `.bin` whose cue sheet is rejected,
/// is a single data track. Cue sheet files are found in the directory of
/// the sheet. Returns how the disc was found and the last cue sheet passed
/// over on the way.
pub async fn open_cd_in<D: BlockDevice + Clone, const N: usize, const FILES: usize>(
    work: &mut CdWork<D, N, FILES>,
    vol: &Volume,
    dev: D,
    path: &[u8],
) -> Result<(CdKind, Option<CueRejected>), CdError<D::Error>> {
    work.disc = None;
    let entry = vol
        .lookup(&mut dev.clone(), path)
        .await
        .map_err(CdError::Fs)?;
    let Some(entry) = entry else {
        return folder(work, vol, dev, b"/").await;
    };
    if entry.attributes.is_dir() {
        return folder(work, vol, dev, path).await;
    }
    let (dir, name) = split_path(path);
    if is_cue(name) {
        return match sheet(work, vol, dev, dir, path, None).await {
            Ok(()) => Ok((CdKind::Sheet, None)),
            Err(r) => Err(CdError::Cue(r)),
        };
    }
    let is_bin = extension(name).is_some_and(|x| x.eq_ignore_ascii_case(b"bin"));
    if !is_bin {
        work.single(vol, dev, &entry);
        return Ok((CdKind::Plain, None));
    }
    let mut cue = Path::new();
    let base = &path[..path.len() - 3];
    if cue.extend_from_slice(base).is_err() || cue.extend_from_slice(b"cue").is_err() {
        work.single(vol, dev, &entry);
        return Ok((CdKind::Plain, None));
    }
    match vol.lookup(&mut dev.clone(), &cue).await {
        Ok(Some(e)) if !e.attributes.is_dir() => {}
        _ => {
            work.single(vol, dev, &entry);
            return Ok((CdKind::Plain, None));
        }
    }
    match sheet(
        work,
        vol,
        dev.clone(),
        dir,
        &cue,
        Some((name, FileRef::of(&entry))),
    )
    .await
    {
        Ok(()) => Ok((CdKind::Pair, None)),
        Err(r) => {
            work.single(vol, dev, &entry);
            Ok((CdKind::Plain, Some(r)))
        }
    }
}

/// The CD of the first valid cue sheet in folder `path`, by
/// case-insensitive name (CDR-3).
async fn folder<D: BlockDevice + Clone, const N: usize, const FILES: usize>(
    work: &mut CdWork<D, N, FILES>,
    vol: &Volume,
    dev: D,
    path: &[u8],
) -> Result<(CdKind, Option<CueRejected>), CdError<D::Error>> {
    let dir = vol
        .open_dir(&mut dev.clone(), path)
        .await
        .map_err(CdError::Fs)?;
    let mut last: Option<Vec<u8, PATH_MAX>> = None;
    let mut rejected = None;
    let mut name = [0u8; NAME_BUF_LEN];
    loop {
        // Selection by repeated passes keeps two names: the last sheet
        // tried and the best candidate of this pass.
        let mut best: Option<Vec<u8, PATH_MAX>> = None;
        let mut it = dir.iter();
        loop {
            let e = match it.next(vol, &mut dev.clone(), &mut name).await {
                Ok(Some(e)) => e,
                Ok(None) => break,
                Err(Error::NameTooLong) => continue,
                Err(e) => return Err(CdError::Fs(e)),
            };
            let n = &name[..e.name_len];
            if e.attributes.is_dir()
                || e.attributes.hidden()
                || !is_cue(n)
                || last.as_ref().is_some_and(|l| name_cmp(n, l).is_le())
                || best.as_ref().is_some_and(|b| name_cmp(n, b).is_ge())
            {
                continue;
            }
            best = Vec::from_slice(n).ok();
        }
        let Some(cue) = best else {
            work.disc = None;
            return Err(rejected.map_or(CdError::NoCue, CdError::Cue));
        };
        if let Some(sheet_path) = join(path, &cue) {
            match sheet(work, vol, dev.clone(), path, &sheet_path, None).await {
                Ok(()) => return Ok((CdKind::Folder, rejected)),
                Err(r) => rejected = Some(r),
            }
        }
        last = Some(cue);
    }
}

/// Parses the cue sheet at `cue` with its data files in `dir` into
/// `work.disc` (CDR-4, CDR-5, CDR-7). With `image`, the first `FILE`
/// statement stands for that `.bin` and has to name it (CDR-6).
async fn sheet<D: BlockDevice + Clone, const N: usize, const FILES: usize>(
    work: &mut CdWork<D, N, FILES>,
    vol: &Volume,
    dev: D,
    dir: &[u8],
    cue: &[u8],
    image: Option<(&[u8], FileRef)>,
) -> Result<(), CueRejected> {
    let file: File<N> = match vol.open_file(&mut dev.clone(), cue).await {
        Ok(f) => f,
        Err(_) => return Err(CueRejected::Read),
    };
    let mut misnamed = false;
    let mut lookup_dev = dev.clone();
    let mut read_dev = dev.clone();
    work.parser.reset();
    let CdWork {
        parser,
        piece,
        disc,
    } = work;
    let disc = start(disc, vol, dev);
    let files = &mut disc.files.files;
    let mut reference = |name: &[u8], _| -> Option<u64> {
        let found = match image {
            Some((image, f)) if files.is_empty() => {
                if !names_image(name, image) {
                    misnamed = true;
                    return None;
                }
                f
            }
            _ => {
                let mut p: Vec<u8, PATH_MAX> = join(dir, name)?;
                for b in p.iter_mut() {
                    if *b == b'\\' {
                        *b = b'/';
                    }
                }
                let e = embassy_futures::block_on(vol.lookup(&mut lookup_dev, &p)).ok()??;
                if e.attributes.is_dir() {
                    return None;
                }
                FileRef::of(&e)
            }
        };
        files.push(found).ok()?;
        Some(found.size)
    };
    let mut at = 0u64;
    let parsed = loop {
        if at >= file.size() {
            break parser.complete(&mut reference);
        }
        let n = (file.size() - at).min(PIECE as u64) as usize;
        if file.read(&mut read_dev, at, &mut piece[..n]).await.is_err() {
            return Err(CueRejected::Read);
        }
        at += n as u64;
        if let Err(e) = parser.feed(&piece[..n], &mut reference) {
            break Err(e);
        }
    };
    match parsed {
        Ok(()) => {
            disc.layout = Layout::Cue(*parser.sheet());
            Ok(())
        }
        Err(CueError {
            kind: CueErrorKind::MissingFile,
            ..
        }) if misnamed => Err(CueRejected::Name),
        Err(e) => Err(CueRejected::Sheet(e)),
    }
}
