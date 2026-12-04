//! The ROM drive in the chip's flash (DSK-44 to DSK-46, PLT-120 to
//! PLT-122, CFG-071): its region between the main firmware and the board
//! configuration, the header read at start-up, the read-only image the
//! disk personality serves straight from the flash, and programming from
//! a file on the card, one sector per step while the bus is free.
//!
//! The format, the checks and the programming steps are
//! `spork_config::rom_drive`; this module reads the card and drives the
//! flash through the board configuration's driver (`crate::bcf`), which
//! pauses core 1 and the interrupts while XIP is off (PLT-151).

use core::fmt::Write as _;

use spork_config::DeviceType;
use spork_config::discovery::{Path, split_path};
use spork_config::rom_drive::{self, Header, Invalid, Programmer, Region, RomFlash, SECTOR, Step};
use spork_disk::{ImageStore, StoreError};
use spork_fs::{CardHooks, File, Volume};
use spork_log::Text;

use crate::bcf::FlashDev;
use crate::storage::{EXTENTS, SdHandle, SharedBuffer, SharedCard};
use crate::textlog::{log_info, log_warn};

/// The main firmware region of this build (PLT-120, `memory/<chip>.x`).
#[cfg(feature = "rp2040")]
pub const FIRMWARE_BYTES: u32 = rom_drive::FIRMWARE_RP2040;
#[cfg(feature = "rp2350")]
pub const FIRMWARE_BYTES: u32 = rom_drive::FIRMWARE_RP2350;

/// The flash seen through XIP without caching or allocating, so serving
/// the ROM drive leaves the code in the XIP cache alone.
#[cfg(feature = "rp2040")]
const XIP_NOALLOC: usize = 0x1300_0000;
#[cfg(feature = "rp2350")]
const XIP_NOALLOC: usize = 0x1400_0000;

/// A programming in progress (PLT-122).
struct Job {
    path: Path,
    vol: Volume,
    file: File<EXTENTS>,
    prog: Programmer,
    /// Rename the file to `<name>_loaded` at the end (compatible mode).
    rename: bool,
    /// Bytes done at the last progress line.
    reported: u32,
}

struct State {
    region: Option<Region>,
    content: Option<Header>,
    job: Option<Job>,
    /// The device table naming `image = "ROM:"`: ID, type and block size
    /// (SCF-63).
    table: Option<(u8, DeviceType, u32)>,
    /// The ID the ROM drive is presented at.
    active: Option<u8>,
}

static mut STATE: State = State {
    region: None,
    content: None,
    job: None,
    table: None,
    active: None,
};

fn state() -> &'static mut State {
    let p = &raw mut STATE;
    // SAFETY: the main task (core 0) alone uses it, and no caller keeps
    // the reference across a call that takes another.
    unsafe { &mut *p }
}

/// The region's bytes through XIP.
fn xip(region: &Region) -> &'static [u8] {
    // SAFETY: the region lies within the flash, which XIP maps; it changes
    // only while programming, and nothing serves the drive meanwhile.
    unsafe {
        core::slice::from_raw_parts(
            (XIP_NOALLOC + region.start as usize) as *const u8,
            region.len as usize,
        )
    }
}

fn read_content(region: &Region) -> Result<Header, Invalid> {
    Header::decode(xip(region), region.max_image())
}

/// Finds the region on a flash of `flash_bytes` and reads its header
/// (PLT-120, PLT-121). Runs at start-up after the board configuration.
pub fn init(flash_bytes: u32) {
    let s = state();
    s.region = Region::new(FIRMWARE_BYTES, flash_bytes);
    let Some(region) = s.region else {
        log_info!(
            "No room for a ROM drive in {} KiB of flash",
            flash_bytes / 1024
        );
        return;
    };
    match read_content(&region) {
        Ok(h) => {
            log_info!(
                "ROM drive at flash offset 0x{:x}: {} (at most {} bytes)",
                region.start,
                h,
                region.max_image()
            );
            s.content = Some(h);
        }
        Err(Invalid::Empty) => {}
        Err(e) => log_warn!("ROM drive at flash offset 0x{:x}: {}", region.start, e),
    }
}

/// The programmed content.
pub fn content() -> Option<Header> {
    state().content
}

/// The largest image the region holds; 0 without one.
pub fn capacity() -> u32 {
    state().region.map_or(0, |r| r.max_image())
}

/// The ROM drive in words, for the console and the web interface:
/// its content or "empty", where it is presented, a programming in
/// progress and its capacity.
pub fn describe(out: &mut impl core::fmt::Write) -> core::fmt::Result {
    let s = state();
    let Some(region) = s.region else {
        return out.write_str("none on this board");
    };
    match s.content {
        Some(h) => write!(out, "{h}")?,
        None => out.write_str("empty")?,
    }
    if let Some(id) = s.active {
        write!(out, ", presented at ID {id}")?;
    }
    if let Some(j) = &s.job {
        write!(
            out,
            ", programming {} ({} of {} bytes)",
            Text(&j.path),
            j.prog.done(),
            j.prog.header().size
        )?;
    }
    write!(out, "; holds at most {} bytes", region.max_image())
}

