//! The sequential-access logical unit (TAP-1 to TAP-107).

use scsi_core::inquiry::{Capabilities, StandardInquiry, device_type};
use scsi_core::sense::asc;
use scsi_core::{Asc, Cdb, Sense, SenseKey, opcode};
use scsi_target::mode::{BLOCK_SIZES, ModeOptions, ModeParameters, ModeSelect};
use scsi_target::{
    BusError, CommandError, Context, DataPhase, HostMode, LogicalUnit, SENSE_DATA_MAX,
};
use spork_config::identity::Identity;
use spork_config::quirks::Quirk;
use spork_config::settings::{DeviceSettings, Quirks, SystemSettings};
use spork_disk::{Buffer, Delay, ImageStore, StoreError};

use crate::name::Extension;
use crate::raw::{RawError, RawTape, Stop};
use crate::record::{Framing, Object, RecordTape, classify};
use crate::store::{CopyPeers, FolderError, TapeFolder, TapeImage};

/// LOAD UNLOAD (TAP-75).
pub const LOAD_UNLOAD: u8 = 0x1B;
/// REWIND (TAP-59), the sequential-access name of opcode 01h.
pub const REWIND: u8 = 0x01;

/// Delay of LOCATE on a raw tape (TAP-54).
const LOCATE_DELAY_US: u32 = 10_000;

/// The firmware identification `spork <board> <yymmdd>`, padded with
/// 00h bytes to INQUIRY byte 55, at least one (TGT-97, TAP-3).
const FIRMWARE_ID_MAX: usize = 19;

/// Block length of the TDC 3820 (TAP-103).
pub const TDC3820_BLOCK: u32 = 512;
/// Density codes the TDC 3820 accepts in MODE SELECT (TAP-102).
const TDC3820_DENSITIES: [u8; 4] = [0x00, 0x0F, 0x10, QIC_525];
/// The QIC-525 tape format, the one in which the TDC 3820 takes 1024-byte
/// blocks (TAP-103).
const QIC_525: u8 = 0x11;
/// Density code 7Fh of MODE SELECT: keep the density (SCSI-2 table 198).
const DENSITY_NO_CHANGE: u8 = 0x7F;
/// Sense data of the TDC 3820 without COPY details (TAP-104).
const TDC3820_SENSE_LEN: usize = 30;

/// The device personality of a tape target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Personality {
    /// The generic tape of TAP-1 to TAP-95.
    Generic,
    /// Tandberg TDC 3820 (TAP-100 to TAP-107).
    Tdc3820,
}

/// Configuration of one tape target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TapeConfig {
    /// SCSI ID of the target, the tape address of COPY (TAP-83).
    pub id: u8,
    pub personality: Personality,
    /// Configured block length (TAP-7).
    pub block_size: u32,
    /// `TapeDensity` (TAP-8).
    pub density: u8,
    /// `TapeCapacityMB`; 0 is unlimited (TAP-8).
    pub capacity_mb: u32,
    /// `TapeEarlyWarningKB` as resolved by the settings: the early-warning
    /// zone in front of the capacity limit (TAP-96).
    pub early_warning_kb: u32,
    /// `TapeCreateVolumes` (TAP-98).
    pub create_volumes: bool,
    pub type_modifier: u8,
    /// Vendor, product and revision (TAP-2, TAP-101).
    pub identity: Identity,
    /// `spork <board> <yymmdd>` appended to INQUIRY (TGT-97, TAP-3).
    pub firmware_id: &'static [u8],
    /// Firmware build date as `MMDDYY`, INQUIRY bytes 45–50 of the TDC 3820
    /// (TAP-101).
    pub build_date: [u8; 6],
    /// `EnableSCSI2`.
    pub scsi2: bool,
    pub quirks: Quirks,
    /// QRK-701 `tape-raw-filemarks`: filemarks a raw tape cannot hold end
    /// GOOD without being stored, and data behind the filemark of a
    /// single-file tape extends its file (TAP-32, TAP-34, TAP-52).
    pub raw_filemarks: bool,
}

impl TapeConfig {
    /// The configuration of a generic tape from the settings of one target.
    /// `block_size` is the mount-time block length from discovery (TAP-7).
    pub fn from_settings(
        id: u8,
        system: &SystemSettings<'_>,
        device: &DeviceSettings<'_>,
        block_size: u32,
        identity: Identity,
        firmware_id: &'static [u8],
    ) -> TapeConfig {
        TapeConfig {
            id,
            personality: Personality::Generic,
            block_size,
            density: device.tape_density,
            capacity_mb: device.tape_capacity_mb,
            early_warning_kb: device.tape_early_warning_kb(),
            create_volumes: device.tape_create_volumes,
            type_modifier: device.type_modifier,
            identity,
            firmware_id,
            build_date: *b"000000",
            scsi2: system.enable_scsi2,
            quirks: device.profile(),
            raw_filemarks: device.quirks.contains(Quirk::TapeRawFilemarks),
        }
    }

    /// Turns the configuration into the TDC 3820 personality (TAP-100):
    /// block length 512 and `density`, which is `TapeDensity` when the key
    /// is set and 11h (QIC-525) otherwise.
    pub fn tdc3820(mut self, density: u8, build_date: [u8; 6]) -> TapeConfig {
        self.personality = Personality::Tdc3820;
        self.block_size = TDC3820_BLOCK;
        self.density = density;
        self.build_date = build_date;
        self
    }

    fn tdc(&self) -> bool {
        self.personality == Personality::Tdc3820
    }
}

/// Default INQUIRY identity of the TDC 3820 (TAP-101); the `Vendor`,
/// `Product` and `Version` keys replace its fields.
pub const TDC3820_IDENTITY: Identity = Identity {
    vendor: *b"TANDBERG",
    product: *b" TDC 3820       ",
    version: *b"=00:",
    serial: None,
};

/// Default density of the TDC 3820: QIC-525 (TAP-8).
pub const TDC3820_DENSITY: u8 = 0x11;

/// Things that happened inside the unit for the firmware to act on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Events {
    /// The tape was ejected (LOAD UNLOAD, eject button): mount the next
    /// image of the tape image directory with [`Tape::insert`] (TAP-11).
    pub ejected: bool,
    /// The host unloaded the tape with LOAD UNLOAD: after the last image
    /// of its set it stays unloaded (TAP-99).
    pub unloaded: bool,
    /// Data was written behind the last filemark of a single-file tape;
    /// log a warning (TAP-34).
    pub single_file_extended: bool,
    /// Filemarks were not stored on a single-file tape; log them (TAP-52).
    pub filemarks_dropped: u32,
}

/// Block mode selected by the host (TAP-12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockMode {
    Default,
    Fixed,
    Variable,
}

/// Host-selected tape parameters (TAP-12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Live {
    /// Selected density; 0 = none selected.
    density: u8,
    buffered: u8,
    mode: BlockMode,
    block_len: u32,
    /// REW of page 10h: report early warning on READ and SPACE (TAP-96).
    rew: bool,
}

impl Live {
    fn new(config: &TapeConfig) -> Self {
        Live {
            density: 0,
            buffered: 0,
            mode: BlockMode::Default,
            block_len: config.block_size,
            rew: false,
        }
    }
}

/// The loaded tape. A target holds one, in place: the crate has no
/// allocator, so the record variant carries its position cache inline.
#[allow(clippy::large_enum_variant)]
enum Medium<F: TapeFolder> {
    Raw(RawTape<F>),
    Record {
        tape: RecordTape<F::File>,
        folder: F,
    },
}

