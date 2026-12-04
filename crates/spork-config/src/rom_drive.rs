//! The ROM drive (DSK-44 to DSK-46): a read-only disk image in the
//! board's flash, between the main firmware and the board configuration
//! (PLT-120). Its first 4 KiB sector holds the header (PLT-121), the
//! image data follows.
//!
//! [`Programmer`] writes a file into the region one sector per step
//! (PLT-122): the caller reads the sector's data from the card, the step
//! compares it with the flash and erases, programs and verifies only a
//! sector that differs. The header is erased before the first sector
//! changes and programmed last, so a power failure at any step leaves
//! either the old drive or an empty one. The flash is behind
//! [`RomFlash`]; the firmware implements it on the chip, the tests on a
//! simulated flash.

use core::fmt;

use crate::image_name::{self, BLOCK_SIZES, DeviceType};

/// Bytes of a flash sector, the unit of erasing and of a programming
/// step; the header page is one sector.
pub const SECTOR: usize = 4096;
/// Bytes programmed at once: the flash page.
pub const PAGE: usize = 256;
/// The magic at the start of the header (PLT-121).
pub const MAGIC: [u8; 8] = *b"ROMDRIVE";
/// Bytes of the header: magic, four 32-bit fields, 128 reserved bytes.
pub const HEADER_BYTES: usize = 8 + 16 + 128;
/// The main firmware region of RP2040 builds (PLT-120, OQ-PLT-16).
pub const FIRMWARE_RP2040: u32 = 1664 * 1024;
/// The main firmware region of RP2350 builds (PLT-120, OQ-PLT-16).
pub const FIRMWARE_RP2350: u32 = 3 * 1024 * 1024;
/// The board configuration at the end of the flash (BCF-1).
pub const BOARD_CONFIG: u32 = 2 * SECTOR as u32;

/// The ROM drive region of the flash (PLT-120).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    /// Offset of the header sector from the start of the flash.
    pub start: u32,
    /// Bytes of the region, the header sector included.
    pub len: u32,
}

impl Region {
    /// The region between a main firmware region of `firmware` bytes and
    /// the board configuration at the end of a flash of `flash` bytes;
    /// `None` when it has no room for a sector of data.
    pub fn new(firmware: u32, flash: u32) -> Option<Region> {
        let end = flash.checked_sub(BOARD_CONFIG)?;
        let len = end.checked_sub(firmware)?;
        (len >= 2 * SECTOR as u32).then_some(Region {
            start: firmware,
            len,
        })
    }

    /// The largest image: the region minus its header sector (PLT-121).
    pub fn max_image(&self) -> u32 {
        self.len - SECTOR as u32
    }
}

/// The device types the ROM drive serves: those of the direct-access
/// personality (PLT-121).
pub fn servable(t: DeviceType) -> bool {
    matches!(
        t,
        DeviceType::Fixed
            | DeviceType::Removable
            | DeviceType::Floppy
            | DeviceType::MagnetoOptical
            | DeviceType::Zip100
    )
}

/// The `type` value of `spork.toml` for a device type the ROM drive
/// serves (SCF-61).
pub fn type_name(t: DeviceType) -> &'static str {
    match t {
        DeviceType::Fixed => "fixed",
        DeviceType::Removable => "removable",
        DeviceType::Floppy => "floppy",
        DeviceType::MagnetoOptical => "mo",
        DeviceType::Zip100 => "zip100",
        DeviceType::Optical => "cdrom",
        DeviceType::Tape => "tape",
        DeviceType::Network => "network",
        DeviceType::AmigaNetwork => "amiga-network",
        DeviceType::Printer => "printer",
    }
}

/// The header of the ROM drive (PLT-121).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// The stored SCSI ID; −1 when programmed without one.
    pub id: i32,
    /// Image bytes.
    pub size: u32,
    pub block_size: u32,
    pub device_type: DeviceType,
}

