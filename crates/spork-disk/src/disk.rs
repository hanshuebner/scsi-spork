//! The direct-access logical unit (DSK-1 to DSK-99).

use embassy_futures::join::join;
use scsi_core::inquiry::{Capabilities, StandardInquiry, device_type};
use scsi_core::sense::asc;
use scsi_core::{Asc, BlockRange, Cdb, Sense, SenseKey, opcode};
use scsi_target::mode::{ModeGeometry, ModeOptions, ModeParameters, ModeSelect};
use scsi_target::{BusError, CommandError, CommandSet, Context, DataPhase, HostMode, LogicalUnit};
use spork_config::DeviceType;
use spork_config::identity::Identity;
use spork_config::quirks::Quirk;
use spork_config::settings::{DeviceSettings, Quirks, SystemSettings};

use crate::geometry::{FloppyFormat, Geometry};
use crate::sasi::{self, HostGeometry, SasiController};
use crate::store::{Delay, ImageStore, StoreError};

/// Iomega non-sense command of the Zip 100 (DSK-96).
const IOMEGA_NON_SENSE: u8 = 0x06;
/// OMTI-5204 Define Flexible Disk Format (DSK-98).
const OMTI_DEFINE_FLEXIBLE_DISK_FORMAT: u8 = 0xC0;
/// OMTI-5204 Assign Disk Parameters (DSK-98).
const OMTI_ASSIGN_DISK_PARAMETERS: u8 = 0xC2;
/// Xebec Initialize Drive Characteristics (DSK-98).
const XEBEC_INITIALIZE_DRIVE: u8 = 0x0C;
/// Xebec Write Sector Buffer (DSK-98).
const XEBEC_WRITE_SECTOR_BUFFER: u8 = 0x0F;
/// Xebec RAM Diagnostic and Drive Diagnostic (DSK-98).
const XEBEC_RAM_DIAGNOSTIC: u8 = 0xE0;
const XEBEC_DRIVE_DIAGNOSTIC: u8 = 0xE4;

/// LBdata of WRITE SAME, CDB byte 1 bit 1 (TGT-167).
const WRITE_SAME_LBDATA: u8 = 0x02;

/// Last LBA that READ CAPACITY reports with PMI under the EWSD quirk
/// (DSK-69).
const EWSD_PMI_LAST_LBA: u32 = 0x1053;

/// Delay before floppy accesses and SCSI-1 seeks (DSK-61, DSK-72).
const SLOW_DELAY_US: u32 = 10_000;
/// Seek delay otherwise (DSK-72).
const SEEK_DELAY_US: u32 = 10;

/// Most bytes read ahead after a READ (DSK-99, `PrefetchBytes`).
pub const PREFETCH_MAX: u32 = 8192;
/// Bytes read ahead per [`Disk::read_ahead`] call, so the caller can
/// answer a selection between the pieces.
const PREFETCH_PIECE: usize = 4096;

/// The firmware identification `spork <board> <yymmdd>`, padded with
/// 00h bytes to INQUIRY byte 55, at least one (TGT-97, DSK-10).
const FIRMWARE_ID_MAX: usize = 19;

/// Vendor-specific INQUIRY bytes of the Zip 100, offsets 36–121 (DSK-11).
const ZIP_INQUIRY_TAIL: [u8; 86] = {
    let mut t = [0u8; 86];
    let date = b"08/20/96";
    let copyright = b"(c) Copyright IOMEGA 1995 ";
    let mut i = 0;
    while i < date.len() {
        t[i] = date[i];
        i += 1;
    }
    let mut i = 0;
    while i < copyright.len() {
        t[96 - 36 + i] = copyright[i];
        i += 1;
    }
    t
};

/// Configuration of one disk target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskConfig {
    /// Fixed, removable, floppy, magneto-optical or Zip 100 (DSK-1).
    pub device_type: DeviceType,
    /// Block size at mount time (CFG-012).
    pub block_size: u32,
    /// `TypeModifier` (DSK-2).
    pub type_modifier: u8,
    /// Vendor, product and revision for INQUIRY (CFG-031, CFG-050, DSK-8).
    pub identity: Identity,
    /// `spork <board> <yymmdd>` appended to INQUIRY (TGT-97, DSK-10).
    pub firmware_id: &'static [u8],
    /// `EnableSCSI2`: INQUIRY version 2, else 1 (TGT-97).
    pub scsi2: bool,
    pub quirks: Quirks,
    /// Quirk QRK-501: a short eject-button press ejects a locked medium
    /// (DSK-84).
    pub eject_overrides_lock: bool,
    /// Quirk QRK-502: a stopped unit serves medium access (DSK-79).
    pub stopped_unit_serves_media: bool,
    /// Quirk QRK-503: the original mode page layout (DSK-95a).
    pub original_mode_pages: bool,
    /// Quirk QRK-802: the OMTI commands C0h and C2h (DSK-98, TGT-111).
    pub omti_commands: bool,
    /// Geometry from `SectorsPerTrack`/`HeadsPerCylinder` (DSK-48) or the
    /// VHD footer (DSK-38); `None` derives it from the capacity (DSK-49).
    pub geometry: Option<Geometry>,
    /// `ReinsertAfterEject` (DSK-82).
    pub reinsert_after_eject: bool,
    /// `ReinsertCDOnInquiry` (DSK-83).
    pub reinsert_on_inquiry: bool,
    /// `StartEjected`: a removable medium starts ejected.
    pub start_ejected: bool,
    /// `PrefetchBytes`: bytes read ahead after a READ, up to
    /// [`PREFETCH_MAX`]; 0 turns read-ahead off (DSK-99).
    pub prefetch_bytes: u32,
    /// The SASI controller personality of the device preset (SAS-2,
    /// SAS-8).
    pub sasi: Option<SasiController>,
    /// Writes go to an overlay (DSK-100): fixed, removable and
    /// magneto-optical disks with `overlay = true` or `kiosk = true`.
    pub overlay: bool,
    /// The overlay is emptied at every power-up (DSK-113).
    pub kiosk: bool,
}

impl DiskConfig {
    /// The configuration from the settings of one target. `block_size` is
    /// the mount-time block size from discovery (CFG-012).
    pub fn from_settings(
        system: &SystemSettings<'_>,
        device: &DeviceSettings<'_>,
        device_type: DeviceType,
        block_size: u32,
        identity: Identity,
        firmware_id: &'static [u8],
    ) -> DiskConfig {
        DiskConfig {
            device_type,
            block_size,
            type_modifier: device.type_modifier,
            identity,
            firmware_id,
            scsi2: system.enable_scsi2,
            quirks: device.profile(),
            eject_overrides_lock: device.quirks.contains(Quirk::EjectOverridesLock),
            stopped_unit_serves_media: device.quirks.contains(Quirk::StoppedUnitServesMedia),
            original_mode_pages: device.quirks.contains(Quirk::OriginalModePages),
            omti_commands: device.quirks.contains(Quirk::OmtiCommands),
            geometry: Geometry::configured(device.sectors_per_track, device.heads_per_cylinder),
            reinsert_after_eject: device.reinsert_after_eject,
            reinsert_on_inquiry: device.reinsert_cd_on_inquiry,
            start_ejected: device.start_ejected,
            prefetch_bytes: device.prefetch_bytes,
            sasi: device.preset.and_then(|p| p.sasi()),
            overlay: (device.overlay || device.kiosk)
                && matches!(
                    device_type,
                    DeviceType::Fixed | DeviceType::Removable | DeviceType::MagnetoOptical
                ),
            kiosk: device.kiosk
                && matches!(
                    device_type,
                    DeviceType::Fixed | DeviceType::Removable | DeviceType::MagnetoOptical
                ),
        }
    }
}