/// Details of a COPY failure that REQUEST SENSE of the TDC 3820 reports
/// with the sense data they belong to (TAP-104, TAP-106).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CopyDetail {
    pub initiator: Option<u8>,
    pub sense: Sense,
    pub segment: u8,
    /// Source and destination sense pointers, bytes 8 and 9.
    pub pointers: [u8; 2],
    /// Status and sense data of the failing device, from byte 30 on.
    pub device: Option<(u8, [u8; 18], usize)>,
}

pub(crate) fn sense_info(key: SenseKey, a: Asc, info: i64) -> Sense {
    // The information field holds residues as 32-bit two's complement.
    Sense::new(key, a).with_information(info as u32)
}

fn check(key: SenseKey, a: Asc, info: i64) -> CommandError {
    sense_info(key, a, info).into()
}

fn illegal(a: Asc) -> CommandError {
    Sense::new(SenseKey::IllegalRequest, a).into()
}

pub(crate) fn filemark_sense(key: SenseKey, a: Asc, info: i64) -> Sense {
    let mut s = sense_info(key, a, info);
    s.filemark = true;
    s
}

pub(crate) fn eom_sense(key: SenseKey, a: Asc, info: i64) -> Sense {
    let mut s = sense_info(key, a, info);
    s.eom = true;
    s
}

/// Filemark passed: `NO SENSE` / `00 01`, FILEMARK set.
fn filemark(info: i64) -> CommandError {
    filemark_sense(SenseKey::NoSense, asc::FILEMARK_DETECTED, info).into()
}

/// End of data: `BLANK CHECK` / `00 05`.
fn end_of_data(info: i64) -> CommandError {
    check(SenseKey::BlankCheck, asc::END_OF_DATA_DETECTED, info)
}

/// Beginning of tape: `NO SENSE` / `00 04`, EOM set.
fn beginning(info: i64) -> CommandError {
    eom_sense(
        SenseKey::NoSense,
        asc::BEGINNING_OF_PARTITION_MEDIUM_DETECTED,
        info,
    )
    .into()
}

/// `TapeCapacityMB` reached: `VOLUME OVERFLOW` / `00 02`, EOM set.
pub(crate) fn overflow_sense(info: i64) -> Sense {
    eom_sense(
        SenseKey::VolumeOverflow,
        asc::END_OF_PARTITION_MEDIUM_DETECTED,
        info,
    )
}

/// Early warning: `NO SENSE` / `00 02`, EOM set (TAP-96).
fn early_warning(info: i64) -> CommandError {
    eom_sense(
        SenseKey::NoSense,
        asc::END_OF_PARTITION_MEDIUM_DETECTED,
        info,
    )
    .into()
}

fn incorrect_length(info: i64) -> CommandError {
    let mut s = sense_info(SenseKey::NoSense, asc::NO_ADDITIONAL_SENSE, info);
    s.ili = true;
    s.into()
}

fn read_failure(info: i64) -> CommandError {
    check(SenseKey::MediumError, asc::UNRECOVERED_READ_ERROR, info)
}

fn write_failure(info: i64) -> CommandError {
    check(SenseKey::MediumError, asc::WRITE_ERROR, info)
}

fn write_protected() -> CommandError {
    Sense::new(SenseKey::DataProtect, asc::WRITE_PROTECTED).into()
}

fn not_ready() -> CommandError {
    Sense::new(SenseKey::NotReady, asc::MEDIUM_NOT_PRESENT).into()
}

/// Sense for a failed raw tape operation while reading (TAP-36, TAP-37).
pub(crate) fn raw_sense(e: RawError, info: i64) -> Sense {
    match e {
        RawError::Folder(FolderError::Open) => {
            sense_info(SenseKey::MediumError, asc::UNRECOVERED_READ_ERROR, info)
        }
        RawError::Folder(FolderError::Create) => sense_info(
            SenseKey::MediumError,
            asc::WRITE_ERROR_AUTO_REALLOCATION_FAILED,
            info,
        ),
        RawError::NameTooLong => overflow_sense(info),
        RawError::Store(StoreError::Read) => {
            sense_info(SenseKey::MediumError, asc::UNRECOVERED_READ_ERROR, info)
        }
        RawError::Store(StoreError::Write) => {
            sense_info(SenseKey::MediumError, asc::WRITE_ERROR, info)
        }
        RawError::Store(StoreError::Seek) => {
            sense_info(SenseKey::MediumError, asc::NO_SEEK_COMPLETE, info)
        }
    }
}

fn raw_error(e: RawError, info: i64) -> CommandError {
    raw_sense(e, info).into()
}

/// Sense for a failed raw tape operation while writing: a tape file that
/// cannot be opened is a write error (TAP-36, TAP-37).
pub(crate) fn raw_write_sense(e: RawError, info: i64) -> Sense {
    match e {
        RawError::Folder(FolderError::Open) => {
            sense_info(SenseKey::MediumError, asc::WRITE_ERROR, info)
        }
        e => raw_sense(e, info),
    }
}

fn raw_write_error(e: RawError, info: i64) -> CommandError {
    raw_write_sense(e, info).into()
}

/// A DATA OUT failure; a parity error ends the command with ABORTED
/// COMMAND (TAP-61).
fn data_out_error(e: BusError) -> CommandError {
    match e {
        BusError::Parity => Sense::new(SenseKey::AbortedCommand, asc::SCSI_PARITY_ERROR).into(),
        e => CommandError::Bus(e),
    }
}

/// Signed 24-bit count of SPACE (TAP-53).
fn signed24(v: u64) -> i64 {
    ((v as i64) << 40) >> 40
}

/// A tape target on a tape image. `F` holds the tape files (a folder tape
/// or a [`SingleFile`](crate::SingleFile)), `P` gives COPY access to the
/// disks of the same device, `B` is the transfer buffer (at least 4 KiB:
/// it holds a COPY parameter list and a chunk of copied data, TAP-81).
pub struct Tape<F: TapeFolder, P, T, B = [u8; 8192]> {
    pub(crate) config: TapeConfig,
    medium: Option<Medium<F>>,
    pub(crate) peers: P,
    delay: T,
    live: Live,
    ejected: bool,
    /// The host wrote to the loaded tape: an unload of a full volume
    /// creates the next one (TAP-98).
    written: bool,
    /// A new tape replaced an ejected one: NOT READY TO READY CHANGE for
    /// the engine (TAP-98, DSK-81).
    attention: Option<Asc>,
    pub(crate) events: Events,
    pub(crate) detail: Option<CopyDetail>,
    firmware_tail: [u8; FIRMWARE_ID_MAX + 1],
    firmware_tail_len: usize,
    tdc_tail: [u8; 15],
    pub(crate) buf: B,
}

impl<F: TapeFolder, P: CopyPeers, T: Delay, const N: usize> Tape<F, P, T, [u8; N]> {
    /// A tape target without a tape with its own transfer buffer;
    /// [`insert`](Tape::insert) loads one.
    pub fn new(config: TapeConfig, peers: P, delay: T) -> Self {
        Self::with_buffer(config, peers, delay, [0u8; N])
    }
}

