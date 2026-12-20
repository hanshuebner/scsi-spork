//! The SD card in 4-bit SDIO mode (PLT-050): CLK from the board's PWM slice, the
//! command and data state machines of `spork_pio::sd` on PIO1, and three
//! DMA channels for data blocks, their CRCs and the receiver's block
//! counts. Implements `spork_sd::SdBus`; the protocol is in `spork_sd`.
//!
//! The driver polls: every call finishes its transfer before it returns,
//! so it also makes progress under `embassy_futures::block_on`. Block
//! reads yield while their DMA runs.

use core::sync::atomic::{Ordering, compiler_fence};

use embassy_rp::Peri;
use embassy_rp::gpio::{Level, Pull};
use embassy_rp::pac;
use embassy_rp::pac::dma::vals::{DataSize, TreqSel};
use embassy_rp::peripherals::{DMA_CH2, DMA_CH3, DMA_CH4, PIO1};
use embassy_rp::pio::{
    Common, Config, Direction, FifoJoin, Pin, Pio, ShiftConfig, ShiftDirection, StateMachine,
};
use embassy_rp::pwm::{self, Pwm};
use embassy_time::{Duration, Instant, Timer};
use fixed::FixedU32;
use spork_pio::sd;
use spork_pio::{Shift, SmProgram};
use spork_sd::card::{BusError, SdBus};
use spork_sd::cmd::Resp;
use spork_sd::crc::crc16x4;

/// DMA channels: data words of a block, its two CRC words, and the block
/// counts for the receiver.
const DATA: usize = 2;
const CRC: usize = 3;
const COUNT: usize = 4;

/// Set over the debug probe, makes every command time out as with an
/// empty slot: card removal for tests on the rig (the symbol keeps its
/// name).
#[unsafe(no_mangle)]
pub static SPORK_SD_FAIL: portable_atomic::AtomicU32 = portable_atomic::AtomicU32::new(0);

/// The address one past the last byte of the running block read whose
/// block passed its CRC check, for sending the start of a disk read while
/// the rest still arrives (DSK-99b, `ImageStore::read_progress`).
pub static READ_MARK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Most blocks one call moves.
pub const MAX_BLOCKS: usize = 256;

#[cfg_attr(feature = "rp2040", unsafe(link_section = ".scratch_data"))]
static mut CRCS: [u32; 2 * MAX_BLOCKS] = [0; 2 * MAX_BLOCKS];
static mut COUNT_WORD: u32 = 0;
/// The words around the data of the block being written: the sender's
/// count and the lead before it, the CRC after it. DMA sends header, data
/// and CRC as one chain: the card's clock runs on, so the stream must not
/// pause.
static mut TX_HEAD: [u32; 2] = [0; 2];
static mut TX_CRC: [u32; 2] = [0; 2];

use crate::board::current::sd as board;

/// The PWM slice that drives CLK.
const SLICE: usize = board::PWM_SLICE;

const CMD_SM: usize = 0;
const RX_SM: usize = 1;
const TX_SM: usize = 2;

/// A command and its response take at most this long, even at 100 kHz.
const COMMAND_TIMEOUT: Duration = Duration::from_millis(10);
/// Read access time limit (SDHC: 100 ms), per block.
const READ_TIMEOUT: Duration = Duration::from_millis(100);
/// Busy limit after a written block or a stop command (SDXC: 500 ms).
const BUSY_TIMEOUT: Duration = Duration::from_millis(500);

pub struct SdPins<'d> {
    pub clk: Peri<'d, board::Clk>,
    pub cmd: Peri<'d, board::Cmd>,
    pub d0: Peri<'d, board::D0>,
    pub d1: Peri<'d, board::D1>,
    pub d2: Peri<'d, board::D2>,
    pub d3: Peri<'d, board::D3>,
}