/// Things that happened inside the unit for the firmware to act on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Events {
    /// The medium was ejected: blink the status LED and mount the next
    /// image of the target's image set with [`Disk::replace_image`]
    /// (DSK-80).
    pub ejected: bool,
    /// A short eject-button press found the medium locked by PREVENT
    /// MEDIUM REMOVAL and left it in; log it (DSK-84).
    pub eject_prevented: bool,
    /// A host read the geometry pages and the capacity is not a whole
    /// number of cylinders; log the warning once (DSK-52).
    pub geometry_mismatch: bool,
    /// The host set the drive geometry of a SASI personality: store
    /// [`Disk::host_geometry`] with the image (SAS-3a).
    pub geometry_set: bool,
}

/// The transfer buffer of a [`Disk`]. Data phases pause only at block
/// boundaries while a block fits into it (DSK-60). Disks that never run
/// commands at the same time may share one buffer through a handle.
pub trait Buffer {
    fn bytes(&mut self) -> &mut [u8];

    /// Changes whenever the buffer may have been written through another
    /// handle since the last [`bytes`](Buffer::bytes) of this one. A disk
    /// keeps read-ahead data in the buffer only while it stays the same
    /// (DSK-99). A buffer that only its disk uses keeps it constant.
    fn generation(&self) -> u32 {
        0
    }
}

impl<const N: usize> Buffer for [u8; N] {
    fn bytes(&mut self) -> &mut [u8] {
        self
    }
}

/// Image bytes `start..start + len` read ahead into the start of the
/// transfer buffer, which [`Disk::read_ahead`] fills up to `want` bytes
/// (DSK-99). `generation` is the buffer's generation after the last use by
/// this disk.
#[derive(Clone, Copy, Debug)]
struct ReadAhead {
    start: u64,
    len: usize,
    want: usize,
    generation: u32,
}

/// A direct-access device on an image, with transfer buffer `B`.
pub struct Disk<S, T, B = [u8; 8192]> {
    config: DiskConfig,
    image: Option<S>,
    delay: T,
    block_size: u32,
    started: bool,
    ejected: bool,
    /// One bit per initiator slot (IDs 0–15, 16 unidentified) that
    /// prevents medium removal (DSK-73a).
    prevent: u32,
    unit_attention: Option<Asc>,
    events: Events,
    geometry_checked: bool,
    firmware_tail: [u8; FIRMWARE_ID_MAX + 1],
    firmware_tail_len: usize,
    ahead: Option<ReadAhead>,
    /// Where the last READ ended: a read starting there continues it, and
    /// only then, or on the first read, is read ahead (DSK-99a).
    last_end: Option<u64>,
    /// The drive geometry a host set on a SASI personality (SAS-3).
    host_geometry: Option<HostGeometry>,
    buf: B,
}

/// WRITE without verify, pieces in the halves of `buf` in turn: the image
/// writes one piece while the bus receives the next (PLT-060). Each piece
/// is written only after it was received without parity error.
async fn write_overlapped<S: ImageStore, D: DataPhase>(
    image: &mut S,
    buf: &mut [u8],
    data: &mut D,
    mut pos: u64,
    end: u64,
    bs: u64,
) -> Result<(), CommandError> {
    let half = buf.len() / 2;
    let (mut cur, mut next) = buf.split_at_mut(half);
    let mut len = piece_len(bs, half, end - pos);
    data.data_out(&mut cur[..len])
        .await
        .map_err(|e| data_out_error(e, pos / bs))?;
    loop {
        let at = pos + len as u64;
        if at >= end {
            return image
                .write(pos, &cur[..len])
                .await
                .map_err(|e| write_error(e, pos / bs));
        }
        let next_len = piece_len(bs, half, end - at);
        // The image write goes first: it starts its transfer before the
        // bus receive takes over.
        let (written, received) = join(
            image.write(pos, &cur[..len]),
            data.data_out(&mut next[..next_len]),
        )
        .await;
        // A bus error other than parity ends the connection, whatever the
        // image write did.
        if let Err(e @ (BusError::Timeout | BusError::Reset)) = received {
            return Err(CommandError::Bus(e));
        }
        written.map_err(|e| write_error(e, pos / bs))?;
        received.map_err(|e| data_out_error(e, at / bs))?;
        core::mem::swap(&mut cur, &mut next);
        pos = at;
        len = next_len;
    }
}

/// READ data phases from `pos` to `end`, pieces in the halves of `buf` in
/// turn: the image reads the next piece while the bus sends the current
/// one (PLT-060). A block larger than half the buffer goes alone through
/// the whole buffer. `hit` is the range of `buf` that already holds the
/// data from `pos` on, read ahead into the first half (DSK-99).
async fn read_pieces<S: ImageStore, D: DataPhase>(
    image: &mut S,
    buf: &mut [u8],
    data: &mut D,
    mut pos: u64,
    end: u64,
    bs: u64,
    hit: Option<(usize, usize)>,
) -> Result<(), CommandError> {
    let half = buf.len() / 2;
    let (size, (mut cur, mut next)) = if bs as usize <= half {
        (half, buf.split_at_mut(half))
    } else {
        (buf.len(), (buf, &mut [][..]))
    };
    let (mut from, mut len) = match hit {
        Some((from, to)) if to <= half => (from, (to - from).min((end - pos) as usize)),
        _ => {
            let len = piece_len(bs, size, end - pos);
            // DSK-99b: a read that fits one piece goes to the bus as its
            // blocks arrive.
            if let (true, Some(progress)) = (
                len as u64 == end - pos && len as u64 > bs,
                image.read_progress(),
            ) {
                return stream_piece(image, &mut cur[..len], data, pos, bs, progress).await;
            }
            image
                .read(pos, &mut cur[..len])
                .await
                .map_err(|e| read_error(e, pos / bs))?;
            (0, len)
        }
    };
    loop {
        let at = pos + len as u64;
        let piece = &cur[from..from + len];
        if at >= end {
            data.data_in(piece).await?;
            return Ok(());
        }
        let next_len = piece_len(bs, size, end - at);
        if next.is_empty() {
            data.data_in(piece).await?;
            image
                .read(at, &mut cur[..next_len])
                .await
                .map_err(|e| read_error(e, at / bs))?;
        } else {
            // The image read goes first: it starts its transfer before the
            // bus send takes over.
            let (read, sent) =
                join(image.read(at, &mut next[..next_len]), data.data_in(piece)).await;
            sent?;
            read.map_err(|e| read_error(e, at / bs))?;
            core::mem::swap(&mut cur, &mut next);
        }
        from = 0;
        pos = at;
        len = next_len;
    }
}

