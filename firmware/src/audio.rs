//! CD audio output over I2S (CDR-41 to CDR-55, PLT-140 to PLT-143): the
//! drive plays the audio tracks of the mounted disc to a DAC that makes
//! its clock from BCLK, as a CD-ROM drive plays to the CD input of a
//! sound card. The scsi-spork board has the DAC on GPIO 34 to 36 (HW-42);
//! on the Pico 2 the loopback build (`SPORK_AUDIO_LOOPBACK`) plays on
//! GPIO 16 and 17 (data and BCLK, WS goes to GPIO 18 inside PIO 2 only)
//! and reads its own output back with a second state machine, which
//! checks the frames the bus played against the image (TST-).
//!
//! PIO 2 state machine 0 runs [`spork_pio::i2s::tx`]. DMA channel 6
//! feeds it from a ring of [`RING`] frames and chains to channel 7, which
//! starts channel 6 at the ring's start again, so the output plays the
//! ring over and over without the CPU. Between SCSI commands [`step`]
//! reads the next sector of the playing drive from the card, routes it
//! through the drive's volume and channel selection and `MaxVolume`
//! (CDR-55, PLT-142), and writes it ahead of channel 6's read position
//! ([`Feed`]). With nothing to play the ring holds silence.
//!
//! The module runs from the flash (`memory/rp2350.x`).

use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use embassy_rp::Peri;
use embassy_rp::pac;
use embassy_rp::pac::dma::vals::{DataSize, TreqSel};
use embassy_rp::peripherals::{DMA_CH6, DMA_CH7, DMA_CH8, DMA_CH9, PIN_16, PIN_17, PIO2};
use embassy_rp::pio::{Common, Config, Direction, FifoJoin, ShiftConfig, ShiftDirection};
use embassy_time::{Duration, Instant};
use scsi_target::Target;
use spork_cdrom::audio::Feed;
use spork_cdrom::{AudioFrame, AudioStatus, RAW_SECTOR};
use spork_pio::i2s;

use crate::textlog::{log_info, log_warn};
use crate::unit::Unit;

/// The Pico 2's loopback build: the output on GPIO 16 and 17 with its
/// check.
pub const LOOPBACK: bool = option_env!("SPORK_AUDIO_LOOPBACK").is_some();

/// The build has an audio output.
pub const BUILT: bool = LOOPBACK;

/// The data pin; BCLK and WS follow it.
const DATA_PIN: u8 = 16;

/// Frames in the ring: 46 ms of audio.
pub const RING: usize = 2048;
/// Frames of silence written ahead of the read position when playback
/// starts: the first sector's read from the card fits into it.
const LEAD: usize = 256;
/// Longer away than this, the output may have gone round the ring.
const STALE: Duration = Duration::from_millis(40);
/// Frames a pause leaves playing after the read position: the step
/// writes silence behind them before the output gets there (0.7 ms).
const PAUSE_MARGIN: usize = 32;

/// The ring channel and the channel that restarts it.
const TX_CH: usize = 6;
const TX_RELOAD_CH: usize = 7;
/// The loopback check's capture channel and its restart channel.
const CAP_CH: usize = 8;
const CAP_RELOAD_CH: usize = 9;
/// Frames in the capture ring: 23 ms.
const CAPTURE: usize = 1024;

/// DREQ of PIO 2's state machine 0 TX FIFO and state machine 1 RX FIFO.
const DREQ_TX0: u8 = 2 * 8;
const DREQ_RX1: u8 = 2 * 8 + 4 + 1;
/// TREQ "permanent": unpaced.
const TREQ_PERMANENT: u8 = 0x3F;

/// RAM the output's buffers take, which the RAM region of BCF-48 gives
/// up in a build with the output.
pub const BYTES: usize = 16 * 1024;
const _: () = assert!(
    (RING + if LOOPBACK { CAPTURE } else { 0 }) * 4 + RAW_SECTOR <= BYTES,
    "the audio buffers outgrow BYTES"
);

