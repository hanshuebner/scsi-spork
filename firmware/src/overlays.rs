//! Copy-on-write overlays on the card (DSK-100 to DSK-112): the overlay
//! file `<image>.ovl` and a pool of overlay states.
//!
//! An overlay's state (its file and caches, about 2 KiB) lives in a pool
//! of [`SLOTS`], not in the target: a target slot keeps only the image and
//! a reference. The file grows in steps while the host writes: between
//! commands it keeps [`HEADROOM`] free ([`keep_room`]), and a write that
//! needs more grows it in place.

use core::mem::MaybeUninit;
use core::sync::atomic::Ordering;

use portable_atomic::AtomicU8;

use spork_config::discovery::{Path, Slot};
use spork_disk::overlay::{Identity, OpenError, Overlay, OverlayFile, OverlayState};
use spork_disk::vhd::DynamicVhd;
use spork_disk::{DiskConfig, ImageStore, StoreError};
use spork_fs::{File, FileStore, Volume};

use crate::storage::{EXTENTS, Image, SdHandle};

type FsError = spork_fs::Error<<SdHandle as spork_fs::BlockDevice>::Error>;
use crate::textlog::{log_info, log_warn};
use spork_log::Text;

/// Overlays served at a time: the RP2040's RAM holds one.
#[cfg(feature = "rp2040")]
pub const SLOTS: usize = 1;
#[cfg(feature = "rp2350")]
pub const SLOTS: usize = 2;
/// Extents of an overlay file: it grows in doubling steps.
const OVL_EXTENTS: usize = 16;
/// Free bytes kept at the end of an overlay file between commands.
const HEADROOM: u64 = 1 << 20;

/// The image under an overlay: a raw file or a VHD (DSK-100).
pub enum Base {
    File(FileStore<SdHandle, EXTENTS>),
    Vhd(DynamicVhd<FileStore<SdHandle, EXTENTS>>),
}

impl ImageStore for Base {
    fn size(&self) -> u64 {
        match self {
            Base::File(i) => i.size(),
            Base::Vhd(i) => i.size(),
        }
    }

    fn read_only(&self) -> bool {
        match self {
            Base::File(i) => i.read_only(),
            Base::Vhd(i) => i.read_only(),
        }
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        match self {
            Base::File(i) => i.read(offset, buf).await,
            Base::Vhd(i) => crate::OutOfLine::new(i.read(offset, buf)).await,
        }
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        match self {
            Base::File(i) => i.write(offset, data).await,
            Base::Vhd(i) => i.write(offset, data).await,
        }
    }

    async fn flush(&mut self) -> Result<(), StoreError> {
        match self {
            Base::File(i) => i.flush().await,
            Base::Vhd(i) => i.flush().await,
        }
    }
}

/// The overlay file on the card, which grows by its path.
pub struct OvlFile {
    store: FileStore<SdHandle, OVL_EXTENTS>,
    path: Path,
    /// Its size with every chunk in it.
    limit: u64,
}

impl ImageStore for OvlFile {
    fn size(&self) -> u64 {
        self.store.size()
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        self.store.read(offset, buf).await
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        self.store.write(offset, data).await
    }

    async fn flush(&mut self) -> Result<(), StoreError> {
        self.store.flush().await
    }
}

impl OverlayFile for OvlFile {
    async fn grow(&mut self, size: u64) -> Result<(), StoreError> {
        let cur = self.store.size();
        // Doubling steps of at least a mebibyte, so a file keeps few
        // extents, up to the size every chunk takes.
        let target = size
            .max(cur.saturating_mul(2))
            .max(cur + HEADROOM)
            .min(self.limit.max(size));
        self.resize(target)
    }
}

