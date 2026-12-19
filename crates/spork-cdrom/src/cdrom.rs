//! The CD-ROM logical unit (CDR-1 to CDR-72, with the direct-access rules
//! of DSK- section 4 that apply to CD-ROM).

use scsi_core::inquiry::{Capabilities, StandardInquiry, device_type};
use scsi_core::sense::asc;
use scsi_core::{Asc, BlockRange, Cdb, Sense, SenseKey, opcode};
use scsi_target::mode::{ModeOptions, ModeParameters, ModeSelect};
use scsi_target::{BusError, CommandError, Context, DataPhase, HostMode, LogicalUnit};
use spork_config::identity::Identity;
use spork_config::quirks::Quirk;
use spork_config::settings::{DeviceSettings, Quirks, SystemSettings};
use spork_disk::{Buffer, Delay, StoreError, out_of_range, rel_adr};

use crate::audio::{Audio, AudioFrame, AudioStatus, Ports};
use crate::cue::{Track, TrackMode, track_index};
use crate::files::{CdFiles, Disc, Layout};
use crate::msf::{lba_to_msf, msf, msf_to_lba, to_bcd};

/// Smallest transfer buffer: a raw sector with its Q sub-channel (READ
/// CD), for the host data and the image data of VERIFY with BytChk each,
/// and a full TOC of 99 tracks.
pub const MIN_BUFFER: usize = 2 * (RAW_SECTOR + Q_LEN);

/// Bytes of a raw CD sector: 588 stereo samples of CD audio.
pub const RAW_SECTOR: usize = 2352;
const USER_DATA: usize = 2048;
const Q_LEN: usize = 16;

/// ILLEGAL MODE FOR THIS TRACK (CDR-12).
const ILLEGAL_MODE_FOR_THIS_TRACK: Asc = Asc::new(0x64, 0x00);
/// Initiator slot of an unidentified initiator (TGT-16).
const NO_ID: u8 = 16;
/// COMMAND SEQUENCE ERROR (CDR-47).
const COMMAND_SEQUENCE_ERROR: Asc = Asc::new(0x2C, 0x00);
/// CIRC UNRECOVERED ERROR (CDR-14).
const CIRC_UNRECOVERED_ERROR: Asc = Asc::new(0x11, 0x06);

/// Media event codes of GET EVENT STATUS NOTIFICATION (CDR-34).
const NEW_MEDIA: u8 = 0x02;
const MEDIA_REMOVAL: u8 = 0x03;

/// PLAY AUDIO TRACK/INDEX (CDR-46).
const PLAY_AUDIO_TRACK_INDEX: u8 = 0x48;
/// AppleCD Audio Player fast-forward/rewind (CDR-57).
const APPLE_SCAN: u8 = 0xCD;
/// Apple READ CD-DA and READ CD-DA MSF, Plextor READ CD-DA (CDR-56,
/// CDR-58).
const READ_CD_DA: u8 = 0xD8;
const READ_CD_DA_MSF: u8 = 0xD9;

/// Seek delays of DSK-72.
const SLOW_DELAY_US: u32 = 10_000;
const SEEK_DELAY_US: u32 = 10;

/// The firmware identification `spork <board> <yymmdd>`, padded with
/// 00h bytes to INQUIRY byte 55, at least one (TGT-97, DSK-10).
const FIRMWARE_ID_MAX: usize = 19;

/// Configuration of one CD-ROM target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CdConfig {
    /// Block size at mount time (CFG-012; 2048 by default).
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
    /// Quirk QRK-501: a short eject-button press ejects a locked disc
    /// (DSK-84).
    pub eject_overrides_lock: bool,
    /// Quirk QRK-502: START STOP UNIT without LoEj leaves the unit started
    /// (CDR-60).
    pub stopped_unit_serves_media: bool,
    /// Quirk QRK-503: pages 01h and 07h with the disk length (DSK-95a).
    pub original_mode_pages: bool,
    /// `ReinsertAfterEject` (DSK-82, CDR-63).
    pub reinsert_after_eject: bool,
    /// `ReinsertCDOnInquiry` (DSK-83, CDR-63).
    pub reinsert_on_inquiry: bool,
    /// `StartEjected` (CDR-65).
    pub start_ejected: bool,
    /// The build has an audio output and `EnableCDAudio` is set (CDR-41).
    pub audio: bool,
    /// `CDAVolume` (CDR-54).
    pub cda_volume: u8,
    /// `VendorExtensions`; bit 0 enables Plextor READ CD-DA (CDR-58).
    pub vendor_extensions: u32,
}

impl CdConfig {
    /// The configuration from the settings of one target. `block_size` is
    /// the mount-time block size from discovery (CFG-012); `audio_output`
    /// tells whether the build has an audio output.
    pub fn from_settings(
        system: &SystemSettings<'_>,
        device: &DeviceSettings<'_>,
        block_size: u32,
        identity: Identity,
        firmware_id: &'static [u8],
        audio_output: bool,
    ) -> CdConfig {
        CdConfig {
            block_size,
            type_modifier: device.type_modifier,
            identity,
            firmware_id,
            scsi2: system.enable_scsi2,
            quirks: device.profile(),
            eject_overrides_lock: device.quirks.contains(Quirk::EjectOverridesLock),
            stopped_unit_serves_media: device.quirks.contains(Quirk::StoppedUnitServesMedia),
            original_mode_pages: device.quirks.contains(Quirk::OriginalModePages),
            reinsert_after_eject: device.reinsert_after_eject,
            reinsert_on_inquiry: device.reinsert_cd_on_inquiry,
            start_ejected: device.start_ejected,
            audio: audio_output && system.enable_cd_audio,
            cda_volume: device.cda_volume,
            vendor_extensions: device.vendor_extensions,
        }
    }
}

/// Things that happened inside the unit for the firmware to act on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Events {
    /// The disc was ejected: blink the status LED and mount the next image
    /// of the target's image set with [`CdRom::replace_disc`] (CDR-61).
    pub ejected: bool,
    /// A short eject-button press found the disc locked by PREVENT
    /// MEDIUM REMOVAL and left it in; log it (DSK-84).
    pub eject_prevented: bool,
    /// Bus reset or BUS DEVICE RESET: mount the first image of the
    /// target's set when another one is mounted (CDR-66). The tray is
    /// already closed unless `StartEjected` holds it open.
    pub reset: bool,
    /// Playback started on this target: stop it on every other target
    /// (CDR-50).
    pub audio_started: bool,
    /// READ CAPACITY found a capacity of 0; log the warning (CDR-37).
    pub empty_capacity: bool,
    /// Apple READ CD-DA with a sub-sector type other than 0; log it
    /// (CDR-56).
    pub sub_sector_type: bool,
}

/// What a read transfers per block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    /// 2048 bytes of user data (READ, VERIFY).
    User,
    /// The raw 2352-byte sector (READ CD-DA).
    Raw,
    /// READ CD: main channel selection byte and the formatted Q
    /// sub-channel.
    Cd { main: u8, q: bool },
}

impl Request {
    fn q(self) -> bool {
        matches!(self, Request::Cd { q: true, .. })
    }
}

/// Main channel data of one block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Main {
    None,
    /// `len` bytes from `skip` into the stored sector.
    Slice {
        skip: usize,
        len: usize,
    },
    /// A raw sector built around 2048 stored bytes (CDR-18).
    Synthesized,
}

impl Main {
    fn len(self) -> usize {
        match self {
            Main::None => 0,
            Main::Slice { len, .. } => len,
            Main::Synthesized => RAW_SECTOR,
        }
    }
}

const USER: Main = Main::Slice {
    skip: 0,
    len: USER_DATA,
};
const RAW: Main = Main::Slice {
    skip: 0,
    len: RAW_SECTOR,
};

/// Main channel data of a stored sector of a `mode` track (CDR-12,
/// CDR-18, CDR-56, CDR-58).
fn main_for(mode: TrackMode, req: Request) -> Result<Main, CommandError> {
    use TrackMode::*;
    let slice = |skip, len| Ok(Main::Slice { skip, len });
    match req {
        Request::User => match mode {
            Mode1_2048 => slice(0, USER_DATA),
            Mode1_2352 => slice(16, USER_DATA),
            Mode2_2352 => slice(24, USER_DATA),
            _ if mode.is_audio() => Err(wrong_track_type()),
            _ => Err(illegal_mode()),
        },
        Request::Raw if mode.sector_size() == 2352 || mode == Cdg => Ok(RAW),
        Request::Raw => Err(illegal_mode()),
        Request::Cd { main: 0, .. } => Ok(Main::None),
        Request::Cd { .. } if mode.is_audio() => Ok(RAW),
        Request::Cd { main, .. } => {
            let raw = main & 0xB8 == 0xB8;
            match mode {
                Mode1_2048 if main == 0x10 => slice(0, USER_DATA),
                Mode1_2048 if raw => Ok(Main::Synthesized),
                Mode1_2352 if main == 0x10 => slice(16, USER_DATA),
                Mode1_2352 if raw => Ok(RAW),
                Mode2_2352 if main == 0x10 => slice(24, USER_DATA),
                _ => Err(illegal_mode()),
            }
        }
    }
}