impl<F: TapeFolder, P: CopyPeers, T: Delay, B: Buffer> Tape<F, P, T, B> {
    /// A tape target without a tape on the transfer buffer `buf`;
    /// [`insert`](Self::insert) loads one.
    pub fn with_buffer(config: TapeConfig, peers: P, delay: T, mut buf: B) -> Self {
        assert!(
            buf.bytes().len() >= 4096,
            "the tape buffer needs at least 4 KiB"
        );
        let mut firmware_tail = [0u8; FIRMWARE_ID_MAX + 1];
        let len = config.firmware_id.len().min(FIRMWARE_ID_MAX);
        firmware_tail[..len].copy_from_slice(&config.firmware_id[..len]);
        let mut tdc_tail = *b"00CREATED000000";
        tdc_tail[9..15].copy_from_slice(&config.build_date);
        Self {
            live: Live::new(&config),
            config,
            medium: None,
            peers,
            delay,
            ejected: false,
            written: false,
            attention: None,
            events: Events::default(),
            detail: None,
            firmware_tail,
            // A 00h byte follows the string.
            firmware_tail_len: FIRMWARE_ID_MAX + 1,
            tdc_tail,
            buf,
        }
    }

    pub fn config(&self) -> &TapeConfig {
        &self.config
    }

    pub fn delay(&self) -> &T {
        &self.delay
    }

    pub fn peers(&self) -> &P {
        &self.peers
    }

    pub fn peers_mut(&mut self) -> &mut P {
        &mut self.peers
    }

