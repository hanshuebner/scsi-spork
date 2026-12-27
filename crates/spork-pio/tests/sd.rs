//! The SDIO programs against a card model at the pads: CLK from the test
//! (PWM on the board), the card sampling host lines at rising edges and
//! changing its outputs after its output delay.

mod common;

use std::collections::VecDeque;

use pio_sim::{Pio, SmConfig};
use spork_pio::sd::{self, CLK, CMD, DAT0};

const CMD_SM: usize = 0;
const RX_SM: usize = 1;
const TX_SM: usize = 2;
const DAT_MASK: u32 = 0xF << DAT0;

/// When the card changes its outputs, in system clock cycles.
#[derive(Clone, Copy)]
enum Launch {
    /// High speed: after the rising edge.
    AfterRising(u64),
    /// Default speed: after the falling edge.
    AfterFalling(u64),
}

/// High speed's CLK and sample timing in system clock cycles: the period,
/// its high part and the delay of the waits before a sample.
#[derive(Clone, Copy)]
struct HighSpeed {
    period: u64,
    high: u64,
    rx_delay: u8,
    /// Delay of the waits before a line changes.
    tx_delay: u8,
    /// CLK bypasses the input synchronizer.
    clk_bypass: bool,
    /// The waits before a line changes wait for CLK low.
    tx_falling: bool,
    /// Cycles from CLK's edge at the pin to the state machines' input
    /// (the pad's round trip), with or without the synchronizer.
    lag: u64,
}

const HIGH_SPEED: HighSpeed = HighSpeed {
    period: sd::HIGH_SPEED_CYCLES as u64,
    high: sd::CYCLES_HIGH as u64,
    rx_delay: 1,
    tx_delay: 0,
    clk_bypass: false,
    tx_falling: false,
    lag: 0,
};

/// `p` with its sample waits at `rx`, the waits before a change at `tx`
/// and, with `falling`, those waiting for CLK low.
fn timed_program(
    mut p: spork_pio::SmProgram,
    rx: u8,
    tx: u8,
    falling: bool,
) -> spork_pio::SmProgram {
    let changes = sd::clk_waits(&p, 0);
    for (i, c) in sd::sample_waits(&p).into_iter().flatten() {
        p.program.code[usize::from(i)] = sd::with_delay(c, rx);
    }
    for (i, c) in changes.into_iter().flatten() {
        p.program.code[usize::from(i)] = sd::with_polarity(sd::with_delay(c, tx), !falling);
    }
    p
}

struct Rig {
    pio: Pio,
    divider: u64,
    hs: HighSpeed,
    launch: Launch,
    cycle: u64,
    rx_origin: u8,
    /// Card outputs, one entry per clock; idle high when empty.
    cmd_out: VecDeque<u8>,
    dat_out: VecDeque<u8>,
    cmd_level: u8,
    dat_level: u8,
    /// Host-driven bits and nibbles the card sampled at rising edges.
    cmd_seen: Vec<u8>,
    dat_seen: Vec<u8>,
    host_drove_dat: bool,
    /// Queued for the card once the host releases DAT.
    after_tx: Vec<u8>,
    cfgs: Option<Vec<SmConfig>>,
    /// The host-driven CMD and DAT levels in the last cycle, and the
    /// phases after CLK's rising edge at which they changed.
    driven_before: u32,
    dirs_before: u32,
    change_phases: std::collections::BTreeSet<u64>,
}

impl Rig {
    fn new(divider: u16, launch: Launch) -> Rig {
        Rig::timed(divider, launch, HIGH_SPEED)
    }

