//! Target-mode bus PHY of the BlueSCSI v2 Desktop board
//! (`board::v2_desktop`), jumpered for target mode (J10 on SEL, J11 open).
//!
//! PIO0 runs the three programs of `spork_pio::v2_desktop::target`, which
//! the host tests run in the PIO simulator:
//!
//! - SM0 sends bytes to the initiator (DATA IN, STATUS, MESSAGE IN): it puts
//!   a byte with parity on DB0–DB7/DBP, asserts REQ after the data setup
//!   time, releases REQ when ACK is asserted and waits for ACK to be
//!   released before the next byte (TGT-25).
//! - SM1 receives bytes (COMMAND, DATA OUT, MESSAGE OUT): it asserts REQ,
//!   waits for ACK, samples data and parity 100 ns later, releases REQ and
//!   waits for ACK to be released (TGT-26).
//! - SM2 watches for selection: SEL asserted while BSY is released latches
//!   the data bus (TGT-10, TGT-12).
//!
//! SM0 and SM1 drive REQ by side-set and DB0–DB7/DBP with `out`; one DMA
//! channel moves 32-bit FIFO words holding the bus levels of one byte
//! (`scsi_core::bus`). The CPU switches
//! MSG, C/D and I/O with a single SIO write, so they change together
//! (TGT-22), and owns BSY and the data transceiver direction.
//!
//! Board behavior this module depends on (from the netlist):
//!
//! - Asserting BSY (GPIO 27 low) enables the MSG, C/D, I/O and REQ drivers
//!   and the ACK and ATN receivers, and disables the MSG, C/D, I/O and REQ
//!   receivers.
//! - The BSY and SEL receivers are always enabled. They feed GPIO 20 (MSG
//!   driver input) and GPIO 18 (C/D driver input) through 1 kΩ, so GPIO 20 is
//!   driven before BSY is asserted, and GPIO 18 stays an input until SEL is
//!   released: C/D follows SEL in that interval, and GPIO 18 shows when SEL
//!   goes away (TGT-14).
//! - The RST receiver output drives the SEL driver on GPIO 21 (see
//!   [`ResetSense`]).
//!
//! PIO delays count cycles at the PIO clock, which is divided down to at
//! most [`PIO_MAX_HZ`] so the delays below are minimum times on every clock.

use core::future::Future;

use defmt::{debug, info, trace, warn};
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_futures::yield_now;
use embassy_rp::Peri;
use embassy_rp::dma;
use embassy_rp::gpio::{Flex, Input, Level, Output, Pull};
use embassy_rp::peripherals::{
    PIN_0, PIN_1, PIN_2, PIN_3, PIN_4, PIN_5, PIN_6, PIN_7, PIN_8, PIN_9, PIN_17, PIN_18, PIN_19,
    PIN_20, PIN_21, PIN_22, PIN_26, PIN_27, PIN_28, PIO0,
};
use embassy_rp::pio::{
    Common, Config, Direction, FifoJoin, Pin, ShiftConfig, ShiftDirection, StateMachine,
};
use embassy_time::{Duration, Instant, Timer};
use fixed::FixedU32;
use scsi_core::bus;
use scsi_target::{BusDelays, BusError, Phase, TargetPhy};
use spork_pio::sync::{SyncTiming, sync_timing};
use spork_pio::{PIO_MAX_HZ, Shift, SmProgram, with_delay};

use crate::board::v2_desktop as pins;

/// SEL or RST asserted this long on the free bus is a stuck line: four
/// times the 250 ms selection time-out SCSI-2 recommends (PLT-161a).
const STUCK_LINE: Duration = Duration::from_secs(1);
use crate::profile::{Profile, Stage};

/// A phase transfer that makes no progress for this long fails (TGT-30).
const NO_PROGRESS: Duration = Duration::from_secs(5);

/// SEL still asserted this long after BSY ends the selection (TGT-14).
const SEL_RELEASE_TIMEOUT: Duration = Duration::from_millis(250);

/// Bytes per DMA transfer; the bus words of one chunk sit in one of two
/// buffers. A synchronous burst covers one chunk, so blocks up to this
/// size transfer without a pause (DSK-60).
pub const CHUNK: usize = 4096;

/// Chunk buffers: DATA IN alternates between them; DATA OUT receives into
/// one while it decodes the other.
pub const BUFFERS: usize = 2;

/// The chunk buffers.
pub type ChunkBuffers = [[u32; CHUNK]; BUFFERS];

/// The PHY's chunk buffers, kept in a static region outside the PHY: while
/// the bus is free they serve as scratch space (`storage::IDLE`).
pub struct Words(core::ptr::NonNull<ChunkBuffers>);

impl Words {
    /// # Safety
    ///
    /// `p` points at chunk buffers that nothing else uses while the PHY
    /// runs a bus phase.
    pub unsafe fn new(p: core::ptr::NonNull<ChunkBuffers>) -> Self {
        Words(p)
    }
}

impl core::ops::Deref for Words {
    type Target = ChunkBuffers;
    fn deref(&self) -> &ChunkBuffers {
        // SAFETY: see `new`.
        unsafe { self.0.as_ref() }
    }
}

impl core::ops::DerefMut for Words {
    fn deref_mut(&mut self) -> &mut ChunkBuffers {
        // SAFETY: see `new`.
        unsafe { self.0.as_mut() }
    }
}

/// Bytes decoded between two looks at the running DATA OUT burst.
const SLICE: usize = 512;

/// Transfers up to this many bytes (messages, status, CDBs) move through
/// the FIFOs by the CPU.
const SHORT: usize = 16;

/// What the synchronous PHY offers in SDTR (TGT-37, TGT-38): an offset the
/// joined 8-entry TX FIFO of the REQ state machine holds, so the DMA never
/// overruns it, and a floor period. On the RP2350 the floor is the Fast-20
/// period 18 (72 ns, 11 PIO cycles of 6.67 ns at 150 MHz), a step of the
/// usual host rate tables (50, 62.5/60, 72/75, 100 ns), so hosts run at it
/// instead of the next slower step (OQ-TGT-4). On the RP2040 ACK passes
/// the input synchronizer, so DATA OUT samples up to 24 ns after the ACK
/// edge; the floor is period 25 (100 ns), which keeps that inside the
/// Fast-10 hold time.
pub const SYNC_LIMITS: scsi_target::SyncLimits = scsi_target::SyncLimits {
    min_period: if cfg!(feature = "rp2040") { 25 } else { 18 },
    max_offset: 8,
    max_width_exponent: 0,
};

const PHASE_LINES: u32 = 1 << pins::OCD_ISEL | 1 << pins::OMSG_IBSY | 1 << pins::OIO_IIO;

/// How the board senses bus reset (BRD-1a, `docs/hardware/mixed-initiator-target.md`).
pub enum ResetSense<'d> {
    /// GPIO 21 is an input and reads the RST receiver. A bus reset also
    /// asserts SEL through the shared SEL driver.
    Shared,
    /// The RST receiver is wired to GPIO 17; GPIO 21 holds SEL negated.
    Gpio17(Peri<'d, PIN_17>),
    /// GPIO 21 holds SEL negated and bus resets go unseen.
    Off,
}

/// DB0–DB7 and DBP.
pub type DataPins<'d> = (
    Peri<'d, PIN_0>,
    Peri<'d, PIN_1>,
    Peri<'d, PIN_2>,
    Peri<'d, PIN_3>,
    Peri<'d, PIN_4>,
    Peri<'d, PIN_5>,
    Peri<'d, PIN_6>,
    Peri<'d, PIN_7>,
    Peri<'d, PIN_8>,
);

/// The board pins the PHY uses.
pub struct Pins<'d> {
    pub db: DataPins<'d>,
    pub data_dir: Peri<'d, PIN_9>,
    pub cd_sel: Peri<'d, PIN_18>,
    pub req: Peri<'d, PIN_19>,
    pub msg_bsy: Peri<'d, PIN_20>,
    pub sel_rst: Peri<'d, PIN_21>,
    pub io: Peri<'d, PIN_22>,
    pub ack: Peri<'d, PIN_26>,
    pub bsy: Peri<'d, PIN_27>,
    pub atn_msg: Peri<'d, PIN_28>,
}