/// Main channel data of a sector in an unstored gap of a `mode` track:
/// zeros in the requested format (CDR-15).
fn gap_main(mode: TrackMode, req: Request) -> Result<Main, CommandError> {
    main_for(mode, req).or(match req {
        Request::User => Ok(USER),
        Request::Raw => Ok(RAW),
        Request::Cd { main: 0x10, .. } => Ok(USER),
        Request::Cd { main, .. } if main & 0xB8 == 0xB8 => Ok(RAW),
        Request::Cd { .. } => Err(illegal_mode()),
    })
}

/// Expected sector type of READ CD (CDR-16, CDR-17): 0 any, 1 CD-DA, 2
/// Mode 1; other types match no track.
fn type_matches(expected: u8, mode: TrackMode) -> bool {
    match expected {
        0 => true,
        1 => mode.is_audio(),
        2 => matches!(mode, TrackMode::Mode1_2048 | TrackMode::Mode1_2352),
        _ => false,
    }
}

fn sense(key: SenseKey, a: Asc) -> CommandError {
    Sense::new(key, a).into()
}

fn illegal(a: Asc) -> CommandError {
    sense(SenseKey::IllegalRequest, a)
}

fn illegal_mode() -> CommandError {
    illegal(ILLEGAL_MODE_FOR_THIS_TRACK)
}

/// A data access in an audio track, or a play in a data track: BLANK
/// CHECK, ILLEGAL MODE FOR THIS TRACK (CDR-12, CDR-44, SCSI-2 14.1.7).
fn wrong_track_type() -> CommandError {
    sense(SenseKey::BlankCheck, ILLEGAL_MODE_FOR_THIS_TRACK)
}

/// LOGICAL UNIT NOT READY, INITIALIZING COMMAND REQUIRED: the unit is
/// stopped (DSK-79, CDR-60).
fn not_ready_stopped() -> Sense {
    Sense::new(
        SenseKey::NotReady,
        asc::LUN_NOT_READY_INITIALIZING_COMMAND_REQUIRED,
    )
}

fn not_present() -> Sense {
    Sense::new(SenseKey::NotReady, asc::MEDIUM_NOT_PRESENT)
}

/// Sense for a failed image read at `lba` (CDR-14).
fn read_error(_e: StoreError, lba: u64) -> CommandError {
    Sense::new(SenseKey::MediumError, CIRC_UNRECOVERED_ERROR)
        .with_information(lba as u32)
        .into()
}

/// A DATA OUT phase that failed; a parity error ends the command with
/// ABORTED COMMAND (TGT-147).
fn data_out_error(e: BusError, lba: u64) -> CommandError {
    match e {
        BusError::Parity => Sense::new(SenseKey::AbortedCommand, asc::SCSI_PARITY_ERROR)
            .with_information(lba as u32)
            .into(),
        e => CommandError::Bus(e),
    }
}

/// Bytes moved per data phase call: whole blocks that fit into the buffer,
/// or the buffer when one block is larger (DSK-60).
fn piece_len(block_size: u64, buffer: usize, remaining: u64) -> usize {
    let whole = (buffer as u64 / block_size) * block_size;
    let max = if whole == 0 { buffer as u64 } else { whole };
    remaining.min(max) as usize
}

/// An address of READ TOC, READ SUB-CHANNEL, READ HEADER and READ TRACK
/// INFORMATION: `00 M S F` or the big-endian LBA (CDR-23).
fn address(lba: u32, msf_form: bool) -> [u8; 4] {
    if msf_form {
        let [m, s, f] = lba_to_msf(lba);
        [0, m, s, f]
    } else {
        lba.to_be_bytes()
    }
}

/// The formatted Q sub-channel of `lba` in track `t` (CDR-19).
fn q_subchannel(t: &Track, lba: u32) -> [u8; Q_LEN] {
    let mut q = [0u8; Q_LEN];
    q[0] = t.mode.control();
    q[1] = t.number;
    q[2] = u8::from(lba >= t.data);
    q[3..6].copy_from_slice(&msf(lba.abs_diff(t.data)));
    q[7..10].copy_from_slice(&lba_to_msf(lba));
    q
}

/// The open data file of a disc.
struct Reader<F: CdFiles> {
    files: F,
    open: Option<(usize, F::File)>,
}

impl<F: CdFiles> Reader<F> {
    async fn read(&mut self, file: usize, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        use spork_disk::ImageStore;
        if self.open.as_ref().map(|(i, _)| *i) != Some(file) {
            self.close().await;
            let f = self.files.open(file).await?;
            self.open = Some((file, f));
        }
        let (_, f) = self.open.as_mut().expect("opened above");
        f.read(offset, buf).await
    }

    async fn close(&mut self) {
        if let Some((i, f)) = self.open.take() {
            self.files.close(i, f).await;
        }
    }
}

/// A mounted disc.
struct Medium<F: CdFiles> {
    reader: Reader<F>,
    layout: Layout,
    /// The data track of a disc without a cue sheet.
    plain: [Track; 1],
}

impl<F: CdFiles> Medium<F> {
    fn new(disc: Disc<F>, block_size: u32) -> Self {
        let mut m = Self {
            reader: Reader {
                files: disc.files,
                open: None,
            },
            layout: disc.layout,
            plain: [Track {
                number: 1,
                mode: TrackMode::Mode1_2048,
                file: 0,
                start: 0,
                stored: 0,
                stored_end: 0,
                data: 0,
                offset: 0,
            }],
        };
        m.set_block_size(block_size);
        m
    }

    /// The plain data track ends at image size / block size (CDR-9).
    fn set_block_size(&mut self, block_size: u32) {
        let blocks = self.reader.files.size(0) / u64::from(block_size.max(1));
        self.plain[0].stored_end = blocks.min(u64::from(u32::MAX)) as u32;
    }

    fn is_cue(&self) -> bool {
        matches!(self.layout, Layout::Cue(_))
    }

    fn tracks(&self) -> &[Track] {
        match &self.layout {
            Layout::Cue(s) => s.tracks(),
            Layout::Plain => &self.plain,
        }
    }

    /// The lead-out LBA, which is the capacity (CDR-8, CDR-9).
    fn lead_out(&self) -> u32 {
        match &self.layout {
            Layout::Cue(s) => s.lead_out(),
            Layout::Plain => self.plain[0].stored_end,
        }
    }

    fn track_at(&self, lba: u32) -> Option<&Track> {
        let tracks = self.tracks();
        track_index(tracks, self.lead_out(), lba).map(|i| &tracks[i])
    }

    /// End of the LBAs of the track at index `i`.
    fn track_end(&self, i: usize) -> u32 {
        self.tracks()
            .get(i + 1)
            .map_or(self.lead_out(), |t| t.start)
    }

    /// Checks a read of `count` blocks from `lba` before any data phase:
    /// the range (CDR-14), the expected sector type (CDR-17) and the main
    /// channel selection for every track it touches (CDR-12, CDR-18).
    fn check_read(
        &self,
        lba: u64,
        count: u64,
        req: Request,
        expected: u8,
    ) -> Result<(), CommandError> {
        let lead_out = u64::from(self.lead_out());
        let end = match lba.checked_add(count) {
            Some(end) if end <= lead_out => end,
            _ => return Err(out_of_range(lba, lead_out)),
        };
        if count == 0 {
            return Ok(());
        }
        let (lba, end) = (lba as u32, end as u32);
        let tracks = self.tracks();
        let first = track_index(tracks, self.lead_out(), lba).expect("range checked");
        for (i, t) in tracks.iter().enumerate().skip(first) {
            let (from, to) = (t.start.max(lba), self.track_end(i).min(end));
            if from >= to {
                break;
            }
            if !type_matches(expected, t.mode) {
                return Err(illegal_mode());
            }
            if from.max(t.stored) < to.min(t.stored_end) {
                main_for(t.mode, req)?;
            }
            if from < t.stored || to > t.stored_end {
                gap_main(t.mode, req)?;
            }
        }
        Ok(())
    }