    fn timed(divider: u16, launch: Launch, hs: HighSpeed) -> Rig {
        let mut pio = Pio::new();
        let mut cfgs: Vec<SmConfig> = Vec::new();
        let mut rx_origin = 0;
        let (rx, tx, falling) = if divider == 1 {
            (hs.rx_delay, hs.tx_delay, hs.tx_falling)
        } else {
            (1, 0, false)
        };
        let programs = [
            timed_program(sd::cmd(), rx, tx, falling),
            timed_program(sd::data_rx(), rx, tx, falling),
            timed_program(sd::data_tx(), rx, tx, falling),
        ];
        for (i, p) in programs.iter().enumerate() {
            let (l, mut c) = common::load(&mut pio, p);
            if let Some((base, count)) = p.set_pins {
                c.set_base = base;
                c.set_count = count;
            }
            c.clock_divider = divider;
            if i == RX_SM {
                rx_origin = l.origin;
            }
            cfgs.push(c);
        }
        let clk = if divider == 1 && hs.clk_bypass {
            1 << CLK
        } else {
            0
        };
        pio.set_input_sync_bypass(1 << CMD | DAT_MASK | clk);
        // CMD and DAT idle high in the output latches.
        pio.set_pins(1 << CMD | DAT_MASK, true);
        let mut rig = Rig {
            pio,
            divider: u64::from(divider),
            hs,
            launch,
            cycle: 0,
            rx_origin,
            cmd_out: VecDeque::new(),
            dat_out: VecDeque::new(),
            cmd_level: 1,
            dat_level: 0xF,
            cmd_seen: Vec::new(),
            dat_seen: Vec::new(),
            host_drove_dat: false,
            after_tx: Vec::new(),
            cfgs: None,
            driven_before: 0,
            dirs_before: 0,
            change_phases: Default::default(),
        };
        let cmd_origin = rig.pio_origin(&cfgs[CMD_SM]);
        rig.pio.start(CMD_SM, cfgs[CMD_SM], cmd_origin);
        let tx_origin = rig.pio_origin(&cfgs[TX_SM]);
        rig.pio.start(TX_SM, cfgs[TX_SM], tx_origin);
        rig.cfgs = Some(cfgs);
        rig
    }

    fn pio_origin(&self, c: &SmConfig) -> u8 {
        c.wrap_bottom.min(c.wrap_top)
    }

    /// Starts the receiver for data blocks or for the CRC status token.
    fn start_rx(&mut self, status: bool) {
        let mut c = self.cfgs.as_ref().unwrap()[RX_SM];
        let entry = self.rx_origin
            + if status {
                sd::RX_STATUS_ENTRY
            } else {
                sd::RX_DATA_ENTRY
            };
        c.wrap_bottom = entry;
        self.pio.start(RX_SM, c, entry);
    }

    /// High speed at the system clock, default speed divided.
    fn period(&self) -> u64 {
        if self.divider == 1 {
            self.hs.period
        } else {
            u64::from(sd::CYCLES_PER_CLOCK) * self.divider
        }
    }

    fn high(&self) -> u64 {
        if self.divider == 1 {
            self.hs.high
        } else {
            u64::from(sd::CYCLES_HIGH) * self.divider
        }
    }

    fn clk(&self, cycle: u64) -> bool {
        cycle % self.period() < self.high()
    }

    fn external(&self) -> u32 {
        // The state machines see CLK `lag` cycles late; the card on time.
        let lag = if self.divider == 1 { self.hs.lag } else { 0 };
        u32::from(self.cycle >= lag && self.clk(self.cycle - lag)) << CLK
            | u32::from(self.cmd_level) << CMD
            | u32::from(self.dat_level) << DAT0
    }

    fn step(&mut self) {
        let ext = self.external();
        let pads = self.pio.pads(ext);
        let (_, dirs) = self.pio.driven();
        let phase = self.cycle % self.period();
        // Level changes of lines driven before and after: taking a line
        // over or releasing it changes no level on the wire.
        let both = dirs & self.dirs_before & (1 << CMD | DAT_MASK);
        if (pads ^ self.driven_before) & both != 0 {
            self.change_phases.insert(phase);
        }
        self.driven_before = pads;
        self.dirs_before = dirs;
        if phase == 0 {
            // Rising edge: the card samples what the host drives.
            // From the start bit on, as a card reads a command.
            let bit = ((pads >> CMD) & 1) as u8;
            if dirs & 1 << CMD != 0 && (bit == 0 || !self.cmd_seen.is_empty()) {
                self.cmd_seen.push(bit);
            }
            let drives = dirs & DAT_MASK == DAT_MASK;
            if drives {
                self.dat_seen.push(((pads >> DAT0) & 0xF) as u8);
            } else if self.host_drove_dat {
                self.dat_out.extend(self.after_tx.drain(..));
            }
            self.host_drove_dat = drives;
        }
        let launch = match self.launch {
            Launch::AfterRising(d) => phase == d,
            Launch::AfterFalling(d) => phase == self.high() + d,
        };
        if launch {
            self.cmd_level = self.cmd_out.pop_front().unwrap_or(1);
            self.dat_level = self.dat_out.pop_front().unwrap_or(0xF);
        }
        self.pio.step(ext);
        self.cycle += 1;
    }