pub struct V2TargetPhy<'d> {
    send: StateMachine<'d, PIO0, 0>,
    recv: StateMachine<'d, PIO0, 1>,
    sel: StateMachine<'d, PIO0, 2>,
    send_cfg: Config<'d, PIO0>,
    recv_cfg: Config<'d, PIO0>,
    sel_cfg: Config<'d, PIO0>,
    /// SM0 runs `sync_req`, SM1 `sync_ack` in synchronous DATA phases.
    sync_req_cfg: Config<'d, PIO0>,
    sync_ack_cfg: Config<'d, PIO0>,
    /// Address of `sync_req` and its unpatched instructions.
    sync_req_origin: u8,
    sync_req_code: [u16; 2],
    /// PIO 0 instruction slots of the target programs, one bit each.
    slots: u32,
    /// PIO clock divider of the asynchronous programs, and the clock it
    /// gives.
    base_divider: u16,
    pio_hz: u32,
    /// The current synchronous agreement: pulse shape and offset.
    sync: Option<(SyncTiming, usize)>,
    /// Owned so that DMA channel 1 is reserved for the drain side of the
    /// synchronous bursts ([`DRAIN`]).
    _dma2: dma::Channel<'d>,
    /// Time per connection stage.
    pub prof: Profile,
    /// Start of the handshakes of the current phase.
    xfer_start: Instant,
    /// Owned so the pins stay with PIO0.
    _data: [Pin<'d, PIO0>; 9],
    req: Pin<'d, PIO0>,
    dma: dma::Channel<'d>,
    dir: Output<'d>,
    bsy: Output<'d>,
    cd: Flex<'d>,
    msg: Flex<'d>,
    io: Flex<'d>,
    ack: Input<'d>,
    atn: Input<'d>,
    rst: Option<Flex<'d>>,
    /// GPIO 21 held high, when it does not sense RST.
    _sel_negated: Option<Output<'d>>,
    /// A bus reset was reported and RST has not been seen released since.
    rst_held: bool,
    /// Since when SEL or RST has been asserted on the free bus, and
    /// whether the stuck line was logged (PLT-161a).
    wanted_since: core::cell::Cell<Option<Instant>>,
    stuck_logged: core::cell::Cell<bool>,
    phase: Option<Phase>,
    /// End of the last handshake of the previous phase or of selection.
    phase_end: Instant,
    delays: BusDelays,
    check_parity: bool,
    /// The first byte with bad parity of the last receive, as a position
    /// in its buffer.
    parity_bad: Option<usize>,
    cycles_100ns: u32,
    /// FIFO words of two chunks; the PIO FIFOs take whole 32-bit accesses.
    words: Words,
    /// The REQ timing currently patched into `sync_req`.
    patched: Option<SyncTiming>,
    /// Buffer of the synchronous DATA IN burst still running after `send`
    /// returned.
    burst: Option<usize>,
    /// Start and size of the running burst.
    burst_start: (Instant, usize),
    /// The running burst is DATA IN.
    burst_in: bool,
    /// DATA OUT bytes announced by the logical unit and not yet requested
    /// from the initiator.
    out_expected: usize,
    /// Received DATA OUT chunks in arrival order: buffer, bytes taken,
    /// bytes received.
    rx_ready: [(usize, usize, usize); BUFFERS],
    rx_count: usize,
    /// Bytes of the current command: sent in DATA IN, received in DATA
    /// OUT, and whether its status went out (the next CDB starts anew).
    moved: (u32, u32, bool),
    /// The SDTR agreement in force: period factor and offset.
    agreement: (u8, u8),
    /// The selected target ID, for the stall report (TGT-30a).
    target: u8,
    /// The current transfer, counted from the start of its phase: the
    /// phase, bytes handshaken (`None` where they are not counted) and the
    /// length up to the end of the transfer. The engine receives a CDB in
    /// parts, so the count of a COMMAND phase spans them.
    xfer: Option<(Phase, Option<usize>, usize)>,
    /// Bytes the transfers of the current phase completed.
    phase_done: usize,
}