    /// Loads a tape: `folder` holds its tape files, `ext` is the extension
    /// of a single image file's name. The head goes to beginning of tape
    /// and the record format is detected (TAP-10, TAP-40). Returns the
    /// folder when its first tape file cannot be opened.
    ///
    /// The future holds the folder once, in a slot the steps borrow: an
    /// async function keeps its arguments for its whole life, so passing
    /// the folder down by value would hold a copy per level.
    pub fn insert(
        &mut self,
        folder: F,
        ext: Extension,
    ) -> impl core::future::Future<Output = Result<(), F>> + '_ {
        let mut slot = Some(folder);
        async move {
            let replaces = self.medium.is_some() || self.ejected;
            self.remove().await;
            let loaded = self.load_medium(&mut slot, ext).await;
            if loaded && replaces {
                self.attention = Some(asc::NOT_READY_TO_READY_CHANGE);
            }
            match slot {
                Some(folder) if !loaded => Err(folder),
                _ => Ok(()),
            }
        }
    }

    /// Loads the folder in `slot`, which it takes when the tape loads.
    async fn load_medium(&mut self, slot: &mut Option<F>, ext: Extension) -> bool {
        let Some(folder) = slot.as_mut() else {
            return false;
        };
        if !folder.is_folder() {
            let mut file = match folder.open(0).await {
                Ok(file) => file,
                Err(_) => return false,
            };
            match classify(&mut file, ext).await {
                Ok(Some(framing)) => {
                    if let Some(folder) = slot.take() {
                        self.medium = Some(Medium::Record {
                            tape: RecordTape::new(file, framing),
                            folder,
                        });
                        self.loaded();
                    }
                    return true;
                }
                Ok(None) => folder.close(0, file).await,
                Err(_) => {
                    folder.close(0, file).await;
                    return false;
                }
            }
        }
        match RawTape::open_in(slot).await {
            Ok(raw) => {
                self.medium = Some(Medium::Raw(raw));
                self.loaded();
                true
            }
            Err(_) => false,
        }
    }

    fn loaded(&mut self) {
        self.ejected = false;
        self.written = false;
        if self.config.tdc() {
            self.live.density = 0;
        }
    }

    /// Unloads the tape and returns its folder.
    pub async fn remove(&mut self) -> Option<F> {
        match self.medium.take()? {
            Medium::Raw(raw) => Some(raw.close().await),
            Medium::Record { tape, mut folder } => {
                folder.close(0, tape.into_image()).await;
                Some(folder)
            }
        }
    }

    /// The folder of the loaded raw tape.
    pub fn raw_folder(&self) -> Option<&F> {
        match &self.medium {
            Some(Medium::Raw(raw)) => Some(raw.folder()),
            _ => None,
        }
    }

    /// The image of the loaded record tape.
    pub fn record_image(&self) -> Option<&F::File> {
        match &self.medium {
            Some(Medium::Record { tape, .. }) => Some(tape.image()),
            _ => None,
        }
    }

    /// The record format of the loaded tape; `None` for a raw tape.
    pub fn framing(&self) -> Option<Framing> {
        match &self.medium {
            Some(Medium::Record { tape, .. }) => Some(tape.framing()),
            _ => None,
        }
    }

    /// Logical position of the head (TAP-33, TAP-46).
    pub fn position(&self) -> u64 {
        match &self.medium {
            Some(Medium::Raw(raw)) => raw.position(self.live.block_len),
            Some(Medium::Record { tape, .. }) => tape.position(),
            None => 0,
        }
    }

    pub fn is_ejected(&self) -> bool {
        self.ejected
    }

    /// Ejects the tape (eject button, TAP-9; LOAD UNLOAD, TAP-75).
    pub fn eject(&mut self) {
        if !self.ejected {
            self.ejected = true;
            self.events.ejected = true;
        }
    }

    /// Loads an unloaded tape again (eject button, TAP-99): the medium
    /// it holds is ready, which raises NOT READY TO READY CHANGE
    /// (DSK-81).
    pub fn load(&mut self) {
        if self.ejected && self.medium.is_some() {
            self.attention = Some(asc::NOT_READY_TO_READY_CHANGE);
        }
        self.ejected = false;
    }

    /// Returns and clears the events since the last call.
    pub fn take_events(&mut self) -> Events {
        core::mem::take(&mut self.events)
    }

    pub(crate) fn tdc(&self) -> bool {
        self.config.tdc()
    }

    fn is_record(&self) -> bool {
        matches!(self.medium, Some(Medium::Record { .. }))
    }

    /// Variable block mode is in effect (TAP-15). The TDC 3820 works in
    /// fixed blocks until the host selects variable block mode (TAP-103).
    fn variable(&self) -> bool {
        match self.live.mode {
            BlockMode::Variable => true,
            BlockMode::Fixed => false,
            BlockMode::Default => self.is_record() && !self.config.tdc(),
        }
    }

    pub(crate) fn block_len(&self) -> u32 {
        self.live.block_len
    }

    /// The density MODE SENSE reports: the selected one, else
    /// `TapeDensity` (TAP-14, TAP-102).
    fn density(&self) -> u8 {
        if self.live.density != 0 {
            self.live.density
        } else {
            self.config.density
        }
    }

    /// `TapeCapacityMB` in bytes; 0 is unlimited.
    pub(crate) fn capacity(&self) -> u64 {
        u64::from(self.config.capacity_mb) << 20
    }

    /// The early-warning position in bytes, `TapeEarlyWarningKB` in front
    /// of the capacity limit; `None` without a limit (TAP-96).
    pub(crate) fn early_warning(&self) -> Option<u64> {
        let limit = self.capacity();
        (limit != 0).then(|| limit.saturating_sub(u64::from(self.config.early_warning_kb) << 10))
    }

    /// The early-warning position when READ and SPACE report it: REW set
    /// in page 10h (TAP-96).
    fn read_warning(&self) -> Option<u64> {
        self.early_warning().filter(|_| self.live.rew)
    }

    /// Bytes in front of the head as counted against `TapeCapacityMB`:
    /// data bytes on a raw tape (TAP-51), image bytes with framing on a
    /// record tape (TAP-47).
    fn used(&self) -> u64 {
        let bs = self.live.block_len;
        match &self.medium {
            Some(Medium::Raw(raw)) => raw.data_before_head(bs),
            Some(Medium::Record { tape, .. }) => tape.offset(),
            None => 0,
        }
    }

    /// The head is at or past early warning (TAP-96).
    fn past_warning(&self, ew: Option<u64>) -> bool {
        ew.is_some_and(|ew| self.used() >= ew)
    }

    /// Bytes the loaded tape holds, counted as [`used`](Self::used) counts.
    fn recorded(&self) -> u64 {
        match &self.medium {
            Some(Medium::Raw(raw)) => (0..raw.count()).map(|i| raw.size(i)).sum(),
            Some(Medium::Record { tape, .. }) => tape.image().size(),
            None => 0,
        }
    }

    /// The loaded tape holds no data (TAP-32, TAP-40).
    pub fn is_blank(&self) -> bool {
        self.recorded() == 0
    }

    /// The loaded tape is recorded up to early warning or beyond: a full
    /// volume (TAP-98).
    pub fn is_full(&self) -> bool {
        self.early_warning().is_some_and(|ew| self.recorded() >= ew)
    }

    /// The host wrote data or filemarks to the loaded tape, erased it or
    /// copied to it (TAP-98).
    pub fn is_written(&self) -> bool {
        self.written
    }

    /// The command writes to a loaded, writable tape: WRITE and WRITE
    /// FILEMARKS with a non-zero count, ERASE, COPY (TAP-98).
    fn writes(&self, cdb: &Cdb<'_>) -> bool {
        let modifies = match cdb.opcode() {
            opcode::WRITE_6 | opcode::WRITE_FILEMARKS => cdb.field(2, 3) != 0,
            opcode::ERASE | opcode::COPY | opcode::COPY_AND_VERIFY => true,
            _ => false,
        };
        modifies && self.readiness().is_ok() && !self.read_only()
    }

    /// The loaded tape is a folder tape.
    pub fn is_folder(&self) -> bool {
        matches!(&self.medium, Some(Medium::Raw(raw)) if raw.folder().is_folder())
    }

    fn readiness(&self) -> Result<(), CommandError> {
        if self.medium.is_none() || self.ejected {
            Err(not_ready())
        } else {
            Ok(())
        }
    }

    fn read_only(&self) -> bool {
        match &self.medium {
            Some(Medium::Raw(raw)) => raw.read_only(),
            Some(Medium::Record { tape, .. }) => tape.image().read_only(),
            None => false,
        }
    }

    pub(crate) fn raw_mut(&mut self) -> Option<&mut RawTape<F>> {
        match &mut self.medium {
            Some(Medium::Raw(raw)) => Some(raw),
            _ => None,
        }
    }

    /// The raw tape, the transfer buffer and the COPY peers.
    pub(crate) fn raw_parts(&mut self) -> Option<(&mut RawTape<F>, &mut [u8], &mut P)> {
        match &mut self.medium {
            Some(Medium::Raw(raw)) => Some((raw, self.buf.bytes(), &mut self.peers)),
            _ => None,
        }
    }

    /// Moves forward over up to `max` blocks or records (TAP-53, TAP-63);
    /// with `ew`, stops behind the block or record that reaches early
    /// warning (TAP-96).
    async fn forward(&mut self, max: u64, ew: Option<u64>) -> Result<(u64, Stop), CommandError> {
        let bs = self.live.block_len;
        match self.medium.as_mut().ok_or_else(not_ready)? {
            Medium::Raw(raw) => {
                let Some(ew) = ew else {
                    return Ok(raw.forward(max, bs));
                };
                let limit = max.min(blocks_to_warning(raw.data_before_head(bs), ew, bs));
                match raw.forward(limit, bs) {
                    (n, Stop::Count) if limit < max || raw.data_before_head(bs) >= ew => {
                        Ok((n, Stop::EarlyWarning))
                    }
                    moved => Ok(moved),
                }
            }
            Medium::Record { tape, .. } => {
                let mut moved = 0;
                while moved < max {
                    let (object, end) = tape.peek().await.map_err(|_| read_failure(0))?;
                    match object {
                        Object::Record { .. } => {
                            tape.pass(end);
                            moved += 1;
                            if ew.is_some_and(|ew| tape.offset() >= ew) {
                                return Ok((moved, Stop::EarlyWarning));
                            }
                        }
                        Object::Filemark => {
                            tape.pass(end);
                            return Ok((moved, Stop::Filemark));
                        }
                        Object::EndOfData => return Ok((moved, Stop::EndOfData)),
                        Object::Damage => return Ok((moved, Stop::Damage)),
                    }
                }
                Ok((moved, Stop::Count))
            }
        }
    }

    /// Moves backward over up to `max` blocks or records; a filemark stops
    /// the motion with the head in front of it (TAP-63).
    async fn backward(&mut self, max: u64) -> Result<(u64, Stop), CommandError> {
        let bs = self.live.block_len;
        match self.medium.as_mut().ok_or_else(not_ready)? {
            Medium::Raw(raw) => Ok(raw.backward(max, bs)),
            Medium::Record { tape, .. } => {
                let mut moved = 0;
                while moved < max {
                    match tape.back().await.map_err(|_| read_failure(0))? {
                        None => return Ok((moved, Stop::BeginningOfTape)),
                        Some(Object::Record { .. }) => moved += 1,
                        Some(Object::Filemark) => return Ok((moved, Stop::Filemark)),
                        Some(_) => return Ok((moved, Stop::Damage)),
                    }
                }
                Ok((moved, Stop::Count))
            }
        }
    }

    /// READ(6) (TAP-50, TAP-60).
    async fn read<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let b1 = cdb.field(1, 1);
        let mut fixed = b1 & 0x01 != 0;
        let sili = b1 & 0x02 != 0;
        let len = cdb.field(2, 3);
        self.readiness()?;
        if fixed && (self.variable() || sili) {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        if len == 0 {
            return Ok(());
        }
        let bs = self.live.block_len;
        if self.config.quirks == Quirks::Omti && !self.is_record() {
            fixed = true;
        }
        let read = Read {
            bs,
            fixed,
            sili,
            len,
            ew: self.read_warning(),
            fixed_mode: !self.variable(),
            transfer: true,
        };
        self.read_blocks(read, data).await
    }

    /// Reads as READ(6) does; without `transfer` (VERIFY) no data phase
    /// follows.
    async fn read_blocks<D: DataPhase>(
        &mut self,
        read: Read,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let result = match self.medium.as_mut().expect("ready") {
            Medium::Raw(raw) => raw_read(raw, self.buf.bytes(), read, data).await,
            Medium::Record { tape, .. } => record_read(tape, self.buf.bytes(), read, data).await,
        };
        self.end_of_data_warning(result, read.ew)
    }

    /// End of data at or past early warning sets EOM when REW is set
    /// (TAP-96, SCSI-2 10.2.4, 10.2.12).
    fn end_of_data_warning(
        &self,
        result: Result<(), CommandError>,
        ew: Option<u64>,
    ) -> Result<(), CommandError> {
        match result {
            Err(CommandError::Check(mut s))
                if s.key == SenseKey::BlankCheck && self.past_warning(ew) =>
            {
                s.eom = true;
                Err(s.into())
            }
            r => r,
        }
    }

    /// WRITE(6) (TAP-51, TAP-61).
    async fn write<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let mut fixed = cdb.field(1, 1) & 0x01 != 0;
        let len = cdb.field(2, 3);
        self.readiness()?;
        if fixed && self.variable() {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        if len == 0 {
            return Ok(());
        }
        if self.read_only() {
            return Err(write_protected());
        }
        let bs = self.live.block_len;
        let limit = self.capacity();
        if self.config.quirks == Quirks::Omti && !self.is_record() {
            fixed = true;
        }
        match self.medium.as_mut().expect("ready") {
            Medium::Raw(raw) => {
                let (blocks, info) = if fixed {
                    (len, len)
                } else if len == u64::from(bs) {
                    (1, len)
                } else {
                    return Err(illegal(asc::INVALID_FIELD_IN_CDB));
                };
                let bytes = blocks * u64::from(bs);
                if limit != 0 && raw.data_before_head(bs) + bytes > limit {
                    return Err(overflow_sense(info as i64).into());
                }
                let extends = raw.behind_single_file();
                if extends && !self.config.raw_filemarks {
                    // A single-file tape ends behind its filemark (TAP-34).
                    return Err(overflow_sense(info as i64).into());
                }
                raw.prepare_write(bs)
                    .await
                    .map_err(|e| raw_write_error(e, info as i64))?;
                if extends {
                    self.events.single_file_extended = true;
                }
                raw_write(raw, self.buf.bytes(), bs, blocks, data).await?;
            }
            Medium::Record { tape, .. } => {
                let framing = tape.framing();
                let (count, rec_len) = if fixed { (len, bs) } else { (1, len as u32) };
                if !fixed && rec_len > framing.max_record() {
                    return Err(check(
                        SenseKey::IllegalRequest,
                        asc::INVALID_FIELD_IN_CDB,
                        len as i64,
                    ));
                }
                let footprint = count * framing.record_len(rec_len);
                if limit != 0 && tape.offset() + footprint > limit {
                    return Err(overflow_sense(len as i64).into());
                }
                tape.cut().await.map_err(|_| write_failure(len as i64))?;
                record_write(tape, self.buf.bytes(), rec_len, count, fixed, data).await?;
            }
        }
        self.warn_after_write()
    }

    /// A write or filemarks that ended at or past early warning end CHECK
    /// CONDITION with EOM, information 0 (TAP-96).
    fn warn_after_write(&self) -> Result<(), CommandError> {
        if self.past_warning(self.early_warning()) {
            Err(early_warning(0))
        } else {
            Ok(())
        }
    }

    /// WRITE FILEMARKS (TAP-52, TAP-62).
    async fn write_filemarks(&mut self, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        if cdb.field(1, 1) & 0x02 != 0 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let count = cdb.field(2, 3);
        self.readiness()?;
        if count > 0 && self.read_only() {
            return Err(write_protected());
        }
        let bs = self.live.block_len;
        let limit = self.capacity();
        match self.medium.as_mut().expect("ready") {
            Medium::Raw(raw) => {
                let drop = self.config.raw_filemarks;
                let refused = if count > 0 {
                    raw.write_filemarks(count, bs, drop)
                        .await
                        .map_err(|e| raw_write_error(e, count as i64))?
                } else {
                    0
                };
                raw.flush().await.map_err(|e| raw_write_error(e, 0))?;
                if drop {
                    self.events.filemarks_dropped += refused as u32;
                } else if refused > 0 {
                    // The partition of the image ends there (TAP-52).
                    return Err(overflow_sense(refused as i64).into());
                }
            }
            Medium::Record { tape, .. } => {
                if count > 0 {
                    let footprint = count * tape.framing().filemark_len();
                    if limit != 0 && tape.offset() + footprint > limit {
                        return Err(overflow_sense(count as i64).into());
                    }
                    tape.cut().await.map_err(|_| write_failure(count as i64))?;
                    for i in 0..count {
                        tape.write_filemark()
                            .await
                            .map_err(|_| write_failure((count - i) as i64))?;
                    }
                }
                tape.image_mut()
                    .flush()
                    .await
                    .map_err(|_| write_failure(0))?;
            }
        }
        if count > 0 {
            self.warn_after_write()
        } else {
            Ok(())
        }
    }

    /// SPACE (TAP-53, TAP-63).
    async fn space(&mut self, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        let code = cdb.field(1, 1) & 0x07;
        let count = signed24(cdb.field(2, 3));
        self.readiness()?;
        if !matches!(code, 0 | 1 | 3) {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        if code == 3 {
            loop {
                match self.forward(u64::MAX, None).await?.1 {
                    Stop::Filemark => {}
                    Stop::Damage => return Err(read_failure(0)),
                    _ => return Ok(()),
                }
            }
        }
        if count == 0 {
            return Ok(());
        }
        let ew = self.read_warning();
        let result = self.space_count(code, count, ew).await;
        self.end_of_data_warning(result, ew)
    }

    /// SPACE over `count` blocks (code 0) or filemarks (code 1); forward
    /// motion stops at early warning `ew` (TAP-63, TAP-96).
    async fn space_count(
        &mut self,
        code: u64,
        count: i64,
        ew: Option<u64>,
    ) -> Result<(), CommandError> {
        let n = count.unsigned_abs();
        let sign = count.signum();
        if code == 0 {
            let (moved, stop) = if count > 0 {
                self.forward(n, ew).await?
            } else {
                self.backward(n).await?
            };
            let info = sign * (n - moved) as i64;
            return match stop {
                Stop::Count => Ok(()),
                Stop::Filemark => Err(filemark(info)),
                Stop::EndOfData => Err(end_of_data(info)),
                Stop::BeginningOfTape => Err(beginning(info)),
                Stop::Damage => Err(read_failure(info)),
                Stop::EarlyWarning => Err(early_warning(info)),
            };
        }
        let mut passed = 0;
        while passed < n {
            let (_, stop) = if count > 0 {
                self.forward(u64::MAX, ew).await?
            } else {
                self.backward(u64::MAX).await?
            };
            let info = sign * (n - passed) as i64;
            match stop {
                Stop::Filemark => passed += 1,
                Stop::EndOfData => return Err(end_of_data(info)),
                Stop::BeginningOfTape => return Err(beginning(info)),
                Stop::EarlyWarning => return Err(early_warning(info)),
                Stop::Damage | Stop::Count => return Err(read_failure(info)),
            }
        }
        Ok(())
    }

    /// VERIFY(6) (TAP-57, TAP-64): reads as READ(6) with SILI = 0 does,
    /// without a data phase (SCSI-2 10.2.13).
    async fn verify<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let b1 = cdb.field(1, 1);
        let fixed = b1 & 0x01 != 0;
        let len = cdb.field(2, 3);
        self.readiness()?;
        if b1 & 0x02 != 0 || (fixed && self.variable()) {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        if len == 0 {
            return Ok(());
        }
        let read = Read {
            bs: self.live.block_len,
            fixed,
            sili: false,
            len,
            ew: self.read_warning(),
            fixed_mode: !self.variable(),
            transfer: false,
        };
        self.read_blocks(read, data).await
    }

    /// LOCATE (TAP-54, TAP-68).
    async fn locate(&mut self, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        if cdb.field(1, 1) & 0x02 != 0 && cdb.field(8, 1) != 0 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let target = cdb.field(3, 4);
        self.readiness()?;
        let bs = self.live.block_len;
        match self.medium.as_mut().expect("ready") {
            Medium::Raw(raw) => {
                self.delay.delay_us(LOCATE_DELAY_US).await;
                if raw.locate(target, bs) {
                    Ok(())
                } else {
                    Err(end_of_data(0))
                }
            }
            Medium::Record { tape, .. } => {
                match tape.seek(target).await.map_err(|_| read_failure(0))? {
                    None => Ok(()),
                    Some(Object::EndOfData) => Err(end_of_data(0)),
                    Some(_) => Err(read_failure(0)),
                }
            }
        }
    }

    /// READ POSITION (TAP-55, TAP-69).
    async fn read_position<D: DataPhase>(&mut self, data: &mut D) -> Result<(), CommandError> {
        self.readiness()?;
        let position = self.position();
        let mut out = [0u8; 20];
        if position == 0 {
            out[0] |= 0x80;
        }
        if self.past_warning(self.early_warning()) {
            out[0] |= 0x40;
        }
        let p = (position.min(u64::from(u32::MAX)) as u32).to_be_bytes();
        out[4..8].copy_from_slice(&p);
        out[8..12].copy_from_slice(&p);
        data.data_in(&out).await?;
        Ok(())
    }

    /// READ BLOCK LIMITS (TAP-56, TAP-67, TAP-103).
    async fn read_block_limits<D: DataPhase>(&mut self, data: &mut D) -> Result<(), CommandError> {
        let bs = self.live.block_len;
        let (max, min) = match (&self.medium, self.config.tdc()) {
            // The limits of the current tape format (manual section 19.3).
            (_, true) if self.density() == QIC_525 => (0xFF_FFFF, 1),
            (_, true) => (0x8000, 1),
            (Some(Medium::Record { tape, .. }), false) => (tape.framing().max_record(), 1),
            // Every block length MODE SELECT accepts (TAP-13).
            _ => (
                bs.max(*BLOCK_SIZES.end()),
                bs.min(*BLOCK_SIZES.start()).min(0xFFFF) as u16,
            ),
        };
        let mut out = [0u8; 6];
        out[1..4].copy_from_slice(&max.to_be_bytes()[1..]);
        out[4..6].copy_from_slice(&min.to_be_bytes());
        data.data_in(&out).await?;
        Ok(())
    }

    /// ERASE (TAP-58, TAP-65): LONG = 1 cuts the tape at the head; the
    /// erase gap of LONG = 0 has length 0 (SCSI-2 10.2.1).
    async fn erase(&mut self, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        let long = cdb.field(1, 1) & 0x01 != 0;
        self.readiness()?;
        if self.read_only() {
            return Err(write_protected());
        }
        if !long {
            return Ok(());
        }
        let bs = self.live.block_len;
        match self.medium.as_mut().expect("ready") {
            Medium::Raw(raw) => {
                raw.cut(bs).await.map_err(|e| raw_write_error(e, 0))?;
                raw.flush().await.map_err(|e| raw_write_error(e, 0))
            }
            Medium::Record { tape, .. } => {
                tape.cut().await.map_err(|_| write_failure(0))?;
                tape.image_mut().flush().await.map_err(|_| write_failure(0))
            }
        }
    }

    fn rewind(&mut self) {
        match &mut self.medium {
            Some(Medium::Raw(raw)) => raw.rewind(),
            Some(Medium::Record { tape, .. }) => tape.rewind(),
            None => {}
        }
    }

    /// LOAD UNLOAD (TAP-75): RETEN needs nothing on an image, and an
    /// unload with EOT unloads as one without.
    fn load_unload(&mut self, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        let b4 = cdb.field(4, 1);
        let load = b4 & 0x01 != 0;
        if load && b4 & 0x04 != 0 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        self.rewind();
        if load {
            // The host's own load: no unit attention (TAP-99).
            self.ejected = false;
        } else if !self.ejected {
            self.eject();
            self.events.unloaded = true;
        }
        Ok(())
    }

    /// TDC 3820 sense data (TAP-104).
    fn tdc_sense(&self, ctx: &Context, sense: &Sense, out: &mut [u8; SENSE_DATA_MAX]) -> usize {
        out[..Sense::FIXED_LEN].copy_from_slice(&sense.to_fixed());
        out[7] = (TDC3820_SENSE_LEN - 8) as u8;
        out[8..12].fill(0);
        let Some(d) = self
            .detail
            .filter(|d| d.initiator == ctx.initiator && d.sense == *sense)
        else {
            return TDC3820_SENSE_LEN;
        };
        out[1] = d.segment;
        out[8] = d.pointers[0];
        out[9] = d.pointers[1];
        match d.device {
            Some((status, bytes, len)) => {
                out[30] = status;
                out[31..31 + len].copy_from_slice(&bytes[..len]);
                out[7] = (0x17 + len) as u8;
                31 + len
            }
            None => TDC3820_SENSE_LEN,
        }
    }
}