/// A programming runs (PLT-122).
pub fn busy() -> bool {
    state().job.is_some()
}

/// Bytes done and total of the programming in progress, with its file.
pub fn programming() -> Option<((u32, u32), Path)> {
    state()
        .job
        .as_ref()
        .map(|j| ((j.prog.done(), j.prog.header().size), j.path.clone()))
}

/// The ID the drive is presented at.
pub fn active() -> Option<u8> {
    state().active
}

pub fn note_active(id: Option<u8>) {
    state().active = id;
}

/// Records the device table that names `image = "ROM:"` (SCF-63).
pub fn note_table(table: Option<(u8, DeviceType, u32)>) {
    state().table = table;
}

/// The region on the chip's flash.
struct Chip<'f> {
    flash: &'f mut FlashDev,
    base: u32,
}

impl RomFlash for Chip<'_> {
    type Error = embassy_rp::flash::Error;

    fn read(&mut self, offset: u32, buf: &mut [u8]) -> Result<(), Self::Error> {
        self.flash.blocking_read(self.base + offset, buf)
    }

    fn erase(&mut self, offset: u32) -> Result<(), Self::Error> {
        let at = self.base + offset;
        let r = self.flash.blocking_erase(at, at + SECTOR as u32);
        crate::bcf::after_write();
        r
    }

    fn program(&mut self, offset: u32, data: &[u8]) -> Result<(), Self::Error> {
        let r = self.flash.blocking_write(self.base + offset, data);
        crate::bcf::after_write();
        r
    }
}