impl OvlFile {
    /// Sets the file's size and maps it again. Out of line and
    /// synchronous, a step per frame: their state is on the stack only
    /// during the call.
    #[inline(never)]
    fn resize(&mut self, size: u64) -> Result<(), StoreError> {
        let Some((vol, dev)) = crate::media::card() else {
            return Err(StoreError::Write);
        };
        let r = entry_of(&vol, dev, &self.path)
            .and_then(|mut e| set_size(&vol, dev, &mut e, size).map(|()| e))
            .and_then(|e| open_file(&vol, dev, &e));
        match r {
            Ok(file) => {
                self.store = FileStore::new(dev, file);
                Ok(())
            }
            Err(e) => {
                log_warn!(
                    "---- Overlay {}: growing to {} bytes failed: {:?}",
                    Text(&self.path),
                    size,
                    e
                );
                Err(StoreError::Write)
            }
        }
    }
}

#[inline(never)]
fn set_size(
    vol: &Volume,
    mut dev: SdHandle,
    e: &mut spork_fs::DirEntry,
    size: u64,
) -> Result<(), FsError> {
    embassy_futures::block_on(vol.set_size(&mut dev, e, size))
}

/// An image with its overlay; its pool slot is free again when it is
/// dropped.
pub struct OverlayImage {
    ov: Overlay<'static, Base, OvlFile>,
    slot: u8,
}

impl OverlayImage {
    pub fn overlay(&mut self) -> &mut Overlay<'static, Base, OvlFile> {
        &mut self.ov
    }

    pub fn get(&self) -> &Overlay<'static, Base, OvlFile> {
        &self.ov
    }
}

impl Drop for OverlayImage {
    fn drop(&mut self) {
        // SAFETY: the state is not used after this; its slot is taken
        // again only after the bit clears.
        unsafe { pool()[usize::from(self.slot)].assume_init_drop() };
        USED.fetch_and(!(1 << self.slot), Ordering::Release);
    }
}

static USED: AtomicU8 = AtomicU8::new(0);
static mut POOL: [MaybeUninit<OverlayState<OvlFile>>; SLOTS] =
    [const { MaybeUninit::uninit() }; SLOTS];

fn pool() -> &'static mut [MaybeUninit<OverlayState<OvlFile>>; SLOTS] {
    // SAFETY: core 0 only; a slot is written once its bit is set and
    // used only by the image holding that bit.
    #[allow(static_mut_refs, reason = "see above")]
    unsafe {
        &mut POOL
    }
}

/// Takes a free pool slot; `None` when all are taken.
fn reserve() -> Option<u8> {
    (0..SLOTS as u8).find(|&i| USED.fetch_or(1 << i, Ordering::Acquire) & 1 << i == 0)
}

/// Frees a slot that holds no state.
fn release(slot: u8) {
    USED.fetch_and(!(1 << slot), Ordering::Release);
}

/// Blocks the overlay of `img` holds, for the status (DSK-112).
pub fn held(img: &Image) -> Option<u64> {
    match img {
        Image::Overlay(o) => Some(o.ov.held()),
        _ => None,
    }
}

/// Between commands: keeps [`HEADROOM`] free at the end of an overlay
/// file, so a write rarely grows it.
pub fn keep_room(img: &mut Image) {
    let Image::Overlay(o) = img else { return };
    let st = o.ov.state();
    let room = st.room();
    let want = HEADROOM.min(st.full_size().saturating_sub(st.file().size()) + room);
    if room < want {
        let size = st.file().size() + (want - room);
        let _ = crate::boot::on_idle_stack(None, || st.file().resize(size));
    }
}

/// `path` with `.ovl` appended (DSK-101).
fn ovl_path(path: &[u8]) -> Option<Path> {
    let mut p = Path::new();
    p.extend_from_slice(path).ok()?;
    p.extend_from_slice(b".ovl").ok()?;
    Some(p)
}