/// Bytes moved per data phase call: whole blocks that fit into the buffer,
/// or the buffer when one block is larger.
fn piece_len(block: u64, buffer: usize, remaining: u64) -> usize {
    let whole = (buffer as u64 / block.max(1)) * block;
    let max = if whole == 0 { buffer as u64 } else { whole };
    remaining.min(max) as usize
}

/// Sends `bytes` from the head of a raw tape without moving it; without
/// `transfer` the bytes are read and not sent.
async fn raw_send<F: TapeFolder, D: DataPhase>(
    raw: &mut RawTape<F>,
    buf: &mut [u8],
    bs: u32,
    bytes: u64,
    info: i64,
    transfer: bool,
    data: &mut D,
) -> Result<(), CommandError> {
    let mut done = 0;
    while done < bytes {
        let n = piece_len(u64::from(bs), buf.len(), bytes - done);
        raw.read_at_head(bs, done, &mut buf[..n])
            .await
            .map_err(|e| raw_error(e, info))?;
        if transfer {
            data.data_in(&buf[..n]).await?;
        }
        done += n as u64;
    }
    Ok(())
}

/// The parameters of a READ(6).
#[derive(Clone, Copy)]
struct Read {
    bs: u32,
    fixed: bool,
    sili: bool,
    len: u64,
    /// Early-warning position to report, with REW set (TAP-96).
    ew: Option<u64>,
    /// Fixed block mode is in effect: MODE SENSE reports a non-zero block
    /// length, and SILI does not hide an overlength block (TAP-50).
    fixed_mode: bool,
    /// Send the data; VERIFY reads without a data phase (TAP-57).
    transfer: bool,
}