impl<'d> V2TargetPhy<'d> {
    /// Takes state machines 0 to 2 of PIO 0 and loads their programs;
    /// state machine 3 and the instructions left stay free (WEB-38).
    pub fn new(
        common: &mut Common<'d, PIO0>,
        (mut send, mut recv, mut sel): (
            StateMachine<'d, PIO0, 0>,
            StateMachine<'d, PIO0, 1>,
            StateMachine<'d, PIO0, 2>,
        ),
        dma: dma::Channel<'d>,
        dma2: dma::Channel<'d>,
        p: Pins<'d>,
        reset: ResetSense<'d>,
        words: Words,
    ) -> Self {
        // Idle: BSY released, transceiver receiving, phase lines read the bus.
        let bsy = Output::new(p.bsy, Level::High);
        let dir = Output::new(p.data_dir, Level::Low);
        let mut cd = Flex::new(p.cd_sel);
        let mut msg = Flex::new(p.msg_bsy);
        let mut io = Flex::new(p.io);
        for f in [&mut cd, &mut msg, &mut io] {
            f.set_pull(Pull::None);
            f.set_as_input();
        }
        // PLT-023: ACK and ATN with pull-ups. GPIO 26 is also the input of
        // the ACK driver, enabled while BSY is released when J11 is fitted;
        // the pull-up holds ACK released then (docs/hardware).
        let ack = Input::new(p.ack, Pull::Up);
        let atn = Input::new(p.atn_msg, Pull::Up);
        let (rst, sel_negated) = match reset {
            ResetSense::Shared => {
                let mut f = Flex::new(p.sel_rst);
                f.set_pull(Pull::None);
                f.set_as_input();
                (Some(f), None)
            }
            ResetSense::Gpio17(pin) => {
                let mut f = Flex::new(pin);
                f.set_pull(Pull::None);
                f.set_as_input();
                (Some(f), Some(Output::new(p.sel_rst, Level::High)))
            }
            ResetSense::Off => (None, Some(Output::new(p.sel_rst, Level::High))),
        };

        let (d0, d1, d2, d3, d4, d5, d6, d7, dp) = p.db;
        let data = [
            common.make_pio_pin(d0),
            common.make_pio_pin(d1),
            common.make_pio_pin(d2),
            common.make_pio_pin(d3),
            common.make_pio_pin(d4),
            common.make_pio_pin(d5),
            common.make_pio_pin(d6),
            common.make_pio_pin(d7),
            common.make_pio_pin(dp),
        ];
        let req = common.make_pio_pin(p.req);
        let data_refs: [&Pin<'d, PIO0>; 9] = core::array::from_fn(|i| &data[i]);

        let sys_hz = embassy_rp::clocks::clk_sys_freq();
        let base_divider = sys_hz.div_ceil(PIO_MAX_HZ).max(1) as u16;
        let divider = FixedU32::from_num(base_divider);
        // The sync ACK sampler needs the data pins without the two-cycle
        // synchronizer delay (TGT-28 hold times); on the RP2350 ACK too.
        // On the RP2040 ACK keeps its synchronizer: the programs branch and
        // wait on ACK, and an unsynchronized edge there sends a state
        // machine past its wrap into the next program.
        #[cfg(feature = "rp2350")]
        let bypass = u32::from(bus::WORD_MASK) | 1 << pins::OACK_IACK;
        #[cfg(feature = "rp2040")]
        let bypass = u32::from(bus::WORD_MASK);
        common.set_input_sync_bypass(bypass, bypass);

        // The instruction slots of the target programs, which initiator
        // mode reuses (INI-016).
        let mut slots = 0u32;
        let mut take = |p: &SmProgram| {
            let (cfg, origin) = configure(common, p, &data_refs, &req, divider);
            slots |= ((1u32 << p.program.code.len()) - 1) << origin;
            (cfg, origin)
        };
        let (send_cfg, _) = take(&pins::target::send());
        let (recv_cfg, _) = take(&pins::target::receive());
        let (sel_cfg, _) = take(&pins::target::select());
        let sync_req = pins::target::sync_req();
        let sync_req_code = [sync_req.program.code[0], sync_req.program.code[1]];
        let (sync_req_cfg, sync_req_origin) = take(&sync_req);
        let (sync_ack_cfg, _) = take(&pins::target::sync_ack());

        send.set_config(&send_cfg);
        recv.set_config(&recv_cfg);
        sel.set_config(&sel_cfg);
        recv.set_pin_dirs(Direction::In, &data_refs);
        send.set_pin_dirs(Direction::In, &[&req]);

        Self {
            send,
            recv,
            sel,
            send_cfg,
            recv_cfg,
            sel_cfg,
            sync_req_cfg,
            sync_ack_cfg,
            sync_req_origin,
            sync_req_code,
            slots,
            base_divider,
            pio_hz: sys_hz / u32::from(base_divider),
            sync: None,
            _dma2: dma2,
            prof: Profile::new(),
            xfer_start: Instant::from_ticks(0),
            _data: data,
            req,
            dma,
            dir,
            bsy,
            cd,
            msg,
            io,
            ack,
            atn,
            rst,
            _sel_negated: sel_negated,
            rst_held: false,
            wanted_since: core::cell::Cell::new(None),
            stuck_logged: core::cell::Cell::new(false),
            phase: None,
            phase_end: Instant::from_ticks(0),
            delays: BusDelays::default(),
            check_parity: true,
            parity_bad: None,
            cycles_100ns: (sys_hz / 10_000_000).max(1),
            words,
            patched: None,
            burst: None,
            burst_start: (Instant::from_ticks(0), 0),
            burst_in: false,
            out_expected: 0,
            rx_ready: [(0, 0, 0); BUFFERS],
            rx_count: 0,
            moved: (0, 0, true),
            target: 0,
            xfer: None,
            phase_done: 0,
            agreement: (0, 0),
        }
    }

    /// The PIO 0 instruction slots of the target programs, one bit per
    /// instruction, for initiator mode, which never runs them (INI-016).
    pub fn initiator_pio(&self) -> u32 {
        self.slots
    }

    /// Logs a data phase that failed: a synchronous timeout is a protocol
    /// error the host may not report as such, so phase, sizes, bytes moved
    /// and the agreement go to the log.
    fn log_failure(&self, phase: Phase, len: usize, e: BusError) {
        let (period, offset) = self.agreement;
        warn!(
            "{} of {} bytes failed: {} ({} bytes in, {} bytes out before; {})",
            phase,
            len,
            e,
            self.moved.0,
            self.moved.1,
            if offset == 0 {
                "asynchronous"
            } else {
                "synchronous"
            }
        );
        if offset != 0 {
            warn!(
                "SDTR agreement: period factor {}, offset {}",
                period, offset
            );
        }
    }

    /// Bytes already transferred in `phase` when the bus is in it.
    fn done_in(&self, phase: Phase) -> usize {
        if self.phase == Some(phase) {
            self.phase_done
        } else {
            0
        }
    }

    /// Logs the transfer that made no progress with the bus as it is now,
    /// before the engines stop (TGT-30a). GPIO 18 and 20 carry C/D and MSG
    /// during a connection, so SEL and BSY are not readable here.
    #[inline(never)]
    fn log_stall(&self) {
        let Some((phase, done, length)) = self.xfer else {
            return;
        };
        let levels = embassy_rp::pac::SIO.gpio_in(0).read();
        let low = |pin: u8| levels & (1 << pin) == 0;
        // The initiator drives the data bus once the bus is in a phase
        // towards the target; a transfer that stopped in `enter_phase`
        // still has the previous phase on the bus.
        let receiving = !to_initiator(phase) && self.phase == Some(phase);
        let stall = scsi_target::Stall {
            id: self.target,
            phase,
            done,
            length,
            req: low(pins::OREQ_IREQ),
            ack: low(pins::OACK_IACK),
            atn: low(pins::IATN_IMSG),
            data: receiving.then(|| bus::byte_of(levels as u16)),
        };
        crate::textlog::log_warn!("{}", stall);
    }

    /// Checks `decode` against the reference for all bytes, every alignment
    /// of the 4-byte groups and a parity error, and logs the result.
    pub fn self_test(&mut self) {
        let mut good = true;
        for start in 0..4 {
            for (i, w) in self.words[0].iter_mut().enumerate() {
                *w = u32::from(bus::LEVELS[(i * 7 + start) & 0xFF]) | 0xFFFF_FE00;
            }
            for len in [0, 1, 3, 4, 5, 255, 256, 257] {
                let mut out = [0u8; 300];
                let ok = decode(&self.words[0][start..start + len], &mut out[..len]);
                good &= ok
                    && out[..len].iter().enumerate().all(|(i, &b)| {
                        b == ((i + start) * 7 + start) as u8 || {
                            b == bus::byte_of(self.words[0][start + i] as u16)
                        }
                    });
            }
            self.words[0][start + 2] ^= 1 << 8;
            let mut out = [0u8; 16];
            good &= !decode(&self.words[0][..16], &mut out);
        }
        info!("decode self-test: {}", if good { "pass" } else { "FAIL" });
    }

    /// Checks parity of received bytes (`EnableParity`).
    #[allow(
        dead_code,
        reason = "set from configuration, which arrives with the SD card"
    )]
    pub fn set_parity_check(&mut self, on: bool) {
        self.check_parity = on;
    }

    /// Waits until one of the IDs in `ids` (bit n = ID n) is selected and
    /// returns the selection data latched with SEL (bit n = DBn asserted).
    /// Fails with [`BusError::Reset`] on a bus reset; a reset still held from
    /// an earlier report is not reported again.
    pub async fn wait_selection(&mut self, ids: u8) -> Result<u8, BusError> {
        let filter = self.cycles_100ns * 5;
        if let Some(rst) = &self.rst {
            if rst.is_high() {
                self.rst_held = false;
            } else if !self.rst_held && rst_filtered(rst, filter) {
                self.rst_held = true;
                return Err(BusError::Reset);
            }
        }
        start(&mut self.sel, &self.sel_cfg);
        let result = loop {
            match select(
                self.sel.rx().wait_pull(),
                rst_asserted(&mut self.rst, true, filter),
            )
            .await
            {
                Either::First(word) => {
                    let data = bus::byte_of(word as u16);
                    if data & ids != 0 {
                        break Ok(data);
                    }
                    // TGT-42c: the selection of an ID without a target
                    // times out.
                    crate::agreements::forget(data);
                }
                Either::Second(()) => {
                    self.rst_held = true;
                    break Err(BusError::Reset);
                }
            }
        };
        self.sel.set_enable(false);
        result
    }

    /// SEL or RST is asserted on the free bus: a selection, arbitration or
    /// bus reset is under way. Work between connections stops at this,
    /// unless the line has stayed asserted for over [`STUCK_LINE`]
    /// (PLT-161a).
    pub fn bus_wanted(&self) -> bool {
        // A release between two looks starts the time again: a host that
        // selects absent targets one after the other holds SEL for each
        // selection timeout, and the looks can all fall on SEL asserted.
        if released_since_last_look(SEL_GPIO) | released_since_last_look(RST_GPIO) {
            self.wanted_since.set(None);
            self.stuck_logged.set(false);
        }
        let sel = self.cd.is_low();
        if !sel && !self.rst.as_ref().is_some_and(|r| r.is_low()) {
            self.wanted_since.set(None);
            self.stuck_logged.set(false);
            return false;
        }
        let since = match self.wanted_since.get() {
            Some(t) => t,
            None => {
                let now = Instant::now();
                self.wanted_since.set(Some(now));
                now
            }
        };
        if since.elapsed() < STUCK_LINE {
            return true;
        }
        if !self.stuck_logged.replace(true) {
            crate::textlog::log_warn!(
                "SCSI: {} held asserted for over 1 s; work between connections goes on",
                if sel { "SEL" } else { "RST" }
            );
        }
        false
    }

    /// Answers a selection of `target`: waits `delay_us` (TGT-13), checks
    /// that the selection is still valid unless `late` (TGT-12, TGT-16a,
    /// quirk `late-selection`), asserts BSY, samples ATN (TGT-15) and
    /// waits for SEL to be released (TGT-14). Returns ATN, or `None` for a
    /// selection aborted before BSY, which gets no answer.
    /// [`BusError::Reset`] asks for the bus reset procedure: RST was
    /// asserted, or SEL stayed asserted.
    /// Arms the early answer for the next step (PLT-161b): a selection of
    /// one of `ids` gets BSY from the interrupt after `delay_us`.
    pub fn arm_early(&mut self, ids: u8, delay_us: u32, late: bool) {
        early::enable(false);
        early::HIT.store(0, core::sync::atomic::Ordering::Relaxed);
        // SAFETY: the interrupt is disabled.
        unsafe {
            early::ARMED = early::Armed {
                ids,
                delay_cycles: delay_us * self.cycles_100ns * 10,
                cycles_100ns: self.cycles_100ns,
                late,
                parity: self.check_parity,
            };
        }
        start(&mut self.sel, &self.sel_cfg);
        early::enable(true);
        {
            use embassy_rp::interrupt::InterruptExt as _;
            // SAFETY: the handler touches only the PIO, SIO and its own
            // statics; it runs on core 0, where the main loop runs.
            unsafe { embassy_rp::interrupt::PIO0_IRQ_1.enable() };
        }
    }

    /// Ends the early answer; the selection data and ATN when the
    /// interrupt asserted BSY.
    pub fn disarm_early(&mut self) -> Option<(u8, bool)> {
        early::enable(false);
        // PLT-161b: an interrupt the NVIC latched before INTE changed can
        // still be taken after that write: off in the NVIC too, and the
        // barriers let any handler entry finish before HIT is read. A
        // handler entered later would assert BSY for an answer no one
        // reads, and the board would hold BSY while it waits for a
        // selection.
        {
            use embassy_rp::interrupt::InterruptExt as _;
            embassy_rp::interrupt::PIO0_IRQ_1.disable();
            cortex_m::asm::dsb();
            cortex_m::asm::isb();
            embassy_rp::interrupt::PIO0_IRQ_1.unpend();
        }
        self.sel.set_enable(false);
        // The interrupt is off: no store can come between these two.
        let hit = early::HIT.load(core::sync::atomic::Ordering::Relaxed);
        early::HIT.store(0, core::sync::atomic::Ordering::Relaxed);
        (hit & 1 << 31 != 0).then_some((hit as u8, hit & 1 << 16 != 0))
    }

    /// Goes to bus free after the interrupt asserted BSY for an ID the
    /// step took away (a changed configuration): the host sees the
    /// selection end and tries again.
    pub fn release_bus(&mut self) {
        self.release_signals();
    }

    /// The target ID the following transfers belong to (TGT-30a).
    pub fn set_target(&mut self, id: u8) {
        self.target = id;
    }

    /// The rest of `respond` after the interrupt asserted BSY: SEL
    /// released (TGT-14).
    pub async fn respond_after_early(&mut self, xebec: bool) -> Result<(), BusError> {
        let filter = self.cycles_100ns * 5;
        let cd = &self.cd;
        let hold = if xebec {
            Duration::from_millis(u64::from(scsi_target::XEBEC_SEL_HOLD_MS))
        } else {
            SEL_RELEASE_TIMEOUT
        };
        match select3(
            until(|| cd.is_high()),
            rst_asserted(&mut self.rst, false, filter),
            Timer::after(hold),
        )
        .await
        {
            Either3::First(()) => {}
            Either3::Second(()) => return self.fail(BusError::Reset),
            Either3::Third(()) if xebec => {}
            Either3::Third(()) => {
                warn!("SEL held {} ms after BSY", SEL_RELEASE_TIMEOUT.as_millis());
                return self.fail(BusError::Reset);
            }
        }
        self.cd.set_high();
        self.cd.set_as_output();
        self.phase = None;
        self.phase_end = Instant::now();
        Ok(())
    }

    pub async fn respond(
        &mut self,
        delay_us: u32,
        target: u8,
        late: bool,
        xebec: bool,
    ) -> Result<Option<bool>, BusError> {
        let filter = self.cycles_100ns * 5;
        if delay_us > 0 {
            let delay = Timer::after_micros(u64::from(delay_us));
            if let Err(e) = guarded(delay, &mut self.rst, filter).await {
                return self.fail(e);
            }
        }
        // The bus as it is now, within the selection abort time of BSY:
        // GPIO 18 shows SEL until BSY is asserted, GPIO 0-8 DB0-DB7 and
        // DBP.
        let levels = (embassy_rp::pac::SIO.gpio_in(0).read() & 0x1FF) as u16;
        if !late
            && !scsi_target::selection_valid(self.cd.is_low(), levels, target, self.check_parity)
        {
            return Ok(None);
        }

        self.send.set_pins(Level::High, &[&self.req]);
        self.send.set_pin_dirs(Direction::Out, &[&self.req]);
        for f in [&mut self.msg, &mut self.io] {
            f.set_high();
            f.set_as_output();
        }
        self.bsy.set_low();
        crate::spin::cycles(self.cycles_100ns);
        let atn = self.atn.is_low();

        // TGT-14: SEL released, or under `xebec-selection` 10 ms after BSY
        // (TGT-120).
        let cd = &self.cd;
        let hold = if xebec {
            Duration::from_millis(u64::from(scsi_target::XEBEC_SEL_HOLD_MS))
        } else {
            SEL_RELEASE_TIMEOUT
        };
        let released = select3(
            until(|| cd.is_high()),
            rst_asserted(&mut self.rst, false, filter),
            Timer::after(hold),
        )
        .await;
        match released {
            Either3::First(()) => {}
            Either3::Second(()) => return self.fail(BusError::Reset),
            Either3::Third(()) if xebec => {}
            Either3::Third(()) => {
                warn!("SEL held {} ms after BSY", SEL_RELEASE_TIMEOUT.as_millis());
                return self.fail(BusError::Reset);
            }
        }
        self.cd.set_high();
        self.cd.set_as_output();
        self.phase = None;
        self.phase_end = Instant::now();
        Ok(Some(atn))
    }

    /// Drives MSG, C/D and I/O for `phase` with one register write.
    fn set_phase_lines(phase: Phase) {
        let (msg, cd, io) = match phase {
            Phase::DataOut => (false, false, false),
            Phase::DataIn => (false, false, true),
            Phase::Command => (false, true, false),
            Phase::Status => (false, true, true),
            Phase::MessageOut => (true, true, false),
            Phase::MessageIn => (true, true, true),
        };
        let asserted = u32::from(msg) << pins::OMSG_IBSY
            | u32::from(cd) << pins::OCD_ISEL
            | u32::from(io) << pins::OIO_IIO;
        let levels = !asserted & PHASE_LINES;
        let out = embassy_rp::pac::SIO.gpio_out(0);
        let current = out.value().read();
        out.value_xor()
            .write_value((current ^ levels) & PHASE_LINES);
    }

    /// Drives DB0–DB7 and DBP (released levels first) or makes them inputs,
    /// with forced instructions on SM0, whose OUT pins they are in every
    /// program it runs. SM0 stops; only its OSR changes, and each start of
    /// SM0 resets it.
    fn data_pins(&mut self, drive: bool) {
        let instrs: &[u16] = if drive {
            &pins::target::DATA_DRIVE
        } else {
            &pins::target::DATA_RELEASE
        };
        // A send phase leaves SM0 running, stalled at its `out`; forced
        // instructions go into a stopped state machine. Every phase starts
        // SM0 afresh.
        self.send.set_enable(false);
        for &instr in instrs {
            // SAFETY: SM0 is stopped, and none of these instructions can
            // stall.
            unsafe { self.send.exec_instr(instr) };
        }
    }

    async fn enter_phase(&mut self, phase: Phase) -> Result<(), BusError> {
        let filter = self.cycles_100ns * 5;
        if self.ack.is_low() {
            let ack = &self.ack;
            guarded(until(|| ack.is_high()), &mut self.rst, filter).await?;
        }
        if self.phase == Some(phase) {
            return Ok(());
        }
        self.out_expected = 0;
        self.rx_count = 0;
        let after_status = self.phase == Some(Phase::Status);
        let was_in = self.phase.is_some_and(to_initiator);
        let is_in = to_initiator(phase);
        if was_in && !is_in {
            self.dir.set_low();
            self.data_pins(false);
        }
        Self::set_phase_lines(phase);
        self.phase = Some(phase);
        // TGT-23: bus settle, and the direction change.
        let settle = if was_in != is_in { 8 } else { 4 };
        crate::spin::cycles(settle * self.cycles_100ns);
        if is_in && !was_in {
            self.data_pins(true);
            self.dir.set_high();
        }
        // TGT-23, TGT-24: host delays before the first REQ, counted from
        // the end of the previous phase.
        let mut delay = self.delays.phase_change;
        match phase {
            Phase::DataIn | Phase::DataOut => delay += self.delays.data_phase,
            // TGT-125: the EWSD status delay.
            Phase::Status => delay += self.delays.status,
            // TGT-121: the Xebec gap before COMMAND COMPLETE.
            Phase::MessageIn if after_status => delay += self.delays.complete,
            _ => {}
        }
        let ready = self.phase_end + Duration::from_micros(u64::from(delay));
        if Instant::now() < ready {
            guarded(Timer::at(ready), &mut self.rst, filter).await?;
        }
        Ok(())
    }

    /// Polls `done` in a busy loop: short phases complete within
    /// microseconds, faster than a wake-up through the executor. RST and
    /// the no-progress timeout end the wait (TGT-29, TGT-30).
    fn spin_until(&self, mut done: impl FnMut() -> bool) -> Result<(), BusError> {
        let filter = self.cycles_100ns * 5;
        let deadline = Instant::now() + NO_PROGRESS;
        let mut n = 0u32;
        loop {
            if done() {
                return Ok(());
            }
            n = n.wrapping_add(1);
            if n % 64 == 0 {
                if let Some(rst) = &self.rst {
                    if rst.is_low() && rst_filtered(rst, filter) {
                        return Err(BusError::Reset);
                    }
                }
                if Instant::now() > deadline {
                    return Err(BusError::Timeout);
                }
            }
        }
    }

    /// Sends a few bytes through SM0's FIFO without DMA.
    fn send_short(&mut self, data: &[u8]) -> Result<(), BusError> {
        let pio = embassy_rp::pac::PIO0;
        self.recv.set_enable(false);
        start(&mut self.send, &self.send_cfg);
        for &b in data {
            self.spin_until(|| pio.fstat().read().txfull() & 1 == 0)?;
            pio.txf(0)
                .write_value(u32::from(bus::LEVELS[usize::from(b)]));
        }
        // Done when SM0 stalls on the empty FIFO after the last ACK. The
        // stall flag is cleared only once SM0 holds the last word, so a
        // stall from before that word cannot count.
        self.spin_until(|| pio.fstat().read().txempty() & 1 != 0)?;
        pio.fdebug().write(|w| w.set_txstall(1));
        self.spin_until(|| pio.fdebug().read().txstall() & 1 != 0)
    }

    /// Receives a few bytes through SM1's FIFO without DMA.
    fn receive_short(&mut self, buf: &mut [u8]) -> Result<bool, BusError> {
        let pio = embassy_rp::pac::PIO0;
        self.send.set_enable(false);
        start(&mut self.recv, &self.recv_cfg);
        pio.txf(1).write_value((buf.len() - 1) as u32);
        let mut parity_ok = true;
        for (i, b) in buf.iter_mut().enumerate() {
            if let Some((_, done, _)) = &mut self.xfer {
                *done = Some(self.phase_done + i);
            }
            self.spin_until(|| pio.fstat().read().rxempty() & 2 == 0)?;
            let levels = pio.rxf(1).read() as u16;
            *b = bus::byte_of(levels);
            if !bus::parity_ok(levels) {
                parity_ok = false;
                self.parity_bad.get_or_insert(i);
            }
        }
        Ok(parity_ok)
    }

    async fn send_phase(&mut self, phase: Phase, data: &[u8]) -> Result<(), BusError> {
        let filter = self.cycles_100ns * 5;
        if let (Phase::DataIn, Some((timing, offset))) = (phase, self.sync) {
            return self.stream_data_in(data, timing, offset).await;
        }
        self.finish_burst().await?;
        let t = Instant::now();
        self.enter_phase(phase).await?;
        self.xfer_start = self.prof.add(Stage::Enter, t, 0);
        if data.len() <= SHORT {
            self.send_short(data)?;
            self.phase_end = Instant::now();
            return Ok(());
        }
        // A stalled state machine keeps driving its side-set, so only the
        // one in use may run (SM1 would hold REQ released over SM0).
        self.recv.set_enable(false);
        start(&mut self.send, &self.send_cfg);
        // Each chunk goes out while the CPU encodes the next one into the
        // other buffer.
        encode(&mut self.words[0], chunk(data, 0));
        let mut cur = 0;
        let mut index = 0;
        while index * CHUNK < data.len() {
            let n = chunk(data, index).len();
            let [w0, w1] = &mut *self.words;
            let (now, other) = if cur == 0 { (w0, w1) } else { (w1, w0) };
            let xfer = self.send.tx().dma_push(&mut self.dma, &now[..n], false);
            encode(other, chunk(data, index + 1));
            guarded(xfer, &mut self.rst, filter).await?;
            cur ^= 1;
            index += 1;
        }
        // The last byte is done when SM0 stalls on the empty FIFO after the
        // ACK of that byte has been released. The stall flag is cleared only
        // once SM0 holds the last word, so a stall from before that word
        // cannot count.
        let tx = &*self.send.tx();
        guarded(until(|| tx.empty()), &mut self.rst, filter).await?;
        let _ = tx.stalled();
        guarded(until(|| tx.stalled()), &mut self.rst, filter).await?;
        self.phase_end = Instant::now();
        Ok(())
    }

    /// Synchronous DATA IN that streams: the first chunk is encoded into the
    /// free buffer while the previous call's last burst is still on the bus,
    /// each further chunk while the one before it is, and the call returns
    /// with its last burst running. The next operation of the PHY waits for
    /// it ([`Self::finish_burst`]). So encoding, the logical unit's work
    /// between calls and the bus overlap, and bursts follow each other with
    /// only their set-up in between.
    async fn stream_data_in(
        &mut self,
        data: &[u8],
        timing: SyncTiming,
        offset: usize,
    ) -> Result<(), BusError> {
        let mut cur = self.burst.map_or(0, |b| b ^ 1);
        let t = Instant::now();
        encode(&mut self.words[cur], chunk(data, 0));
        self.prof
            .add_untimed(Stage::Encode, t, chunk(data, 0).len());
        self.finish_burst().await?;
        let t = Instant::now();
        self.enter_phase(Phase::DataIn).await?;
        self.xfer_start = self.prof.add(Stage::Enter, t, 0);
        let mut index = 0;
        loop {
            let n = chunk(data, index).len();
            if n == 0 {
                return Ok(());
            }
            self.start_burst(true, cur, n, timing, offset);
            index += 1;
            if index * CHUNK >= data.len() {
                return Ok(());
            }
            cur ^= 1;
            let t = Instant::now();
            encode(&mut self.words[cur], chunk(data, index));
            self.prof
                .add_untimed(Stage::Encode, t, chunk(data, index).len());
            self.finish_burst().await?;
        }
    }

    async fn receive_phase(&mut self, phase: Phase, buf: &mut [u8]) -> Result<(), BusError> {
        let filter = self.cycles_100ns * 5;
        let sync = match (phase, self.sync) {
            (Phase::DataOut, Some(agreement)) => Some(agreement),
            _ => None,
        };
        if self.burst_in || sync.is_none() {
            self.finish_burst().await?;
        }
        let t = Instant::now();
        self.enter_phase(phase).await?;
        self.xfer_start = self.prof.add(Stage::Enter, t, 0);
        if buf.is_empty() {
            return Ok(());
        }
        if let Some((timing, offset)) = sync {
            let parity_ok = self.stream_data_out(buf, timing, offset).await?;
            self.phase_end = Instant::now();
            return if parity_ok || !self.check_parity {
                Ok(())
            } else {
                Err(BusError::Parity)
            };
        }
        let parity_ok = if buf.len() <= SHORT {
            self.receive_short(buf)?
        } else {
            self.send.set_enable(false);
            start(&mut self.recv, &self.recv_cfg);
            self.recv.tx().push((buf.len() - 1) as u32);
            // Each chunk comes in while the CPU decodes the previous one
            // from the other buffer.
            let mut parity_ok = true;
            let mut cur = 0;
            let mut decoded = 0;
            let mut prev: Option<&mut [u8]> = None;
            for piece in buf.chunks_mut(CHUNK) {
                let n = piece.len();
                let done = prev.take();
                let [w0, w1] = &mut *self.words;
                let (now, other) = if cur == 0 { (w0, w1) } else { (w1, w0) };
                let xfer = self.recv.rx().dma_pull(&mut self.dma, &mut now[..n], false);
                if let Some(bytes) = done {
                    let words = &other[..bytes.len()];
                    if !decode(words, bytes) {
                        parity_ok = false;
                        note_bad(&mut self.parity_bad, decoded, words);
                    }
                    decoded += bytes.len();
                }
                guarded(xfer, &mut self.rst, filter).await?;
                prev = Some(piece);
                cur ^= 1;
            }
            if let Some(bytes) = prev {
                let words = &self.words[cur ^ 1][..bytes.len()];
                if !decode(words, bytes) {
                    parity_ok = false;
                    note_bad(&mut self.parity_bad, decoded, words);
                }
            }
            parity_ok
        };
        self.phase_end = Instant::now();
        if parity_ok || !self.check_parity {
            Ok(())
        } else {
            Err(BusError::Parity)
        }
    }

    /// Synchronous DATA OUT as a stream across calls: bursts of up to one
    /// chunk receive the bytes the logical unit announced
    /// ([`TargetPhy::expect_data_out`]), and each call takes its bytes from
    /// the received chunks. Three buffers let a burst run into one while
    /// another is decoded; decoding goes in slices, and between slices a
    /// completed burst is taken over and the next one started, so the bus
    /// idles only for a burst's set-up. A call beyond the announced bytes
    /// receives its own length. Returns whether all bytes had odd parity.
    async fn stream_data_out(
        &mut self,
        buf: &mut [u8],
        timing: SyncTiming,
        offset: usize,
    ) -> Result<bool, BusError> {
        let ready: usize = self.rx_ready[..self.rx_count]
            .iter()
            .map(|&(_, pos, len)| len - pos)
            .sum();
        let running = if self.burst.is_some() {
            self.burst_start.1
        } else {
            0
        };
        self.out_expected = self
            .out_expected
            .max(buf.len().saturating_sub(ready + running));
        let mut filled = 0;
        let mut parity_ok = true;
        while filled < buf.len() {
            // Keep the bus busy.
            if self.burst.is_some() && !dma_busy(DRAIN) && !dma_busy(FEED) {
                self.take_out_burst();
            }
            if self.burst.is_none() && self.out_expected > 0 {
                if let Some(free) = self.free_buffer() {
                    self.start_ahead(free, timing, offset);
                }
            }
            if self.rx_count > 0 {
                let (b, pos, len) = self.rx_ready[0];
                let take = (len - pos).min(buf.len() - filled).min(SLICE);
                let t = Instant::now();
                let words = &self.words[b][pos..pos + take];
                if !decode(words, &mut buf[filled..filled + take]) {
                    parity_ok = false;
                    note_bad(&mut self.parity_bad, filled, words);
                }
                self.prof.add_untimed(Stage::Decode, t, take);
                filled += take;
                if pos + take < len {
                    self.rx_ready[0].1 = pos + take;
                } else {
                    self.rx_ready.copy_within(1..self.rx_count, 0);
                    self.rx_count -= 1;
                }
                continue;
            }
            // Nothing received yet: wait for the running burst.
            let filter = self.cycles_100ns * 5;
            let done = guarded(
                until(|| !dma_busy(DRAIN) && !dma_busy(FEED)),
                &mut self.rst,
                filter,
            )
            .await;
            if let Err(e) = done {
                dump_engines();
                self.stop_burst();
                return Err(e);
            }
            self.take_out_burst();
        }
        Ok(parity_ok)
    }

    /// Takes over a completed DATA OUT burst: its chunk joins the received
    /// ones.
    fn take_out_burst(&mut self) {
        if let Some(b) = self.burst.take() {
            let (t, n) = self.burst_start;
            self.prof.add_untimed(Stage::Burst, t, n);
            self.send.set_enable(false);
            self.recv.set_enable(false);
            self.rx_ready[self.rx_count] = (b, 0, n);
            self.rx_count += 1;
            self.phase_end = Instant::now();
        }
    }

    /// A buffer neither running a burst nor holding received bytes.
    fn free_buffer(&self) -> Option<usize> {
        (0..BUFFERS).find(|&b| {
            self.burst != Some(b) && !self.rx_ready[..self.rx_count].iter().any(|r| r.0 == b)
        })
    }

    /// Starts the next DATA OUT burst into buffer `cur`, if announced bytes
    /// remain.
    fn start_ahead(&mut self, cur: usize, timing: SyncTiming, offset: usize) {
        let n = self.out_expected.min(CHUNK);
        if n > 0 {
            self.out_expected -= n;
            self.start_burst(false, cur, n, timing, offset);
        }
    }

    /// Starts a synchronous burst of `n` bytes from or into buffer `cur`
    /// (TGT-27, TGT-28, TGT-37); [`Self::finish_burst`] waits for it.
    ///
    /// SM1 runs `sync_ack`, one RX word per ACK. SM0 runs `sync_req` with
    /// its REQ halves patched for the agreement, one REQ per TX word. The
    /// first `offset` words go into SM0 up front; after that, both DMA
    /// channels are paced by SM1's RX DREQ, each keeping its own count of
    /// it: the drain channel empties SM1 (into the buffer, or into a sink
    /// for DATA IN) and the feed channel gives SM0 one more word (data or a
    /// token) per ACK. So at most `offset` REQs are ever waiting for their
    /// ACK, and the burst is done when the drain channel has counted the
    /// last ACK.
    fn start_burst(
        &mut self,
        data_in: bool,
        cur: usize,
        n: usize,
        timing: SyncTiming,
        offset: usize,
    ) {
        self.send.set_enable(false);
        self.recv.set_enable(false);

        // REQ pulse shape for this agreement.
        if self.patched != Some(timing) {
            let pio = embassy_rp::pac::PIO0;
            let bits = pins::target::SYNC_REQ_SIDE_SET_BITS;
            let origin = usize::from(self.sync_req_origin);
            for (index, delay) in [
                (pins::target::SYNC_REQ_NEGATE, timing.negate_delay()),
                (pins::target::SYNC_REQ_ASSERT, timing.assert_delay()),
            ] {
                let instr = with_delay(self.sync_req_code[index], bits, delay);
                pio.instr_mem(origin + index)
                    .write(|w| w.set_instr_mem(instr));
            }
            self.sync_req_cfg.clock_divider =
                FixedU32::from_num(self.base_divider * timing.divider);
            self.patched = Some(timing);
        }

        start(&mut self.recv, &self.sync_ack_cfg);
        self.send.restart();
        self.send.set_config(&self.sync_req_cfg);
        self.send.set_enable(false);
        self.send.clear_fifos();
        let words = &mut self.words[cur];
        let preload = offset.min(n);
        for &w in &words[..preload] {
            self.send.tx().push(if data_in { w } else { 0 });
        }

        let treq = self.recv.rx_treq();
        let rx = self.recv.rx_fifo_ptr() as u32;
        let tx = self.send.tx_fifo_ptr() as u32;
        let sink = (&raw mut DMA_SINK) as u32;
        let zero = (&raw const DMA_ZERO) as u32;
        if data_in {
            dma_start(DRAIN, rx, sink, n, false, false, treq);
        } else {
            dma_start(DRAIN, rx, words.as_mut_ptr() as u32, n, false, true, treq);
        }
        if n > preload {
            if data_in {
                let from = words[preload..].as_ptr() as u32;
                dma_start(FEED, from, tx, n - preload, true, false, treq);
            } else {
                dma_start(FEED, zero, tx, n - preload, false, false, treq);
            }
        }
        self.send.set_enable(true);
        self.burst = Some(cur);
        self.burst_in = data_in;
        self.burst_start = (Instant::now(), n);
    }

    /// Waits for the running burst, if any, to count its last ACK.
    async fn finish_burst(&mut self) -> Result<(), BusError> {
        if self.burst.is_none() {
            return Ok(());
        }
        let filter = self.cycles_100ns * 5;
        let done = guarded(
            until(|| !dma_busy(DRAIN) && !dma_busy(FEED)),
            &mut self.rst,
            filter,
        )
        .await;
        if done.is_ok() {
            let (t, n) = self.burst_start;
            self.prof.add_untimed(Stage::Burst, t, n);
        } else {
            dump_engines();
        }
        self.stop_burst();
        done?;
        self.phase_end = Instant::now();
        Ok(())
    }

    /// Stops the burst engines; aborts the channels of an unfinished burst.
    fn stop_burst(&mut self) {
        if self.burst.take().is_some() {
            dma_abort(FEED);
            dma_abort(DRAIN);
        }
        self.send.set_enable(false);
        self.recv.set_enable(false);
    }

    /// Releases every bus signal: BSY, and with it the control drivers,
    /// the data bus, REQ and the phase lines.
    fn release_signals(&mut self) {
        self.dir.set_low();
        self.bsy.set_high();
        self.send.set_enable(false);
        self.recv.set_enable(false);
        self.data_pins(false);
        self.send.set_pins(Level::High, &[&self.req]);
        self.send.set_pin_dirs(Direction::In, &[&self.req]);
        for f in [&mut self.cd, &mut self.msg, &mut self.io] {
            f.set_high();
            f.set_as_input();
        }
        self.phase = None;
    }

    /// Stops the transfer engines after a failed phase; on a bus reset
    /// releases the bus at once (TGT-32).
    fn fail<T>(&mut self, e: BusError) -> Result<T, BusError> {
        debug!("bus error {} in {}", e, self.phase);
        if e == BusError::Timeout {
            self.log_stall();
        }
        let burst =
            self.sync.is_some() && matches!(self.phase, Some(Phase::DataIn | Phase::DataOut));
        if e == BusError::Timeout && !burst {
            dump_engines();
        }
        self.stop_burst();
        self.send.set_enable(false);
        self.recv.set_enable(false);
        if e == BusError::Reset {
            self.release_signals();
            self.rst_held = true;
        }
        Err(e)
    }
}