/// Makes the overlay file of `slot` when missing (DSK-101), before
/// [`attach`]: called first, its frames stay apart from the overlay's.
#[inline(never)]
pub fn prepare(vol: &Volume, dev: SdHandle, slot: &Slot) {
    if slot.path.starts_with(b"RAW:") || slot.path.starts_with(b"ROM:") {
        return;
    }
    if let Some(path) = ovl_path(&slot.path)
        && let Err(e) = ensure(vol, dev, &path)
    {
        log_warn!("---- Overlay {}: {:?}", Text(&path), e);
    }
}

/// The image of `slot` with its overlay when `config` asks for one
/// (DSK-100): the overlay file is made when missing, checked against the
/// image (DSK-103) and consolidated first when a consolidation was cut
/// short (DSK-108). An overlay that cannot be used leaves the ID
/// write-protected, so the image is never written.
#[inline(never)]
pub fn attach(
    vol: &Volume,
    handle: SdHandle,
    slot: &Slot,
    img: Image,
    config: &DiskConfig,
) -> Image {
    if !config.overlay {
        return img;
    }
    let base = match img {
        Image::File(f) => Base::File(f),
        Image::Vhd(v) => Base::Vhd(v),
        other => {
            log_warn!(
                "---- Overlay: only image files have one; {} is served without",
                Text(&slot.path)
            );
            return other;
        }
    };
    match open(vol, handle, slot, config, base) {
        Ok(img) => img,
        Err(base) => Image::Protected(base),
    }
}

#[allow(
    clippy::result_large_err,
    reason = "the image goes back to the caller by value; there is no heap"
)]
#[inline(never)]
fn open(
    vol: &Volume,
    dev: SdHandle,
    slot: &Slot,
    config: &DiskConfig,
    base: Base,
) -> Result<Image, Base> {
    let Some(path) = ovl_path(&slot.path) else {
        log_warn!(
            "---- Overlay: the path of {} is too long; write-protected",
            Text(&slot.path)
        );
        return Err(base);
    };
    let mut base = base;
    // At most twice: a consolidation cut short, then the new overlay.
    for _ in 0..2 {
        let Some(slot_no) = reserve() else {
            log_warn!(
                "---- Overlay {}: the board serves {} overlays; write-protected",
                Text(&path),
                SLOTS
            );
            return Err(base);
        };
        let blocks = base.size() / u64::from(config.block_size);
        if let Err(e) = open_into(
            vol,
            dev,
            &slot.path,
            &path,
            config.block_size,
            blocks,
            slot_no,
        ) {
            release(slot_no);
            match e {
                OpenError::Changed => {
                    log_warn!("---- The image changed since its overlay was made; overlay not used")
                }
                e => log_warn!(
                    "---- Overlay {}: not usable ({:?}); write-protected",
                    Text(&path),
                    e
                ),
            }
            return Err(base);
        }
        // SAFETY: `open_into` initialized the reserved slot.
        let state = unsafe { pool()[usize::from(slot_no)].assume_init_mut() };
        let mut img = OverlayImage {
            ov: Overlay::new(base, state),
            slot: slot_no,
        };
        if !img.ov.state().header().consolidating {
            log_info!(
                "---- Overlay {}: {} blocks in it",
                Text(&path),
                img.ov.held()
            );
            return Ok(Image::Overlay(img));
        }
        // DSK-108: a consolidation cut short runs again before serving.
        log_info!("---- Overlay {}: finishing a consolidation", Text(&path));
        // The overlay is emptied, not deleted: the ID keeps one.
        let done = consolidate(&mut img).and_then(|()| img.ov.state().file().resize(0));
        base = take_base(img).0;
        if done.is_err() {
            log_warn!(
                "---- Overlay {}: the consolidation failed; write-protected",
                Text(&path)
            );
            return Err(base);
        }
        log_info!("---- Overlay consolidated into the image");
    }
    Err(base)
}

/// The directory entry of `path`.
#[inline(never)]
fn entry_of(vol: &Volume, mut dev: SdHandle, path: &[u8]) -> Result<spork_fs::DirEntry, FsError> {
    embassy_futures::block_on(vol.lookup(&mut dev, path))?.ok_or(spork_fs::Error::NotFound)
}