pub struct Sdio<'d> {
    _common: Common<'d, PIO1>,
    cmd: StateMachine<'d, PIO1, 0>,
    rx: StateMachine<'d, PIO1, 1>,
    tx: StateMachine<'d, PIO1, 2>,
    cmd_cfg: Config<'d, PIO1>,
    rx_cfg: Config<'d, PIO1>,
    tx_cfg: Config<'d, PIO1>,
    rx_origin: u8,
    /// The waits before a sample in the command and receive programs:
    /// their addresses and code, for the delay of each speed.
    sample_waits: [Option<(u8, u16)>; 6],
    /// The waits before a line changes in the command and send programs.
    change_waits: [Option<(u8, u16)>; 6],
    pwm: Pwm<'d>,
    _pins: [Pin<'d, PIO1>; 5],
    sys_hz: u32,
    divider: u32,
    /// System clock cycles per CLK period.
    period: u32,
    /// The first answer that failed its checks: command index, the 48
    /// bits and the milliseconds since reset (PLT-057).
    pub wrong: Option<(u8, [u8; 6], u32)>,
    _dma: (Peri<'d, DMA_CH2>, Peri<'d, DMA_CH3>, Peri<'d, DMA_CH4>),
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

/// The state machine configuration of `p`, with its pins among `pins`
/// (CMD, DAT0–3) and its load address.
fn configure<'d>(
    common: &mut Common<'d, PIO1>,
    p: &SmProgram,
    pins: &[Pin<'d, PIO1>; 5],
) -> (Config<'d, PIO1>, u8) {
    let loaded = common.load_program(&p.program);
    let mut cfg = Config::default();
    cfg.use_program(&loaded, &[]);
    let at = |gpio: u8| usize::from(gpio - sd::CMD);
    if let Some((base, count)) = p.out_pins {
        let refs: [&Pin<'d, PIO1>; 5] = core::array::from_fn(|i| &pins[i]);
        cfg.set_out_pins(&refs[at(base)..at(base) + usize::from(count)]);
    }
    if let Some((base, count)) = p.set_pins {
        let refs: [&Pin<'d, PIO1>; 5] = core::array::from_fn(|i| &pins[i]);
        cfg.set_set_pins(&refs[at(base)..at(base) + usize::from(count)]);
    }
    let refs: [&Pin<'d, PIO1>; 5] = core::array::from_fn(|i| &pins[i]);
    cfg.set_in_pins(&refs[at(p.in_base)..]);
    if let Some(pin) = p.jmp_pin {
        cfg.set_jmp_pin(&pins[at(pin)]);
    }
    cfg.shift_in = shift(p.shift_in);
    cfg.shift_out = shift(p.shift_out);
    if p.join_tx {
        cfg.fifo_join = FifoJoin::TxOnly;
    }
    (cfg, loaded.origin)
}

fn pio() -> pac::pio::Pio {
    pac::PIO1
}

/// `jmp addr`.
const fn jmp(addr: u8) -> u16 {
    addr as u16
}

fn dat0_high() -> bool {
    pac::SIO.gpio_in(0).read() & 1 << sd::DAT0 != 0
}

/// Programs channel `ch` for `count` words from `from` to `to`, paced by
/// `treq`, with byte swapping and chaining to `chain`, and starts it when
/// `start`.
#[allow(clippy::too_many_arguments)]
fn dma_setup(
    ch: usize,
    from: u32,
    to: u32,
    count: usize,
    incr_read: bool,
    incr_write: bool,
    treq: TreqSel,
    bswap: bool,
    chain: usize,
    start: bool,
) {
    let p = pac::DMA.ch(ch);
    p.read_addr().write_value(from);
    p.write_addr().write_value(to);
    #[cfg(feature = "rp2040")]
    p.trans_count().write(|w| *w = count as u32);
    #[cfg(feature = "rp2350")]
    p.trans_count().write(|w| {
        w.set_mode(0.into());
        w.set_count(count as u32);
    });
    compiler_fence(Ordering::SeqCst);
    let ctrl = |w: &mut pac::dma::regs::CtrlTrig| {
        w.set_treq_sel(treq);
        w.set_data_size(DataSize::SIZE_WORD);
        w.set_incr_read(incr_read);
        w.set_incr_write(incr_write);
        w.set_bswap(bswap);
        w.set_chain_to(chain as u8);
        // The card's clock runs on its own: a block's words go before
        // those of other channels (WiFi on channel 5), so the FIFO does not
        // run dry mid-block.
        w.set_high_priority(true);
        w.set_en(true);
    };
    if start {
        p.ctrl_trig().write(ctrl);
    } else {
        p.al1_ctrl().write(|w| {
            let mut c = pac::dma::regs::CtrlTrig(0);
            ctrl(&mut c);
            *w = c.0;
        });
    }
    compiler_fence(Ordering::SeqCst);
}

fn dma_busy(ch: usize) -> bool {
    pac::DMA.ch(ch).ctrl_trig().read().busy()
}

fn dma_abort(mask: u16) {
    pac::DMA.chan_abort().write(|w| w.set_chan_abort(mask));
    while (0..16).any(|ch| mask & 1 << ch != 0 && dma_busy(ch)) {}
}

fn treq_tx(sm: usize) -> TreqSel {
    TreqSel::from(8 + sm as u8)
}

fn treq_rx(sm: usize) -> TreqSel {
    TreqSel::from(12 + sm as u8)
}

fn timed_out(deadline: Instant) -> bool {
    Instant::now() > deadline
}

impl<'d> Sdio<'d> {
    pub fn new(
        pio: Pio<'d, PIO1>,
        slice: Peri<'d, board::Pwm>,
        p: SdPins<'d>,
        dma: (Peri<'d, DMA_CH2>, Peri<'d, DMA_CH3>, Peri<'d, DMA_CH4>),
    ) -> Self {
        let Pio {
            mut common,
            sm0: mut cmd,
            sm1: rx,
            sm2: mut tx,
            ..
        } = pio;
        let mut pins = [
            common.make_pio_pin(p.cmd),
            common.make_pio_pin(p.d0),
            common.make_pio_pin(p.d1),
            common.make_pio_pin(p.d2),
            common.make_pio_pin(p.d3),
        ];
        for pin in pins.iter_mut() {
            pin.set_pull(Pull::Up);
        }
        let mask = 0x1F << sd::CMD;
        common.set_input_sync_bypass(mask, mask);
        let (cmd_cfg, cmd_origin) = configure(&mut common, &sd::cmd(), &pins);
        let (rx_cfg, rx_origin) = configure(&mut common, &sd::data_rx(), &pins);
        let (tx_cfg, tx_origin) = configure(&mut common, &sd::data_tx(), &pins);
        let mut sample_waits = [None; 6];
        let waits = [(cmd_origin, sd::cmd()), (rx_origin, sd::data_rx())]
            .into_iter()
            .flat_map(|(origin, p)| sd::sample_waits(&p).map(|w| w.map(|(i, c)| (origin + i, c))));
        for (slot, w) in sample_waits.iter_mut().zip(waits) {
            *slot = w;
        }
        let mut change_waits = [None; 6];
        let waits = [(cmd_origin, sd::cmd()), (tx_origin, sd::data_tx())]
            .into_iter()
            .flat_map(|(origin, p)| sd::clk_waits(&p, 0).map(|w| w.map(|(i, c)| (origin + i, c))));
        for (slot, w) in change_waits.iter_mut().zip(waits) {
            *slot = w;
        }
        cmd.set_config(&cmd_cfg);
        tx.set_config(&tx_cfg);
        {
            let [c, d0, d1, d2, d3] = &pins;
            cmd.set_pins(Level::High, &[c]);
            cmd.set_pin_dirs(Direction::In, &[c]);
            tx.set_pins(Level::High, &[d0, d1, d2, d3]);
            tx.set_pin_dirs(Direction::In, &[d0, d1, d2, d3]);
        }
        let pwm = board::pwm(slice, p.clk);
        // The state machines follow CLK through its pad input. Fast edges
        // and 8 mA keep CLK, CMD and DAT clean at 25 MHz.
        // OQ-PLT-25 experiment, never released: SPORK_SD_PADS=slow4 for
        // slow edges at 4 mA.
        let gentle = option_env!("SPORK_SD_PADS").is_some();
        for gpio in sd::CLK..=sd::DAT0 + 3 {
            pac::PADS_BANK0.gpio(usize::from(gpio)).modify(|w| {
                w.set_ie(true);
                w.set_slewfast(!gentle);
                w.set_drive(if gentle {
                    pac::pads::vals::Drive::_4M_A
                } else {
                    pac::pads::vals::Drive::_8M_A
                });
            });
        }
        let mut sdio = Sdio {
            _common: common,
            cmd,
            rx,
            tx,
            cmd_cfg,
            rx_cfg,
            tx_cfg,
            rx_origin,
            sample_waits,
            change_waits,
            pwm,
            _pins: pins,
            sys_hz: embassy_rp::clocks::clk_sys_freq(),
            divider: 1,
            period: 1,
            wrong: None,
            _dma: dma,
        };
        // The DMA goes first in the bus fabric, so the cores' accesses
        // (core 1 copying WiFi data, core 0's loops) do not delay the SD
        // card's FIFOs, which its free-running clock drains and fills.
        pac::BUSCTRL.bus_priority().write(|w| {
            w.set_dma_r(true);
            w.set_dma_w(true);
        });
        sdio.set_clock(spork_sd::card::IDENT_HZ, false);
        sdio.cmd.set_enable(true);
        sdio.tx.set_enable(true);
        sdio
    }

    /// The clock divider of all three state machines, restarted half a
    /// state machine cycle (and the few cycles of the poll below) after
    /// CLK's rising edge: the state machines' cycles, and with them the
    /// receive loops' samples, fall that long after CLK's edges (PLT-050).
    /// At 400 kHz a bit is sampled 250 to 350 ns after the falling edge,
    /// past the card's output delay of up to 50 ns in identification mode.
    fn apply_divider(&mut self) {
        let d = FixedU32::from_num(self.divider);
        self.cmd_cfg.clock_divider = d;
        self.rx_cfg.clock_divider = d;
        self.tx_cfg.clock_divider = d;
        for sm in [CMD_SM, RX_SM, TX_SM] {
            pio().sm(sm).clkdiv().write(|w| {
                w.set_int(self.divider as u16);
                w.set_frac(0);
            });
        }
        // The slice takes a new period at its next wrap.
        let wrap = pac::pwm::regs::Intr(1 << SLICE);
        pac::PWM.intr().write_value(wrap);
        while pac::PWM.intr().read().0 & wrap.0 == 0 {}
        let half = (self.divider / 2) as u16;
        let ctr = pac::PWM.ch(SLICE).ctr();
        cortex_m::interrupt::free(|_| {
            while ctr.read().ctr().wrapping_sub(half) >= 16 {}
            pio().ctrl().modify(|w| w.set_clkdiv_restart(0b111));
        });
    }

    /// Puts the command state machine back at its start, CMD released.
    fn reset_cmd(&mut self) {
        self.cmd.set_enable(false);
        self.cmd.restart();
        self.cmd.clear_fifos();
        // SAFETY: a jump to the program's own start.
        unsafe {
            self.cmd.exec_instr(jmp(self.cmd_cfg_origin()));
            // set pindirs, 0
            self.cmd.exec_instr(0xE080);
        }
        self.cmd.set_enable(true);
    }

    fn cmd_cfg_origin(&self) -> u8 {
        self.cmd_cfg.get_exec().wrap_bottom
    }

    fn reset_tx(&mut self) {
        self.tx.set_enable(false);
        self.tx.restart();
        self.tx.clear_fifos();
        let start = self.tx_cfg.get_exec().wrap_bottom;
        // SAFETY: a jump to the program's start; `set pindirs, 0` releases
        // DAT0–3.
        unsafe {
            self.tx.exec_instr(jmp(start));
            self.tx.exec_instr(0xE080);
        }
        self.tx.set_enable(true);
    }

    /// Leaves the bus ready for the firmware update's installer (PLT-115),
    /// which reads blocks by itself from RAM: no DMA, the transmitter
    /// stopped with DAT0–3 released, the clock at 10 MHz, the receiver
    /// waiting for the count of a data block.
    pub fn prepare_installer(&mut self) {
        dma_abort(1 << DATA | 1 << CRC | 1 << COUNT);
        self.reset_tx();
        self.tx.set_enable(false);
        // The installer takes each word from the FIFO with the CPU: at
        // 10 MHz a word arrives every 800 ns.
        self.set_clock(10_000_000, false);
        self.start_rx(false);
    }

    /// Starts the receiver for data blocks or for a CRC status token.
    fn start_rx(&mut self, status: bool) {
        self.rx.set_enable(false);
        let entry = self.rx_origin
            + if status {
                sd::RX_STATUS_ENTRY
            } else {
                sd::RX_DATA_ENTRY
            };
        let mut exec = self.rx_cfg.get_exec();
        exec.wrap_bottom = entry;
        // SAFETY: only the wrap bottom changes, to an entry of the program.
        unsafe { self.rx_cfg.set_exec(exec) };
        self.rx.set_config(&self.rx_cfg);
        self.rx.restart();
        self.rx.clear_fifos();
        // Clear IRQ 0 of an earlier block.
        pio().irq().write(|w| w.set_irq(1));
        // SAFETY: a jump to an entry of the program.
        unsafe { self.rx.exec_instr(jmp(entry)) };
        self.rx.set_enable(true);
    }

    fn stop_rx(&mut self) {
        self.rx.set_enable(false);
    }

    fn push(&mut self, sm: usize, w: u32, deadline: Instant) -> Result<(), BusError> {
        while pio().fstat().read().txfull() & 1 << sm != 0 {
            if timed_out(deadline) {
                return Err(BusError::Timeout);
            }
        }
        pio().txf(sm).write_value(w);
        Ok(())
    }

    fn pull(&mut self, sm: usize, deadline: Instant) -> Result<u32, BusError> {
        while pio().fstat().read().rxempty() & 1 << sm != 0 {
            if timed_out(deadline) {
                return Err(BusError::Timeout);
            }
        }
        Ok(pio().rxf(sm).read())
    }

    fn wait_not_busy(&mut self) -> Result<(), BusError> {
        let deadline = Instant::now() + BUSY_TIMEOUT;
        while !dat0_high() {
            if timed_out(deadline) {
                return Err(BusError::Busy);
            }
        }
        Ok(())
    }

    async fn wait_not_busy_yielding(&mut self) -> Result<(), BusError> {
        let deadline = Instant::now() + BUSY_TIMEOUT;
        while !dat0_high() {
            if timed_out(deadline) {
                defmt::debug!("SD write: busy timeout");
                return Err(BusError::Busy);
            }
            embassy_futures::yield_now().await;
        }
        Ok(())
    }

    fn command_sync(
        &mut self,
        frame: &[u8; 6],
        resp: Resp,
        out: &mut [u8; 17],
    ) -> Result<(), BusError> {
        let r = self.command_inner(frame, resp, out);
        if r.is_err() {
            let levels = pac::SIO.gpio_in(0).read();
            let mut toggles = 0;
            let mut last = levels & 1 << sd::CLK;
            for _ in 0..1000 {
                let now = pac::SIO.gpio_in(0).read() & 1 << sd::CLK;
                toggles += u32::from(now != last);
                last = now;
            }
            defmt::debug!(
                "SD CMD{} timeout: pc {} (origin {}), CLK/CMD/DAT0 {}/{}/{}, {} CLK edges in 1000 reads, divider {}",
                frame[0] & 0x3F,
                pio().sm(CMD_SM).addr().read().addr(),
                self.cmd_cfg_origin(),
                (levels >> sd::CLK) & 1,
                (levels >> sd::CMD) & 1,
                (levels >> sd::DAT0) & 1,
                toggles,
                self.divider
            );
            self.reset_cmd();
        }
        r
    }

    fn command_inner(
        &mut self,
        frame: &[u8; 6],
        resp: Resp,
        out: &mut [u8; 17],
    ) -> Result<(), BusError> {
        if SPORK_SD_FAIL.load(Ordering::Relaxed) != 0 {
            let deadline = Instant::now() + COMMAND_TIMEOUT;
            while !timed_out(deadline) {}
            return Err(BusError::Timeout);
        }
        let bits = resp.bits();
        // N_CC and N_RC: at least 8 clocks after the command or response
        // before (PLT-051). 24, the length this wait has had since the
        // card clock dropped to 25 MHz (OQ-PLT-25): with 8, a write was
        // rejected once on the rig (2026-12-14), after about 20 clean runs.
        crate::spin::cycles(24 * self.period);
        let deadline = Instant::now() + COMMAND_TIMEOUT;
        while pio().fstat().read().rxempty() & 1 << CMD_SM == 0 {
            pio().rxf(CMD_SM).read();
        }
        // Both words go into the FIFO while the state machine is stopped at
        // the start of the program, so the frame goes out without a pause
        // between them, whatever delays the CPU (on the RP2040, code
        // fetches through the XIP cache).
        self.cmd.set_enable(false);
        let pushed = sd::cmd_words(frame, bits)
            .into_iter()
            .try_for_each(|w| self.push(CMD_SM, w, deadline));
        self.cmd.set_enable(true);
        pushed?;
        if bits == 0 {
            // Done when the machine stalls on the next command.
            while pio().fstat().read().txempty() & 1 << CMD_SM == 0 {
                if timed_out(deadline) {
                    return Err(BusError::Timeout);
                }
            }
            pio().fdebug().write(|w| w.set_txstall(1 << CMD_SM));
            while pio().fdebug().read().txstall() & 1 << CMD_SM == 0 {
                if timed_out(deadline) {
                    return Err(BusError::Timeout);
                }
            }
            return Ok(());
        }
        let mut words = [0u32; 5];
        let n = (bits - 1).div_ceil(32);
        for w in words.iter_mut().take(n) {
            *w = self.pull(CMD_SM, deadline)?;
        }
        sd::cmd_response(&words[..n], bits, out);
        Ok(())
    }

    /// Reads blocks; yields while DMA receives them, so other work of the
    /// task (the bus sending the previous piece) runs meanwhile.
    async fn read_blocks(
        &mut self,
        frame: &[u8; 6],
        out: &mut [u8; 17],
        buf: &mut [u8],
        block: usize,
        stop: Option<(&[u8; 6], &mut [u8; 17])>,
    ) -> Result<(), BusError> {
        let blocks = buf.len() / block;
        assert!(blocks <= MAX_BLOCKS && block % 4 == 0 && buf.len() == blocks * block);
        let crcs = (&raw mut CRCS).cast::<u32>();
        self.start_rx(false);
        // SAFETY: the count word is only read by DMA while this call runs.
        unsafe { COUNT_WORD = sd::block_nibbles(block) - 1 };
        let rxf = pio().rxf(RX_SM).as_ptr() as u32;
        let txf = pio().txf(RX_SM).as_ptr() as u32;
        dma_setup(
            COUNT,
            (&raw const COUNT_WORD) as u32,
            txf,
            blocks,
            false,
            false,
            treq_tx(RX_SM),
            false,
            COUNT,
            true,
        );
        dma_setup(
            CRC,
            rxf,
            crcs as u32,
            2,
            false,
            true,
            treq_rx(RX_SM),
            true,
            DATA,
            false,
        );
        dma_setup(
            DATA,
            rxf,
            buf.as_mut_ptr() as u32,
            block / 4,
            false,
            true,
            treq_rx(RX_SM),
            true,
            CRC,
            true,
        );

        // A block is complete once its two CRC words are in; blocks are
        // checked as they complete, while later ones arrive.
        let crc_ok = |i: usize, data: &[u8]| {
            // SAFETY: DMA has written block `i`'s CRC words.
            let (hi, lo) = unsafe {
                (
                    crcs.add(2 * i).read_volatile(),
                    crcs.add(2 * i + 1).read_volatile(),
                )
            };
            let mut bytes = [0u8; 8];
            bytes[..4].copy_from_slice(&hi.to_le_bytes());
            bytes[4..].copy_from_slice(&lo.to_le_bytes());
            crc16x4(data) == u64::from_be_bytes(bytes)
        };
        let mut checked = 0;
        let mut crc_failed = false;
        let z = crate::profile::zone(crate::profile::Zone::CardCommand);
        let mut r = self.command_sync(frame, Resp::Short, out);
        z.end();
        if r.is_ok() {
            let deadline = Instant::now() + READ_TIMEOUT * (blocks as u32).min(10);
            let mut first = Some(crate::profile::zone(crate::profile::Zone::CardFirst));
            loop {
                let done = (pac::DMA.ch(CRC).write_addr().read() - crcs as u32) as usize / 8;
                if done > 0 || pac::DMA.ch(DATA).write_addr().read() != buf.as_ptr() as u32 {
                    if let Some(z) = first.take() {
                        z.end();
                    }
                }
                while checked < done {
                    compiler_fence(Ordering::SeqCst);
                    let _z = crate::profile::zone(crate::profile::Zone::CardCrc);
                    crc_failed |= !crc_ok(checked, &buf[checked * block..(checked + 1) * block]);
                    checked += 1;
                    if !crc_failed {
                        READ_MARK.store(buf.as_ptr() as usize + checked * block, Ordering::Release);
                    }
                }
                if done == blocks {
                    break;
                }
                if timed_out(deadline) {
                    r = Err(BusError::DataTimeout);
                    break;
                }
                let _z = crate::profile::zone(crate::profile::Zone::CardYield);
                embassy_futures::yield_now().await;
            }
        }
        dma_abort(1 << DATA | 1 << CRC | 1 << COUNT);
        self.stop_rx();
        if let Some((f, o)) = stop {
            let _z = crate::profile::zone(crate::profile::Zone::CardStop);
            self.command_sync(f, Resp::Short, o)?;
            self.wait_not_busy()?;
        }
        r?;
        if crc_failed {
            return Err(BusError::DataCrc);
        }
        Ok(())
    }

    /// Writes blocks; yields while the card is busy and while DMA sends a
    /// block, so other work of the task (the bus receiving the next piece)
    /// runs meanwhile.
    async fn write_blocks(
        &mut self,
        start: Option<(&[u8; 6], &mut [u8; 17])>,
        buf: &[u8],
        block: usize,
        stop: Option<(&[u8; 6], &mut [u8; 17])>,
    ) -> Result<(), BusError> {
        assert!(block % 4 == 0 && buf.len() % block == 0);
        if let Some((frame, out)) = start {
            // A new write starts from clean state machines and FIFOs,
            // whatever an earlier failed block left.
            dma_abort(1 << DATA | 1 << CRC | 1 << COUNT);
            self.reset_tx();
            self.stop_rx();
            self.rx.clear_fifos();
            self.command_sync(frame, Resp::Short, out)?;
            let status = u32::from_be_bytes([out[1], out[2], out[3], out[4]]);
            if status & spork_sd::cmd::status::ERRORS != 0 {
                return Err(BusError::StartStatus(status));
            }
        }
        // The receiver stays in status mode for the whole write: after each
        // token it waits for the sender's next IRQ.
        if !buf.is_empty() {
            self.start_rx(true);
        }
        let mut blocks = buf.chunks(block).peekable();
        let mut crc = blocks.peek().map_or(0, |d| crc16x4(d));
        let mut r = Ok(());
        while let Some(data) = blocks.next() {
            match self.write_block(data, crc, blocks.peek().copied()).await {
                Ok(next) => crc = next,
                Err(e) => {
                    r = Err(e);
                    break;
                }
            }
        }
        self.stop_rx();
        if let Some((f, o)) = stop {
            self.command_sync(f, Resp::Short, o)?;
        }
        self.wait_not_busy_yielding().await?;
        r
    }

    /// Sends one block with its CRC `crc` and checks the card's CRC status;
    /// computes the CRC of `next` while DMA sends this one and returns it.
    async fn write_block(
        &mut self,
        data: &[u8],
        crc: u64,
        next: Option<&[u8]>,
    ) -> Result<u64, BusError> {
        self.wait_not_busy_yielding().await?;
        let deadline = Instant::now() + COMMAND_TIMEOUT;
        self.push(RX_SM, 7, deadline)
            .map_err(|_| BusError::NoCrcStatus)?;
        let txf = pio().txf(TX_SM).as_ptr() as u32;
        // SAFETY: DMA reads these words only during this block.
        unsafe {
            TX_HEAD = [sd::tx_count(data.len()), sd::TX_LEAD];
            TX_CRC = [(crc >> 32) as u32, crc as u32];
        }
        dma_setup(
            CRC,
            (&raw const TX_CRC) as u32,
            txf,
            2,
            true,
            false,
            treq_tx(TX_SM),
            false,
            CRC,
            false,
        );
        dma_setup(
            DATA,
            data.as_ptr() as u32,
            txf,
            data.len() / 4,
            true,
            false,
            treq_tx(TX_SM),
            true,
            CRC,
            false,
        );
        dma_setup(
            COUNT,
            (&raw const TX_HEAD) as u32,
            txf,
            2,
            true,
            false,
            treq_tx(TX_SM),
            false,
            DATA,
            true,
        );
        let next_crc = next.map_or(0, crc16x4);
        let mut r = Ok(0);
        while dma_busy(DATA)
            || dma_busy(CRC)
            || pac::DMA.ch(CRC).read_addr().read() != (&raw const TX_CRC) as u32 + 8
        {
            if timed_out(deadline) {
                defmt::debug!("SD write: block DMA timeout");
                r = Err(BusError::DmaTimeout);
                break;
            }
            embassy_futures::yield_now().await;
        }
        if r.is_ok() {
            // The CRC status token follows the block's end bit.
            while pio().fstat().read().rxempty() & 1 << RX_SM != 0 {
                if timed_out(deadline) {
                    defmt::debug!(
                        "SD write: no CRC status; rx pc {} tx pc {} irq {:x}",
                        pio().sm(RX_SM).addr().read().addr(),
                        pio().sm(TX_SM).addr().read().addr(),
                        pio().irq().read().irq()
                    );
                    r = Err(BusError::NoCrcStatus);
                    break;
                }
                embassy_futures::yield_now().await;
            }
            if r.is_ok() {
                r = Ok(pio().rxf(RX_SM).read());
            }
        }
        let word = match r {
            Ok(w) => w,
            Err(e) => {
                dma_abort(1 << COUNT | 1 << DATA | 1 << CRC);
                self.reset_tx();
                return Err(e);
            }
        };
        let bit = |i: u32| (word >> (28 - 4 * i)) & 1;
        let token = (bit(0) << 2 | bit(1) << 1 | bit(2)) as u8;
        if token != 0b010 {
            return Err(BusError::WriteRejected(token));
        }
        Ok(next_crc)
    }
}

/// A number from the build's environment, or `default`.
const fn env_u32(v: Option<&str>, default: u32) -> u32 {
    let Some(v) = v else {
        return default;
    };
    let b = v.as_bytes();
    let mut n = 0;
    let mut i = 0;
    while i < b.len() {
        n = n * 10 + (b[i] - b'0') as u32;
        i += 1;
    }
    n
}

/// High speed's timing for measurements of OQ-PLT-25, never released:
/// `SPORK_SD_HS_CYCLES` system clock cycles per CLK period (at least),
/// `SPORK_SD_HS_HIGH` of them high, the waits before a sample delayed by
/// `SPORK_SD_RX_DELAY` cycles (`spork_pio::sd::sample_waits`; period - 3
/// samples at the next rising edge). Any of them lifts the clock's limit
/// to 50 MHz.
const HS_CYCLES: u32 = env_u32(option_env!("SPORK_SD_HS_CYCLES"), sd::HIGH_SPEED_CYCLES);
const HS_HIGH: u32 = env_u32(option_env!("SPORK_SD_HS_HIGH"), sd::CYCLES_HIGH);
const HS_RX_DELAY: u32 = env_u32(option_env!("SPORK_SD_RX_DELAY"), 1);
/// `SPORK_SD_TX_DELAY`: delay of the waits before a line changes;
/// `SPORK_SD_CLK_BYPASS`: CLK past the input synchronizer in high speed.
const HS_TX_DELAY: u32 = env_u32(option_env!("SPORK_SD_TX_DELAY"), 0);
const HS_CLK_BYPASS: bool = option_env!("SPORK_SD_CLK_BYPASS").is_some();
/// `SPORK_SD_TX_FALLING`: the waits before a line changes wait for CLK
/// low, which moves the changes by half a period.
const HS_TX_FALLING: bool = option_env!("SPORK_SD_TX_FALLING").is_some();
const HS_EXPERIMENT: bool = option_env!("SPORK_SD_HS_CYCLES").is_some()
    || HS_CLK_BYPASS
    || HS_TX_FALLING
    || option_env!("SPORK_SD_HS_HIGH").is_some()
    || option_env!("SPORK_SD_RX_DELAY").is_some();

/// The highest SD clock in High Speed (PLT-054, OQ-PLT-25): at 33.3 MHz
/// some cards fail multi-block reads and writes on the v2 board.
const HIGH_SPEED_MAX_HZ: u32 = if HS_EXPERIMENT {
    50_000_000
} else {
    25_000_000
};

impl SdBus for Sdio<'_> {
    fn set_clock(&mut self, hz: u32, high_speed: bool) -> u32 {
        let hz = if high_speed {
            hz.clamp(1, HIGH_SPEED_MAX_HZ)
        } else {
            hz.max(1)
        };
        // The timing of both modes is described in `spork_pio::sd`.
        let period = self.sys_hz.div_ceil(hz);
        let fast = high_speed && period <= 12;
        let (d, cycles) = if fast {
            (1, period.max(HS_CYCLES))
        } else {
            let d = self.sys_hz.div_ceil(sd::CYCLES_PER_CLOCK * hz);
            (
                d.max((self.sys_hz / 50_000_000).max(1)).min(13_000),
                sd::CYCLES_PER_CLOCK,
            )
        };
        self.divider = d;
        self.period = cycles * d;
        let mut cfg = pwm::Config::default();
        cfg.top = (cycles * d - 1) as u16;
        let high = (if fast { HS_HIGH } else { sd::CYCLES_HIGH } * d) as u16;
        if board::PWM_CHANNEL_B {
            cfg.compare_b = high;
        } else {
            cfg.compare_a = high;
        }
        let delay = if fast { HS_RX_DELAY } else { 1 } as u8;
        for (at, code) in self.sample_waits.iter().flatten() {
            pio()
                .instr_mem(usize::from(*at))
                .write(|w| w.set_instr_mem(sd::with_delay(*code, delay)));
        }
        let delay = if fast { HS_TX_DELAY } else { 0 } as u8;
        let rising = !(fast && HS_TX_FALLING);
        for (at, code) in self.change_waits.iter().flatten() {
            let code = sd::with_polarity(sd::with_delay(*code, delay), rising);
            pio()
                .instr_mem(usize::from(*at))
                .write(|w| w.set_instr_mem(code));
        }
        let clk = 1u32 << sd::CLK;
        pio().input_sync_bypass().modify(|w| {
            if fast && HS_CLK_BYPASS {
                *w |= clk;
            } else {
                *w &= !clk;
            }
        });
        self.pwm.set_config(&cfg);
        self.apply_divider();
        self.sys_hz / (cycles * d)
    }

    async fn delay_ms(&mut self, ms: u32) {
        Timer::after_millis(u64::from(ms)).await;
    }

    fn wrong_answer(&mut self, index: u8, resp: &[u8; 6]) {
        if self.wrong.is_none() {
            self.wrong = Some((index, *resp, Instant::now().as_millis() as u32));
        }
    }

    async fn command(
        &mut self,
        frame: &[u8; 6],
        resp: Resp,
        out: &mut [u8; 17],
    ) -> Result<(), BusError> {
        self.command_sync(frame, resp, out)
    }

    async fn read(
        &mut self,
        frame: &[u8; 6],
        out: &mut [u8; 17],
        buf: &mut [u8],
        block: usize,
        stop: Option<(&[u8; 6], &mut [u8; 17])>,
    ) -> Result<(), BusError> {
        self.read_blocks(frame, out, buf, block, stop).await
    }

    async fn write(
        &mut self,
        start: Option<(&[u8; 6], &mut [u8; 17])>,
        buf: &[u8],
        block: usize,
        stop: Option<(&[u8; 6], &mut [u8; 17])>,
    ) -> Result<(), BusError> {
        self.write_blocks(start, buf, block, stop).await
    }
}