/// Blocks of `bs` bytes from `used` bytes on whose last one reaches `ew`;
/// at least one.
fn blocks_to_warning(used: u64, ew: u64, bs: u32) -> u64 {
    ew.saturating_sub(used).div_ceil(u64::from(bs)).max(1)
}

/// A variable-length read of a `block`-byte block ended: early warning
/// with REW, or a length mismatch without SILI (TAP-50, TAP-60, TAP-96).
/// The information field is the requested minus the block length.
fn variable_read_end(r: Read, block: u32, warning: bool) -> Result<(), CommandError> {
    let block_len = u64::from(block);
    // SILI hides an underlength block, and an overlength one only in
    // variable block mode (SCSI-2 10.2.4 a, b).
    let ili = r.len != block_len && (!r.sili || (block_len > r.len && r.fixed_mode));
    let info = r.len as i64 - i64::from(block);
    if warning {
        let mut s = eom_sense(
            SenseKey::NoSense,
            asc::END_OF_PARTITION_MEDIUM_DETECTED,
            info,
        );
        s.ili = ili;
        return Err(s.into());
    }
    if ili {
        return Err(incorrect_length(info));
    }
    Ok(())
}

/// READ(6) on a raw tape (TAP-50, TAP-96).
async fn raw_read<F: TapeFolder, D: DataPhase>(
    raw: &mut RawTape<F>,
    buf: &mut [u8],
    r: Read,
    data: &mut D,
) -> Result<(), CommandError> {
    let Read { bs, len, .. } = r;
    let info = len as i64;
    if raw.at_end_of_data(bs) {
        return Err(end_of_data(info));
    }
    let left = raw.blocks_left(bs);
    let reached = |raw: &RawTape<F>| r.ew.is_some_and(|ew| raw.data_before_head(bs) >= ew);
    if r.fixed {
        // With REW, the read stops at the block that reaches early warning.
        let want = r.ew.map_or(len, |ew| {
            len.min(blocks_to_warning(raw.data_before_head(bs), ew, bs))
        });
        let blocks = left.min(want);
        raw_send(raw, buf, bs, blocks * u64::from(bs), info, r.transfer, data).await?;
        return match raw.forward(want, bs) {
            (_, Stop::Count) if want < len || reached(raw) => {
                Err(early_warning((len - want) as i64))
            }
            (_, Stop::Count) => Ok(()),
            (moved, _) => Err(filemark((len - moved) as i64)),
        };
    }
    if left == 0 {
        raw.forward(1, bs);
        return Err(filemark(info));
    }
    raw_send(raw, buf, bs, len.min(u64::from(bs)), info, r.transfer, data).await?;
    raw.forward(1, bs);
    variable_read_end(r, bs, reached(raw))
}