    /// Fills `buf` with whole blocks from `*lba` up to `end` (checked with
    /// [`check_read`]) and returns the bytes written; `*lba` advances past
    /// them.
    ///
    /// [`check_read`]: Medium::check_read
    async fn fill(
        &mut self,
        lba: &mut u32,
        end: u32,
        req: Request,
        buf: &mut [u8],
    ) -> Result<usize, CommandError> {
        let Medium {
            reader,
            layout,
            plain,
        } = self;
        let (tracks, lead_out) = match layout {
            Layout::Cue(s) => (s.tracks(), s.lead_out()),
            Layout::Plain => (&plain[..], plain[0].stored_end),
        };
        let q = req.q();
        let mut pos = 0;
        while *lba < end {
            let t = &tracks[track_index(tracks, lead_out, *lba).expect("range checked")];
            let stored = t.file_offset(*lba);
            let main = match stored {
                Some(_) => main_for(t.mode, req)?,
                None => gap_main(t.mode, req)?,
            };
            let block = main.len() + if q { Q_LEN } else { 0 };
            if pos + block > buf.len() || block == 0 && pos > 0 {
                break;
            }
            let at = u64::from(*lba);
            let file = usize::from(t.file);
            let mut n = 1;
            match (stored, main) {
                (_, Main::None) => {}
                (None, m) => buf[pos..pos + m.len()].fill(0),
                (Some(offset), Main::Slice { skip, len }) => {
                    let size = t.sector_size() as usize;
                    let run = (end.min(t.stored_end) - *lba) as usize;
                    let room = buf.len() - pos;
                    if !q && skip == 0 && len == size {
                        n = run.min(room / len);
                        reader
                            .read(file, offset, &mut buf[pos..pos + n * len])
                            .await
                            .map_err(|e| read_error(e, at))?;
                    } else if !q && room / size >= 2 && run >= 2 {
                        // Whole sectors in one read, then their user data
                        // moved together.
                        n = run.min(room / size);
                        reader
                            .read(file, offset, &mut buf[pos..pos + n * size])
                            .await
                            .map_err(|e| read_error(e, at))?;
                        for i in 0..n {
                            let from = pos + i * size + skip;
                            buf.copy_within(from..from + len, pos + i * len);
                        }
                    } else {
                        reader
                            .read(file, offset + skip as u64, &mut buf[pos..pos + len])
                            .await
                            .map_err(|e| read_error(e, at))?;
                    }
                }
                (Some(offset), Main::Synthesized) => {
                    let s = &mut buf[pos..pos + RAW_SECTOR];
                    reader
                        .read(file, offset, &mut s[16..16 + USER_DATA])
                        .await
                        .map_err(|e| read_error(e, at))?;
                    s[0] = 0;
                    s[1..11].fill(0xFF);
                    s[11] = 0;
                    s[12..15].copy_from_slice(&to_bcd(lba_to_msf(*lba)));
                    s[15] = 0x01;
                    s[16 + USER_DATA..].fill(0);
                }
            }
            if q {
                let at = pos + main.len();
                buf[at..at + Q_LEN].copy_from_slice(&q_subchannel(t, *lba));
            }
            pos += n * block;
            *lba += n as u32;
            if block == 0 {
                // No data at all: the remaining blocks add nothing.
                *lba = end;
            }
        }
        Ok(pos)
    }
}

/// How the transferred blocks are used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sink {
    Send,
    Discard,
    Compare,
}

/// The audio status code of READ SUB-CHANNEL: 00 without audio (CDR-52).
fn status_code(audio: bool, a: &mut Audio) -> u8 {
    if audio { a.take_status().code() } else { 0x00 }
}

/// A CD-ROM drive on the files of a disc, with transfer buffer `B`.
pub struct CdRom<F: CdFiles, T, B = [u8; 8192]> {
    config: CdConfig,
    medium: Option<Medium<F>>,
    delay: T,
    block_size: u32,
    ejected: bool,
    /// START STOP UNIT started or stopped the unit (CDR-60).
    started: bool,
    /// Initiator slot that requested the last play operation; only it
    /// sees audio status 11h to 14h (CDR-52).
    audio_owner: u8,
    /// `StartEjected` holds the tray open against automatic reinsertion
    /// (CDR-65).
    held_open: bool,
    /// A newly selected disc reinserts after the next `02/3A00`
    /// whatever `ReinsertAfterEject` says (CDR-64).
    force_reinsert: bool,
    /// One bit per initiator slot (IDs 0–15, 16 unidentified) that
    /// prevents medium removal (DSK-73a).
    prevent: u32,
    unit_attention: Option<Asc>,
    /// Pending media event for GET EVENT STATUS NOTIFICATION (CDR-34).
    media_event: Option<u8>,
    audio: Audio,
    events: Events,
    firmware_tail: [u8; FIRMWARE_ID_MAX + 1],
    firmware_tail_len: usize,
    buf: B,
}

impl<F: CdFiles, T: Delay, const N: usize> CdRom<F, T, [u8; N]> {
    pub fn new(config: CdConfig, disc: Option<Disc<F>>, delay: T) -> Self {
        Self::with_buffer(config, disc, delay, [0u8; N])
    }
}

impl<F: CdFiles, T: Delay, B: Buffer> CdRom<F, T, B> {
    /// A drive with `disc` mounted. `buf` holds at least [`MIN_BUFFER`]
    /// bytes.
    pub fn with_buffer(config: CdConfig, disc: Option<Disc<F>>, delay: T, mut buf: B) -> Self {
        assert!(buf.bytes().len() >= MIN_BUFFER, "CD-ROM transfer buffer");
        let mut firmware_tail = [0u8; FIRMWARE_ID_MAX + 1];
        let len = config.firmware_id.len().min(FIRMWARE_ID_MAX);
        firmware_tail[..len].copy_from_slice(&config.firmware_id[..len]);
        Self {
            block_size: config.block_size,
            medium: disc.map(|d| Medium::new(d, config.block_size)),
            delay,
            ejected: config.start_ejected,
            started: true,
            audio_owner: NO_ID,
            held_open: config.start_ejected,
            force_reinsert: false,
            prevent: 0,
            unit_attention: None,
            media_event: None,
            audio: Audio::new(config.cda_volume),
            events: Events::default(),
            firmware_tail,
            // A 00h byte follows the string.
            firmware_tail_len: FIRMWARE_ID_MAX + 1,
            buf,
            config,
        }
    }

    pub fn config(&self) -> &CdConfig {
        &self.config
    }

    /// The live block size (CFG-012, changed by MODE SELECT).
    pub fn block_size(&self) -> u32 {
        self.block_size
    }

    /// The capacity in blocks: the lead-out LBA (CDR-8, CDR-9); 0 without
    /// a disc.
    pub fn capacity(&self) -> u32 {
        self.medium.as_ref().map_or(0, Medium::lead_out)
    }

    pub fn has_disc(&self) -> bool {
        self.medium.is_some()
    }

    /// The data files of the mounted disc.
    pub fn files(&self) -> Option<&F> {
        self.medium.as_ref().map(|m| &m.reader.files)
    }

    /// Mounts another disc, e.g. the next of the image set after an eject
    /// (CDR-61) or the first after a reset (CDR-66), and returns the
    /// previous one with its files closed. Playback stops; the tray keeps
    /// its state.
    pub async fn replace_disc(&mut self, disc: Option<Disc<F>>) -> Option<Disc<F>> {
        let mut disc = disc;
        self.swap_disc(&mut disc).await;
        disc
    }

    /// [`replace_disc`](Self::replace_disc) in place: mounts the disc in
    /// `disc` and leaves the previous one there with its files closed.
    /// A disc built in a work area moves into the drive without a copy on
    /// the stack (SCF-91).
    pub async fn swap_disc(&mut self, disc: &mut Option<Disc<F>>) {
        self.audio.stop();
        if let Some(m) = self.medium.as_mut() {
            m.reader.close().await;
        }
        match (self.medium.as_mut(), disc.as_mut()) {
            (Some(m), Some(d)) => {
                core::mem::swap(&mut m.reader.files, &mut d.files);
                core::mem::swap(&mut m.layout, &mut d.layout);
                m.set_block_size(self.block_size);
            }
            (Some(_), None) => {
                *disc = self.medium.take().map(|m| Disc {
                    files: m.reader.files,
                    layout: m.layout,
                });
            }
            (None, _) => {
                self.medium = disc.take().map(|d| Medium::new(d, self.block_size));
            }
        }
    }

    /// Mounts a newly selected disc (CDR-64): the drive reports
    /// the tray open once, then closes it whatever `ReinsertAfterEject`
    /// says, with media event 02 queued. Clears `StartEjected` (CDR-65).
    pub async fn switch_disc(&mut self, disc: Disc<F>) -> Option<Disc<F>> {
        let mut disc = Some(disc);
        self.swap_selected_disc(&mut disc).await;
        disc
    }

    /// [`switch_disc`](Self::switch_disc) in place, as
    /// [`swap_disc`](Self::swap_disc) is to `replace_disc`.
    pub async fn swap_selected_disc(&mut self, disc: &mut Option<Disc<F>>) {
        self.swap_disc(disc).await;
        self.held_open = false;
        self.ejected = true;
        self.force_reinsert = true;
        self.media_event = Some(NEW_MEDIA);
    }