static mut RING_BUF: [u32; RING] = [0; RING];
static mut CAPTURE_BUF: [u32; CAPTURE] = [0; CAPTURE];
/// The start addresses the restart channels write.
static mut RING_START: u32 = 0;
static mut CAPTURE_START: u32 = 0;
static mut SECTOR: [u8; RAW_SECTOR] = [0; RAW_SECTOR];

/// Core 0's state of the output; [`step`] alone uses it.
struct State {
    feed: Feed<RING>,
    last: Instant,
    /// A drive played in the last step.
    playing: bool,
    /// The drive's pause has been seen: the ring was cut there.
    paused: bool,
    /// Frames of the next sector that played before a pause.
    skip: usize,
    underruns: u32,
    check: Check,
}

static mut STATE: State = State {
    feed: Feed::new(),
    last: Instant::from_ticks(0),
    playing: false,
    paused: false,
    skip: 0,
    underruns: 0,
    check: Check::new(),
};

/// The core-0 state of the output.
fn state() -> &'static mut State {
    let p = &raw mut STATE;
    // SAFETY: core 0's main task alone calls `start` and `step`, one at a
    // time, and holds the reference only within the call.
    unsafe { &mut *p }
}

/// The ring, for the writer.
fn ring() -> &'static mut [u32; RING] {
    let p = &raw mut RING_BUF;
    // SAFETY: core 0 writes only the frames ahead of the ring channel's
    // read position (`Feed::room`); the channel reads the others.
    unsafe { &mut *p }
}

/// The output runs.
static ON: AtomicBool = AtomicBool::new(false);
/// `MaxVolume` of the card's configuration (CDR-54, PLT-142).
static MAX_VOLUME: AtomicU8 = AtomicU8::new(100);

/// The output runs; the CD-ROM drives report audio status (CDR-52).
pub fn present() -> bool {
    BUILT && ON.load(Ordering::Relaxed)
}

/// Takes `MaxVolume` of the card's configuration.
pub fn set_max_volume(v: u8) {
    MAX_VOLUME.store(v.min(100), Ordering::Relaxed);
}

/// The peripherals of the output.
pub struct Parts {
    pub pio: Peri<'static, PIO2>,
    pub data: Peri<'static, PIN_16>,
    pub bclk: Peri<'static, PIN_17>,
    pub dma: (
        Peri<'static, DMA_CH6>,
        Peri<'static, DMA_CH7>,
        Peri<'static, DMA_CH8>,
        Peri<'static, DMA_CH9>,
    ),
}

fn shift(s: spork_pio::Shift) -> ShiftConfig {
    ShiftConfig {
        threshold: s.threshold,
        direction: if s.right {
            ShiftDirection::Right
        } else {
            ShiftDirection::Left
        },
        auto_fill: s.auto,
    }
}

/// The configuration of `p` with its pin settings written directly: WS,
/// the second side-set pin, need not be a pin of PIO 2.
fn config<'d>(common: &mut Common<'d, PIO2>, p: &spork_pio::SmProgram) -> (Config<'d, PIO2>, u8) {
    let loaded = common.load_program(&p.program);
    let mut cfg = Config::default();
    let mut exec = cfg.get_exec();
    exec.side_en = loaded.side_set.optional();
    exec.side_pindir = loaded.side_set.pindirs();
    exec.wrap_bottom = loaded.wrap.target;
    exec.wrap_top = loaded.wrap.source;
    let mut pins = cfg.get_pins();
    pins.sideset_count = loaded.side_set.bits();
    pins.sideset_base = p.side_set_base.unwrap_or(0);
    if let Some((base, count)) = p.out_pins {
        pins.out_base = base;
        pins.out_count = count;
    }
    pins.in_base = p.in_base;
    // SAFETY: wrap and side-set settings are those of the loaded program,
    // the pins those the program names.
    unsafe {
        cfg.set_exec(exec);
        cfg.set_pins(pins);
    }
    cfg.shift_in = shift(p.shift_in);
    cfg.shift_out = shift(p.shift_out);
    if p.join_tx {
        cfg.fifo_join = FifoJoin::TxOnly;
    }
    (cfg, loaded.origin)
}