fn with_chip<R>(f: impl FnOnce(&mut Chip<'_>) -> R) -> Option<R> {
    let base = state().region?.start;
    crate::bcf::with_flash(|flash| f(&mut Chip { flash, base }))
}

/// Erases the header (CFG-071 `CLEAR_ROM`).
pub fn clear() {
    if state().job.is_some() {
        log_warn!("CLEAR_ROM: the ROM drive is being programmed, header kept");
        return;
    }
    match with_chip(|c| rom_drive::clear(c)) {
        Some(Ok(())) => log_info!("CLEAR_ROM: ROM drive header erased"),
        Some(Err(e)) => log_warn!("CLEAR_ROM: erasing the ROM drive header failed: {:?}", e),
        None => log_info!("CLEAR_ROM: this board has no ROM drive"),
    }
    let s = state();
    s.content = s.region.and_then(|r| read_content(&r).ok());
}

/// The file operations of discovery erase the header before a
/// `CLEAR_ROM` file is deleted (CFG-071).
pub struct ClearHooks;

impl CardHooks for ClearHooks {
    fn erase_rom_header(&mut self) {
        clear();
    }
}

/// The ROM drive as a disk image: read-only, read straight from the
/// flash (DSK-45, DSK-45a).
pub struct RomImage {
    data: &'static [u8],
}

/// The image of the programmed content.
pub fn image() -> Option<RomImage> {
    let s = state();
    let (region, h) = (s.region?, s.content?);
    let data = &xip(&region)[SECTOR..SECTOR + h.size as usize];
    Some(RomImage { data })
}

impl ImageStore for RomImage {
    fn size(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        let start = usize::try_from(offset).map_err(|_| StoreError::Seek)?;
        let src = start
            .checked_add(buf.len())
            .and_then(|end| self.data.get(start..end))
            .ok_or(StoreError::Seek)?;
        buf.copy_from_slice(src);
        Ok(())
    }

    async fn write(&mut self, _offset: u64, _data: &[u8]) -> Result<(), StoreError> {
        Err(StoreError::Write)
    }
}

/// Why programming did not start, as one line.
pub type Refusal = heapless::String<160>;

fn refusal(args: core::fmt::Arguments<'_>) -> Refusal {
    let mut s = Refusal::new();
    let _ = s.write_fmt(args);
    s
}

/// How the header of an explicit programming is made (SCF-63, SCF-90):
/// in compatible mode from the file's name, in native mode from the
/// device table naming `ROM:`.
pub fn header_for(name: &[u8], size: u32) -> Header {
    if crate::convert::mode().is_native() {
        let (id, device_type, block_size) = state()
            .table
            .map_or((-1, DeviceType::Fixed, 512), |(id, t, bs)| {
                (i32::from(id), t, bs)
            });
        Header {
            id,
            size,
            block_size,
            device_type,
        }
    } else {
        Header::from_name(name, size, false)
    }
}

/// Starts programming the file `path` of the card (PLT-122); `header`
/// makes the header from the file's name and size. `rename`: the file
/// becomes `<name>_loaded` at the end (DSK-44).
///
/// The refusal is a fixed-size message so the firmware needs no allocator;
/// it is returned once per programming request.
#[allow(clippy::result_large_err)]
pub async fn start(
    vol: Volume,
    mut dev: SdHandle,
    path: &[u8],
    header: impl FnOnce(&[u8], u32) -> Header,
    rename: bool,
) -> Result<Header, Refusal> {
    if let Some(j) = &state().job {
        return Err(refusal(format_args!(
            "the ROM drive is being programmed from {}",
            Text(&j.path)
        )));
    }
    let Some(region) = state().region else {
        return Err(refusal(format_args!(
            "this board has no room for a ROM drive"
        )));
    };
    let Ok(Some(e)) = vol.lookup(&mut dev, path).await else {
        return Err(refusal(format_args!("{}: no such file", Text(path))));
    };
    if e.attributes.is_dir() {
        return Err(refusal(format_args!("{}: a folder", Text(path))));
    }
    let (_, name) = split_path(path);
    let size = e.size;
    let h = header(name, u32::try_from(size).unwrap_or(u32::MAX));
    let prog = Programmer::new(h, size, &region)
        .map_err(|r| refusal(format_args!("{}: {}", Text(path), r)))?;
    let file = File::open(&vol, &mut dev, &e)
        .await
        .map_err(|err| refusal(format_args!("{}: cannot open: {:?}", Text(path), err)))?;
    let h = *prog.header();
    log_info!("ROM drive: programming {}: {}", Text(path), h);
    state().job = Some(Job {
        path: Path::from_slice(path).unwrap_or_default(),
        vol,
        file,
        prog,
        rename,
        reported: 0,
    });
    Ok(h)
}

/// What a step of [`step`] asks of the main loop.
pub struct Stepped {
    /// The programming ended: set the targets up again.
    pub reload: bool,
    /// The progress moved by a report: publish the status.
    pub publish: bool,
}

/// Bytes between two progress lines (PLT-122).
const REPORT: u32 = 64 * 1024;

/// One step of the programming in progress (PLT-122); `None` without
/// one.
pub async fn step(shared: &'static SharedCard) -> Option<Stepped> {
    let mut job = state().job.take()?;
    // SAFETY: called between commands, while the bus is free; the PHY's
    // chunk buffers are idle.
    let scratch = unsafe { SharedBuffer::chunk_scratch() };
    let Ok(buf) = <&mut [u8; SECTOR]>::try_from(&mut scratch[..SECTOR]) else {
        return Some(end());
    };
    let mut dev = SdHandle(shared);
    if let Some((at, len)) = job.prog.want()
        && let Err(e) = job
            .file
            .read(&mut dev, u64::from(at), &mut buf[..len])
            .await
    {
        log_warn!(
            "ROM drive: reading {} at {} failed: {:?}; programming ends",
            Text(&job.path),
            at,
            e
        );
        return Some(end());
    }
    let prog = &mut job.prog;
    match with_chip(|c| prog.step(c, buf)) {
        Some(Ok(Step::Sector { done, total, .. })) => {
            let publish = done - job.reported >= REPORT || done == total;
            if publish {
                job.reported = done;
                log_info!("ROM drive: {} of {} KiB", done / 1024, total.div_ceil(1024));
            }
            state().job = Some(job);
            Some(Stepped {
                reload: false,
                publish,
            })
        }
        Some(Ok(Step::Finished { written })) => {
            if written {
                log_info!("ROM drive: {} programmed", Text(&job.path));
            } else {
                log_info!(
                    "ROM drive: already holds {}, nothing written",
                    Text(&job.path)
                );
            }
            if job.rename {
                rename_loaded(&job, dev).await;
            }
            Some(end())
        }
        Some(Err(e)) => {
            log_warn!("ROM drive: programming {} failed: {}", Text(&job.path), e);
            Some(end())
        }
        None => Some(end()),
    }
}

/// Ends the programming (the job is taken) and reads the header again.
fn end() -> Stepped {
    let s = state();
    s.content = s.region.and_then(|r| read_content(&r).ok());
    if s.content.is_none() {
        log_info!("ROM drive: empty");
    }
    Stepped {
        reload: true,
        publish: true,
    }
}

/// Renames the programmed file to `<name>_loaded` (DSK-44, PLT-121).
async fn rename_loaded(job: &Job, mut dev: SdHandle) {
    let (dir, name) = split_path(&job.path);
    let mut new: heapless::Vec<u8, 264> = heapless::Vec::new();
    let _ = new.extend_from_slice(name);
    let _ = new.extend_from_slice(b"_loaded");
    let renamed = match job.vol.lookup(&mut dev, &job.path).await {
        Ok(Some(e)) => job.vol.rename(&mut dev, dir, &e, &new).await.is_ok(),
        _ => false,
    };
    if renamed {
        log_info!("ROM drive: {} renamed to {}", Text(&job.path), Text(&new));
    } else {
        log_warn!(
            "ROM drive: renaming {} to {} failed",
            Text(&job.path),
            Text(&new)
        );
    }
}