/// Why the header sector holds no ROM drive (PLT-121).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// The sector is erased: no ROM drive was programmed.
    Empty,
    /// No `ROMDRIVE` at the start.
    Magic,
    /// The image size is 0 or above the region's maximum.
    Size(u32),
    /// The block size lies outside the supported range (OQ-DSK-1).
    BlockSize(u32),
    /// The device type is unknown or not a direct-access type.
    DeviceType(u32),
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Invalid::Empty => f.write_str("empty"),
            Invalid::Magic => f.write_str("no ROMDRIVE header"),
            Invalid::Size(n) => write!(f, "image size {n} out of range"),
            Invalid::BlockSize(n) => write!(f, "block size {n} out of range"),
            Invalid::DeviceType(n) => write!(f, "device type {n} not served"),
        }
    }
}

fn le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

impl Header {
    /// The header bytes: magic, ID, size, block size, device type, all
    /// little-endian, then 128 zero bytes (PLT-121).
    pub fn encode(&self) -> [u8; HEADER_BYTES] {
        let mut b = [0u8; HEADER_BYTES];
        b[..8].copy_from_slice(&MAGIC);
        b[8..12].copy_from_slice(&self.id.to_le_bytes());
        b[12..16].copy_from_slice(&self.size.to_le_bytes());
        b[16..20].copy_from_slice(&self.block_size.to_le_bytes());
        b[20..24].copy_from_slice(&(self.device_type as u32).to_le_bytes());
        b
    }

    /// Reads and checks a header (PLT-121); `bytes` holds at least
    /// [`HEADER_BYTES`] of the header sector.
    pub fn decode(bytes: &[u8], max_image: u32) -> Result<Header, Invalid> {
        let b = bytes.get(..HEADER_BYTES).ok_or(Invalid::Magic)?;
        if b.iter().all(|&x| x == 0xFF) {
            return Err(Invalid::Empty);
        }
        if b[..8] != MAGIC {
            return Err(Invalid::Magic);
        }
        let size = le(b, 12);
        if size == 0 || size > max_image {
            return Err(Invalid::Size(size));
        }
        let block_size = le(b, 16);
        if !BLOCK_SIZES.contains(&block_size) {
            return Err(Invalid::BlockSize(block_size));
        }
        let t = le(b, 20);
        let device_type = DeviceType::from_key(i64::from(t))
            .filter(|&d| servable(d))
            .ok_or(Invalid::DeviceType(t))?;
        Ok(Header {
            id: le(b, 8) as i32,
            size,
            block_size,
            device_type,
        })
    }

    /// The stored ID when it lies within the board's `ids` (DSK-45).
    pub fn stored_id(&self, ids: u8) -> Option<u8> {
        u8::try_from(self.id).ok().filter(|&id| id < ids)
    }

    /// The header for programming the file `name` of `size` bytes by its
    /// name (compatible mode, CFG-073, CFG-075): the name's ID, type and
    /// block size, ID −1 when it has none, a fixed disk with 512-byte
    /// blocks when it has no device prefix.
    pub fn from_name(name: &[u8], size: u32, wide: bool) -> Header {
        let img = image_name::image_name(name, wide);
        let device_type = img.map_or(DeviceType::Fixed, |n| n.device_type);
        Header {
            id: img.and_then(|n| n.id).map_or(-1, i32::from),
            size,
            block_size: img
                .and_then(|n| n.block_size)
                .unwrap_or_else(|| device_type.default_block_size()),
            device_type,
        }
    }
}

impl fmt::Display for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bytes, ", self.size)?;
        if self.id >= 0 {
            write!(f, "ID {}", self.id)?;
        } else {
            f.write_str("no ID")?;
        }
        write!(
            f,
            ", {}, {}-byte blocks",
            type_name(self.device_type),
            self.block_size
        )
    }
}