    pub fn is_ejected(&self) -> bool {
        self.ejected
    }

    /// Some initiator prevents medium removal (DSK-73a).
    pub fn is_locked(&self) -> bool {
        self.prevent != 0
    }

    /// Ejects the disc regardless of a removal lock (eject button, image
    /// selection; DSK-73a, CDR-61).
    pub fn eject(&mut self) {
        self.audio.stop();
        if !self.ejected {
            self.ejected = true;
            self.media_event = Some(MEDIA_REMOVAL);
            self.events.ejected = true;
        }
    }

    /// Closes the tray of an ejected drive, starts the unit and posts
    /// unit attention `06/28/00` for every initiator (CDR-62, DSK-81).
    pub fn load(&mut self) {
        self.close_tray(true);
    }

    /// Closes the tray; a bus reset closes it without a unit attention of
    /// its own, since the reset reports one (CDR-66).
    fn close_tray(&mut self, unit_attention: bool) {
        if self.ejected {
            self.ejected = false;
            self.started = true;
            self.force_reinsert = false;
            self.media_event = Some(NEW_MEDIA);
            if unit_attention {
                self.unit_attention = Some(asc::NOT_READY_TO_READY_CHANGE);
            }
        }
    }

    /// An eject button press toggles the tray (DSK-84, CDR-67) and clears
    /// `StartEjected` (CDR-65). A short press leaves a disc that a host
    /// locked with PREVENT MEDIUM REMOVAL in and reports
    /// [`Events::eject_prevented`], unless quirk QRK-501 is in effect; a
    /// long press ejects it and releases the lock (DSK-73a).
    pub fn eject_button(&mut self, long: bool) {
        self.held_open = false;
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

    /// Playback is running or paused on this target.
    pub fn is_playing(&self) -> bool {
        self.audio.is_active()
    }

    /// Stops playback, e.g. because another target started (CDR-50).
    pub fn stop_audio(&mut self) {
        self.audio.stop();
    }

    /// Audio status as READ SUB-CHANNEL would report it next, without
    /// consuming a completed or error status.
    pub fn audio_status(&self) -> AudioStatus {
        self.audio.status
    }

    /// The current audio position (CDR-53).
    pub fn audio_position(&self) -> u32 {
        self.audio.position
    }

    /// Channel selection and volume of the output ports (CDR-54, CDR-55).
    pub fn audio_ports(&self) -> Ports {
        self.audio.ports
    }

    /// The audio output dropped what it had queued from the sector at
    /// `lba` on (a pause, CDR-47): the play operation goes on from there.
    pub fn audio_seek(&mut self, lba: u32) {
        if self.audio.is_active() {
            self.audio.position = lba;
            self.audio.next = lba;
        }
    }

    /// The audio output plays the sector at `lba` (CDR-53): its buffer
    /// runs behind the sectors [`Self::next_audio_sector`] handed out.
    pub fn audio_played(&mut self, lba: u32) {
        if self.audio.is_active() {
            self.audio.position = lba;
        }
    }

    /// The next sector of a play operation for the audio output: the
    /// samples of the audio tracks, silence for unstored gaps and while
    /// paused (CDR-45, CDR-47). Playback completes at the end of the
    /// requested range or when the audio data runs out (CDR-49).
    pub async fn next_audio_sector(&mut self, out: &mut [u8; RAW_SECTOR]) -> AudioFrame {
        match self.audio.status {
            AudioStatus::Paused => {
                out.fill(0);
                return AudioFrame::Silence;
            }
            AudioStatus::Playing => {}
            _ => return AudioFrame::Idle,
        }
        let lba = self.audio.next;
        let track = self
            .medium
            .as_ref()
            .filter(|_| lba < self.audio.end)
            .and_then(|m| m.track_at(lba))
            .filter(|t| t.mode.is_audio())
            .copied();
        let (Some(t), Some(m)) = (track, self.medium.as_mut()) else {
            self.audio.status = AudioStatus::Completed;
            return AudioFrame::Idle;
        };
        match t.file_offset(lba) {
            Some(offset) => {
                if m.reader
                    .read(usize::from(t.file), offset, out)
                    .await
                    .is_err()
                {
                    self.audio.status = AudioStatus::Error;
                    return AudioFrame::Idle;
                }
            }
            None => out.fill(0),
        }
        self.audio.position = lba;
        self.audio.next = lba + 1;
        AudioFrame::Sector(lba)
    }

    fn apple(&self) -> bool {
        self.config.quirks == Quirks::Apple
    }

    /// Plextor READ CD-DA (CDR-58). D8h follows the Plextor layout when
    /// the per-device `VendorExtensions` bit is set, whatever the
    /// system-wide quirk (OQ-CDR-5).
    fn plextor(&self) -> bool {
        self.config.vendor_extensions & 1 != 0
    }

    /// The readiness check of TEST UNIT READY and medium access (DSK-75,
    /// DSK-79, DSK-82, DSK-86, CDR-63): no disc or an open tray reports
    /// `02/3A00`, a stopped unit `02/0402`.
    fn readiness(&mut self) -> Result<(), Sense> {
        if self.medium.is_none() {
            return Err(not_present());
        }
        if self.ejected {
            self.reinsert();
            return Err(not_present());
        }
        if !self.started {
            return Err(not_ready_stopped());
        }
        Ok(())
    }

    /// Closes the tray of an ejected drive after it reported `02/3A00`
    /// (DSK-82, CDR-34, CDR-64), unless `StartEjected` holds it open.
    fn reinsert(&mut self) {
        if (self.config.reinsert_after_eject || self.force_reinsert) && !self.held_open {
            self.load();
        }
    }

    fn medium(&self) -> &Medium<F> {
        self.medium.as_ref().expect("readiness checked")
    }

    /// Reads `count` blocks from `lba` (checked) in pieces of whole blocks
    /// through the buffer, and sends, discards or compares them.
    async fn transfer<D: DataPhase>(
        &mut self,
        lba: u64,
        count: u64,
        req: Request,
        sink: Sink,
        data: &mut D,
    ) -> Result<(), CommandError> {
        if count == 0 {
            return Ok(());
        }
        let medium = self.medium.as_mut().expect("readiness checked");
        let buf = self.buf.bytes();
        let size = if sink == Sink::Compare {
            buf.len() / 2
        } else {
            buf.len()
        };
        let (buf, host) = buf.split_at_mut(size);
        if req == Request::User && !medium.is_cue() {
            // A plain image in the current block size (CDR-11, DSK-53).
            let bs = u64::from(self.block_size);
            let mut pos = lba * bs;
            let end = (lba + count) * bs;
            while pos < end {
                let len = piece_len(bs, buf.len(), end - pos);
                medium
                    .reader
                    .read(0, pos, &mut buf[..len])
                    .await
                    .map_err(|e| read_error(e, pos / bs))?;
                deliver(sink, &buf[..len], host, data, pos / bs).await?;
                pos += len as u64;
            }
            return Ok(());
        }
        let mut at = lba as u32;
        let end = (lba + count) as u32;
        while at < end {
            let from = at;
            let len = medium.fill(&mut at, end, req, buf).await?;
            if len > 0 {
                deliver(sink, &buf[..len], host, data, u64::from(from)).await?;
            }
        }
        Ok(())
    }

    /// READ(6/10/12/16) (CDR-11 to CDR-15).
    async fn read<D: DataPhase>(
        &mut self,
        r: BlockRange,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        let count = u64::from(r.blocks);
        self.medium().check_read(r.lba, count, Request::User, 0)?;
        self.transfer(r.lba, count, Request::User, Sink::Send, data)
            .await
    }

    /// VERIFY(10/12/16) (DSK-64, DSK-66).
    async fn verify<D: DataPhase>(
        &mut self,
        r: BlockRange,
        byte_check: bool,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        let count = u64::from(r.blocks);
        self.medium().check_read(r.lba, count, Request::User, 0)?;
        let sink = if byte_check {
            Sink::Compare
        } else {
            Sink::Discard
        };
        self.transfer(r.lba, count, Request::User, sink, data).await
    }

    /// READ CD and READ CD MSF (CDR-16 to CDR-21).
    async fn read_cd<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        self.audio.stop();
        let expected = (cdb.field(1, 1) as u8 >> 2) & 0x07;
        let main = cdb.field(9, 1) as u8;
        let q = match cdb.field(10, 1) {
            0x00 => false,
            0x02 => true,
            _ => return Err(illegal(asc::INVALID_FIELD_IN_CDB)),
        };
        let (lba, count) = if cdb.opcode() == opcode::READ_CD {
            (cdb.field(2, 4), cdb.field(6, 3))
        } else {
            let start = msf_to_lba(
                cdb.field(3, 1) as u8,
                cdb.field(4, 1) as u8,
                cdb.field(5, 1) as u8,
            );
            let end = msf_to_lba(
                cdb.field(6, 1) as u8,
                cdb.field(7, 1) as u8,
                cdb.field(8, 1) as u8,
            );
            if start < 0 {
                return Err(illegal(asc::LBA_OUT_OF_RANGE));
            }
            if end < start {
                return Err(illegal(asc::INVALID_FIELD_IN_CDB));
            }
            (start as u64, (end - start) as u64)
        };
        let plain = !self.medium().is_cue();
        if plain && matches!(expected, 0 | 2) && main == 0x10 && !q {
            // A plain read (CDR-20).
            self.medium().check_read(lba, count, Request::User, 0)?;
            return self
                .transfer(lba, count, Request::User, Sink::Send, data)
                .await;
        }
        if plain {
            // Raw and sub-channel reads address the image in sectors of
            // 2048 bytes of user data, whatever the block size.
            let sectors = self.medium().reader.files.size(0) / USER_DATA as u64;
            if lba + count > sectors {
                return Err(illegal(asc::LBA_OUT_OF_RANGE));
            }
        }
        let req = Request::Cd { main, q };
        self.medium().check_read(lba, count, req, expected)?;
        self.transfer(lba, count, req, Sink::Send, data).await
    }