/// Receives `blocks` blocks and writes them at the head of a raw tape,
/// which was prepared for writing; the head moves behind them.
async fn raw_write<F: TapeFolder, D: DataPhase>(
    raw: &mut RawTape<F>,
    buf: &mut [u8],
    bs: u32,
    blocks: u64,
    data: &mut D,
) -> Result<(), CommandError> {
    let bytes = blocks * u64::from(bs);
    data.expect_data_out(usize::try_from(bytes).unwrap_or(usize::MAX));
    let mut done = 0;
    while done < bytes {
        let n = piece_len(u64::from(bs), buf.len(), bytes - done);
        let received = data.data_out(&mut buf[..n]).await;
        let written = match received {
            Ok(()) => raw
                .write_at_head(bs, done, &buf[..n])
                .await
                .map_err(|e| raw_write_error(e, (blocks - done / u64::from(bs)) as i64)),
            Err(e) => Err(data_out_error(e)),
        };
        if let Err(e) = written {
            // Keep the whole blocks written before the failure.
            raw.forward(done / u64::from(bs), bs);
            let _ = raw.cut(bs).await;
            return Err(e);
        }
        done += n as u64;
    }
    raw.forward(blocks, bs);
    Ok(())
}

/// Sends `len` bytes of a record from image offset `at`; without
/// `transfer` the bytes are read and not sent.
async fn record_send<S: TapeImage, D: DataPhase>(
    tape: &mut RecordTape<S>,
    buf: &mut [u8],
    at: u64,
    len: u64,
    info: i64,
    transfer: bool,
    data: &mut D,
) -> Result<(), CommandError> {
    let mut done = 0;
    while done < len {
        let n = (len - done).min(buf.len() as u64) as usize;
        tape.image_mut()
            .read(at + done, &mut buf[..n])
            .await
            .map_err(|_| read_failure(info))?;
        if transfer {
            data.data_in(&buf[..n]).await?;
        }
        done += n as u64;
    }
    Ok(())
}

/// The object that ended a read on a record tape (TAP-60).
fn record_stop<S: TapeImage>(
    tape: &mut RecordTape<S>,
    object: Object,
    end: u64,
    info: i64,
) -> CommandError {
    match object {
        Object::Filemark => {
            tape.pass(end);
            filemark(info)
        }
        Object::EndOfData => end_of_data(info),
        _ => read_failure(info),
    }
}

/// READ(6) on a record tape (TAP-60, TAP-96).
async fn record_read<S: TapeImage, D: DataPhase>(
    tape: &mut RecordTape<S>,
    buf: &mut [u8],
    r: Read,
    data: &mut D,
) -> Result<(), CommandError> {
    let Read { bs, len, .. } = r;
    let reached = |tape: &RecordTape<S>| r.ew.is_some_and(|ew| tape.offset() >= ew);
    if !r.fixed {
        let info = len as i64;
        let (object, end) = tape.peek().await.map_err(|_| read_failure(info))?;
        let Object::Record {
            len: rec_len,
            bad,
            data: at,
        } = object
        else {
            return Err(record_stop(tape, object, end, info));
        };
        let n = u64::from(rec_len).min(len);
        record_send(tape, buf, at, n, info, r.transfer, data).await?;
        tape.pass(end);
        if bad {
            // FIXED = 0: the requested length (SCSI-2 10.1.8).
            return Err(read_failure(info));
        }
        return variable_read_end(r, rec_len, reached(tape));
    }
    for i in 0..len {
        let info = (len - i) as i64;
        let (object, end) = tape.peek().await.map_err(|_| read_failure(info))?;
        match object {
            Object::Record {
                len: rec_len,
                bad: false,
                data: at,
            } if rec_len == bs => {
                record_send(tape, buf, at, u64::from(bs), info, r.transfer, data).await?;
                tape.pass(end);
                if reached(tape) {
                    return Err(early_warning(info - 1));
                }
            }
            Object::Record { bad: true, .. } => {
                tape.pass(end);
                return Err(read_failure(info));
            }
            Object::Record { .. } => {
                tape.pass(end);
                return Err(incorrect_length(info));
            }
            _ => return Err(record_stop(tape, object, end, info)),
        }
    }
    Ok(())
}

/// Writes `count` records of `len` bytes at the head of a record tape,
/// which was cut there (TAP-61). A failing record is cut away.
async fn record_write<S: TapeImage, D: DataPhase>(
    tape: &mut RecordTape<S>,
    buf: &mut [u8],
    len: u32,
    count: u64,
    fixed: bool,
    data: &mut D,
) -> Result<(), CommandError> {
    data.expect_data_out(usize::try_from(count * u64::from(len)).unwrap_or(usize::MAX));
    for i in 0..count {
        let info = if fixed {
            (count - i) as i64
        } else {
            i64::from(len)
        };
        let result = async {
            let at = tape
                .begin_record(len)
                .await
                .map_err(|_| write_failure(info))?;
            let mut done = 0u64;
            while done < u64::from(len) {
                let n = (u64::from(len) - done).min(buf.len() as u64) as usize;
                data.data_out(&mut buf[..n]).await.map_err(data_out_error)?;
                tape.image_mut()
                    .write(at + done, &buf[..n])
                    .await
                    .map_err(|_| write_failure(info))?;
                done += n as u64;
            }
            tape.end_record(len).await.map_err(|_| write_failure(info))
        }
        .await;
        if let Err(e) = result {
            let _ = tape.cut().await;
            return Err(e);
        }
    }
    tape.image_mut().flush().await.map_err(|_| write_failure(0))
}