/// DSK-99b: reads `buf.len()` bytes from `pos` into `buf` and sends them
/// in the same DATA IN phase as they arrive: while the read runs, the
/// blocks below the store's progress mark go out, the rest once the read
/// is done. A read error after some blocks went out ends the command with
/// its sense all the same; the host takes no data from a command that
/// ends with CHECK CONDITION.
async fn stream_piece<S: ImageStore, D: DataPhase>(
    image: &mut S,
    buf: &mut [u8],
    data: &mut D,
    pos: u64,
    bs: u64,
    progress: &'static core::sync::atomic::AtomicUsize,
) -> Result<(), CommandError> {
    use core::cell::Cell;
    use core::sync::atomic::Ordering;
    let len = buf.len();
    let start = buf.as_mut_ptr();
    progress.store(0, Ordering::Relaxed);
    // None while the read runs, then whether it succeeded.
    let done: Cell<Option<bool>> = Cell::new(None);
    let read = async {
        // SAFETY: the store writes `buf` through this slice; the sender
        // below reads only the part below the progress mark, which the
        // store no longer writes (`ImageStore::read_progress`), or all of
        // it once the read returned.
        let r = image
            .read(pos, unsafe { core::slice::from_raw_parts_mut(start, len) })
            .await;
        done.set(Some(r.is_ok()));
        r
    };
    let send = async {
        let mut sent = 0;
        while sent < len {
            let finished = done.get();
            if finished == Some(false) {
                break;
            }
            let mark = progress.load(Ordering::Acquire);
            let base = start as usize;
            let ready = if finished.is_some() {
                len
            } else if mark > base && mark <= base + len {
                // Whole blocks only.
                (mark - base) / bs as usize * bs as usize
            } else {
                sent
            };
            if ready > sent {
                // SAFETY: bytes `sent..ready` are in and checked, see above.
                let part = unsafe { core::slice::from_raw_parts(start.add(sent), ready - sent) };
                data.data_in(part).await?;
                sent = ready;
            } else {
                embassy_futures::yield_now().await;
            }
        }
        Ok::<(), BusError>(())
    };
    let (read, sent) = join(read, send).await;
    sent?;
    read.map_err(|e| read_error(e, pos / bs))?;
    Ok(())
}

fn sense(key: SenseKey, a: Asc) -> CommandError {
    Sense::new(key, a).into()
}

fn sense_at(key: SenseKey, a: Asc, lba: u64) -> CommandError {
    Sense::new(key, a).with_information(lba as u32).into()
}

fn illegal(a: Asc) -> CommandError {
    sense(SenseKey::IllegalRequest, a)
}

/// A parameter list outside the manual's ranges (SAS-3): invalid command
/// on the controllers whose code tables have no parameter error, illegal
/// parameter on the others.
fn parameter_error(c: SasiController) -> CommandError {
    match c {
        SasiController::XebecS1410 | SasiController::Wd1002Shd => {
            illegal(asc::INVALID_COMMAND_OPERATION_CODE)
        }
        _ => illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST),
    }
}

/// LOGICAL UNIT NOT READY, INITIALIZING COMMAND REQUIRED (DSK-75).
fn not_ready_stopped() -> Sense {
    Sense::new(
        SenseKey::NotReady,
        asc::LUN_NOT_READY_INITIALIZING_COMMAND_REQUIRED,
    )
}

/// LOGICAL BLOCK ADDRESS OUT OF RANGE with the first invalid address in
/// the information field: `lba` when it lies beyond the capacity, else
/// the capacity (DSK-56, SCSI-2 9.1.4).
pub fn out_of_range(lba: u64, capacity: u64) -> CommandError {
    sense_at(
        SenseKey::IllegalRequest,
        asc::LBA_OUT_OF_RANGE,
        lba.max(capacity),
    )
}

/// RelAdr (CDB byte 1 bit 0) of the commands that define it; the target
/// does not support relative addressing (DSK-53a).
pub fn rel_adr(cdb: &Cdb<'_>) -> bool {
    matches!(
        cdb.opcode(),
        opcode::READ_10
            | opcode::READ_12
            | opcode::WRITE_10
            | opcode::WRITE_12
            | opcode::WRITE_AND_VERIFY_10
            | opcode::WRITE_AND_VERIFY_12
            | opcode::VERIFY_10
            | opcode::VERIFY_12
            | opcode::READ_CAPACITY_10
            | opcode::PRE_FETCH
            | opcode::SYNCHRONIZE_CACHE_10
            | opcode::LOCK_UNLOCK_CACHE
    ) && cdb.field(1, 1) & 0x01 != 0
}

/// Sense for a failed image read at `lba` (DSK-58).
fn read_error(e: StoreError, lba: u64) -> CommandError {
    match e {
        StoreError::Seek => sense_at(SenseKey::MediumError, asc::NO_SEEK_COMPLETE, lba),
        _ => sense_at(SenseKey::MediumError, asc::UNRECOVERED_READ_ERROR, lba),
    }
}

/// Sense for a failed image write at `lba` (DSK-58).
fn write_error(e: StoreError, lba: u64) -> CommandError {
    match e {
        StoreError::Seek => sense_at(SenseKey::MediumError, asc::NO_SEEK_COMPLETE, lba),
        StoreError::Read => sense_at(SenseKey::MediumError, asc::UNRECOVERED_READ_ERROR, lba),
        StoreError::Write => sense_at(
            SenseKey::MediumError,
            asc::WRITE_ERROR_AUTO_REALLOCATION_FAILED,
            lba,
        ),
    }
}

/// A DATA OUT phase that failed; a parity error ends the command with
/// ABORTED COMMAND and the block being received (DSK-59, TGT-81).
fn data_out_error(e: BusError, lba: u64) -> CommandError {
    match e {
        BusError::Parity => sense_at(SenseKey::AbortedCommand, asc::SCSI_PARITY_ERROR, lba),
        e => CommandError::Bus(e),
    }
}

/// Bytes moved per data phase call: whole blocks that fit into the buffer,
/// or the buffer when one block is larger.
fn piece_len(block_size: u64, buffer: usize, remaining: u64) -> usize {
    let whole = (buffer as u64 / block_size) * block_size;
    let max = if whole == 0 { buffer as u64 } else { whole };
    remaining.min(max) as usize
}

/// Compares `expected` with the image from `offset` on; returns the byte
/// index of the first difference.
async fn compare<S: ImageStore>(
    image: &mut S,
    offset: u64,
    expected: &[u8],
) -> Result<Option<usize>, StoreError> {
    let mut tmp = [0u8; 256];
    let mut done = 0;
    while done < expected.len() {
        let n = (expected.len() - done).min(tmp.len());
        image.read(offset + done as u64, &mut tmp[..n]).await?;
        if let Some(i) = tmp[..n]
            .iter()
            .zip(&expected[done..done + n])
            .position(|(a, b)| a != b)
        {
            return Ok(Some(done + i));
        }
        done += n;
    }
    Ok(None)
}

impl<S: ImageStore, T: Delay, const N: usize> Disk<S, T, [u8; N]> {
    pub fn new(config: DiskConfig, image: Option<S>, delay: T) -> Self {
        Self::with_buffer(config, image, delay, [0u8; N])
    }
}

impl<S: ImageStore, T: Delay, B: Buffer> Disk<S, T, B> {
    pub fn with_buffer(config: DiskConfig, image: Option<S>, delay: T, buf: B) -> Self {
        let mut firmware_tail = [0u8; FIRMWARE_ID_MAX + 1];
        let len = config.firmware_id.len().min(FIRMWARE_ID_MAX);
        firmware_tail[..len].copy_from_slice(&config.firmware_id[..len]);
        let removable = config.device_type != DeviceType::Fixed;
        Self {
            block_size: config.block_size,
            started: true,
            ejected: removable && config.start_ejected,
            config,
            image,
            delay,
            prevent: 0,
            unit_attention: None,
            events: Events::default(),
            geometry_checked: false,
            firmware_tail,
            // A 00h byte follows the string.
            firmware_tail_len: FIRMWARE_ID_MAX + 1,
            ahead: None,
            last_end: None,
            host_geometry: None,
            buf,
        }
    }