impl TargetPhy for V2TargetPhy<'_> {
    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<(), BusError> {
        if phase == Phase::Command && self.moved.2 {
            self.moved = (0, 0, false);
        }
        self.parity_bad = None;
        // `receive_short` counts the bytes of the transfers it takes.
        let counted = buf.len() <= SHORT && !(phase == Phase::DataOut && self.sync.is_some());
        let before = self.done_in(phase);
        self.xfer = Some((phase, counted.then_some(before), before + buf.len()));
        self.prof.op_start(phase);
        let r = self.receive_phase(phase, buf).await;
        if r.is_ok() {
            self.phase_done = before + buf.len();
        }
        match r {
            Ok(()) if phase == Phase::DataOut => self.moved.1 += buf.len() as u32,
            Err(e) if phase == Phase::DataOut => self.log_failure(phase, buf.len(), e),
            _ => {}
        }
        self.prof.op_end();
        if r.is_ok() {
            self.prof
                .add(Stage::Transfer(phase), self.xfer_start, buf.len());
        }
        trace!("<- {} {=[u8]:02x} {}", phase, &buf[..buf.len().min(16)], r);
        match r {
            Err(e) if e != BusError::Parity => self.fail(e),
            r => r,
        }
    }

    fn parity_error_at(&self) -> usize {
        self.parity_bad.unwrap_or(0)
    }

    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<(), BusError> {
        let before = self.done_in(phase);
        self.xfer = Some((phase, None, before + data.len()));
        self.prof.op_start(phase);
        let r = self.send_phase(phase, data).await;
        if r.is_ok() {
            self.phase_done = before + data.len();
        }
        match r {
            Ok(()) if phase == Phase::DataIn => self.moved.0 += data.len() as u32,
            Ok(()) if phase == Phase::Status => {
                debug!(
                    "status {:02x} after {} bytes in, {} bytes out",
                    data[0], self.moved.0, self.moved.1
                );
                self.moved.2 = true;
            }
            Err(e) if phase == Phase::DataIn => self.log_failure(phase, data.len(), e),
            _ => {}
        }
        self.prof.op_end();
        if r.is_ok() {
            self.prof
                .add(Stage::Transfer(phase), self.xfer_start, data.len());
        }
        trace!(
            "-> {} {=[u8]:02x} {}",
            phase,
            &data[..data.len().min(16)],
            r
        );
        match r {
            Err(e) => self.fail(e),
            r => r,
        }
    }

    fn atn(&self) -> bool {
        self.atn.is_low()
    }

    fn set_transfer_mode(&mut self, period: u8, offset: u8, width_exponent: u8) {
        self.agreement = (period, offset);
        self.sync = match offset {
            0 => None,
            o => match sync_timing(period, self.pio_hz) {
                Some(t) => Some((t, usize::from(o))),
                None => {
                    warn!("no REQ timing for period {}; asynchronous", period);
                    None
                }
            },
        };
        if width_exponent != 0 {
            warn!("wide transfers are not supported on this board");
        }
    }

    fn expect_data_out(&mut self, bytes: usize) {
        self.out_expected = bytes;
    }

    fn set_delays(&mut self, delays: BusDelays) {
        self.delays = delays;
    }

    async fn release(&mut self) {
        let t = Instant::now();
        if self.finish_burst().await.is_err() {
            self.stop_burst();
        }
        // TGT-8: bus free delay from the end of the last phase. A bus reset
        // during the wait releases the bus at once all the same.
        let free = self.phase_end + Duration::from_micros(u64::from(self.delays.bus_free));
        if Instant::now() < free {
            let filter = self.cycles_100ns * 5;
            let _ = guarded(Timer::at(free), &mut self.rst, filter).await;
        }
        self.release_signals();
        // TGT-8: 800 ns before selections count again.
        crate::spin::cycles(8 * self.cycles_100ns);
        self.prof.add(Stage::Release, t, 0);
    }
}