    fn run_until(&mut self, mut done: impl FnMut(&mut Rig) -> bool) {
        for _ in 0..2_000_000 {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("timed out");
    }
}

fn bits_of(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .flat_map(|&b| (0..8).rev().map(move |i| (b >> i) & 1))
        .collect()
}

fn nibbles_of(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().flat_map(|&b| [b >> 4, b & 0xF]).collect()
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 37 + 11) as u8).collect()
}

fn command_and_response(divider: u16, launch: Launch, response: &[u8]) {
    command_and_response_timed(divider, launch, HIGH_SPEED, response);
}

fn command_and_response_timed(
    divider: u16,
    launch: Launch,
    hs: HighSpeed,
    response: &[u8],
) -> Vec<u64> {
    let mut rig = Rig::timed(divider, launch, hs);
    let frame = [0x48, 0x00, 0x00, 0x01, 0xAA, 0x87];
    for w in sd::cmd_words(&frame, response.len() * 8) {
        rig.pio.push(CMD_SM, w);
    }
    rig.run_until(|r| r.cmd_seen.len() == 48);
    assert_eq!(rig.cmd_seen, bits_of(&frame), "frame on CMD");
    // Two clocks of idle (N_CR), then the response.
    rig.run_until(|r| r.pio.driven().1 & 1 << CMD == 0);
    rig.cmd_out.extend([1, 1]);
    rig.cmd_out.extend(bits_of(response));
    let words = (response.len() * 8 - 1).div_ceil(32);
    let mut got = Vec::new();
    rig.run_until(|r| {
        while let Some(w) = r.pio.pull(CMD_SM) {
            got.push(w);
        }
        got.len() == words
    });
    let mut out = vec![0u8; response.len()];
    sd::cmd_response(&got, response.len() * 8, &mut out);
    assert_eq!(out, response);
    rig.change_phases.into_iter().collect()
}

#[test]
fn plt_050_command_and_short_response_high_speed() {
    command_and_response(
        1,
        Launch::AfterRising(2),
        &[0x08, 0x00, 0x00, 0x01, 0xAA, 0x13],
    );
}

#[test]
fn plt_050_command_and_long_response_high_speed() {
    let mut r = pattern(17);
    r[0] = 0x3F;
    r[16] |= 1;
    command_and_response(1, Launch::AfterRising(2), &r);
}

#[test]
fn plt_051_command_and_response_at_identification_speed() {
    command_and_response(
        75,
        Launch::AfterFalling(2),
        &[0x08, 0x00, 0x00, 0x01, 0xAA, 0x13],
    );
}

#[test]
fn plt_054_command_and_response_default_speed() {
    command_and_response(
        3,
        Launch::AfterFalling(2),
        &[0x08, 0x00, 0x00, 0x01, 0xAA, 0x13],
    );
}

fn receive_block(divider: u16, launch: Launch) {
    receive_block_timed(divider, launch, HIGH_SPEED);
}

fn receive_block_timed(divider: u16, launch: Launch, hs: HighSpeed) {
    let mut rig = Rig::timed(divider, launch, hs);
    rig.start_rx(false);
    let data = pattern(512 + 8);
    rig.pio.push(RX_SM, sd::block_nibbles(512) - 1);
    rig.dat_out.extend([0xF, 0xF, 0xF, 0x0]);
    rig.dat_out.extend(nibbles_of(&data));
    rig.dat_out.push_back(0xF);
    let mut got = Vec::new();
    rig.run_until(|r| {
        while let Some(w) = r.pio.pull(RX_SM) {
            got.push(w);
        }
        got.len() == 130
    });
    let bytes: Vec<u8> = got.iter().flat_map(|w| w.to_be_bytes()).collect();
    assert_eq!(bytes, data);
}

#[test]
fn plt_050_receives_a_block_high_speed() {
    receive_block(1, Launch::AfterRising(2));
}

#[test]
fn plt_054_receives_a_block_default_speed() {
    receive_block(3, Launch::AfterFalling(2));
}

fn send_block(divider: u16, launch: Launch) {
    send_block_timed(divider, launch, HIGH_SPEED);
}