    pub fn config(&self) -> &DiskConfig {
        &self.config
    }

    /// The live block size (CFG-012, changed by MODE SELECT).
    pub fn block_size(&self) -> u32 {
        self.block_size
    }

    /// Capacity in blocks of the live block size, from the image size at
    /// this moment (DSK-21, DSK-70); on a SASI personality at most what
    /// the host-set geometry addresses (SAS-3).
    pub fn capacity(&self) -> u64 {
        let image = self
            .image
            .as_ref()
            .map_or(0, |i| i.size() / u64::from(self.block_size));
        match (self.config.sasi, self.host_geometry) {
            (Some(c), Some(g)) => image.min(g.blocks(c)),
            _ => image,
        }
    }

    /// The drive geometry in effect on a SASI personality (SAS-3).
    pub fn host_geometry(&self) -> Option<HostGeometry> {
        self.host_geometry
    }

    /// Sets the drive geometry, as stored with the image (SAS-3a).
    pub fn set_host_geometry(&mut self, g: Option<HostGeometry>) {
        self.host_geometry = g;
    }

    pub fn image(&self) -> Option<&S> {
        self.image.as_ref()
    }

    /// The image, for access around the disk (tape COPY); drops the
    /// read-ahead data (DSK-99).
    pub fn image_mut(&mut self) -> Option<&mut S> {
        self.drop_read_ahead();
        self.image.as_mut()
    }

    /// The image, for work that leaves the blocks it holds as they are,
    /// such as the room of an overlay file (DSK-100): unlike
    /// [`Disk::image_mut`] it keeps the read-ahead (DSK-99).
    pub fn image_same_blocks(&mut self) -> Option<&mut S> {
        self.image.as_mut()
    }

    /// Mounts another image, e.g. the next one of the image set after an
    /// eject (DSK-80), and returns the previous one.
    pub fn replace_image(&mut self, image: Option<S>) -> Option<S> {
        self.drop_read_ahead();
        core::mem::replace(&mut self.image, image)
    }

    pub fn is_removable(&self) -> bool {
        self.config.device_type != DeviceType::Fixed
    }

    pub fn is_ejected(&self) -> bool {
        self.ejected
    }

    /// The unit is started (START STOP UNIT, DSK-79).
    pub fn is_started(&self) -> bool {
        self.started
    }

    /// Some initiator prevents medium removal (DSK-73a).
    pub fn is_locked(&self) -> bool {
        self.prevent != 0
    }

    /// Ejects the medium of a removable type, regardless of a removal lock
    /// (eject button, image selection; DSK-73a, DSK-80).
    pub fn eject(&mut self) {
        if self.is_removable() && !self.ejected {
            self.drop_read_ahead();
            self.ejected = true;
            self.events.ejected = true;
        }
    }

    /// Closes the tray of an ejected medium, starts the unit and posts
    /// unit attention `06/28/00` for every initiator (DSK-81).
    pub fn load(&mut self) {
        if self.ejected {
            self.ejected = false;
            self.started = true;
            self.unit_attention = Some(asc::NOT_READY_TO_READY_CHANGE);
        }
    }

    /// An eject button press toggles the medium of a removable type;
    /// fixed disks ignore it (DSK-84). A short press leaves a medium that
    /// a host locked with PREVENT MEDIUM REMOVAL in and reports
    /// [`Events::eject_prevented`], unless quirk QRK-501 is in effect; a
    /// long press ejects it and releases the lock (DSK-73a).
    pub fn eject_button(&mut self, long: bool) {
        if !self.is_removable() {
            return;
        }
        if self.ejected {
            self.load();
        } else if self.is_locked() && !long && !self.config.eject_overrides_lock {
            self.events.eject_prevented = true;
        } else {
            self.prevent = 0;
            self.eject();
        }
    }

    /// Returns and clears the events since the last call.
    pub fn take_events(&mut self) -> Events {
        core::mem::take(&mut self.events)
    }

    /// The readiness check of TEST UNIT READY (DSK-75, DSK-82).
    fn unit_readiness(&mut self) -> Result<(), Sense> {
        self.medium_present()?;
        if !self.started {
            return Err(not_ready_stopped());
        }
        Ok(())
    }

    /// The readiness check of medium access (DSK-79, DSK-86): a stopped
    /// unit fails unless quirk QRK-502 is in effect.
    fn readiness(&mut self) -> Result<(), Sense> {
        self.medium_present()?;
        if !self.started && !self.config.stopped_unit_serves_media {
            return Err(not_ready_stopped());
        }
        Ok(())
    }

    /// `02/3A00` for a removable type without an image or with the medium
    /// ejected, then closes the tray with `ReinsertAfterEject` (DSK-82);
    /// `02/0402` for a fixed disk without an image (DSK-75).
    fn medium_present(&mut self) -> Result<(), Sense> {
        if self.image.is_none() {
            return Err(if self.is_removable() {
                Sense::new(SenseKey::NotReady, asc::MEDIUM_NOT_PRESENT)
            } else {
                not_ready_stopped()
            });
        }
        if self.ejected {
            if self.config.reinsert_after_eject {
                self.load();
            }
            return Err(Sense::new(SenseKey::NotReady, asc::MEDIUM_NOT_PRESENT));
        }
        Ok(())
    }

    /// Fails with LOGICAL BLOCK ADDRESS OUT OF RANGE when the range ends
    /// beyond the capacity, without wrap-around (DSK-55, DSK-56).
    fn check_range(&self, r: BlockRange) -> Result<(), CommandError> {
        let capacity = self.capacity();
        match r.lba.checked_add(u64::from(r.blocks)) {
            Some(end) if end <= capacity => Ok(()),
            _ => Err(out_of_range(r.lba, capacity)),
        }
    }

    fn check_writable(&self) -> Result<(), CommandError> {
        if self.image.as_ref().is_some_and(|i| i.read_only()) {
            Err(sense(SenseKey::DataProtect, asc::WRITE_PROTECTED))
        } else {
            Ok(())
        }
    }

    async fn floppy_delay(&mut self) {
        if self.config.device_type == DeviceType::Floppy {
            self.delay.delay_us(SLOW_DELAY_US).await;
        }
    }

    fn image_and_buf(&mut self) -> (&mut S, &mut [u8]) {
        (
            self.image.as_mut().expect("readiness checked"),
            self.buf.bytes(),
        )
    }

    /// READ(6/10/12/16) (DSK-53, DSK-55 to DSK-58, DSK-60 to DSK-62).
    /// A read that starts in the read-ahead data sends that part from the
    /// buffer, and the next read ahead follows the last block read
    /// (DSK-99). Only the first read and a read that continues the previous
    /// one read ahead: after a read elsewhere, the card would be busy with
    /// data the host most likely does not ask for when its next command
    /// comes (DSK-99a).
    async fn read<D: DataPhase>(
        &mut self,
        r: BlockRange,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        if r.blocks == 0 {
            return Ok(());
        }
        self.check_range(r)?;
        self.floppy_delay().await;
        let bs = u64::from(self.block_size);
        let pos = r.lba * bs;
        let end = pos + u64::from(r.blocks) * bs;
        let window = self.ahead.take();
        let hit = window.and_then(|a| self.ahead_at(&a, pos));
        let sequential = self.last_end.is_none_or(|e| e == pos);
        self.last_end = Some(end);
        let capacity = self.capacity() * bs;
        let (image, buf) = self.image_and_buf();
        let half = buf.len() / 2;
        read_pieces(image, buf, data, pos, end, bs, hit).await?;
        let generation = self.buf.generation();
        self.ahead = match (window, hit) {
            // The read ended inside the read-ahead data, which stays.
            (Some(a), Some((offset, len))) if ((end - pos) as usize) < len - offset => {
                Some(ReadAhead { generation, ..a })
            }
            _ if !sequential => None,
            _ => {
                let want = (self.config.prefetch_bytes.min(PREFETCH_MAX) as u64)
                    .min(half as u64)
                    .min(capacity - end);
                let want = (want / bs * bs) as usize;
                (want > 0).then_some(ReadAhead {
                    start: end,
                    len: 0,
                    want,
                    generation,
                })
            }
        };
        Ok(())
    }

