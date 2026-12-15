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
use spork_config::mode_convert::Files as _;
use spork_config::overlay_request::{Action, REQUEST, REQUEST_BYTES, Request};
use spork_disk::overlay::{Identity, OpenError, Overlay, OverlayFile, OverlayState};
use spork_disk::vhd::DynamicVhd;
use spork_disk::vhd::FOOTER_LEN;
use spork_disk::{DiskConfig, ImageStore, StoreError};
use spork_fs::CardFs;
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
    /// Emptied at every power-up (DSK-113).
    kiosk: bool,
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

/// Blocks the overlay of `img` holds, and whether it is a kiosk
/// overlay, for the status (DSK-112, DSK-113).
pub fn held(img: &Image) -> Option<(u64, bool)> {
    match img {
        Image::Overlay(o) => Some((o.ov.held(), o.kiosk)),
        _ => None,
    }
}

/// Between commands: keeps [`HEADROOM`] free at the end of an overlay
/// file, so a write rarely grows it. Inline: an image without an overlay
/// costs the bus loop one comparison, not a call into the flash.
#[inline(always)]
pub fn keep_room(img: &mut Image) {
    if let Image::Overlay(o) = img {
        keep_room_of(o);
    }
}

#[inline(never)]
fn keep_room_of(o: &mut OverlayImage) {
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
/// A kiosk overlay is deleted first at the start after a power-up
/// (DSK-113), so it starts empty.
#[inline(never)]
pub fn prepare(vol: &Volume, dev: SdHandle, slot: &Slot, kiosk: bool) {
    if slot.path.starts_with(b"RAW:") || slot.path.starts_with(b"ROM:") {
        return;
    }
    let Some(path) = ovl_path(&slot.path) else {
        return;
    };
    if kiosk && crate::boot::power_up() {
        match remove(vol, dev, &path) {
            Ok(()) => log_info!("---- Overlay {}: emptied at power-up (kiosk)", Text(&path)),
            Err(spork_fs::Error::NotFound) => {}
            Err(e) => log_warn!("---- Overlay {}: not emptied: {:?}", Text(&path), e),
        }
    }
    if let Err(e) = ensure(vol, dev, &path) {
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
            kiosk: config.kiosk,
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

#[inline(never)]
fn remove(vol: &Volume, mut dev: SdHandle, path: &[u8]) -> Result<(), FsError> {
    embassy_futures::block_on(vol.remove(&mut dev, path))
}

/// Asks for an overlay action: writes the request to the card and
/// restarts the board, whose start-up carries it out before the card is
/// loaded (DSK-111, PLT-057b). The ID is offline from the answer until
/// the board is back.
pub fn request(vol: Volume, dev: SdHandle, r: &Request<'_>) -> Result<(), &'static str> {
    if crate::bcf::raw_active() {
        return Err("a RAW mapping of the card is presented (CFG-111)");
    }
    let Some(ovl) = ovl_path(r.image) else {
        return Err("the image's path is too long");
    };
    if entry_of(&vol, dev, r.image).is_err() {
        return Err("the image is not on the card");
    }
    if entry_of(&vol, dev, &ovl).is_err() {
        return Err("the image has no overlay file");
    }
    if let Some(to) = r.to
        && entry_of(&vol, dev, to).is_ok()
    {
        return Err("a file of the new name exists");
    }
    let mut text = [0u8; REQUEST_BYTES];
    let n = r
        .write(&mut text)
        .ok_or("a path is too long or holds a line break")?;
    let mut fs = CardFs::new(dev, vol);
    fs.write(REQUEST, &text[..n])
        .map_err(|_| "writing the overlay request to the SD card failed")?;
    crate::boot::restart_to_load(match r.action {
        Action::Discard => "the overlay's discard",
        Action::Consolidate => "the overlay's consolidation",
        Action::Copy => "the overlay's copy",
    });
    Ok(())
}

/// In the start-up, before the card configuration is loaded: carries out
/// an overlay request on the card (DSK-107, DSK-109, DSK-110). Out of
/// line: its frames are not part of the load's other paths (PLT-154).
#[inline(never)]
pub fn at_load(vol: Volume, handle: SdHandle, buf: &mut [u8]) {
    let mut text = [0u8; REQUEST_BYTES];
    let Some(n) = crate::boot::on_idle_stack(None, || take_request(vol, handle, &mut text)) else {
        return;
    };
    let Some(r) = Request::parse(&text[..n]) else {
        log_warn!("Overlay request not understood; it is not carried out");
        return;
    };
    crate::boot::on_idle_stack(Some("Overlay action"), || carry_out(&vol, handle, &r, buf));
}

#[inline(never)]
fn take_request(vol: Volume, handle: SdHandle, text: &mut [u8]) -> Option<usize> {
    let mut fs = CardFs::new(handle, vol);
    let n = match fs.read(REQUEST, text) {
        Ok(Some(n)) => n,
        _ => return None,
    };
    if fs.remove(REQUEST).is_err() {
        log_warn!("Removing the overlay request failed; it is not carried out");
        return None;
    }
    Some(n)
}

#[inline(never)]
fn carry_out(vol: &Volume, dev: SdHandle, r: &Request<'_>, buf: &mut [u8]) {
    let Some(ovl) = ovl_path(r.image) else {
        return;
    };
    if r.action == Action::Discard {
        match remove(vol, dev, &ovl) {
            Ok(()) => log_info!("---- Overlay {}: discarded", Text(&ovl)),
            Err(e) => log_warn!("---- Overlay {}: not discarded: {:?}", Text(&ovl), e),
        }
        return;
    }
    let Some(mut img) = open_merged(vol, dev, r.image, &ovl) else {
        return;
    };
    match r.to {
        None => {
            if matches!(img.ov.base(), Base::Vhd(_)) {
                // DSK-107: a dynamic VHD keeps its overlay.
                log_warn!(
                    "---- Overlay {}: a dynamic VHD is not consolidated into",
                    Text(&ovl)
                );
                return;
            }
            log_info!(
                "---- Overlay {}: consolidating {} blocks into the image",
                Text(&ovl),
                img.ov.held()
            );
            let done = consolidate(&mut img);
            drop(img);
            if done.is_err() {
                log_warn!(
                    "---- Overlay {}: the consolidation failed; it runs again at the next start",
                    Text(&ovl)
                );
                return;
            }
            match remove(vol, dev, &ovl) {
                Ok(()) => log_info!("---- Overlay consolidated into the image"),
                Err(e) => log_warn!("---- Overlay {}: not deleted: {:?}", Text(&ovl), e),
            }
        }
        Some(to) => copy_to(vol, dev, &mut img, to, buf),
    }
}

/// The image of `image` with its overlay `ovl`, in a pool slot.
#[inline(never)]
fn open_merged(vol: &Volume, dev: SdHandle, image: &[u8], ovl: &Path) -> Option<OverlayImage> {
    let Some(header) = read_header(vol, dev, ovl) else {
        log_warn!("---- Overlay {}: no valid header", Text(ovl));
        return None;
    };
    let mut path = Path::new();
    path.extend_from_slice(image).ok()?;
    let slot = Slot {
        path,
        device_type: spork_config::DeviceType::Fixed,
        block_size: header.block_size,
        source: spork_config::discovery::Source::Scan,
        rom: false,
    };
    let (img, _) = embassy_futures::block_on(crate::boot::open_disk(Some(vol), dev, &slot))?;
    let base = match img {
        Image::File(f) => Base::File(f),
        Image::Vhd(v) => Base::Vhd(v),
        _ => return None,
    };
    let Some(slot_no) = reserve() else {
        log_warn!("---- Overlay {}: no overlay slot free", Text(ovl));
        return None;
    };
    let blocks = base.size() / u64::from(header.block_size);
    if let Err(e) = open_into(vol, dev, image, ovl, header.block_size, blocks, slot_no) {
        release(slot_no);
        log_warn!("---- Overlay {}: not usable ({:?})", Text(ovl), e);
        return None;
    }
    // SAFETY: `open_into` initialized the reserved slot.
    let state = unsafe { pool()[usize::from(slot_no)].assume_init_mut() };
    Some(OverlayImage {
        ov: Overlay::new(base, state),
        slot: slot_no,
        kiosk: false,
    })
}

/// The header of the overlay file `ovl`.
#[inline(never)]
fn read_header(vol: &Volume, dev: SdHandle, ovl: &[u8]) -> Option<spork_disk::overlay::Header> {
    let e = entry_of(vol, dev, ovl).ok()?;
    let file = open_file(vol, dev, &e).ok()?;
    let mut store = FileStore::new(dev, file);
    let mut sector = [0u8; 512];
    embassy_futures::block_on(store.read(0, &mut sector)).ok()?;
    spork_disk::overlay::Header::decode(sector[..64].try_into().ok()?)
}

/// Most bytes a copy moves at a time.
const COPY_PIECE: usize = 16 * 1024;

/// DSK-109: the image as the host sees it into the new file `to`, raw for
/// a raw image and a fixed VHD for a VHD; `<to>.part` until it is
/// complete, as an upload (WEB-170).
#[inline(never)]
fn copy_to(vol: &Volume, dev: SdHandle, img: &mut OverlayImage, to: &[u8], buf: &mut [u8]) {
    let data = img.ov.size();
    let vhd = is_vhd(to);
    let size = data + if vhd { FOOTER_LEN as u64 } else { 0 };
    let Some(part) = part_path(to) else {
        return;
    };
    let mut file = match make_part(vol, dev, &part, size) {
        Ok(f) => f,
        Err(e) => {
            log_warn!(
                "---- Overlay copy {}: the file cannot be made: {:?}",
                Text(to),
                e
            );
            return;
        }
    };
    log_info!("---- Overlay copy into {}: {} bytes", Text(to), size);
    let piece = (buf.len().min(COPY_PIECE) / 512 * 512) as u64;
    if piece == 0 {
        return;
    }
    let mut at = 0u64;
    let mut tenth = 0;
    let r = embassy_futures::block_on(async {
        while at < data {
            let n = (data - at).min(piece) as usize;
            img.ov.read(at, &mut buf[..n]).await?;
            file.write(at, &buf[..n]).await?;
            at += n as u64;
            if at * 10 / data > tenth {
                tenth = at * 10 / data;
                log_info!("---- Overlay copy: {} %", tenth * 10);
            }
        }
        if vhd {
            let footer = spork_initiator::vhd::footer(data, 0);
            file.write(data, &footer).await?;
        }
        file.flush().await
    });
    if let Err(e) = r {
        log_warn!("---- Overlay copy into {} failed: {:?}", Text(to), e);
        let _ = remove(vol, dev, &part);
        return;
    }
    let mut fs = CardFs::new(dev, *vol);
    if fs.rename(&part, to).is_err() {
        log_warn!(
            "---- Overlay copy: {} not renamed to {}",
            Text(&part),
            Text(to)
        );
        return;
    }
    log_info!("---- Overlay copied into {}", Text(to));
}

fn is_vhd(path: &[u8]) -> bool {
    path.len() > 4 && path[path.len() - 4..].eq_ignore_ascii_case(b".vhd")
}

fn part_path(path: &[u8]) -> Option<Path> {
    let mut p = Path::new();
    p.extend_from_slice(path).ok()?;
    p.extend_from_slice(b".part").ok()?;
    Some(p)
}

/// The file `part` of `size` bytes, made anew.
#[inline(never)]
fn make_part(
    vol: &Volume,
    mut dev: SdHandle,
    part: &[u8],
    size: u64,
) -> Result<FileStore<SdHandle, EXTENTS>, FsError> {
    let _ = remove(vol, dev, part);
    let (dir, name) = spork_config::discovery::split_path(part);
    let file = embassy_futures::block_on(async {
        let mut e = vol.create_file(&mut dev, dir, name, size).await?.entry;
        vol.set_valid_size(&mut dev, &mut e, size).await?;
        File::open(vol, &mut dev, &e).await
    })?;
    Ok(FileStore::new(dev, file))
}