/// Programs DMA channel `ch`: `count` words from `from` to `to`, paced by
/// `treq`, chaining to `chain`, started at once with `start`.
#[allow(clippy::too_many_arguments)]
fn dma(
    ch: usize,
    from: u32,
    to: u32,
    count: u32,
    incr_read: bool,
    incr_write: bool,
    treq: u8,
    chain: usize,
    start: bool,
) {
    let p = pac::DMA.ch(ch);
    p.read_addr().write_value(from);
    p.write_addr().write_value(to);
    p.trans_count().write(|w| {
        w.set_mode(0.into());
        w.set_count(count);
    });
    let mut c = pac::dma::regs::CtrlTrig(0);
    c.set_treq_sel(TreqSel::from(treq));
    c.set_data_size(DataSize::SIZE_WORD);
    c.set_incr_read(incr_read);
    c.set_incr_write(incr_write);
    c.set_chain_to(chain as u8);
    c.set_en(true);
    if start {
        p.ctrl_trig().write_value(c);
    } else {
        p.al1_ctrl().write_value(c.0);
    }
}

/// Starts the output: PIO 2 and DMA channels 6 to 9, the ring silent.
/// The log names the output (PLT-141).
#[inline(never)]
pub fn start(parts: Parts) {
    if !BUILT {
        return;
    }
    let Parts {
        pio,
        data,
        bclk,
        dma: _dma,
    } = parts;
    let embassy_rp::pio::Pio {
        mut common,
        mut sm0,
        mut sm1,
        ..
    } = embassy_rp::pio::Pio::new(pio, crate::Irqs);
    let data = common.make_pio_pin(data);
    let bclk = common.make_pio_pin(bclk);
    let sys = embassy_rp::clocks::clk_sys_freq();

    // Both pins low before either machine starts: the capture waits for
    // BCLK low, and the I2C pull-ups hold the pins high until then.
    sm0.set_pins(embassy_rp::gpio::Level::Low, &[&data, &bclk]);
    sm0.set_pin_dirs(Direction::Out, &[&data, &bclk]);

    let (mut tx, tx_origin) = config(&mut common, &i2s::tx(DATA_PIN));
    let (int, frac) = i2s::divider(sys);
    tx.clock_divider = fixed::FixedU32::from_bits(u32::from(int) << 8 | u32::from(frac));
    sm0.set_config(&tx);

    // SAFETY: the statics belong to the output alone; the DMA channels
    // read and write them from here on, core 0 writes the ring ahead of
    // the read position only.
    unsafe {
        let ring = (&raw const RING_BUF) as u32;
        RING_START = ring;
        let txf = pac::PIO2.txf(0).as_ptr() as u32;
        dma(
            TX_CH,
            ring,
            txf,
            RING as u32,
            true,
            false,
            DREQ_TX0,
            TX_RELOAD_CH,
            false,
        );
        let reload_to = pac::DMA.ch(TX_CH).al3_read_addr_trig().as_ptr() as u32;
        dma(
            TX_RELOAD_CH,
            (&raw const RING_START) as u32,
            reload_to,
            1,
            false,
            false,
            TREQ_PERMANENT,
            TX_RELOAD_CH,
            false,
        );
    }

    if LOOPBACK {
        let (mut cap, cap_origin) = config(&mut common, &i2s::capture(DATA_PIN));
        cap.clock_divider = fixed::FixedU32::from_num(1);
        sm1.set_config(&cap);
        // SAFETY: as above, for the capture ring, which only `step` reads.
        unsafe {
            let buf = (&raw const CAPTURE_BUF) as u32;
            CAPTURE_START = buf;
            let rxf = pac::PIO2.rxf(1).as_ptr() as u32;
            dma(
                CAP_CH,
                rxf,
                buf,
                CAPTURE as u32,
                false,
                true,
                DREQ_RX1,
                CAP_RELOAD_CH,
                true,
            );
            let reload_to = pac::DMA.ch(CAP_CH).al2_write_addr_trig().as_ptr() as u32;
            dma(
                CAP_RELOAD_CH,
                (&raw const CAPTURE_START) as u32,
                reload_to,
                1,
                false,
                false,
                TREQ_PERMANENT,
                CAP_RELOAD_CH,
                false,
            );
            sm1.exec_jmp(cap_origin);
        }
        sm1.set_enable(true);
    }
    // SAFETY: the ring channel is set up; its trigger starts it.
    unsafe {
        sm0.exec_jmp(tx_origin + i2s::TX_ENTRY);
        let p = pac::DMA.ch(TX_CH);
        p.al3_read_addr_trig().write_value(RING_START);
    }
    sm0.set_enable(true);
    // The state machines and the pins stay with the output.
    core::mem::forget((common, sm0, sm1, data, bclk));
    state().last = Instant::now();
    ON.store(true, Ordering::Relaxed);
    let hz = sys as u64 * 256 / (u64::from(int) * 256 + u64::from(frac)) / 64;
    log_info!(
        "CD audio: I2S on GPIO {} to {}, {} Hz{}",
        DATA_PIN,
        DATA_PIN + 2,
        hz,
        if LOOPBACK {
            " (loopback check, WS inside PIO 2)"
        } else {
            ""
        }
    );
}