impl<F: TapeFolder, P: CopyPeers, T: Delay, B: Buffer> LogicalUnit for Tape<F, P, T, B> {
    fn inquiry(&self) -> StandardInquiry<'_> {
        self.inquiry_for(HostMode::Scsi2)
    }

    /// TAP-1 to TAP-3, TAP-101.
    fn inquiry_for(&self, mode: HostMode) -> StandardInquiry<'_> {
        let id = &self.config.identity;
        let tdc = self.config.tdc();
        StandardInquiry {
            device_type: device_type::SEQUENTIAL_ACCESS,
            removable: true,
            device_type_modifier: if tdc { 0 } else { self.config.type_modifier },
            version: if tdc || self.config.scsi2 { 2 } else { 1 },
            response_format: if tdc || mode == HostMode::Scsi2 { 2 } else { 1 },
            capabilities: Capabilities {
                synchronous: true,
                linked: true,
                ..Capabilities::default()
            },
            vendor: &id.vendor,
            product: &id.product,
            revision: &id.version,
            vendor_specific: if tdc {
                &self.tdc_tail
            } else {
                &self.firmware_tail[..self.firmware_tail_len]
            },
            additional_length: None,
        }
    }

    fn take_unit_attention(&mut self) -> Option<Asc> {
        self.attention.take()
    }

    fn ready(&mut self) -> Result<(), Sense> {
        match self.readiness() {
            Err(CommandError::Check(s)) => Err(s),
            _ => Ok(()),
        }
    }

    async fn execute<D: DataPhase>(
        &mut self,
        ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        if self.detail.is_some_and(|d| d.initiator == ctx.initiator) {
            self.detail = None;
        }
        if self.writes(cdb) {
            self.written = true;
        }
        match cdb.opcode() {
            opcode::READ_6 => self.read(cdb, data).await,
            opcode::WRITE_6 => self.write(cdb, data).await,
            opcode::WRITE_FILEMARKS => self.write_filemarks(cdb).await,
            opcode::SPACE => self.space(cdb).await,
            opcode::VERIFY_6 => self.verify(cdb, data).await,
            opcode::LOCATE => self.locate(cdb).await,
            opcode::READ_POSITION => self.read_position(data).await,
            opcode::READ_BLOCK_LIMITS => self.read_block_limits(data).await,
            opcode::ERASE => self.erase(cdb).await,
            REWIND => {
                self.readiness()?;
                self.rewind();
                Ok(())
            }
            LOAD_UNLOAD => self.load_unload(cdb),
            opcode::COPY | opcode::COPY_AND_VERIFY => {
                let result = self.copy(cdb, data).await;
                if let Err(CommandError::Check(s)) = result {
                    if let Some(d) = self.detail.as_mut() {
                        d.sense = s;
                        d.initiator = ctx.initiator;
                    }
                }
                result
            }
            _ => Err(CommandError::Unsupported),
        }
    }

    /// Bus reset and BUS DEVICE RESET reset the host-selected parameters
    /// (TAP-12); the TDC 3820 keeps its selected density until the tape
    /// is reloaded (TAP-102).
    fn device_reset(&mut self) {
        let density = self.live.density;
        self.live = Live::new(&self.config);
        if self.config.tdc() {
            self.live.density = density;
        }
    }

    /// The transfer buffer (TGT-107).
    fn data_buffer(&mut self) -> Option<&mut [u8]> {
        Some(self.buf.bytes())
    }

    /// TAP-14, TGT-133, TGT-134; no geometry, since pages 03h and 04h are
    /// reserved for tapes (TAP-17).
    fn mode_parameters(&self) -> Option<ModeParameters> {
        let block_len = self.live.block_len;
        let blocks = self.recorded() / u64::from(block_len.max(1));
        let wp = if self.read_only() { 0x80 } else { 0x00 };
        Some(ModeParameters {
            peripheral_type: device_type::SEQUENTIAL_ACCESS,
            medium_type: 0,
            device_specific: wp | (self.live.buffered << 4),
            density: self.density(),
            block_size: if self.variable() { 0 } else { block_len },
            blocks,
            geometry: None,
            notch_page: false,
            variable_blocks: true,
            options: ModeOptions {
                apple: self.config.quirks == Quirks::Apple,
                pc98: self.config.quirks == Quirks::Pc9801,
                ..ModeOptions::default()
            },
        })
    }

    /// Device configuration page 10h (TAP-16).
    fn mode_page(&self, _ctx: &Context, code: u8, out: &mut [u8]) -> usize {
        if code != 0x10 {
            return 0;
        }
        // SCSI-2 table 200: write delay time 1 (bytes 6-7), byte 8 flags
        // (DBR..REW) with BIS and REW (bit 0) as selected, gap size 0 (byte 9),
        // EEG and SEW (byte 10 bits 4 and 3): every write reaches the
        // image before its status.
        // BIS (byte 8 bit 6): READ POSITION reports block locations.
        out[..16].copy_from_slice(&[
            0x10, 0x0E, 0, 0, 0, 0, 0, 0x01, 0x40, 0, 0x18, 0, 0, 0, 0, 0,
        ]);
        out[8] |= u8::from(self.live.rew);
        16
    }

    /// Page 10h: REW is the one changeable field (TAP-16, TGT-135).
    fn mode_page_for(&self, ctx: &Context, code: u8, pc: u8, out: &mut [u8]) -> usize {
        let len = self.mode_page(ctx, code, out);
        if pc == 1 && len > 2 {
            out[2..len].fill(0);
            out[8] = 0x01;
        }
        len
    }

    /// TDC 3820 density codes and block lengths (TAP-102, TAP-103): 0,
    /// 512, and 1024 in the QIC-525 format.
    fn check_mode_select(&self, select: &ModeSelect<'_>) -> Result<(), Sense> {
        if !self.config.tdc() {
            return Ok(());
        }
        let bad_density = select
            .density
            .is_some_and(|d| !TDC3820_DENSITIES.contains(&d));
        let density = match select.density {
            Some(d) if d != 0 => d,
            _ => self.density(),
        };
        let bad_block = select.block_size.is_some_and(|b| match b {
            0 | TDC3820_BLOCK => false,
            1024 => density != QIC_525,
            _ => true,
        });
        if bad_density || bad_block {
            Err(Sense::new(
                SenseKey::IllegalRequest,
                asc::INVALID_FIELD_IN_PARAMETER_LIST,
            ))
        } else {
            Ok(())
        }
    }

    /// TAP-13, TAP-102; REW of page 10h (TAP-96).
    fn apply_mode_select(&mut self, select: &ModeSelect<'_>) {
        self.live.buffered = (select.device_specific >> 4) & 0x07;
        for page in select.pages() {
            if page[0] & 0x3F == 0x10 && page.len() > 8 {
                self.live.rew = page[8] & 0x01 != 0;
            }
        }
        match select.density {
            Some(0) if self.config.tdc() => {}
            Some(DENSITY_NO_CHANGE) | None => {}
            Some(d) => self.live.density = d,
        }
        match select.block_size {
            Some(0) => self.live.mode = BlockMode::Variable,
            Some(size) => {
                self.live.mode = BlockMode::Fixed;
                self.live.block_len = size;
            }
            None => {}
        }
    }

    /// Tape sense data: VALID set when the information field holds a
    /// residue or block address (TAP-18), the segment number of a failed
    /// COPY (TAP-84), or the 30-byte layout of the TDC 3820 (TAP-104).
    fn sense_data(
        &mut self,
        ctx: &Context,
        sense: &Sense,
        out: &mut [u8; SENSE_DATA_MAX],
    ) -> Option<usize> {
        let len = if self.config.tdc() {
            self.tdc_sense(ctx, sense, out)
        } else {
            out[..Sense::FIXED_LEN].copy_from_slice(&sense.to_fixed());
            // The segment number of a failed COPY (TAP-84).
            if let Some(d) = self
                .detail
                .filter(|d| d.initiator == ctx.initiator && d.sense == *sense)
            {
                out[1] = d.segment;
            }
            Sense::FIXED_LEN
        };
        if self.detail.is_some_and(|d| d.initiator == ctx.initiator) {
            self.detail = None;
        }
        Some(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tap_53_signed_count() {
        assert_eq!(signed24(0xFF_FFFB), -5);
        assert_eq!(signed24(0x7F_FFFF), 0x7F_FFFF);
        assert_eq!(signed24(5), 5);
    }

    #[test]
    fn tap_18_two_complement_information() {
        let s = sense_info(SenseKey::NoSense, asc::NO_ADDITIONAL_SENSE, -2);
        assert_eq!(s.information, Some(0xFFFF_FFFE));
    }
}