/// Whether and where the ROM drive is presented (DSK-45).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    /// Presented at this ID.
    Active(u8),
    /// `DisableROMDrive` is set.
    Disabled,
    /// Neither the header nor `ROMDriveSCSIID` gives an ID of the board.
    NoId,
    /// The ID is taken by an image or the RAM disk.
    InUse(u8),
}

/// Where the programmed drive `h` is presented after discovery (DSK-45):
/// `ROMDriveSCSIID` (`override_id`, already checked against the board's
/// range by the settings) wins over the stored ID; `taken` tells the IDs
/// discovery and the RAM disk hold.
pub fn activation(
    h: &Header,
    ids: u8,
    override_id: Option<u8>,
    disabled: bool,
    taken: impl Fn(u8) -> bool,
) -> Activation {
    if disabled {
        return Activation::Disabled;
    }
    let Some(id) = override_id.filter(|&i| i < ids).or(h.stored_id(ids)) else {
        return Activation::NoId;
    };
    if taken(id) {
        Activation::InUse(id)
    } else {
        Activation::Active(id)
    }
}

/// The region on the chip's flash; offsets count from the region's
/// start, so the header sector is at 0.
pub trait RomFlash {
    type Error: fmt::Debug;
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> Result<(), Self::Error>;
    /// Erases the sector at `offset`: every byte becomes FFh.
    fn erase(&mut self, offset: u32) -> Result<(), Self::Error>;
    /// Programs `data` into erased flash at `offset`; both are multiples
    /// of [`PAGE`].
    fn program(&mut self, offset: u32, data: &[u8]) -> Result<(), Self::Error>;
}

/// Why programming does not start (PLT-122).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The file is empty.
    Empty,
    /// The file is larger than the region's maximum.
    TooLarge { size: u64, max: u32 },
    /// The block size lies outside the supported range.
    BlockSize(u32),
    /// The device type is not one the ROM drive serves.
    DeviceType(DeviceType),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Refused::Empty => f.write_str("the file is empty"),
            Refused::TooLarge { size, max } => write!(
                f,
                "the file has {size} bytes, the ROM drive holds at most {max} bytes"
            ),
            Refused::BlockSize(n) => write!(f, "block size {n} is out of range"),
            Refused::DeviceType(t) => {
                write!(f, "a {} device cannot be a ROM drive", type_name(t))
            }
        }
    }
}

/// Why programming ended early (PLT-122); the ROM drive is then empty
/// unless no sector had changed yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed<E> {
    /// The flash driver failed.
    Flash(E),
    /// A sector read back differs from what was programmed, at this
    /// offset of the region.
    Verify(u32),
}

impl<E: fmt::Debug> fmt::Display for Failed<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failed::Flash(e) => write!(f, "flash error {e:?}"),
            Failed::Verify(at) => write!(f, "verify failed at region offset 0x{at:x}"),
        }
    }
}

/// What a step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// A data sector is done: `done` of `total` image bytes; `written`
    /// when it differed and was programmed.
    Sector {
        done: u32,
        total: u32,
        written: bool,
    },
    /// The header is in place; `written` when any sector or the header
    /// was programmed.
    Finished { written: bool },
}

/// Programming of one image (PLT-122).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Programmer {
    header: Header,
    /// Image bytes done.
    next: u32,
    /// The header sector is erased.
    header_erased: bool,
    /// A sector was programmed.
    written: bool,
    finished: bool,
}