    /// Where the read-ahead data `a` holds the image byte `pos`: the
    /// range of the buffer from there to the end of the data, while the
    /// buffer still holds it.
    fn ahead_at(&self, a: &ReadAhead, pos: u64) -> Option<(usize, usize)> {
        let valid =
            a.generation == self.buf.generation() && pos >= a.start && pos < a.start + a.len as u64;
        valid.then(|| ((pos - a.start) as usize, a.len))
    }

    /// Read-ahead is pending: the last READ left room for more data, and
    /// the buffer still holds what was read ahead so far (DSK-99).
    pub fn wants_read_ahead(&self) -> bool {
        self.ahead.is_some_and(|a| {
            a.len < a.want
                && a.generation == self.buf.generation()
                && self.started
                && !self.ejected
                && self.image.is_some()
        })
    }

    /// Reads the next piece of the pending read-ahead, at most 4 KiB, into
    /// the transfer buffer (DSK-99). Returns whether more remains; the
    /// caller runs it while the bus is free and stops between pieces for a
    /// selection. A failed read drops the read-ahead.
    pub async fn read_ahead(&mut self) -> bool {
        if !self.wants_read_ahead() {
            return false;
        }
        let Some(mut a) = self.ahead.take() else {
            return false;
        };
        let bs = self.block_size as usize;
        let n = (PREFETCH_PIECE / bs * bs).max(bs).min(a.want - a.len);
        let (image, buf) = self.image_and_buf();
        if image
            .read(a.start + a.len as u64, &mut buf[a.len..a.len + n])
            .await
            .is_err()
        {
            return false;
        }
        a.len += n;
        a.generation = self.buf.generation();
        self.ahead = Some(a);
        a.len < a.want
    }

    /// Drops the read-ahead data: the image or its block size changed, or
    /// the buffer is needed for something else (DSK-99).
    fn drop_read_ahead(&mut self) {
        self.ahead = None;
    }

    /// WRITE(6/10/12/16) and WRITE AND VERIFY(10/12/16) (DSK-54 to DSK-59,
    /// DSK-63, DSK-65). Each piece is written only after it was received
    /// without parity error.
    async fn write<D: DataPhase>(
        &mut self,
        r: BlockRange,
        verify: bool,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.drop_read_ahead();
        self.readiness()?;
        self.check_writable()?;
        if r.blocks == 0 {
            return Ok(());
        }
        self.check_range(r)?;
        self.floppy_delay().await;
        let bs = u64::from(self.block_size);
        let (image, buf) = self.image_and_buf();
        let mut pos = r.lba * bs;
        let end = pos + u64::from(r.blocks) * bs;
        data.expect_data_out(usize::try_from(end - pos).unwrap_or(usize::MAX));
        if !verify && bs as usize <= buf.len() / 2 {
            write_overlapped(image, buf, data, pos, end, bs).await?;
            // The data is on the medium before the command completes.
            return image
                .flush()
                .await
                .map_err(|e| write_error(e, end / bs - 1));
        }
        while pos < end {
            let len = piece_len(bs, buf.len(), end - pos);
            data.data_out(&mut buf[..len])
                .await
                .map_err(|e| data_out_error(e, pos / bs))?;
            image
                .write(pos, &buf[..len])
                .await
                .map_err(|e| write_error(e, pos / bs))?;
            if verify {
                let diff = compare(image, pos, &buf[..len])
                    .await
                    .map_err(|e| read_error(e, pos / bs))?;
                if let Some(i) = diff {
                    let lba = (pos + i as u64) / bs;
                    return Err(sense_at(
                        SenseKey::Miscompare,
                        asc::MISCOMPARE_DURING_VERIFY,
                        lba,
                    ));
                }
            }
            pos += len as u64;
        }
        image
            .flush()
            .await
            .map_err(|e| write_error(e, end / bs - 1))
    }

    /// WRITE SAME(10) (TGT-167, SCSI-2 9.2.24): one block received and
    /// written to every block of the range, with LBdata its logical block
    /// address in the first four bytes of each.
    async fn write_same<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let flags = cdb.field(1, 1) as u8 & 0x07;
        // RelAdr and PBdata are not supported, LBdata alone is.
        if flags & !WRITE_SAME_LBDATA != 0 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let lb_data = flags & WRITE_SAME_LBDATA != 0;
        self.drop_read_ahead();
        self.readiness()?;
        self.check_writable()?;
        let lba = cdb.field(2, 4);
        let capacity = self.capacity();
        let blocks = match cdb.field(7, 2) {
            0 if lba >= capacity => return Err(out_of_range(lba, capacity)),
            0 => capacity - lba,
            n => n,
        };
        let r = BlockRange {
            lba,
            blocks: u32::try_from(blocks).unwrap_or(u32::MAX),
        };
        self.check_range(r)?;
        self.floppy_delay().await;
        let bs = self.block_size as usize;
        let (image, buf) = self.image_and_buf();
        if bs > buf.len() {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        data.expect_data_out(bs);
        data.data_out(&mut buf[..bs])
            .await
            .map_err(|e| data_out_error(e, lba))?;
        // The block repeated through the buffer, written a piece at a time.
        let per_piece = buf.len() / bs;
        for i in 1..per_piece {
            buf.copy_within(..bs, i * bs);
        }
        let end = lba + blocks;
        let mut at = lba;
        while at < end {
            let n = (end - at).min(per_piece as u64) as usize;
            if lb_data {
                for i in 0..n {
                    let address = (at + i as u64) as u32;
                    buf[i * bs..i * bs + 4].copy_from_slice(&address.to_be_bytes());
                }
            }
            image
                .write(at * bs as u64, &buf[..n * bs])
                .await
                .map_err(|e| write_error(e, at))?;
            at += n as u64;
        }
        image.flush().await.map_err(|e| write_error(e, end - 1))
    }

    /// VERIFY(10/12/16) (DSK-64, DSK-66).
    async fn verify<D: DataPhase>(
        &mut self,
        r: BlockRange,
        byte_check: bool,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.drop_read_ahead();
        self.readiness()?;
        if r.blocks == 0 {
            return Ok(());
        }
        self.check_range(r)?;
        self.floppy_delay().await;
        let bs = u64::from(self.block_size);
        let (image, buf) = self.image_and_buf();
        let mut pos = r.lba * bs;
        let end = pos + u64::from(r.blocks) * bs;
        while pos < end {
            let len = piece_len(bs, buf.len(), end - pos);
            if byte_check {
                data.data_out(&mut buf[..len])
                    .await
                    .map_err(|e| data_out_error(e, pos / bs))?;
                let diff = compare(image, pos, &buf[..len])
                    .await
                    .map_err(|e| read_error(e, pos / bs))?;
                if let Some(i) = diff {
                    let lba = (pos + i as u64) / bs;
                    return Err(sense_at(
                        SenseKey::Miscompare,
                        asc::MISCOMPARE_DURING_VERIFY,
                        lba,
                    ));
                }
            } else {
                image
                    .read(pos, &mut buf[..len])
                    .await
                    .map_err(|e| read_error(e, pos / bs))?;
            }
            pos += len as u64;
        }
        Ok(())
    }