/// Sends a block and reads its CRC status; the phases at which the host's
/// lines changed.
fn send_block_timed(divider: u16, launch: Launch, hs: HighSpeed) -> Vec<u64> {
    let mut rig = Rig::timed(divider, launch, hs);
    rig.start_rx(true);
    rig.pio.push(RX_SM, 7);
    // After the end bit: one idle clock, start bit, status 010, end bit,
    // then busy on DAT0 for 10 clocks.
    rig.after_tx = [0xF, 0xE, 0xE, 0xF, 0xE, 0xF]
        .into_iter()
        .chain([0xE; 10])
        .collect();
    let data = pattern(512 + 8);
    let mut words: VecDeque<u32> = [sd::tx_count(512), sd::TX_LEAD].into_iter().collect();
    words.extend(
        data.chunks(4)
            .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])),
    );
    let mut status = None;
    rig.run_until(|r| {
        while r.pio.tx_level(TX_SM) < 4 {
            match words.pop_front() {
                Some(w) => _ = r.pio.push(TX_SM, w),
                None => break,
            }
        }
        status = r.pio.pull(RX_SM);
        status.is_some()
    });
    // The card saw the lead, the start bit, data and CRC, and the end bit.
    let start = rig.dat_seen.iter().position(|&n| n == 0).unwrap();
    assert!(rig.dat_seen[..start].iter().all(|&n| n == 0xF));
    assert_eq!(
        rig.dat_seen[start + 1..start + 1 + 1040],
        nibbles_of(&data)[..]
    );
    assert_eq!(rig.dat_seen[start + 1040 + 1..], [0xF]);
    // DAT0 of the nibbles after the status start bit: 0 1 0, end bit 1,
    // then busy.
    let s = status.unwrap();
    let dat0: Vec<u32> = (0..8).map(|i| (s >> (28 - 4 * i)) & 1).collect();
    assert_eq!(dat0, [0, 1, 0, 1, 0, 0, 0, 0]);
    rig.change_phases.into_iter().collect()
}

#[test]
fn plt_050_sends_a_block_and_reads_its_crc_status_high_speed() {
    send_block(1, Launch::AfterRising(2));
}

#[test]
fn plt_054_sends_a_block_and_reads_its_crc_status_default_speed() {
    send_block(3, Launch::AfterFalling(2));
}

/// Sends a block as [`send_block`] does, but the feed of the FIFO pauses
/// for `gap` cycles after `after` words; the nibbles the card saw after
/// the start bit.
fn send_block_with_gap(after: usize, gap: u64) -> (Vec<u8>, Vec<u8>) {
    let mut rig = Rig::new(1, Launch::AfterRising(2));
    rig.start_rx(true);
    rig.pio.push(RX_SM, 7);
    let data = pattern(512 + 8);
    let mut words: VecDeque<u32> = [sd::tx_count(512), sd::TX_LEAD].into_iter().collect();
    words.extend(
        data.chunks(4)
            .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])),
    );
    let mut fed = 0;
    let mut resume = 0;
    rig.run_until(|r| {
        if fed == after && resume == 0 {
            resume = r.cycle + gap;
        }
        if r.cycle >= resume || fed < after {
            while words.front().is_some() && r.pio.push(TX_SM, words[0]) {
                words.pop_front();
                fed += 1;
                if fed == after {
                    break;
                }
            }
        }
        words.is_empty()
            && r.pio.tx_level(TX_SM) == 0
            && r.pio.pc(TX_SM) == r.pio_origin(&r.cfgs.as_ref().unwrap()[TX_SM])
    });
    for _ in 0..200 {
        rig.step();
    }
    let start = rig.dat_seen.iter().position(|&n| n == 0).unwrap();
    let seen = rig.dat_seen[start + 1..].to_vec();
    (seen, nibbles_of(&data))
}

#[test]
fn plt_050_web_170_the_data_fifo_holds_eight_words() {
    // Joined, the FIFO of the sending state machine takes eight words:
    // 64 clocks of a block in hand while the DMA waits for the bus.
    let mut rig = Rig::new(1, Launch::AfterRising(2));
    rig.pio.set_enabled(TX_SM, false);
    let pushed = (0..9).filter(|_| rig.pio.push(TX_SM, 0)).count();
    assert_eq!(pushed, 8);
}

#[test]
fn plt_050_web_170_a_pause_within_the_fifo_leaves_the_block_intact() {
    // A pause of the feed shorter than the FIFO's eight words: the card
    // sees the block as sent.
    let (seen, data) = send_block_with_gap(40, 6 * 40);
    assert_eq!(seen[..1040], data[..]);
}