impl Programmer {
    /// Checks `header` against the region before anything is written.
    pub fn new(header: Header, size: u64, region: &Region) -> Result<Programmer, Refused> {
        if size == 0 {
            return Err(Refused::Empty);
        }
        if size > u64::from(region.max_image()) {
            return Err(Refused::TooLarge {
                size,
                max: region.max_image(),
            });
        }
        if !BLOCK_SIZES.contains(&header.block_size) {
            return Err(Refused::BlockSize(header.block_size));
        }
        if !servable(header.device_type) {
            return Err(Refused::DeviceType(header.device_type));
        }
        Ok(Programmer {
            header: Header {
                size: size as u32,
                ..header
            },
            next: 0,
            header_erased: false,
            written: false,
            finished: false,
        })
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// The bytes of the file the next step needs, as its offset and
    /// length; `None` when the next step writes the header, or all is
    /// done.
    pub fn want(&self) -> Option<(u32, usize)> {
        (self.next < self.header.size).then(|| {
            (
                self.next,
                ((self.header.size - self.next) as usize).min(SECTOR),
            )
        })
    }

    /// Image bytes done.
    pub fn done(&self) -> u32 {
        self.next
    }

    pub fn finished(&self) -> bool {
        self.finished
    }

    /// One step: with data left, `buf` holds the [`Programmer::want`]
    /// bytes of the file at its start and the sector is compared and, if
    /// it differs, written; then the header. `buf` is the step's work
    /// space.
    pub fn step<F: RomFlash>(
        &mut self,
        flash: &mut F,
        buf: &mut [u8; SECTOR],
    ) -> Result<Step, Failed<F::Error>> {
        if let Some((at, len)) = self.want() {
            buf[len..].fill(0xFF);
            let offset = SECTOR as u32 + at;
            let written = !same(flash, offset, buf)?;
            if written {
                if !self.header_erased {
                    flash.erase(0).map_err(Failed::Flash)?;
                    self.header_erased = true;
                }
                flash.erase(offset).map_err(Failed::Flash)?;
                write_verified(flash, offset, buf)?;
                self.written = true;
            }
            self.next += len as u32;
            return Ok(Step::Sector {
                done: self.next,
                total: self.header.size,
                written,
            });
        }
        if !self.finished {
            buf.fill(0xFF);
            buf[..HEADER_BYTES].copy_from_slice(&self.header.encode());
            if self.header_erased || !same(flash, 0, &buf[..PAGE])? {
                if !self.header_erased {
                    flash.erase(0).map_err(Failed::Flash)?;
                    self.header_erased = true;
                }
                write_verified(flash, 0, &buf[..PAGE])?;
                self.written = true;
            }
            self.finished = true;
        }
        Ok(Step::Finished {
            written: self.written,
        })
    }
}

/// Whether the flash at `offset` holds `data`.
fn same<F: RomFlash>(flash: &mut F, offset: u32, data: &[u8]) -> Result<bool, Failed<F::Error>> {
    let mut chunk = [0u8; PAGE];
    for (i, want) in data.chunks(PAGE).enumerate() {
        let got = &mut chunk[..want.len()];
        flash
            .read(offset + (i * PAGE) as u32, got)
            .map_err(Failed::Flash)?;
        if got != want {
            return Ok(false);
        }
    }
    Ok(true)
}

fn write_verified<F: RomFlash>(
    flash: &mut F,
    offset: u32,
    data: &[u8],
) -> Result<(), Failed<F::Error>> {
    flash.program(offset, data).map_err(Failed::Flash)?;
    let mut chunk = [0u8; PAGE];
    for (i, want) in data.chunks(PAGE).enumerate() {
        let at = offset + (i * PAGE) as u32;
        let got = &mut chunk[..want.len()];
        flash.read(at, got).map_err(Failed::Flash)?;
        if got != want {
            return Err(Failed::Verify(at));
        }
    }
    Ok(())
}

/// Erases the header sector (CFG-071 `CLEAR_ROM`): the ROM drive is
/// empty afterwards.
pub fn clear<F: RomFlash>(flash: &mut F) -> Result<(), F::Error> {
    flash.erase(0)
}

/// Reads the header of the region (PLT-121).
pub fn read_header<F: RomFlash>(flash: &mut F, region: &Region) -> Result<Header, Invalid> {
    let mut b = [0u8; HEADER_BYTES];
    flash.read(0, &mut b).map_err(|_| Invalid::Magic)?;
    Header::decode(&b, region.max_image())
}