/// Loads `p` and builds its state machine configuration. `data` are the
/// PIO pins of DB0–DB7 and DBP (GPIO 0–8).
fn configure<'d>(
    common: &mut Common<'d, PIO0>,
    p: &SmProgram,
    data: &[&Pin<'d, PIO0>; 9],
    req: &Pin<'d, PIO0>,
    divider: FixedU32<fixed::types::extra::U8>,
) -> (Config<'d, PIO0>, u8) {
    let loaded = common.load_program(&p.program);
    let mut cfg = Config::default();
    match p.side_set_base {
        Some(base) => {
            assert_eq!(base, req.pin(), "side-set drives REQ");
            cfg.use_program(&loaded, &[req]);
        }
        None => cfg.use_program(&loaded, &[]),
    }
    let from = usize::from(pins::DATA_BASE);
    if let Some((base, count)) = p.out_pins {
        let first = usize::from(base) - from;
        cfg.set_out_pins(&data[first..first + usize::from(count)]);
    }
    cfg.set_in_pins(&data[usize::from(p.in_base) - from..]);
    if let Some(pin) = p.jmp_pin {
        // The jump pin may be an SIO pin (GPIO 20 is the MSG driver input).
        let mut exec = cfg.get_exec();
        exec.jmp_pin = pin;
        // SAFETY: only the jump pin changes; wrap and side-set settings come
        // from `use_program`.
        unsafe { cfg.set_exec(exec) };
    }
    cfg.shift_in = shift(p.shift_in);
    cfg.shift_out = shift(p.shift_out);
    cfg.clock_divider = divider;
    if p.join_tx {
        cfg.fifo_join = FifoJoin::TxOnly;
    }
    (cfg, loaded.origin)
}