#[test]
fn plt_050_web_170_a_fifo_that_runs_dry_mid_block_corrupts_the_block() {
    // CLK runs on its own: with the FIFO empty the state machine stalls
    // and the card samples the last nibble again, so the block it sees
    // differs from the one sent and fails its CRC at the card.
    let (seen, data) = send_block_with_gap(40, 6 * 200);
    assert_ne!(seen[..1040], data[..]);
}

/// Sends a block of zeros whose feed pauses for `gap` cycles, to a card
/// that answers "accepted" two clocks after the block's end as it counts
/// it; the clocks the sender stalled and the code the receiver read.
fn zero_block_with_gap(gap: u64) -> (usize, Option<u32>) {
    let mut rig = Rig::new(1, Launch::AfterRising(2));
    rig.start_rx(true);
    rig.pio.push(RX_SM, 7);
    let mut words: VecDeque<u32> = [sd::tx_count(512), sd::TX_LEAD].into_iter().collect();
    words.extend([0; 130]);
    let (mut fed, mut resume, mut answered) = (0, 0, false);
    let mut status = None;
    for _ in 0..20_000 {
        let r = &mut rig;
        if fed == 40 && resume == 0 {
            resume = r.cycle + gap;
        }
        while (fed < 40 || r.cycle >= resume)
            && words.front().is_some_and(|&w| r.pio.push(TX_SM, w))
        {
            words.pop_front();
            fed += 1;
            if fed == 40 {
                break;
            }
        }
        let start = r.dat_seen.iter().position(|&n| n == 0);
        if !answered && start.is_some_and(|s| r.dat_seen.len() == s + 1 + 1040 + 1) {
            answered = true;
            // Idle clock, start bit, 010, end bit, busy.
            r.dat_out = [0xF, 0xE, 0xE, 0xF, 0xE, 0xF]
                .into_iter()
                .chain([0xE; 20])
                .collect();
        }
        status = r.pio.pull(RX_SM);
        if status.is_some() {
            break;
        }
        r.step();
    }
    let zeros = rig.dat_seen.iter().filter(|&&n| n == 0).count();
    let code = status.map(|s| {
        let bit = |i: u32| (s >> (28 - 4 * i)) & 1;
        bit(0) << 2 | bit(1) << 1 | bit(2)
    });
    (zeros - 1041, code)
}

#[test]
fn plt_059_a_late_block_of_zeros_is_accepted_and_its_answer_misread() {
    // The CRC of zeros is zero, so the card takes a block of zeros that a
    // pause of the feed lengthened, and answers before the sender is done:
    // the receiver starts within the answer and reads a refusal.
    let seen: std::collections::BTreeMap<usize, Option<u32>> =
        (0..700).map(zero_block_with_gap).collect();
    println!("{seen:?}");
    assert_eq!(seen[&0], Some(0b010));
    assert!(
        seen.iter()
            .any(|(&stall, &code)| stall > 0 && code == Some(0b100))
    );
}

#[test]
fn plt_050_programs_fit_one_pio_block() {
    let len: usize = [sd::cmd(), sd::data_rx(), sd::data_tx()]
        .iter()
        .map(|p| p.program.code.len())
        .sum();
    assert!(len <= 32, "{len} instructions");
}

#[test]
fn plt_050_high_speed_receive_across_the_card_output_delay() {
    // 7 to 27 ns after the rising edge at 150 MHz.
    for delay in 1..=4 {
        receive_block(1, Launch::AfterRising(delay));
        command_and_response(
            1,
            Launch::AfterRising(delay),
            &[0x08, 0x00, 0x00, 0x01, 0xAA, 0x13],
        );
    }
}

#[test]
fn plt_050_oq_plt_25_sampling_at_the_next_rising_edge() {
    // With the waits before a sample delayed by period - 3 cycles, the
    // samples fall on the next rising edge: the card's outputs launched
    // after one edge are read at the next, wherever between the edges
    // they change. 5 cycles: 40 MHz at 200 MHz; 6: 33.3 MHz.
    for (period, high) in [(5, 2), (5, 3), (6, 2), (6, 3)] {
        let hs = HighSpeed {
            period,
            high,
            rx_delay: (period - 3) as u8,
            ..HIGH_SPEED
        };
        for delay in 1..period {
            receive_block_timed(1, Launch::AfterRising(delay), hs);
            command_and_response_timed(
                1,
                Launch::AfterRising(delay),
                hs,
                &[0x08, 0x00, 0x00, 0x01, 0xAA, 0x13],
            );
        }
    }
}