/// The overlay file `path`, made when missing (DSK-101).
#[inline(never)]
fn ensure(vol: &Volume, mut dev: SdHandle, path: &[u8]) -> Result<(), FsError> {
    match embassy_futures::block_on(vol.lookup(&mut dev, path)) {
        Err(spork_fs::Error::NotFound) => make_file(vol, dev, path).map(|_| ()),
        r => r.map(|_| ()),
    }
}

#[inline(never)]
fn make_file(vol: &Volume, mut dev: SdHandle, path: &[u8]) -> Result<spork_fs::DirEntry, FsError> {
    let (dir, name) = spork_config::discovery::split_path(path);
    Ok(embassy_futures::block_on(vol.create_file(&mut dev, dir, name, 0))?.entry)
}

#[inline(never)]
fn open_file(
    vol: &Volume,
    mut dev: SdHandle,
    e: &spork_fs::DirEntry,
) -> Result<File<OVL_EXTENTS>, FsError> {
    embassy_futures::block_on(File::open(vol, &mut dev, e))
}

/// The overlay file of `path` for the image `image`, checked (DSK-103).
#[inline(never)]
fn checked(
    vol: &Volume,
    dev: SdHandle,
    image: &[u8],
    path: &Path,
    block_size: u32,
    blocks: u64,
) -> Result<(OvlFile, spork_disk::overlay::Header), OpenError> {
    let fs = |e: FsError| {
        log_warn!("---- Overlay {}: {:?}", Text(path), e);
        OpenError::Io(StoreError::Read)
    };
    let img = entry_of(vol, dev, image).map_err(fs)?;
    let ovl = entry_of(vol, dev, path).map_err(fs)?;
    let file = open_file(vol, dev, &ovl).map_err(fs)?;
    let modified = if img.modified == spork_time::UNSET_STAMP {
        0
    } else {
        u32::from(img.modified.date) << 16 | u32::from(img.modified.time)
    };
    let id = Identity {
        size: img.size,
        cluster: img.first_cluster,
        modified,
    };
    let mut file = OvlFile {
        store: FileStore::new(dev, file),
        path: path.clone(),
        limit: 0,
    };
    let header = embassy_futures::block_on(OverlayState::check(&mut file, block_size, blocks, id))?;
    Ok((file, header))
}

/// Opens the overlay `path` of `image` into pool slot `slot_no`.
#[inline(never)]
fn open_into(
    vol: &Volume,
    dev: SdHandle,
    image: &[u8],
    path: &Path,
    block_size: u32,
    blocks: u64,
    slot_no: u8,
) -> Result<(), OpenError> {
    let (file, header) = checked(vol, dev, image, path, block_size, blocks)?;
    let state = pool()[usize::from(slot_no)].write(OverlayState::new(file, header));
    if let Err(e) = embassy_futures::block_on(state.scan()) {
        // SAFETY: written above, not used after this.
        unsafe { pool()[usize::from(slot_no)].assume_init_drop() };
        return Err(OpenError::Io(e));
    }
    state.file().limit = state.full_size();
    Ok(())
}

#[inline(never)]
fn consolidate(img: &mut OverlayImage) -> Result<(), StoreError> {
    let mut buf = [0u8; 512];
    embassy_futures::block_on(img.ov.consolidate(&mut buf))
}

/// The image of an overlay image; the overlay's slot is freed.
fn take_base(img: OverlayImage) -> (Base, u8) {
    let img = core::mem::ManuallyDrop::new(img);
    let slot = img.slot;
    // SAFETY: `img` is not dropped; its parts are moved out once.
    let ov = unsafe { core::ptr::read(&img.ov) };
    let (base, _) = ov.into_parts();
    // SAFETY: as in `Drop`.
    unsafe { pool()[usize::from(slot)].assume_init_drop() };
    release(slot);
    (base, slot)
}