    /// READ CAPACITY(10) and READ CAPACITY(16) (DSK-67 to DSK-70).
    async fn read_capacity<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        sixteen: bool,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let (lba, pmi, alloc) = if sixteen {
            (
                cdb.field(2, 8),
                cdb.field(14, 1) & 1 != 0,
                cdb.field(10, 4) as usize,
            )
        } else {
            (cdb.field(2, 4), cdb.field(8, 1) & 1 != 0, 8)
        };
        if !pmi && lba != 0 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        self.readiness()?;
        let capacity = self.capacity();
        if capacity == 0 {
            return Err(sense(SenseKey::NotReady, asc::MEDIUM_NOT_PRESENT));
        }
        let last = if pmi && self.config.quirks == Quirks::Ewsd {
            u64::from(EWSD_PMI_LAST_LBA)
        } else {
            capacity - 1
        };
        let mut out = [0u8; 32];
        let len = if sixteen {
            out[0..8].copy_from_slice(&last.to_be_bytes());
            out[8..12].copy_from_slice(&self.block_size.to_be_bytes());
            alloc.min(32)
        } else {
            out[0..4].copy_from_slice(&(last.min(0xFFFF_FFFF) as u32).to_be_bytes());
            out[4..8].copy_from_slice(&self.block_size.to_be_bytes());
            8
        };
        if len > 0 {
            data.data_in(&out[..len]).await?;
        }
        Ok(())
    }

    /// Receives and discards `len` bytes of DATA OUT.
    async fn discard<D: DataPhase>(
        &mut self,
        mut len: usize,
        data: &mut D,
    ) -> Result<(), BusError> {
        self.drop_read_ahead();
        while len > 0 {
            let n = len.min(self.buf.bytes().len());
            data.data_out(&mut self.buf.bytes()[..n]).await?;
            len -= n;
        }
        Ok(())
    }

    /// FORMAT UNIT (DSK-71): fails on a write-protected image; parameter
    /// lists are received and discarded, the image stays unchanged.
    async fn format_unit<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        self.check_writable()?;
        if cdb.field(1, 1) & 0x10 == 0 {
            return Ok(());
        }
        let mut header = [0u8; 4];
        data.data_out(&mut header).await?;
        let mut len = usize::from(u16::from_be_bytes([header[2], header[3]]));
        if header[1] & 0x08 != 0 {
            let mut pattern = [0u8; 4];
            data.data_out(&mut pattern).await?;
            len += usize::from(u16::from_be_bytes([pattern[2], pattern[3]]));
        }
        self.discard(len, data).await?;
        Ok(())
    }

    /// SEEK(6) and SEEK(10) (DSK-72).
    async fn seek(&mut self, ctx: &Context, lba: u64) -> Result<(), CommandError> {
        self.readiness()?;
        let capacity = self.capacity();
        if lba >= capacity {
            return Err(out_of_range(lba, capacity));
        }
        let slow = self.config.device_type == DeviceType::Floppy || ctx.mode == HostMode::Scsi1;
        self.delay
            .delay_us(if slow { SLOW_DELAY_US } else { SEEK_DELAY_US })
            .await;
        Ok(())
    }

    /// ERASE(10) and ERASE(12) on a magneto-optical device (DSK-77):
    /// checked like a write, without effect.
    fn erase(&mut self, r: BlockRange) -> Result<(), CommandError> {
        self.drop_read_ahead();
        self.readiness()?;
        self.check_writable()?;
        self.check_range(r)
    }

    /// START STOP UNIT (DSK-79).
    fn start_stop(&mut self, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        self.drop_read_ahead();
        let b4 = cdb.field(4, 1);
        let start = b4 & 0x01 != 0;
        let load_eject = b4 & 0x02 != 0;
        if !(load_eject && self.is_removable()) {
            self.started = start;
            return Ok(());
        }
        if start {
            self.load();
            self.started = true;
        } else if !self.ejected {
            if self.is_locked() {
                return Err(illegal(asc::MEDIUM_REMOVAL_PREVENTED));
            }
            self.eject();
        }
        Ok(())
    }

    /// PREVENT ALLOW MEDIUM REMOVAL (DSK-73a).
    fn prevent_allow(&mut self, ctx: &Context, cdb: &Cdb<'_>) {
        if !self.is_removable() {
            return;
        }
        let slot = ctx.initiator.map_or(16, |i| u32::from(i & 0x0F));
        if cdb.field(4, 1) & 0x01 != 0 {
            self.prevent |= 1 << slot;
        } else {
            self.prevent &= !(1 << slot);
        }
    }

    /// READ DEFECT DATA(10) (DSK-74).
    async fn read_defect_data<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        let header = [0, cdb.field(2, 1) as u8, 0, 0];
        let n = (cdb.field(7, 2) as usize).min(header.len());
        if n > 0 {
            data.data_in(&header[..n]).await?;
        }
        Ok(())
    }

    /// Iomega non-sense command of the Zip 100 (DSK-96).
    async fn iomega_non_sense<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let mut page = [0u8; 63];
        let len = match cdb.field(2, 1) {
            0x01 => {
                page[..58].fill(0xFF);
                page[0] = 0x01;
                page[1] = 58 - 2;
                page[2..15].copy_from_slice(&[
                    0x01, 0x00, 0x00, 0x00, 0x05, 0xDC, 0x06, 0x0C, 0x05, 0xDC, 0x06, 0x0C, 0x00,
                ]);
                58
            }
            0x02 => {
                page[0] = 0x02;
                page[1] = 63 - 2;
                page[3] = 0x02;
                page[6] = 0x02;
                page[7] = 0xFF;
                page[8] = 0xFF;
                page[14] = 0x7E;
                page[18] = 0x7E;
                page[20] = 0x00;
                for (i, b) in page[25..45].iter_mut().enumerate() {
                    *b = b'A' + i as u8;
                }
                page[0x3E] = 0x01;
                63
            }
            _ => return Err(illegal(asc::LOGICAL_UNIT_NOT_SUPPORTED)),
        };
        let n = len.min(cdb.field(4, 1) as usize);
        if n > 0 {
            data.data_in(&page[..n]).await?;
        }
        Ok(())
    }

    /// The commands of a SASI personality beyond the standard ones
    /// (SAS-9 to SAS-17, SAS-3).
    async fn sasi_command<D: DataPhase>(
        &mut self,
        c: SasiController,
        command: sasi::Command,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        use sasi::Command::*;
        let lba = cdb.field(1, 3) & 0x1F_FFFF;
        match command {
            Standard => Err(CommandError::Unsupported),
            Ready => Ok(self.readiness()?),
            Track => {
                self.readiness()?;
                self.check_address(lba)
            }
            Format => {
                self.readiness()?;
                self.check_writable()
            }
            Discard { len, track } => {
                if track {
                    self.readiness()?;
                    self.check_address(lba)?;
                }
                Ok(self.discard(len, data).await?)
            }
            Zeros(n) => {
                let zeros = [0u8; 1];
                for _ in 0..n {
                    data.data_in(&zeros).await?;
                }
                Ok(())
            }
            BufferOut(len) => {
                self.drop_read_ahead();
                let len = len.unwrap_or(self.block_size as usize);
                let buf = self.buf.bytes();
                let len = len.min(buf.len());
                data.data_out(&mut buf[..len]).await?;
                Ok(())
            }
            BufferIn(len) => {
                self.drop_read_ahead();
                let len = len.unwrap_or(self.block_size as usize);
                let buf = self.buf.bytes();
                let len = len.min(buf.len());
                data.data_in(&buf[..len]).await?;
                Ok(())
            }
            SetGeometry => {
                let mut p = [0u8; 10];
                let n = sasi::parameter_len(c);
                data.data_out(&mut p[..n]).await?;
                let g = HostGeometry::from_parameters(c, &p[..n], self.block_size)
                    .map_err(|_| parameter_error(c))?;
                self.set_geometry(g);
                Ok(())
            }
            GetGeometry => {
                let p = self.host_geometry.map_or([0; 10], |g| g.s1420_parameters());
                data.data_in(&p).await?;
                Ok(())
            }
            AcbModeSelect => self.acb_mode_select(cdb, data).await,
            AcbModeSense => {
                let alloc = cdb.field(4, 1) as usize;
                let g = self.host_geometry.unwrap_or_default();
                let (d, n) =
                    sasi::acb_mode_sense(&g, self.capacity(), self.block_size, alloc >= 22);
                let n = n.min(alloc);
                if n > 0 {
                    data.data_in(&d[..n]).await?;
                }
                Ok(())
            }
        }
    }

    /// MODE SELECT of the ACB-4000 (SAS-3): the block size, and from 22
    /// bytes on the drive parameters.
    async fn acb_mode_select<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let len = cdb.field(4, 1) as usize;
        let mut p = [0u8; 22];
        if len < 12 {
            self.discard(len, data).await?;
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let take = len.min(p.len());
        data.data_out(&mut p[..take]).await?;
        self.discard(len - take, data).await?;
        let block_size = u32::from_be_bytes([0, p[9], p[10], p[11]]);
        if !matches!(block_size, 256 | 512 | 1024) {
            return Err(illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST));
        }
        let g = if take >= 22 && p[12] == 0x01 {
            Some(
                HostGeometry::from_parameters(SasiController::Acb4000, &p, block_size)
                    .map_err(|_| illegal(asc::INVALID_FIELD_IN_PARAMETER_LIST))?,
            )
        } else {
            None
        };
        self.drop_read_ahead();
        self.block_size = block_size;
        if let Some(g) = g {
            self.set_geometry(g);
        }
        Ok(())
    }

    fn set_geometry(&mut self, g: HostGeometry) {
        self.host_geometry = Some(g);
        self.events.geometry_set = true;
    }

    /// Fails with the illegal-address code when `lba` lies beyond the
    /// capacity (SAS-9).
    fn check_address(&self, lba: u64) -> Result<(), CommandError> {
        let capacity = self.capacity();
        if lba >= capacity {
            return Err(out_of_range(lba, capacity));
        }
        Ok(())
    }

    /// Geometry reported in the mode pages (DSK-38, DSK-48 to DSK-50).
    fn geometry(&self) -> Geometry {
        let blocks = self.capacity();
        if self.config.device_type == DeviceType::Floppy {
            FloppyFormat::of(blocks, self.block_size, self.config.geometry).geometry
        } else {
            self.config
                .geometry
                .unwrap_or_else(|| Geometry::derive(blocks))
        }
    }

    /// DSK-52: the first MODE SENSE of pages 03h, 04h or 3Fh, or RECEIVE
    /// DIAGNOSTIC RESULTS, checks the capacity against the geometry.
    fn check_geometry(&mut self) {
        if self.geometry_checked {
            return;
        }
        self.geometry_checked = true;
        if !self.geometry().fits(self.capacity(), self.block_size) {
            self.events.geometry_mismatch = true;
        }
    }
}