/// Setup and hold of the host's changes at the card's rising edge, in
/// cycles: the period minus the latest change, and the earliest change.
fn margins(period: u64, phases: &[u64]) -> (u64, u64) {
    let latest = *phases.iter().max().unwrap();
    let earliest = *phases.iter().min().unwrap();
    (period - latest, earliest)
}

#[test]
fn plt_050_oq_plt_25_clk_without_synchronizer() {
    // CLK past the input synchronizer: whatever the pad's round trip (0
    // to 2 cycles), the host's lines change in the middle of the period
    // and the samples fall late in it. 6 cycles: 33.3 MHz at 200 MHz.
    for lag in 0..=2 {
        let hs = HighSpeed {
            period: 6,
            high: 2,
            rx_delay: 3,
            tx_delay: 0,
            clk_bypass: true,
            tx_falling: false,
            lag,
        };
        let mut phases = Vec::new();
        for delay in 1..6 {
            receive_block_timed(1, Launch::AfterRising(delay), hs);
            phases.extend(command_and_response_timed(
                1,
                Launch::AfterRising(delay),
                hs,
                &[0x08, 0x00, 0x00, 0x01, 0xAA, 0x13],
            ));
            phases.extend(send_block_timed(1, Launch::AfterRising(delay), hs));
        }
        let (setup, hold) = margins(6, &phases);
        assert!(
            setup >= 2 && hold >= 2,
            "lag {lag}: setup {setup}, hold {hold}, phases {phases:?}"
        );
    }
}

#[test]
fn plt_050_oq_plt_25_a_command_starts_in_step() {
    // The command machine takes CMD over at any point of the clock: at
    // every start phase, CMD changes only at the cycle the steady loop
    // gives (4 after the edge with the synchronizer), the start bit
    // included, thanks to the idle bits before it.
    for start in 0..6 {
        let hs = HighSpeed {
            period: 6,
            ..HIGH_SPEED
        };
        let mut rig = Rig::timed(1, Launch::AfterRising(2), hs);
        for _ in 0..start {
            rig.step();
        }
        let frame = [0x48, 0x00, 0x00, 0x01, 0xAA, 0x87];
        for w in sd::cmd_words(&frame, 0) {
            rig.pio.push(CMD_SM, w);
        }
        rig.run_until(|r| r.cmd_seen.len() == 48);
        assert_eq!(rig.cmd_seen, bits_of(&frame));
        let phases: Vec<u64> = rig.change_phases.iter().copied().collect();
        assert_eq!(phases, [4], "start {start}");
    }
}

#[test]
fn plt_050_oq_plt_25_four_cycles_per_clock() {
    // CLK past the synchronizer at 4 cycles per period (37.5 MHz at
    // 150 MHz): the loops keep step with the clock whatever the pad's
    // round trip. The host's lines change 2 cycles plus the round trip
    // after the rising edge, or after the falling edge with `tx_falling`;
    // one of the two keeps a cycle of setup and hold for each round trip.
    let mut best = Vec::new();
    for lag in 0..=2 {
        let mut by_edge = Vec::new();
        for falling in [false, true] {
            let hs = HighSpeed {
                period: 4,
                high: 2,
                rx_delay: 1,
                tx_delay: 0,
                clk_bypass: true,
                tx_falling: falling,
                lag,
            };
            let mut phases = Vec::new();
            for delay in 1..4 {
                receive_block_timed(1, Launch::AfterRising(delay), hs);
                phases.extend(command_and_response_timed(
                    1,
                    Launch::AfterRising(delay),
                    hs,
                    &[0x08, 0x00, 0x00, 0x01, 0xAA, 0x13],
                ));
                phases.extend(send_block_timed(1, Launch::AfterRising(delay), hs));
            }
            by_edge.push(margins(4, &phases));
        }
        println!(
            "lag {lag}: rising {:?}, falling {:?} (setup, hold)",
            by_edge[0], by_edge[1]
        );
        best.push(by_edge.iter().any(|&(s, h)| s >= 1 && h >= 1));
    }
    assert!(best.iter().all(|&b| b), "{best:?}");
}