fn shift(s: Shift) -> ShiftConfig {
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

/// DMA channels of the synchronous bursts (`DMA_CH0`, `DMA_CH1`), programmed
/// through their registers so that a burst can outlive the call that
/// started it.
const FEED: usize = 0;
const DRAIN: usize = 1;

/// Where the DATA IN drain channel writes the ACK words, and the source of
/// the DATA OUT tokens. Both are in SRAM: on the RP2040 a feed channel
/// reading its token from flash through the XIP cache left DATA OUT bursts
/// short of their last REQs.
static mut DMA_SINK: u32 = 0;
static mut DMA_ZERO: u32 = 0;

/// Starts a word transfer of `count` words on channel `ch`, paced by `treq`.
fn dma_start(
    ch: usize,
    from: u32,
    to: u32,
    count: usize,
    incr_read: bool,
    incr_write: bool,
    treq: embassy_rp::pac::dma::vals::TreqSel,
) {
    let p = embassy_rp::pac::DMA.ch(ch);
    p.read_addr().write_value(from);
    p.write_addr().write_value(to);
    #[cfg(feature = "rp2040")]
    p.trans_count().write(|w| *w = count as u32);
    #[cfg(feature = "rp2350")]
    p.trans_count().write(|w| {
        w.set_mode(0.into());
        w.set_count(count as u32);
    });
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
    p.ctrl_trig().write(|w| {
        w.set_treq_sel(treq);
        w.set_data_size(embassy_rp::pac::dma::vals::DataSize::SIZE_WORD);
        w.set_incr_read(incr_read);
        w.set_incr_write(incr_write);
        w.set_chain_to(ch as u8);
        w.set_en(true);
    });
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

#[cfg(feature = "rp2040")]
fn trans_count(c: &embassy_rp::pac::dma::Channel) -> u32 {
    c.trans_count().read()
}
#[cfg(feature = "rp2350")]
fn trans_count(c: &embassy_rp::pac::dma::Channel) -> u32 {
    c.trans_count().read().0
}

/// Logs the state of the PIO0 state machines, the burst DMA channels and
/// the GPIO levels, for a transfer that made no progress.
fn dump_engines() {
    let pio = embassy_rp::pac::PIO0;
    let dma = embassy_rp::pac::DMA;
    debug!(
        "PIO0 ctrl {:x} fstat {:08x} flevel {:08x} fdebug {:08x} pc {} {} {}",
        pio.ctrl().read().0,
        pio.fstat().read().0,
        pio.flevel().read().0,
        pio.fdebug().read().0,
        pio.sm(0).addr().read().addr(),
        pio.sm(1).addr().read().addr(),
        pio.sm(2).addr().read().addr()
    );
    for sm in 0..2 {
        debug!(
            "SM{} instr {:04x} exec {:08x} shift {:08x} pinctrl {:08x} clkdiv {:08x}",
            sm,
            pio.sm(sm).instr().read().0,
            pio.sm(sm).execctrl().read().0,
            pio.sm(sm).shiftctrl().read().0,
            pio.sm(sm).pinctrl().read().0,
            pio.sm(sm).clkdiv().read().0
        );
    }
    for ch in 0..2 {
        let c = dma.ch(ch);
        debug!(
            "DMA{} ctrl {:08x} count {:08x} read {:08x} write {:08x}",
            ch,
            c.ctrl_trig().read().0,
            trans_count(&c),
            c.read_addr().read(),
            c.write_addr().read()
        );
    }
    debug!(
        "DMA inte0 {:08x} intr {:08x}; GPIO in {:08x} out {:08x} oe {:08x}",
        dma.inte(0).read(),
        dma.intr(0).read(),
        embassy_rp::pac::SIO.gpio_in(0).read(),
        embassy_rp::pac::SIO.gpio_out(0).value().read(),
        embassy_rp::pac::SIO.gpio_oe(0).value().read()
    );
}

fn dma_busy(ch: usize) -> bool {
    embassy_rp::pac::DMA.ch(ch).ctrl_trig().read().busy()
}

fn dma_abort(ch: usize) {
    embassy_rp::pac::DMA
        .chan_abort()
        .write(|w| w.set_chan_abort(1 << ch));
    while dma_busy(ch) {}
}

/// Chunk `index` of `data`; empty past the end.
fn chunk(data: &[u8], index: usize) -> &[u8] {
    let start = (index * CHUNK).min(data.len());
    &data[start..(start + CHUNK).min(data.len())]
}

/// FIFO words with the bus levels of `bytes`.
#[cfg_attr(feature = "rp2350", unsafe(link_section = ".fast_text.encode"))]
#[inline(never)]
fn encode(words: &mut [u32; CHUNK], bytes: &[u8]) {
    for (w, &b) in words.iter_mut().zip(bytes) {
        *w = u32::from(bus::LEVELS[usize::from(b)]);
    }
}

/// The bytes in sampled FIFO words; whether all had odd parity. On the
/// RP2350 the bulk goes through [`decode_quads`].
#[cfg_attr(feature = "rp2350", unsafe(link_section = ".fast_text.decode"))]
#[inline(never)]
fn decode(words: &[u32], bytes: &mut [u8]) -> bool {
    let n = words.len().min(bytes.len());
    let mut errors: u32 = 0;
    #[cfg(feature = "rp2350")]
    let done = decode_quads(&words[..n], &mut bytes[..n], &mut errors);
    #[cfg(feature = "rp2040")]
    let done = 0;
    for (b, &w) in bytes[done..n].iter_mut().zip(&words[done..n]) {
        *b = !w as u8;
        errors |= u32::from(bus::PARITY_BAD[(w & u32::from(bus::WORD_MASK)) as usize]);
    }
    errors == 0
}

/// Keeps in `bad` the position of the first word with bad parity, where
/// `words` starts at position `base` of the transfer.
#[cold]
#[inline(never)]
fn note_bad(bad: &mut Option<usize>, base: usize, words: &[u32]) {
    if bad.is_none() {
        *bad = words
            .iter()
            .position(|&w| !bus::parity_ok(w as u16))
            .map(|i| base + i);
    }
}

/// Decodes whole groups of four words: their parity failures collect from
/// a 0/1 table with a bitwise OR and their low bytes go out as one word,
/// about 21 instructions for four bytes, so decoding keeps pace with the
/// bus. Returns the number of bytes decoded.
#[cfg(feature = "rp2350")]
#[unsafe(link_section = ".fast_text.decode_quads")]
#[inline(never)]
fn decode_quads(words: &[u32], bytes: &mut [u8], errors: &mut u32) -> usize {
    let quads = words.len().min(bytes.len()) / 4;
    if quads == 0 {
        return 0;
    }
    let mut src = words.as_ptr();
    let mut dst = bytes.as_mut_ptr().cast::<u32>();
    let mut count = quads;
    let mut err = *errors;
    // SAFETY: reads 4 * quads words from `words` and writes 4 * quads bytes
    // to `bytes`, both within their lengths; the output is written as
    // words, which Armv8-M allows unaligned.
    unsafe {
        core::arch::asm!(
            "2:",
            "ldmia {src}!, {{r2, r3, r4, r5}}",
            "ubfx {t}, r2, #0, #9",
            "ldrb {t}, [{tab}, {t}]",
            "orr {err}, {err}, {t}",
            "ubfx {t}, r3, #0, #9",
            "ldrb {t}, [{tab}, {t}]",
            "orr {err}, {err}, {t}",
            "ubfx {t}, r4, #0, #9",
            "ldrb {t}, [{tab}, {t}]",
            "orr {err}, {err}, {t}",
            "ubfx {t}, r5, #0, #9",
            "ldrb {t}, [{tab}, {t}]",
            "orr {err}, {err}, {t}",
            "uxtb r2, r2",
            "bfi r2, r3, #8, #8",
            "bfi r2, r4, #16, #8",
            "orr r2, r2, r5, lsl #24",
            "mvn r2, r2",
            "str r2, [{dst}], #4",
            "subs {count}, {count}, #1",
            "bne 2b",
            src = inout(reg) src,
            dst = inout(reg) dst,
            count = inout(reg) count,
            err = inout(reg) err,
            tab = in(reg) bus::PARITY_BAD.as_ptr(),
            t = out(reg) _,
            out("r2") _,
            out("r3") _,
            out("r4") _,
            out("r5") _,
            options(nostack),
        );
    }
    let _ = (src, dst, count);
    *errors = err;
    quads * 4
}

fn to_initiator(phase: Phase) -> bool {
    matches!(phase, Phase::DataIn | Phase::Status | Phase::MessageIn)
}

/// Starts a state machine at the top of its program with empty FIFOs.
fn start<'d, const SM: usize>(sm: &mut StateMachine<'d, PIO0, SM>, cfg: &Config<'d, PIO0>) {
    sm.set_enable(false);
    sm.clear_fifos();
    sm.restart();
    sm.set_config(cfg);
    sm.set_enable(true);
}

async fn until(mut done: impl FnMut() -> bool) {
    while !done() {
        yield_now().await;
    }
}

/// RST reads asserted again after the glitch filter time (TGT-31).
/// A selection answered while the main loop runs a step (PLT-161b): while
/// a step runs, the selection state machine and PIO0 interrupt line 1
/// stay armed; the interrupt checks the selection as `respond` does and
/// asserts BSY at once, so a step that waits on the card (an SD card may
/// stay busy 250 ms, 500 ms for SDXC) cannot let the host's selection
/// time out. The main loop takes the connection on after the step.
mod early {
    use core::sync::atomic::{AtomicU32, Ordering};

    use embassy_rp::interrupt;
    use embassy_rp::pac;

    use super::pins;

    /// What the interrupt needs, written while the interrupt is off.
    #[derive(Clone, Copy)]
    pub(super) struct Armed {
        pub ids: u8,
        pub delay_cycles: u32,
        pub cycles_100ns: u32,
        pub late: bool,
        pub parity: bool,
    }

    pub(super) static mut ARMED: Armed = Armed {
        ids: 0,
        delay_cycles: 0,
        cycles_100ns: 1,
        late: false,
        parity: false,
    };
    /// Bit 31: answered; bit 16: ATN; bits 0-7: the selection data.
    pub(super) static HIT: AtomicU32 = AtomicU32::new(0);
    /// Selections answered by the interrupt since start-up, for the debug
    /// probe; only the interrupt writes it.
    #[unsafe(no_mangle)]
    pub static SPORK_EARLY_ANSWERS: AtomicU32 = AtomicU32::new(0);

    pub(super) const SEL_SM: usize = 2;

    /// Sets `bits` of the peripheral register at `reg` through its atomic
    /// set alias (+0x2000), or clears them through the clear alias
    /// (+0x3000): core 1 shares the PIO block.
    fn atomic(reg: *mut u32, bits: u32, set: bool) {
        let alias = reg as usize + if set { 0x2000 } else { 0x3000 };
        // SAFETY: every RP2040 and RP2350 peripheral register has these
        // aliases; a write changes only `bits`.
        unsafe { core::ptr::with_exposed_provenance_mut::<u32>(alias).write_volatile(bits) };
    }
    const INTE_RXNEMPTY: u32 = 1 << SEL_SM;

    pub(super) fn enable(on: bool) {
        atomic(pac::PIO0.irqs(1).inte().as_ptr().cast(), INTE_RXNEMPTY, on);
    }

    fn input() -> u32 {
        pac::SIO.gpio_in(0).read()
    }

    /// The first part of `respond`: REQ, MSG and I/O driven released,
    /// then BSY asserted.
    fn assert_bsy() {
        let sm = pac::PIO0.sm(0);
        // SM0 pauses through the atomic clear and set aliases of CTRL: the
        // WiFi driver on core 1 starts and stops SM3 of this block at any
        // time, and a read-modify-write here could undo that.
        let ctrl = pac::PIO0.ctrl();
        let enabled = ctrl.read().sm_enable() & 1 != 0;
        atomic(ctrl.as_ptr().cast(), 1, false);
        let pincfg = sm.pinctrl().read();
        let execcfg = sm.execctrl().read();
        sm.execctrl().modify(|w| w.set_out_sticky(false));
        sm.pinctrl().write(|w| {
            w.set_set_base(pins::OREQ_IREQ);
            w.set_set_count(1);
        });
        // SET PINS, 1 and SET PINDIRS, 1: REQ released and driven. The
        // digits group as the instruction's fields.
        #[allow(clippy::unusual_byte_groupings)]
        {
            sm.instr().write(|w| w.set_instr(0b11100_000_000_00001));
            sm.instr().write(|w| w.set_instr(0b11100_000_100_00001));
        }
        sm.pinctrl().write_value(pincfg);
        sm.execctrl().write_value(execcfg);
        if enabled {
            atomic(ctrl.as_ptr().cast(), 1, true);
        }
        let lines = 1u32 << pins::OMSG_IBSY | 1u32 << pins::OIO_IIO;
        pac::SIO.gpio_out(0).value_set().write_value(lines);
        pac::SIO.gpio_oe(0).value_set().write_value(lines);
        pac::SIO
            .gpio_out(0)
            .value_clr()
            .write_value(1u32 << pins::OBSY);
    }

    #[interrupt]
    fn PIO0_IRQ_1() {
        let pio = pac::PIO0;
        // SAFETY: written only while this interrupt is disabled.
        let a = unsafe { ARMED };
        while pio.fstat().read().rxempty() & (1 << SEL_SM) == 0 {
            let word = pio.rxf(SEL_SM).read();
            let data = scsi_core::bus::byte_of(word as u16);
            let ours = data & a.ids;
            // Only what `Selection::decode` takes as one of these IDs;
            // anything else waits for the main loop.
            if ours.count_ones() != 1 || data.count_ones() > 2 {
                continue;
            }
            let target = ours.trailing_zeros() as u8;
            if a.delay_cycles > 0 {
                crate::spin::cycles(a.delay_cycles);
            }
            let now = input();
            let sel = now & (1 << pins::OCD_ISEL) == 0;
            if !a.late && !scsi_target::selection_valid(sel, (now & 0x1FF) as u16, target, a.parity)
            {
                continue;
            }
            assert_bsy();
            crate::spin::cycles(a.cycles_100ns);
            let atn = input() & (1 << pins::IATN_IMSG) == 0;
            HIT.store(
                1 << 31 | u32::from(atn) << 16 | u32::from(data),
                Ordering::Relaxed,
            );
            SPORK_EARLY_ANSWERS.store(
                SPORK_EARLY_ANSWERS.load(Ordering::Relaxed).wrapping_add(1),
                Ordering::Relaxed,
            );
            enable(false);
            return;
        }
    }
}

/// SEL and RST as the free bus shows them: GPIO 18 and GPIO 21.
const SEL_GPIO: usize = 18;
const RST_GPIO: usize = 21;

/// Whether GPIO `pin` rose (its active-low line was released) since the
/// last call: the GPIO block latches edges in its raw interrupt status
/// whether or not the interrupt is enabled; the EDGE_HIGH bit is read and
/// cleared. The RST wait uses EDGE_LOW, which stays untouched.
fn released_since_last_look(pin: usize) -> bool {
    let intr = embassy_rp::pac::IO_BANK0.intr(pin / 8);
    let bit = 1u32 << (4 * (pin % 8) + 3);
    let rose = intr.read().0 & bit != 0;
    if rose {
        intr.write_value(embassy_rp::pac::io::regs::Int(bit));
    }
    rose
}

fn rst_filtered(rst: &Flex<'_>, filter_cycles: u32) -> bool {
    crate::spin::cycles(filter_cycles);
    rst.is_low()
}

/// Completes when a bus reset is seen: on a falling edge of RST with
/// `edge`, otherwise while RST is asserted.
async fn rst_asserted(rst: &mut Option<Flex<'_>>, edge: bool, filter_cycles: u32) {
    let Some(rst) = rst else {
        return core::future::pending().await;
    };
    loop {
        if edge {
            rst.wait_for_falling_edge().await;
        } else {
            rst.wait_for_low().await;
        }
        if rst_filtered(rst, filter_cycles) {
            return;
        }
    }
}

/// Runs `fut` until it completes, RST is asserted, or [`NO_PROGRESS`]
/// passes (TGT-29, TGT-30).
async fn guarded<F: Future>(
    fut: F,
    rst: &mut Option<Flex<'_>>,
    filter_cycles: u32,
) -> Result<F::Output, BusError> {
    match select3(
        fut,
        rst_asserted(rst, false, filter_cycles),
        Timer::after(NO_PROGRESS),
    )
    .await
    {
        Either3::First(v) => Ok(v),
        Either3::Second(()) => Err(BusError::Reset),
        Either3::Third(()) => Err(BusError::Timeout),
    }
}