impl<S: ImageStore, T: Delay, B: Buffer> LogicalUnit for Disk<S, T, B> {
    fn inquiry(&self) -> StandardInquiry<'_> {
        self.inquiry_for(HostMode::Scsi2)
    }

    /// DSK-2, DSK-10, DSK-11, TGT-97.
    fn inquiry_for(&self, mode: HostMode) -> StandardInquiry<'_> {
        let zip = self.config.device_type == DeviceType::Zip100;
        let id = &self.config.identity;
        StandardInquiry {
            device_type: if self.config.device_type == DeviceType::MagnetoOptical {
                device_type::OPTICAL_MEMORY
            } else {
                device_type::DIRECT_ACCESS
            },
            removable: self.is_removable(),
            device_type_modifier: self.config.type_modifier,
            version: if self.config.scsi2 { 2 } else { 1 },
            response_format: if mode == HostMode::Scsi2 { 2 } else { 1 },
            capabilities: Capabilities {
                synchronous: !zip,
                linked: !zip,
                ..Capabilities::default()
            },
            vendor: &id.vendor,
            product: &id.product,
            revision: &id.version,
            vendor_specific: if zip {
                &ZIP_INQUIRY_TAIL
            } else {
                &self.firmware_tail[..self.firmware_tail_len]
            },
            additional_length: None,
        }
    }

    fn after_inquiry(&mut self) {
        if self.ejected && self.config.reinsert_on_inquiry {
            self.load();
        }
    }

    fn take_unit_attention(&mut self) -> Option<Asc> {
        self.unit_attention.take()
    }

    fn ready(&mut self) -> Result<(), Sense> {
        self.unit_readiness()
    }

    fn command_set(&self, opcode: u8) -> CommandSet {
        match self.config.sasi {
            Some(c) => sasi::command_set(c, opcode),
            None => CommandSet::Standard,
        }
    }

    async fn execute<D: DataPhase>(
        &mut self,
        ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        use DeviceType::*;
        if let Some(c) = self.config.sasi {
            match sasi::command(c, cdb.opcode()) {
                Some(sasi::Command::Standard) => {}
                Some(command) => return self.sasi_command(c, command, cdb, data).await,
                None => return Err(illegal(asc::INVALID_COMMAND_OPERATION_CODE)),
            }
        }
        let byte_check = cdb.field(1, 1) & 0x02 != 0;
        if rel_adr(cdb) {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        match cdb.opcode() {
            opcode::READ_6 => self.read(cdb.rw6(), data).await,
            opcode::READ_10 => self.read(cdb.rw10(), data).await,
            opcode::READ_12 => self.read(cdb.rw12(), data).await,
            opcode::READ_16 => self.read(cdb.rw16(), data).await,
            opcode::WRITE_6 => self.write(cdb.rw6(), false, data).await,
            opcode::WRITE_10 => self.write(cdb.rw10(), false, data).await,
            opcode::WRITE_12 => self.write(cdb.rw12(), false, data).await,
            opcode::WRITE_16 => self.write(cdb.rw16(), false, data).await,
            opcode::WRITE_AND_VERIFY_10 => self.write(cdb.rw10(), true, data).await,
            opcode::WRITE_AND_VERIFY_12 => self.write(cdb.rw12(), true, data).await,
            opcode::WRITE_AND_VERIFY_16 => self.write(cdb.rw16(), true, data).await,
            opcode::WRITE_SAME_10 => self.write_same(cdb, data).await,
            opcode::VERIFY_10 => self.verify(cdb.rw10(), byte_check, data).await,
            opcode::VERIFY_12 => self.verify(cdb.rw12(), byte_check, data).await,
            opcode::VERIFY_16 => self.verify(cdb.rw16(), byte_check, data).await,
            opcode::READ_CAPACITY_10 => self.read_capacity(cdb, false, data).await,
            opcode::SERVICE_ACTION_IN_16 => {
                if cdb.field(1, 1) as u8 & 0x1F == opcode::SA_READ_CAPACITY_16 {
                    self.read_capacity(cdb, true, data).await
                } else {
                    Err(illegal(asc::INVALID_FIELD_IN_CDB))
                }
            }
            opcode::FORMAT_UNIT => self.format_unit(cdb, data).await,
            opcode::SEEK_6 => self.seek(ctx, cdb.field(1, 3) & 0x1F_FFFF).await,
            opcode::SEEK_10 => self.seek(ctx, cdb.field(2, 4)).await,
            opcode::REZERO_UNIT | opcode::LOCK_UNLOCK_CACHE => Ok(()),
            opcode::PRE_FETCH | opcode::SYNCHRONIZE_CACHE_10 => Ok(self.readiness()?),
            opcode::PREVENT_ALLOW_MEDIUM_REMOVAL => {
                self.prevent_allow(ctx, cdb);
                Ok(())
            }
            opcode::READ_DEFECT_DATA_10 => self.read_defect_data(cdb, data).await,
            opcode::START_STOP_UNIT => self.start_stop(cdb),
            opcode::ERASE_10 if self.config.device_type == MagnetoOptical => self.erase(cdb.rw10()),
            opcode::ERASE_12 if self.config.device_type == MagnetoOptical => self.erase(cdb.rw12()),
            IOMEGA_NON_SENSE if self.config.device_type == Zip100 => {
                self.iomega_non_sense(cdb, data).await
            }
            opcode::MODE_SENSE_6 | opcode::MODE_SENSE_10 => {
                if matches!(cdb.field(2, 1) as u8 & 0x3F, 0x03 | 0x04 | 0x3F) {
                    self.check_geometry();
                }
                Err(CommandError::Unsupported)
            }
            opcode::RECEIVE_DIAGNOSTIC_RESULTS => {
                self.check_geometry();
                Err(CommandError::Unsupported)
            }
            OMTI_DEFINE_FLEXIBLE_DISK_FORMAT if self.config.omti_commands => Ok(()),
            OMTI_ASSIGN_DISK_PARAMETERS if self.config.omti_commands => {
                Ok(self.discard(10, data).await?)
            }
            XEBEC_INITIALIZE_DRIVE if self.config.quirks == Quirks::Xebec => {
                Ok(self.discard(8, data).await?)
            }
            XEBEC_WRITE_SECTOR_BUFFER if self.config.quirks == Quirks::Xebec => {
                Ok(self.discard(self.block_size as usize, data).await?)
            }
            XEBEC_RAM_DIAGNOSTIC | XEBEC_DRIVE_DIAGNOSTIC
                if self.config.quirks == Quirks::Xebec =>
            {
                Ok(())
            }
            _ => Err(CommandError::Unsupported),
        }
    }

    /// Bus reset and BUS DEVICE RESET release all removal locks (DSK-73a)
    /// and drop the read-ahead data (DSK-99).
    fn device_reset(&mut self) {
        self.drop_read_ahead();
        self.prevent = 0;
    }

    /// The transfer buffer; its read-ahead data is dropped (TGT-107,
    /// DSK-99).
    fn data_buffer(&mut self) -> Option<&mut [u8]> {
        self.drop_read_ahead();
        Some(self.buf.bytes())
    }

    /// TGT-133, TGT-134, DSK-88, DSK-89.
    fn mode_parameters(&self) -> Option<ModeParameters> {
        let blocks = self.capacity();
        let (peripheral_type, medium_type) = match self.config.device_type {
            DeviceType::Floppy => (
                device_type::DIRECT_ACCESS,
                FloppyFormat::of(blocks, self.block_size, self.config.geometry).medium_type,
            ),
            DeviceType::MagnetoOptical => (device_type::OPTICAL_MEMORY, 0x03),
            _ => (device_type::DIRECT_ACCESS, 0x00),
        };
        let read_only = self.image.as_ref().is_some_and(|i| i.read_only());
        let g = self.geometry();
        Some(ModeParameters {
            peripheral_type,
            medium_type,
            device_specific: if read_only { 0x80 } else { 0x00 },
            density: 0,
            block_size: self.block_size,
            blocks,
            geometry: Some(ModeGeometry {
                heads: g.heads.min(255) as u8,
                sectors_per_track: g.sectors_per_track.min(0xFFFF) as u16,
            }),
            notch_page: true,
            variable_blocks: false,
            options: ModeOptions {
                apple: self.config.quirks == Quirks::Apple,
                pc98: self.config.quirks == Quirks::Pc9801,
                removable: self.is_removable(),
                cd: false,
                original_pages: self.config.original_mode_pages,
            },
        })
    }

    /// Page 05h of a floppy (DSK-92) and page 2Fh of a Zip 100.
    fn mode_page(&self, _ctx: &Context, code: u8, out: &mut [u8]) -> usize {
        match (code, self.config.device_type) {
            (0x05, DeviceType::Floppy) => {
                let blocks = self.capacity();
                let f = FloppyFormat::of(blocks, self.block_size, self.config.geometry);
                let cyl = (f.geometry.cylinders(blocks).min(0xFFFF) as u16).to_be_bytes();
                let p = &mut out[..32];
                p.fill(0);
                p[0] = 0x05;
                p[1] = 0x1E;
                p[2..4].copy_from_slice(&f.rate_kbit.to_be_bytes());
                p[4] = f.geometry.heads.min(255) as u8;
                p[5] = f.geometry.sectors_per_track.min(255) as u8;
                p[6..8].copy_from_slice(&(self.block_size.min(0xFFFF) as u16).to_be_bytes());
                p[8..10].copy_from_slice(&cyl);
                p[10..12].copy_from_slice(&cyl);
                p[12..14].copy_from_slice(&cyl);
                32
            }
            (0x2F, DeviceType::Zip100) => {
                out[..6].copy_from_slice(&[0x2F, 0x04, 0x5C, 0x0F, 0xFF, 0x0F]);
                6
            }
            _ => 0,
        }
    }

    /// MODE SELECT sets the live block size (DSK-94, DSK-95, TGT-144) and
    /// drops the read-ahead data (DSK-99).
    fn apply_mode_select(&mut self, select: &ModeSelect<'_>) {
        if let Some(size) = select.block_size.filter(|&s| s != 0) {
            self.drop_read_ahead();
            self.block_size = size;
        }
    }
}

/// A Zip 100 image of any size other than 100 663 296 bytes mounts with a
/// warning (DSK-97).
pub fn zip_size_warning(image_size: u64) -> bool {
    image_size != 100_663_296
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsk_60_pieces_are_whole_blocks() {
        assert_eq!(piece_len(512, 8192, 100_000), 8192);
        assert_eq!(piece_len(3000, 8192, 100_000), 6000);
        assert_eq!(piece_len(3000, 8192, 3000), 3000);
        assert_eq!(piece_len(9000, 8192, 9000), 8192);
    }

    #[test]
    fn dsk_11_zip_inquiry_tail() {
        assert_eq!(&ZIP_INQUIRY_TAIL[..8], b"08/20/96");
        assert!(ZIP_INQUIRY_TAIL[8..60].iter().all(|&b| b == 0));
        assert_eq!(&ZIP_INQUIRY_TAIL[60..], b"(c) Copyright IOMEGA 1995 ");
    }

    #[test]
    fn dsk_97_zip_size() {
        assert!(!zip_size_warning(100_663_296));
        assert!(zip_size_warning(100_663_295));
    }
}