/// The ring channel's read position, in frames.
fn read_index() -> usize {
    let addr = pac::DMA.ch(TX_CH).read_addr().read();
    // SAFETY: a plain read of the start address.
    let start = unsafe { RING_START };
    (addr.wrapping_sub(start) / 4) as usize % RING
}

/// Writes `frames` frames from `f` into the ring from the feed's write
/// position on.
fn write_ring(feed: &Feed<RING>, frames: usize, mut f: impl FnMut(usize) -> u32) {
    let at = feed.write_index();
    let ring = ring();
    for k in 0..frames {
        ring[(at + k) % RING] = f(k);
    }
}

/// How often the main loop comes back to [`step`] while audio plays, the
/// ring is not silent yet, or (loopback build) the capture runs: well
/// inside the rings.
const POLL: Duration = Duration::from_millis(10);

/// When the main loop next has to run [`step`].
pub fn deadline() -> Instant {
    if !present() {
        return Instant::MAX;
    }
    let st = state();
    if LOOPBACK || st.playing || !st.feed.silent() {
        st.last + POLL
    } else {
        Instant::MAX
    }
}

/// One step of the output between commands: true when it read a sector
/// from the card, which takes the step.
#[inline(never)]
pub fn step(targets: &mut [Target<Unit>]) -> bool {
    if !present() {
        return false;
    }
    let st = state();
    let now = Instant::now();
    let stale = now - st.last > STALE;
    st.last = now;
    if LOOPBACK {
        st.check.drain();
    }
    if st.feed.read_at(read_index(), stale) && st.playing {
        st.underruns += 1;
    }
    let cd = targets.iter_mut().find_map(|t| match t.unit_mut() {
        Unit::Cd(cd) if cd.is_playing() || st.playing => Some(cd),
        _ => None,
    });
    let Some(cd) = cd else {
        return silence(st);
    };
    if let Some(lba) = st.feed.playing() {
        cd.audio_played(lba);
    }
    // A pause holds at once (CDR-47): the ring's queued audio is dropped
    // and the drive goes back to the first frame not played, which
    // follows the resume.
    let paused = cd.audio_status() == AudioStatus::Paused;
    if paused && !st.paused {
        if let Some((lba, played)) = st.feed.cut_at(PAUSE_MARGIN) {
            cd.audio_seek(lba);
            st.skip = played;
        }
    }
    st.paused = paused;
    if !cd.is_playing() {
        // Stopped, or the data ran out: a completed play operation plays
        // out what the ring holds, a stopped one ends now (CDR-48).
        st.playing = false;
        if cd.audio_status() != AudioStatus::Completed {
            st.feed.cut();
        }
        if st.underruns > 0 {
            log_warn!(
                "CD audio: {} underruns: the card did not keep up",
                st.underruns
            );
            st.underruns = 0;
        }
        return silence(st);
    }
    if !st.playing {
        // Playback starts behind a short stretch of silence.
        st.playing = true;
        st.skip = 0;
        st.feed.cut();
        write_ring(&st.feed, LEAD, |_| 0);
        st.feed.wrote(LEAD, None);
    }
    if st.feed.room() < RAW_SECTOR / 4 {
        return false;
    }
    let sector = &raw mut SECTOR;
    // SAFETY: the sector buffer belongs to `step`.
    let sector = unsafe { &mut *sector };
    let frame = embassy_futures::block_on(cd.next_audio_sector(sector));
    let lba = match frame {
        AudioFrame::Idle => return false,
        AudioFrame::Silence => None,
        AudioFrame::Sector(lba) => Some(lba),
    };
    let ports = cd.audio_ports();
    let max = MAX_VOLUME.load(Ordering::Relaxed);
    let at = st.feed.write_index();
    let ring = ring();
    let skip = if lba.is_some() {
        core::mem::take(&mut st.skip)
    } else {
        0
    };
    let (mut n, mut k) = (0, 0);
    ports.render(max, &sector[..], |[l, r]| {
        if n >= skip {
            ring[(at + k) % RING] = i2s::frame(l, r);
            k += 1;
        }
        n += 1;
    });
    st.feed.wrote(k, lba);
    true
}