    /// Apple READ CD-DA / READ CD-DA MSF (CDR-56) and Plextor READ CD-DA
    /// (CDR-58): raw 2352-byte sectors through the track layout
    /// (OQ-CDR-4).
    async fn read_cd_da<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let (lba, count) = if cdb.opcode() == READ_CD_DA {
            if self.plextor() && (cdb.field(1, 1) & 0x07 != 0 || cdb.field(10, 1) != 0) {
                return Err(illegal(asc::INVALID_FIELD_IN_CDB));
            }
            if !self.plextor() && cdb.field(10, 1) != 0 {
                self.events.sub_sector_type = true;
            }
            (cdb.field(2, 4), cdb.field(6, 4))
        } else {
            let start = msf_to_lba(
                cdb.field(3, 1) as u8,
                cdb.field(4, 1) as u8,
                cdb.field(5, 1) as u8,
            );
            let end = msf_to_lba(
                cdb.field(7, 1) as u8,
                cdb.field(8, 1) as u8,
                cdb.field(9, 1) as u8,
            );
            if start < 0 {
                return Err(illegal(asc::LBA_OUT_OF_RANGE));
            }
            if end < start {
                return Err(illegal(asc::INVALID_FIELD_IN_CDB));
            }
            (start as u64, (end - start) as u64)
        };
        self.readiness()?;
        if !self.medium().is_cue() {
            return Err(illegal_mode());
        }
        self.medium().check_read(lba, count, Request::Raw, 0)?;
        self.transfer(lba, count, Request::Raw, Sink::Send, data)
            .await
    }

    /// Sends `len` bytes of the buffer, truncated to `alloc`.
    async fn send<D: DataPhase>(
        &mut self,
        len: usize,
        alloc: usize,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let n = len.min(alloc);
        if n > 0 {
            data.data_in(&self.buf.bytes()[..n]).await?;
        }
        Ok(())
    }

    /// READ TOC (CDR-22 to CDR-29).
    async fn read_toc<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        let msf_form = cdb.field(1, 1) & 0x02 != 0;
        let mut format = cdb.field(2, 1) as u8 & 0x0F;
        let track = cdb.field(6, 1) as u8;
        let alloc = cdb.field(7, 2) as usize;
        let mut bcd = false;
        if self.apple() && format == 0 {
            match cdb.control() & 0xC0 {
                0x80 => {
                    format = 2;
                    bcd = true;
                }
                0x40 => format = 1,
                _ => {}
            }
        }
        let medium = self.medium.as_ref().expect("readiness checked");
        let out = self.buf.bytes();
        let tracks = medium.tracks();
        let lead_out = medium.lead_out();
        let first = tracks[0];
        let last = tracks[tracks.len() - 1];
        let len = match format {
            0 => {
                let mut n = 4;
                let mut put = |out: &mut [u8], control: u8, number: u8, lba: u32| {
                    out[n..n + 4].copy_from_slice(&[0, control, number, 0]);
                    out[n + 4..n + 8].copy_from_slice(&address(lba, msf_form));
                    n += 8;
                };
                if track != 0xAA {
                    let mut any = false;
                    for t in tracks.iter().filter(|t| t.number >= track) {
                        put(out, t.mode.control(), t.number, t.data);
                        any = true;
                    }
                    if !any {
                        return Err(illegal(asc::INVALID_FIELD_IN_CDB));
                    }
                }
                put(out, last.mode.control(), 0xAA, lead_out);
                out[..2].copy_from_slice(&((n - 2) as u16).to_be_bytes());
                out[2] = first.number;
                out[3] = last.number;
                n
            }
            1 => {
                out[..4].copy_from_slice(&[0x00, 0x0A, 0x01, 0x01]);
                out[4..8].copy_from_slice(&[0, first.mode.control(), first.number, 0]);
                out[8..12].copy_from_slice(&address(first.data, msf_form));
                12
            }
            2 => {
                if track > 1 {
                    return Err(illegal(asc::INVALID_FIELD_IN_CDB));
                }
                let number = |v: u8| if bcd { crate::msf::bcd(v) } else { v };
                let time = |lba: u32| {
                    let m = lba_to_msf(lba);
                    if bcd { to_bcd(m) } else { m }
                };
                let mut n = 4;
                let mut put = |out: &mut [u8], control: u8, point: u8, p: [u8; 3]| {
                    out[n..n + 8].copy_from_slice(&[0x01, control, 0x00, point, 0, 0, 0, 0]);
                    out[n + 8..n + 11].copy_from_slice(&p);
                    n += 11;
                };
                put(
                    out,
                    first.mode.control(),
                    0xA0,
                    [number(first.number), 0, 0],
                );
                put(out, last.mode.control(), 0xA1, [number(last.number), 0, 0]);
                put(out, last.mode.control(), 0xA2, time(lead_out));
                for t in tracks {
                    put(out, t.mode.control(), number(t.number), time(t.data));
                }
                out[..2].copy_from_slice(&((n - 2) as u16).to_be_bytes());
                out[2] = 0x01;
                out[3] = 0x01;
                n
            }
            _ => return Err(illegal(asc::INVALID_FIELD_IN_CDB)),
        };
        self.send(len, alloc, data).await
    }

    /// READ HEADER (CDR-30).
    async fn read_header<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        use TrackMode::*;
        self.readiness()?;
        self.audio.stop();
        let lba = cdb.field(2, 4);
        let lead_out = u64::from(self.medium().lead_out());
        let t = u32::try_from(lba)
            .ok()
            .and_then(|lba| self.medium().track_at(lba))
            .ok_or_else(|| out_of_range(lba, lead_out))?;
        let mut out = [0u8; 8];
        out[0] = match t.mode {
            Audio | Cdg => return Err(wrong_track_type()),
            Mode2_2048 | Mode2_2324 | Mode2_2336 | Mode2_2352 | Cdi2336 | Cdi2352 => 0x02,
            Mode1_2048 | Mode1_2352 => 0x01,
        };
        out[4..8].copy_from_slice(&address(lba as u32, cdb.field(1, 1) & 0x02 != 0));
        self.buf.bytes()[..8].copy_from_slice(&out);
        self.send(8, cdb.field(7, 2) as usize, data).await
    }

    /// READ SUB-CHANNEL (CDR-51 to CDR-53): formats 00h (sub-Q channel
    /// data), 01h (current position), 02h (media catalogue number) and 03h
    /// (track ISRC). The images carry no catalogue number and no ISRC, so
    /// MCVal and TCVal are clear.
    async fn read_sub_channel<D: DataPhase>(
        &mut self,
        slot: u8,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        let msf_form = cdb.field(1, 1) & 0x02 != 0;
        let sub_q = cdb.field(2, 1) & 0x40 != 0;
        let format = cdb.field(3, 1) as u8;
        if format > 3 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let isrc_track = if sub_q && format == 3 {
            let number = cdb.field(6, 1) as u8;
            let t = self
                .medium()
                .tracks()
                .iter()
                .find(|t| t.number == number)
                .copied()
                .ok_or_else(|| illegal(asc::INVALID_FIELD_IN_CDB))?;
            Some(t)
        } else {
            None
        };
        let mut out = [0u8; 48];
        out[1] = if !self.config.audio {
            0x00
        } else if slot == self.audio_owner {
            status_code(true, &mut self.audio)
        } else {
            AudioStatus::None.code()
        };
        let len = match (sub_q, format) {
            (false, _) => 4,
            (true, 0 | 1) => {
                let pos = self.audio.position;
                let m = self.medium();
                let tracks = m.tracks();
                let t = m.track_at(pos).unwrap_or(&tracks[tracks.len() - 1]);
                out[4] = format;
                out[5] = t.mode.control();
                out[6] = t.number;
                out[7] = u8::from(pos >= t.data);
                out[8..12].copy_from_slice(&address(pos, msf_form));
                let relative = if msf_form {
                    let [mm, ss, ff] = msf(pos.abs_diff(t.data));
                    [0, mm, ss, ff]
                } else {
                    let diff = i64::from(pos) - i64::from(t.data);
                    (diff.clamp(i32::MIN.into(), i32::MAX.into()) as i32).to_be_bytes()
                };
                out[12..16].copy_from_slice(&relative);
                // Format 00h adds the catalogue number and ISRC fields,
                // MCVal and TCVal clear.
                if format == 0 { 48 } else { 16 }
            }
            (true, _) => {
                out[4] = format;
                if let Some(t) = isrc_track {
                    out[5] = t.mode.control();
                    out[6] = t.number;
                }
                24
            }
        };
        out[2..4].copy_from_slice(&((len - 4) as u16).to_be_bytes());
        self.buf.bytes()[..len].copy_from_slice(&out[..len]);
        self.send(len, cdb.field(7, 2) as usize, data).await
    }

    /// READ DISC INFORMATION (CDR-31).
    async fn read_disc_information<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        let tracks = self.medium().tracks();
        let (first, last) = (tracks[0].number, tracks[tracks.len() - 1].number);
        let out = &mut self.buf.bytes()[..34];
        out.fill(0);
        out[1] = 0x20;
        out[2] = 0x0E;
        out[3] = first;
        out[4] = 0x01;
        out[5] = first;
        out[6] = last;
        self.send(34, cdb.field(7, 2) as usize, data).await
    }

    /// READ TRACK INFORMATION (CDR-32).
    async fn read_track_information<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        self.readiness()?;
        let value = cdb.field(2, 4);
        let m = self.medium();
        let tracks = m.tracks();
        let index = match cdb.field(1, 1) & 0x03 {
            0b00 => u32::try_from(value)
                .ok()
                .and_then(|lba| track_index(tracks, m.lead_out(), lba)),
            0b01 => tracks.iter().position(|t| u64::from(t.number) == value),
            0b10 => (value == 1).then_some(0),
            _ => None,
        }
        .ok_or_else(|| illegal(asc::INVALID_FIELD_IN_CDB))?;
        let t = tracks[index];
        let next = tracks.get(index + 1).map_or(m.lead_out(), |n| n.data);
        let out = &mut self.buf.bytes()[..28];
        out.fill(0);
        out[1] = 0x1A;
        out[2] = t.number;
        out[3] = 0x01;
        out[5] = if t.mode.is_audio() { 0x00 } else { 0x04 };
        out[6] = 0x8F;
        out[8..12].copy_from_slice(&t.data.to_be_bytes());
        out[12..16].fill(0xFF);
        out[24..28].copy_from_slice(&next.saturating_sub(t.data).to_be_bytes());
        self.send(28, cdb.field(7, 2) as usize, data).await
    }

    /// GET CONFIGURATION (CDR-33).
    async fn get_configuration<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let rt = cdb.field(1, 1) & 0x03;
        if rt > 2 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let start = cdb.field(2, 2) as u16;
        let loaded = self.medium.is_some() && !self.ejected;
        let cur = u8::from(loaded);
        let blocking: u8 = if loaded { 1 } else { 0 };
        // Code, flags, data; the additional length is the data length.
        let features: [(u16, u8, &[u8]); 8] = [
            (
                0x0000,
                0x03,
                &[0x00, 0x08, cur, 0x00, 0x00, 0x02, 0x00, 0x00],
            ),
            (
                0x0001,
                0x0B,
                &[0x00, 0x00, 0x00, 0x01, 0x03, 0x00, 0x00, 0x00],
            ),
            (0x0002, 0x07, &[0x02, 0x00, 0x00, 0x00]),
            (0x0003, 0x03, &[0x29, 0x00, 0x00, 0x00]),
            (
                0x0010,
                cur,
                &[0x00, 0x00, 0x08, 0x00, 0x00, blocking, 0x00, 0x00],
            ),
            (0x001D, cur, &[]),
            (0x001E, 0x08 | cur, &[0x00, 0x00, 0x00, 0x00]),
            (0x0103, 0x04 | cur, &[0x03, 0x00, 0x01, 0x00]),
        ];
        let out = &mut self.buf.bytes()[..128];
        out.fill(0);
        out[6..8].copy_from_slice(&[0x00, if loaded { 0x08 } else { 0x00 }]);
        let mut n = 8;
        for (code, flags, body) in features {
            let wanted = match rt {
                2 => code == start,
                _ => code >= start,
            };
            let media = matches!(code, 0x0010 | 0x001D | 0x001E | 0x0103);
            if !wanted || code == 0x0103 && !self.config.audio || rt == 1 && media && !loaded {
                continue;
            }
            out[n..n + 2].copy_from_slice(&code.to_be_bytes());
            out[n + 2] = flags;
            out[n + 3] = body.len() as u8;
            out[n + 4..n + 4 + body.len()].copy_from_slice(body);
            n += 4 + body.len();
        }
        out[..4].copy_from_slice(&((n - 4) as u32).to_be_bytes());
        self.send(n, cdb.field(7, 2) as usize, data).await
    }

    /// GET EVENT STATUS NOTIFICATION (CDR-34).
    async fn event_status<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        if cdb.field(1, 1) & 0x01 == 0 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let mut out = [0u8; 8];
        let len = if cdb.field(4, 1) & 0x10 == 0 {
            out[..4].copy_from_slice(&[0x00, 0x02, 0x80, 0x10]);
            4
        } else {
            let loaded = self.medium.is_some() && !self.ejected;
            out[..4].copy_from_slice(&[0x00, 0x06, 0x04, 0x10]);
            out[4] = self.media_event.take().unwrap_or(0);
            out[5] = u8::from(loaded) << 1 | u8::from(self.ejected);
            if self.ejected {
                self.reinsert();
            }
            8
        };
        self.buf.bytes()[..len].copy_from_slice(&out[..len]);
        self.send(len, cdb.field(7, 2) as usize, data).await
    }

    /// MECHANISM STATUS (CDR-35).
    async fn mechanism_status<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let mut out = [0u8; 8];
        if self.audio.status == AudioStatus::Playing {
            out[1] = 0x20;
        }
        out[2..5].copy_from_slice(&self.audio.position.to_be_bytes()[1..]);
        self.buf.bytes()[..8].copy_from_slice(&out);
        self.send(8, cdb.field(8, 2) as usize, data).await
    }

    /// READ CAPACITY(10) and (16) (CDR-37).
    async fn read_capacity<D: DataPhase>(
        &mut self,
        cdb: &Cdb<'_>,
        sixteen: bool,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let (lba, pmi, rel_adr, alloc) = if sixteen {
            (
                cdb.field(2, 8),
                cdb.field(14, 1) & 1 != 0,
                false,
                cdb.field(10, 4) as usize,
            )
        } else {
            (
                cdb.field(2, 4),
                cdb.field(8, 1) & 1 != 0,
                cdb.field(1, 1) & 1 != 0,
                8,
            )
        };
        if rel_adr || !pmi && lba != 0 {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        self.readiness()?;
        let capacity = self.capacity();
        if capacity == 0 {
            self.events.empty_capacity = true;
        }
        let last = capacity.saturating_sub(1);
        let mut out = [0u8; 32];
        let len = if sixteen {
            out[0..8].copy_from_slice(&u64::from(last).to_be_bytes());
            out[8..12].copy_from_slice(&self.block_size.to_be_bytes());
            32
        } else {
            out[0..4].copy_from_slice(&last.to_be_bytes());
            out[4..8].copy_from_slice(&self.block_size.to_be_bytes());
            8
        };
        self.buf.bytes()[..len].copy_from_slice(&out[..len]);
        self.send(len, alloc, data).await
    }

    /// SEEK(6) and SEEK(10) (CDR-38, DSK-72).
    async fn seek(&mut self, ctx: &Context, lba: u64) -> Result<(), CommandError> {
        self.audio.stop();
        self.readiness()?;
        let capacity = u64::from(self.capacity());
        if lba >= capacity {
            return Err(out_of_range(lba, capacity));
        }
        if self.config.audio && self.medium().is_cue() {
            self.audio.position = lba as u32;
            self.audio.next = lba as u32;
        }
        let slow = ctx.mode == HostMode::Scsi1;
        self.delay
            .delay_us(if slow { SLOW_DELAY_US } else { SEEK_DELAY_US })
            .await;
        Ok(())
    }

    /// START STOP UNIT (CDR-60, CDR-65, DSK-79).
    fn start_stop(&mut self, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        self.audio.stop();
        let b4 = cdb.field(4, 1);
        let start = b4 & 0x01 != 0;
        if b4 & 0x02 == 0 {
            if !self.config.stopped_unit_serves_media {
                self.started = start;
            }
            return Ok(());
        }
        self.held_open = false;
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
        let slot = ctx.initiator.map_or(16, |i| u32::from(i & 0x0F));
        if cdb.field(4, 1) & 0x01 != 0 {
            self.prevent |= 1 << slot;
        } else {
            self.prevent &= !(1 << slot);
        }
    }

    /// The audio commands fail on builds without audio (CDR-42).
    fn check_audio(&self) -> Result<(), CommandError> {
        if self.config.audio {
            Ok(())
        } else {
            Err(illegal(asc::NO_ADDITIONAL_SENSE))
        }
    }

    /// Starts playback of `length` sectors from `start` (`None`: the
    /// current position) (CDR-43, CDR-44, OQ-CDR-7).
    fn play(&mut self, slot: u8, start: Option<u64>, length: u64) -> Result<(), CommandError> {
        self.check_audio()?;
        self.readiness()?;
        self.audio.stop();
        let start = start.unwrap_or(u64::from(self.audio.position));
        let m = self.medium();
        let lead_out = m.lead_out();
        if length == 0 {
            let start = start.min(u64::from(u32::MAX)) as u32;
            self.audio.position = start;
            self.audio.next = start;
            return Ok(());
        }
        if start >= u64::from(lead_out) {
            return Err(out_of_range(start, u64::from(lead_out)));
        }
        let start = start as u32;
        if !m.is_cue() || !m.track_at(start).is_some_and(|t| t.mode.is_audio()) {
            return Err(wrong_track_type());
        }
        let end = (u64::from(start) + length).min(u64::from(lead_out)) as u32;
        self.start_playing(slot, start, end);
        Ok(())
    }

    /// Starts a play operation that `slot` requested; READ SUB-CHANNEL
    /// reports its status to that initiator only (CDR-52).
    fn start_playing(&mut self, slot: u8, start: u32, end: u32) {
        self.audio.play(start, end);
        self.audio_owner = slot;
        self.events.audio_started = true;
    }

    /// PLAY AUDIO MSF (CDR-43).
    fn play_msf(&mut self, slot: u8, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        let b = |i| cdb.field(i, 1) as u8;
        let current = b(3) == 0xFF && b(4) == 0xFF && b(5) == 0xFF;
        let start = if current {
            i64::from(self.audio.position)
        } else {
            msf_to_lba(b(3), b(4), b(5)).max(0)
        };
        let end = msf_to_lba(b(6), b(7), b(8));
        if end < start {
            self.check_audio()?;
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        self.play(
            slot,
            (!current).then_some(start as u64),
            (end - start) as u64,
        )
    }

    /// PLAY AUDIO TRACK/INDEX (CDR-46).
    fn play_track(&mut self, slot: u8, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        self.check_audio()?;
        self.readiness()?;
        self.audio.stop();
        let m = self.medium();
        let tracks = m.tracks();
        let b = |i| cdb.field(i, 1) as u8;
        let (from, to) = (b(4), b(7));
        let s = tracks
            .iter()
            .position(|t| t.number == from)
            .ok_or_else(|| illegal(asc::INVALID_FIELD_IN_CDB))?;
        // A start behind the end fails (SCSI-2 14.2.5).
        if to < from || to == from && b(5) > b(8) {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        let e = tracks.iter().rposition(|t| t.number <= to).unwrap_or(s);
        if !m.is_cue() || !tracks[s].mode.is_audio() {
            return Err(wrong_track_type());
        }
        let (start, end) = (tracks[s].data, m.track_end(e));
        self.start_playing(slot, start, end);
        Ok(())
    }

    /// PAUSE/RESUME (CDR-47).
    fn pause_resume(&mut self, cdb: &Cdb<'_>) -> Result<(), CommandError> {
        self.check_audio()?;
        if !self.audio.is_active() {
            return Err(illegal(COMMAND_SEQUENCE_ERROR));
        }
        self.audio.status = if cdb.field(8, 1) & 0x01 != 0 {
            AudioStatus::Playing
        } else {
            AudioStatus::Paused
        };
        Ok(())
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

    /// Medium type of SCSI-2 Table 264 for the mounted disc (CDR-68): 01h
    /// data only, 02h audio only, 03h data and audio, 00h without a disc.
    fn medium_type(&self) -> u8 {
        let Some(m) = self.medium.as_ref() else {
            return 0x00;
        };
        let audio = m.tracks().iter().any(|t| t.mode.is_audio());
        let data = m.tracks().iter().any(|t| !t.mode.is_audio());
        match (data, audio) {
            (true, true) => 0x03,
            (false, true) => 0x02,
            _ => 0x01,
        }
    }

    /// Mode page 0Eh (CDR-70) for page control `pc`.
    fn audio_control_page(&self, pc: u8, out: &mut [u8]) -> usize {
        let p = &mut out[..16];
        p.fill(0);
        p[0] = 0x0E;
        p[1] = 0x0E;
        match pc {
            1 => p[8..12].fill(0xFF),
            _ => {
                let ports = if pc == 0 {
                    self.audio.ports
                } else {
                    Ports::new(0x3F)
                };
                p[2] = 0x04;
                for (i, port) in ports.0.iter().enumerate() {
                    p[8 + 2 * i] = port.channel;
                    p[9 + 2 * i] = port.volume;
                }
            }
        }
        16
    }
}

/// Hands a piece of blocks to its sink; `host` is the room for the host's
/// data of VERIFY with BytChk.
async fn deliver<D: DataPhase>(
    sink: Sink,
    piece: &[u8],
    host: &mut [u8],
    data: &mut D,
    lba: u64,
) -> Result<(), CommandError> {
    match sink {
        Sink::Send => Ok(data.data_in(piece).await?),
        Sink::Discard => Ok(()),
        Sink::Compare => {
            let host = &mut host[..piece.len()];
            data.data_out(host)
                .await
                .map_err(|e| data_out_error(e, lba))?;
            match piece.iter().zip(host.iter()).position(|(a, b)| a != b) {
                None => Ok(()),
                Some(i) => Err(
                    Sense::new(SenseKey::Miscompare, asc::MISCOMPARE_DURING_VERIFY)
                        .with_information((lba + (i / USER_DATA) as u64) as u32)
                        .into(),
                ),
            }
        }
    }
}

impl<F: CdFiles, T: Delay, B: Buffer> LogicalUnit for CdRom<F, T, B> {
    fn inquiry(&self) -> StandardInquiry<'_> {
        self.inquiry_for(HostMode::Scsi2)
    }

    /// DSK-2, DSK-10, TGT-97.
    fn inquiry_for(&self, mode: HostMode) -> StandardInquiry<'_> {
        let id = &self.config.identity;
        StandardInquiry {
            device_type: device_type::CD_ROM,
            removable: true,
            device_type_modifier: self.config.type_modifier,
            version: if self.config.scsi2 { 2 } else { 1 },
            response_format: if mode == HostMode::Scsi2 { 2 } else { 1 },
            capabilities: Capabilities {
                synchronous: true,
                linked: true,
                ..Capabilities::default()
            },
            vendor: &id.vendor,
            product: &id.product,
            revision: &id.version,
            vendor_specific: &self.firmware_tail[..self.firmware_tail_len],
            additional_length: None,
        }
    }

    /// CDR-63, CDR-65.
    fn after_inquiry(&mut self) {
        if self.ejected && self.config.reinsert_on_inquiry && !self.held_open {
            self.load();
        }
    }

    fn take_unit_attention(&mut self) -> Option<Asc> {
        self.unit_attention.take()
    }

    fn ready(&mut self) -> Result<(), Sense> {
        self.readiness()
    }

    fn vendor_cdb_length(&self, op: u8) -> Option<usize> {
        match op {
            READ_CD_DA if self.plextor() || self.apple() => Some(12),
            READ_CD_DA_MSF if self.apple() => Some(12),
            APPLE_SCAN if self.apple() => Some(10),
            _ => None,
        }
    }

    async fn execute<D: DataPhase>(
        &mut self,
        ctx: &Context,
        cdb: &Cdb<'_>,
        data: &mut D,
    ) -> Result<(), CommandError> {
        let byte_check = cdb.field(1, 1) & 0x02 != 0;
        let slot = ctx.initiator.map_or(NO_ID, |i| i & 0x0F);
        if rel_adr(cdb) {
            return Err(illegal(asc::INVALID_FIELD_IN_CDB));
        }
        match cdb.opcode() {
            opcode::READ_6 => self.read(cdb.rw6(), data).await,
            opcode::READ_10 => self.read(cdb.rw10(), data).await,
            opcode::READ_12 => self.read(cdb.rw12(), data).await,
            opcode::READ_16 => self.read(cdb.rw16(), data).await,
            opcode::VERIFY_10 => self.verify(cdb.rw10(), byte_check, data).await,
            opcode::VERIFY_12 => self.verify(cdb.rw12(), byte_check, data).await,
            opcode::VERIFY_16 => self.verify(cdb.rw16(), byte_check, data).await,
            opcode::WRITE_6
            | opcode::WRITE_10
            | opcode::WRITE_12
            | opcode::WRITE_16
            | opcode::WRITE_AND_VERIFY_10
            | opcode::WRITE_AND_VERIFY_12
            | opcode::WRITE_AND_VERIFY_16
            | opcode::WRITE_SAME_10 => {
                self.readiness()?;
                Err(sense(SenseKey::DataProtect, asc::WRITE_PROTECTED))
            }
            opcode::READ_CAPACITY_10 => self.read_capacity(cdb, false, data).await,
            opcode::SERVICE_ACTION_IN_16 => {
                if cdb.field(1, 1) as u8 & 0x1F == opcode::SA_READ_CAPACITY_16 {
                    self.read_capacity(cdb, true, data).await
                } else {
                    Err(illegal(asc::INVALID_FIELD_IN_CDB))
                }
            }
            opcode::READ_CD | opcode::READ_CD_MSF => self.read_cd(cdb, data).await,
            opcode::READ_TOC => self.read_toc(cdb, data).await,
            opcode::READ_HEADER => self.read_header(cdb, data).await,
            opcode::READ_SUB_CHANNEL => self.read_sub_channel(slot, cdb, data).await,
            opcode::READ_DISC_INFORMATION => self.read_disc_information(cdb, data).await,
            opcode::READ_TRACK_INFORMATION => self.read_track_information(cdb, data).await,
            opcode::GET_CONFIGURATION => self.get_configuration(cdb, data).await,
            opcode::GET_EVENT_STATUS_NOTIFICATION => self.event_status(cdb, data).await,
            opcode::MECHANISM_STATUS => self.mechanism_status(cdb, data).await,
            opcode::SET_CD_SPEED => Ok(()),
            opcode::PLAY_AUDIO_10 => {
                let lba = cdb.field(2, 4);
                let start = (lba != 0xFFFF_FFFF).then_some(lba);
                self.play(slot, start, cdb.field(7, 2))
            }
            opcode::PLAY_AUDIO_12 => {
                let lba = cdb.field(2, 4);
                let start = (lba != 0xFFFF_FFFF).then_some(lba);
                self.play(slot, start, cdb.field(6, 4))
            }
            opcode::PLAY_AUDIO_MSF => self.play_msf(slot, cdb),
            PLAY_AUDIO_TRACK_INDEX => self.play_track(slot, cdb),
            opcode::PAUSE_RESUME => self.pause_resume(cdb),
            opcode::STOP_PLAY_SCAN => {
                self.audio.stop();
                Ok(())
            }
            // FORMAT UNIT is not a CD-ROM command (CDR-40, SCSI-2 Table
            // 238).
            opcode::FORMAT_UNIT => Err(illegal(asc::INVALID_COMMAND_OPERATION_CODE)),
            opcode::SEEK_6 => self.seek(ctx, cdb.field(1, 3) & 0x1F_FFFF).await,
            opcode::SEEK_10 => self.seek(ctx, cdb.field(2, 4)).await,
            opcode::REZERO_UNIT => {
                self.audio.stop();
                Ok(())
            }
            opcode::LOCK_UNLOCK_CACHE => Ok(()),
            opcode::PRE_FETCH | opcode::SYNCHRONIZE_CACHE_10 => Ok(self.readiness()?),
            opcode::PREVENT_ALLOW_MEDIUM_REMOVAL => {
                self.prevent_allow(ctx, cdb);
                Ok(())
            }
            opcode::READ_DEFECT_DATA_10 => self.read_defect_data(cdb, data).await,
            opcode::START_STOP_UNIT => self.start_stop(cdb),
            READ_CD_DA if self.plextor() || self.apple() => self.read_cd_da(cdb, data).await,
            READ_CD_DA_MSF if self.apple() => self.read_cd_da(cdb, data).await,
            APPLE_SCAN if self.apple() => Err(illegal(asc::INVALID_COMMAND_OPERATION_CODE)),
            _ => Err(CommandError::Unsupported),
        }
    }

    /// Bus reset and BUS DEVICE RESET stop playback, close an ejected tray
    /// unless `StartEjected` holds it open (CDR-66) and release all removal
    /// locks (DSK-73a). An ABORT message leaves them as they are.
    fn device_reset(&mut self) {
        self.audio.stop();
        if !self.held_open {
            self.close_tray(false);
            self.events.reset = true;
        }
        self.prevent = 0;
    }

    /// The transfer buffer (TGT-107).
    fn data_buffer(&mut self) -> Option<&mut [u8]> {
        Some(self.buf.bytes())
    }

    /// CDR-68, TGT-133.
    fn mode_parameters(&self) -> Option<ModeParameters> {
        let apple = self.apple();
        Some(ModeParameters {
            peripheral_type: device_type::CD_ROM,
            medium_type: if apple { 0x00 } else { self.medium_type() },
            device_specific: 0x00,
            density: if apple { 0x00 } else { 0x01 },
            block_size: self.block_size,
            blocks: u64::from(self.capacity()),
            geometry: None,
            notch_page: false,
            variable_blocks: false,
            options: ModeOptions {
                apple,
                pc98: self.config.quirks == Quirks::Pc9801,
                removable: true,
                cd: true,
                original_pages: self.config.original_mode_pages,
            },
        })
    }

    /// Pages 0Dh (CDR-69), 0Eh (CDR-70) and 2Ah (CDR-72), current values.
    fn mode_page(&self, _ctx: &Context, code: u8, out: &mut [u8]) -> usize {
        let audio = self.config.audio;
        match code {
            0x0D => {
                out[..8].copy_from_slice(&[0x0D, 0x06, 0x00, 0x0D, 0x00, 0x3C, 0x00, 0x4B]);
                8
            }
            0x0E if audio => self.audio_control_page(0, out),
            0x2A => {
                let lock = 0x28 | 0x01 | if self.is_locked() { 0x02 } else { 0x00 };
                let volume_levels: u16 = if audio { 0x0100 } else { 0 };
                let p = &mut out[..16];
                p.fill(0);
                p[0] = 0x2A;
                p[1] = 0x0E;
                p[4] = u8::from(audio);
                p[5] = 0x03;
                p[6] = lock;
                p[7] = if audio { 0x03 } else { 0x00 };
                p[8..10].copy_from_slice(&0x0562u16.to_be_bytes());
                p[10..12].copy_from_slice(&volume_levels.to_be_bytes());
                p[12..14].copy_from_slice(&0x0040u16.to_be_bytes());
                p[14..16].copy_from_slice(&0x0562u16.to_be_bytes());
                16
            }
            _ => 0,
        }
    }

    /// Page 0Eh reports its changeable ports and default volumes (CDR-70).
    fn mode_page_for(&self, ctx: &Context, code: u8, pc: u8, out: &mut [u8]) -> usize {
        if code == 0x0E && self.config.audio {
            return self.audio_control_page(pc, out);
        }
        let len = self.mode_page(ctx, code, out);
        if pc == 1 && len > 2 {
            out[2..len].fill(0);
        }
        len
    }

    /// Page 0Eh needs an audio build and page length 0Eh (CDR-71).
    fn check_mode_page(&self, page: &[u8]) -> Result<(), Sense> {
        if page[0] & 0x3F == 0x0E && (!self.config.audio || page[1] != 0x0E) {
            return Err(Sense::new(
                SenseKey::IllegalRequest,
                asc::INVALID_FIELD_IN_PARAMETER_LIST,
            ));
        }
        Ok(())
    }

    /// MODE SELECT sets the block size (DSK-94) and the audio ports
    /// (CDR-71).
    fn apply_mode_select(&mut self, select: &ModeSelect<'_>) {
        if let Some(size) = select.block_size.filter(|&s| s != 0) {
            self.block_size = size;
            if let Some(m) = self.medium.as_mut() {
                m.set_block_size(size);
            }
        }
        for page in select.pages() {
            if page[0] & 0x3F == 0x0E && page.len() >= 12 {
                for (i, port) in self.audio.ports.0.iter_mut().enumerate() {
                    port.channel = page[8 + 2 * i];
                    port.volume = page[9 + 2 * i];
                }
            }
        }
    }
}