/// Without a drive playing: silence until the whole ring is silent.
fn silence(st: &mut State) -> bool {
    if st.feed.silent() {
        return false;
    }
    let n = st.feed.room().min(RAW_SECTOR / 4);
    if n == 0 {
        return false;
    }
    write_ring(&st.feed, n, |_| 0);
    st.feed.wrote(n, None);
    false
}

/// The loopback check: a CRC-32 over the frames the capture read back,
/// silence left out, logged when the output has been silent for a
/// second after audio.
struct Check {
    at: usize,
    crc: u32,
    frames: u32,
    quiet: u32,
}

/// Frames of silence after which the check reports: one second.
const CHECK_QUIET: u32 = i2s::FRAME_HZ;

impl Check {
    const fn new() -> Self {
        Check {
            at: 0,
            crc: !0,
            frames: 0,
            quiet: 0,
        }
    }

    fn drain(&mut self) {
        let addr = pac::DMA.ch(CAP_CH).write_addr().read();
        // SAFETY: a plain read of the start address.
        let start = unsafe { CAPTURE_START };
        let end = (addr.wrapping_sub(start) / 4) as usize % CAPTURE;
        // SAFETY: the capture channel writes ahead of `end`; the frames
        // up to it are complete.
        let buf = &raw const CAPTURE_BUF;
        // SAFETY: as above.
        let buf = unsafe { &*buf };
        while self.at != end {
            let w = buf[self.at];
            self.at = (self.at + 1) % CAPTURE;
            if w == 0 {
                self.quiet = self.quiet.saturating_add(1);
                if self.quiet == CHECK_QUIET && self.frames > 0 {
                    log_info!(
                        "CD audio loopback: {} frames, CRC-32 {:08x}",
                        self.frames,
                        !self.crc
                    );
                    self.crc = !0;
                    self.frames = 0;
                }
                continue;
            }
            self.quiet = 0;
            self.frames += 1;
            for b in w.to_le_bytes() {
                self.crc = crc32_byte(self.crc, b);
            }
        }
    }
}

/// CRC-32 (IEEE 802.3, reflected), a nibble at a time.
fn crc32_byte(mut crc: u32, b: u8) -> u32 {
    const T: [u32; 16] = [
        0x0000_0000,
        0x1DB7_1064,
        0x3B6E_20C8,
        0x26D9_30AC,
        0x76DC_4190,
        0x6B6B_51F4,
        0x4DB2_6158,
        0x5005_713C,
        0xEDB8_8320,
        0xF00F_9344,
        0xD6D6_A3E8,
        0xCB61_B38C,
        0x9B64_C2B0,
        0x86D3_D2D4,
        0xA00A_E278,
        0xBDBD_F21C,
    ];
    crc ^= u32::from(b);
    crc = (crc >> 4) ^ T[(crc & 0xF) as usize];
    (crc >> 4) ^ T[(crc & 0xF) as usize]
}
