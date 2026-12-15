//! The v2 Desktop target-mode PIO programs in the PIO simulator, against a
//! simulated initiator (docs/requirements/target-core.md, sections 3 and 5).
//!
//! One simulator cycle is one PIO clock at `PIO_MAX_HZ` (6.67 ns). Pad
//! levels are active low like the bus: an asserted line reads 0.

mod common;

use common::load;
use pio_sim::{Pio, SmConfig};
use scsi_core::bus;
use spork_pio::v2_desktop::{OACK_IACK, OCD_ISEL, OMSG_IBSY, OREQ_IREQ, target};

const REQ: u32 = 1 << OREQ_IREQ;
const ACK: u32 = 1 << OACK_IACK;
const SEL: u32 = 1 << OCD_ISEL;
const BSY: u32 = 1 << OMSG_IBSY;
const DATA: u32 = bus::WORD_MASK as u32;
const IDLE: u32 = u32::MAX;

/// Cycles at 150 MHz covering `ns`, rounded up.
const fn cycles(ns: u64) -> u64 {
    (ns * 150).div_ceil(1000)
}

fn asserted(pads: u32, line: u32) -> bool {
    pads & line == 0
}

/// An initiator answering REQ with ACK, with configurable reaction times.
struct Initiator {
    /// Cycles from seeing REQ asserted to asserting ACK.
    ack_after_req: u64,
    /// Cycles from seeing REQ released to releasing ACK.
    release_after_req: u64,
    /// Bytes to send in an initiator-to-target phase.
    to_target: Vec<u8>,
    /// Bytes latched on REQ in a target-to-initiator phase.
    received: Vec<u8>,
    parity_errors: usize,
    ack: bool,
    data: Option<u16>,
    pending: Option<(u64, bool)>,
    req_seen: bool,
    /// Cycles the data comes before ACK (SCSI-2: deskew and cable skew,
    /// 55 ns), at the earliest when REQ is seen.
    setup: u64,
    /// Cycles the data stays after ACK is asserted before it turns to
    /// garbage; `None`: until ACK is released (asynchronous).
    hold: Option<u64>,
    data_at: Option<u64>,
    garbage_at: Option<u64>,
}

impl Initiator {
    fn new(ack_after_req: u64, release_after_req: u64) -> Self {
        Initiator {
            ack_after_req,
            release_after_req,
            to_target: Vec::new(),
            received: Vec::new(),
            parity_errors: 0,
            ack: false,
            data: None,
            pending: None,
            req_seen: false,
            setup: cycles(55),
            hold: None,
            data_at: None,
            garbage_at: None,
        }
    }

    /// An initiator that sends with synchronous ACK pulses: the data holds
    /// `hold` cycles after ACK is asserted.
    fn holding(mut self, hold: u64) -> Self {
        self.hold = Some(hold);
        self
    }

    /// External levels this cycle, given the pads of this cycle.
    fn step(&mut self, now: u64, pads: u32, target_drives_data: bool) -> u32 {
        let req = asserted(pads, REQ);
        if req && !self.req_seen {
            self.req_seen = true;
            if target_drives_data {
                let levels = (pads & DATA) as u16;
                match bus::from_levels(levels) {
                    Some(b) => self.received.push(b),
                    None => self.parity_errors += 1,
                }
            }
            self.pending = Some((now + self.ack_after_req, true));
            if !target_drives_data {
                self.data_at = Some(now + self.ack_after_req.saturating_sub(self.setup));
            }
        } else if !req && self.req_seen {
            self.req_seen = false;
            self.pending = Some((now + self.release_after_req, false));
        }
        if self.data_at.is_some_and(|at| now >= at) {
            self.data_at = None;
            let b = self.to_target.remove(0);
            self.data = Some(bus::to_levels(b));
        }
        if self.garbage_at.is_some_and(|at| now >= at) {
            self.garbage_at = None;
            self.data = Some(0x0A5);
        }
        if let Some((at, ack)) = self.pending {
            if now >= at {
                self.pending = None;
                self.ack = ack;
                if !target_drives_data {
                    if ack {
                        self.garbage_at = self.hold.map(|h| now + h);
                    } else {
                        // Garbage once ACK is released.
                        self.data = Some(0x0A5);
                    }
                }
            }
        }
        let mut ext = IDLE;
        if self.ack {
            ext &= !ACK;
        }
        if let Some(d) = self.data {
            ext = (ext & !DATA) | u32::from(d);
        }
        ext
    }
}

/// Pads of every cycle.
struct Trace(Vec<u32>);

impl Trace {
    fn edges(&self, line: u32, to_asserted: bool) -> Vec<usize> {
        self.0
            .windows(2)
            .enumerate()
            .filter(|(_, w)| {
                asserted(w[0], line) != to_asserted && asserted(w[1], line) == to_asserted
            })
            .map(|(i, _)| i + 1)
            .collect()
    }
}

/// Runs SM0 with the send program: `feed_every` cycles between TX FIFO
/// writes models a slow DMA. Returns the initiator, the trace and the cycle
/// at which the firmware's completion test (TX FIFO empty and TXSTALL set,
/// checked after the last word was written) first passed.
fn run_send(bytes: &[u8], ini: Initiator, feed_every: u64) -> (Initiator, Trace, Option<usize>) {
    let mut pio = Pio::new();
    let (l, cfg) = load(&mut pio, &target::send());
    pio.set_pins(REQ, true);
    pio.set_pindirs(REQ | DATA, true);
    pio.start(0, cfg, l.origin);
    let mut ini = ini;
    let mut trace = Vec::new();
    let mut next = 0;
    let mut done_at = None;
    let mut fed_all = false;
    for now in 0..200_000u64 {
        if next < bytes.len()
            && now % feed_every == 0
            && pio.push(0, u32::from(bus::LEVELS[usize::from(bytes[next])]))
        {
            next += 1;
            if next == bytes.len() {
                fed_all = true;
                let _ = pio.take_tx_stall(0);
            }
        } else if fed_all && done_at.is_none() && pio.tx_level(0) == 0 && pio.take_tx_stall(0) {
            done_at = Some(now as usize);
        }
        let pads = pio.pads(IDLE);
        let ext = ini.step(now, pads, true);
        trace.push(pio.pads(ext));
        pio.step(ext);
        if done_at.is_some() {
            break;
        }
    }
    (ini, Trace(trace), done_at)
}

#[test]
fn tgt_25_send_delivers_bytes_with_parity() {
    let bytes: Vec<u8> = (0..=255).collect();
    let (ini, _, done) = run_send(&bytes, Initiator::new(10, 10), 1);
    assert_eq!(ini.received, bytes);
    assert_eq!(ini.parity_errors, 0);
    assert!(done.is_some());
}

#[test]
fn tgt_25_send_sets_data_up_before_req() {
    let bytes = [0x00, 0xFF, 0x55, 0xAA, 0x01];
    let (_, trace, _) = run_send(&bytes, Initiator::new(5, 5), 1);
    for fall in trace.edges(REQ, true) {
        let data = trace.0[fall] & DATA;
        let stable = trace.0[..fall]
            .iter()
            .rev()
            .take_while(|&&p| p & DATA == data)
            .count() as u64;
        assert!(
            stable >= cycles(100),
            "data stable {stable} cycles before REQ"
        );
    }
}

#[test]
fn tgt_25_send_holds_data_and_req_until_ack() {
    let bytes = [0x12, 0x34, 0x56];
    let (_, trace, _) = run_send(&bytes, Initiator::new(40, 3), 1);
    let falls = trace.edges(REQ, true);
    let rises = trace.edges(REQ, false);
    let acks = trace.edges(ACK, true);
    let ack_releases = trace.edges(ACK, false);
    assert_eq!(falls.len(), 3);
    for i in 0..3 {
        assert!(rises[i] > acks[i], "REQ released after ACK asserted");
        let data = trace.0[falls[i]] & DATA;
        assert!(
            trace.0[falls[i]..=rises[i]]
                .iter()
                .all(|&p| p & DATA == data),
            "data held while REQ is asserted"
        );
        if i + 1 < 3 {
            // The next byte goes on the bus only after ACK is released.
            let change = (rises[i]..falls[i + 1])
                .find(|&c| trace.0[c] & DATA != data)
                .unwrap();
            assert!(change > ack_releases[i]);
        }
    }
}

#[test]
fn tgt_25_send_survives_a_slow_fifo_feed() {
    let bytes: Vec<u8> = (0..40u8).map(|i| i.wrapping_mul(7)).collect();
    let (ini, _, done) = run_send(&bytes, Initiator::new(2, 2), 150);
    assert_eq!(ini.received, bytes);
    assert!(done.is_some());
}

#[test]
fn tgt_22_send_completes_only_after_the_last_ack_is_released() {
    for slow_ack in [1, 50, 2000] {
        let (_, trace, done) = run_send(&[0xC3, 0x3C], Initiator::new(3, slow_ack), 1);
        let last_release = *trace.edges(ACK, false).last().unwrap();
        assert!(done.unwrap() > last_release, "ACK release delay {slow_ack}");
    }
}

/// Runs SM1 with the receive program over `phases` (byte counts pushed one
/// after the other). `pull_every` models a slow DMA reading the RX FIFO.
/// What the firmware does to start a state machine for a phase: disable,
/// clear the FIFOs, restart, force a jump to the program start (embassy's
/// `set_config`, whose forced `jmp` carries a side-set field of 0) and
/// enable.
fn firmware_start(pio: &mut Pio, sm: usize, cfg: SmConfig, origin: u8) {
    pio.set_enabled(sm, false);
    pio.start(sm, cfg, origin);
    pio.set_enabled(sm, false);
    pio.exec(sm, u16::from(origin));
    pio.set_enabled(sm, true);
}

/// Runs SM1 with the receive program over `phases` (byte counts, one
/// receive call each). With `restart`, each call starts the state machine
/// the way the firmware does, after ACK has been released.
fn run_receive_calls(
    bytes: &[u8],
    phases: &[usize],
    ini: Initiator,
    pull_every: u64,
    restart: bool,
) -> (Vec<u16>, Trace) {
    let mut pio = Pio::new();
    let (l, cfg) = load(&mut pio, &target::receive());
    pio.set_pins(REQ, true);
    pio.set_pindirs(REQ, true);
    pio.start(1, cfg, l.origin);
    let mut ini = ini;
    ini.to_target = bytes.to_vec();
    let mut words = Vec::new();
    let mut trace: Vec<u32> = Vec::new();
    let mut phase = 0;
    let mut expected = 0;
    for now in 0..200_000u64 {
        let ack_released = trace.last().is_none_or(|&p| !asserted(p, ACK));
        if words.len() == expected && phase < phases.len() && (!restart || ack_released) {
            if restart {
                firmware_start(&mut pio, 1, cfg, l.origin);
            }
            pio.push(1, phases[phase] as u32 - 1);
            expected += phases[phase];
            phase += 1;
        }
        if now % pull_every == 0 {
            if let Some(w) = pio.pull(1) {
                words.push((w & u32::from(bus::WORD_MASK)) as u16);
            }
        }
        let ext = ini.step(now, pio.pads(IDLE), false);
        trace.push(pio.pads(ext));
        pio.step(ext);
        if phase == phases.len() && words.len() == expected && now > 0 && trace.len() > 1000 {
            break;
        }
    }
    (words, Trace(trace))
}

fn run_receive(
    bytes: &[u8],
    phases: &[usize],
    ini: Initiator,
    pull_every: u64,
) -> (Vec<u16>, Trace) {
    run_receive_calls(bytes, phases, ini, pull_every, false)
}

#[test]
fn tgt_26_receive_samples_bytes_and_parity() {
    let bytes: Vec<u8> = (0..=255).rev().collect();
    let (words, _) = run_receive(&bytes, &[256], Initiator::new(4, 4), 1);
    let expected: Vec<u16> = bytes.iter().map(|&b| bus::to_levels(b)).collect();
    assert_eq!(words, expected);
}

#[test]
fn tgt_26_oq_tgt_8_receive_takes_the_byte_from_before_ack() {
    // An initiator that still sends with synchronous ACK pulses to a
    // target restarted without its agreement: the data holds only 10 ns
    // after ACK. The target takes each byte from before the ACK edge and
    // releases REQ only after ACK.
    let bytes = [0x81, 0x7E, 0x00, 0xA5, 0x5A];
    for hold in [0, 1, cycles(10)] {
        let (words, trace) = run_receive(&bytes, &[5], Initiator::new(20, 2).holding(hold), 1);
        assert_eq!(words, bytes.map(bus::to_levels), "hold {hold}");
        let acks = trace.edges(ACK, true);
        let rises = trace.edges(REQ, false);
        for (a, r) in acks.iter().zip(&rises) {
            assert!(r > a, "REQ released before ACK");
        }
    }
}

#[test]
fn tgt_26_receive_requests_exactly_the_byte_count() {
    // A CDB read as first byte, then the rest: two counts, one REQ per byte.
    let cdb = [0x12, 0x00, 0x00, 0x00, 0x24, 0x00];
    let (words, trace) = run_receive(&cdb, &[1, 5], Initiator::new(3, 3), 1);
    assert_eq!(words, cdb.map(bus::to_levels));
    assert_eq!(trace.edges(REQ, true).len(), 6);
    assert!(
        !asserted(*trace.0.last().unwrap(), REQ),
        "REQ released at the end"
    );
}

#[test]
fn tgt_26_receive_waits_for_ack_release_between_bytes() {
    let bytes = [1, 2, 3, 4];
    let (_, trace) = run_receive(&bytes, &[4], Initiator::new(3, 300), 1);
    let falls = trace.edges(REQ, true);
    let ack_releases = trace.edges(ACK, false);
    for i in 1..falls.len() {
        assert!(falls[i] > ack_releases[i - 1]);
    }
}

#[test]
fn tgt_26_receive_survives_a_slow_fifo_drain() {
    let bytes: Vec<u8> = (0..32).map(|i| i * 5 + 1).collect();
    let (words, _) = run_receive(&bytes, &[32], Initiator::new(2, 2), 400);
    let expected: Vec<u16> = bytes.iter().map(|&b| bus::to_levels(b)).collect();
    assert_eq!(words, expected);
}

/// Runs SM2 with the selection program; `bus(cycle)` gives the external
/// levels. Returns the RX FIFO words with the cycle each was first seen.
fn run_select(len: u64, bus: impl Fn(u64) -> u32) -> Vec<(u64, u8)> {
    let mut pio = Pio::new();
    let (l, cfg) = load(&mut pio, &target::select());
    pio.start(2, cfg, l.origin);
    let mut words = Vec::new();
    for now in 0..len {
        pio.step(bus(now));
        while let Some(w) = pio.pull(2) {
            words.push((now, bus::byte_of(w as u16)));
        }
    }
    words
}

/// External levels with `ids` asserted on DB0–DB7 and the given control
/// lines asserted.
fn levels(ids: u8, sel: bool, bsy: bool) -> u32 {
    let mut ext = IDLE & !u32::from(ids);
    if sel {
        ext &= !SEL;
    }
    if bsy {
        ext &= !BSY;
    }
    ext
}

#[test]
fn tgt_10_selection_after_arbitration_latches_both_ids() {
    // Arbitration: BSY and own ID; then SEL; then the target ID is added;
    // then BSY is released.
    let words = run_select(2000, |t| match t {
        0..100 => IDLE,
        100..300 => levels(0x80, false, true),
        300..400 => levels(0x80, true, true),
        400..600 => levels(0x88, true, true),
        _ => levels(0x88, true, false),
    });
    assert_eq!(words.len(), 1);
    let (at, data) = words[0];
    assert_eq!(data, 0x88);
    assert!(at > 600, "latched after BSY is released");
}

#[test]
fn tgt_11_single_initiator_selection_without_bsy() {
    let words = run_select(1000, |t| match t {
        0..100 => IDLE,
        100..110 => levels(0x01, false, false),
        _ => levels(0x01, true, false),
    });
    assert_eq!(words, vec![(words[0].0, 0x01)]);
}

#[test]
fn tgt_12_short_sel_pulse_is_latched() {
    // SEL and data together for 600 ns, then everything released.
    let pulse = cycles(600);
    let words = run_select(2000, |t| {
        if (100..100 + pulse).contains(&t) {
            levels(0x41, true, false)
        } else {
            IDLE
        }
    });
    assert_eq!(words.len(), 1);
    assert_eq!(words[0].1, 0x41);
}

#[test]
fn tgt_12_data_settling_with_sel_is_latched() {
    // The host asserts SEL first and the data bits 50 ns later.
    let skew = cycles(50);
    let words = run_select(2000, |t| match t {
        0..100 => IDLE,
        t if t < 100 + skew => levels(0x00, true, false),
        _ => levels(0x24, true, false),
    });
    assert_eq!(words[0].1, 0x24);
}

#[test]
fn tgt_10_one_latch_per_sel_assertion() {
    let words = run_select(10_000, |t| match t {
        0..100 => IDLE,
        100..5000 => levels(0x09, true, false),
        5000..6000 => IDLE,
        _ => levels(0x0A, true, false),
    });
    assert_eq!(
        words.iter().map(|w| w.1).collect::<Vec<_>>(),
        vec![0x09, 0x0A]
    );
}

#[test]
fn tgt_26_forced_instructions_leave_req_released() {
    // The firmware configures state machines and pin directions by forcing
    // instructions; none of them may assert REQ.
    let mut pio = Pio::new();
    let (l, cfg) = load(&mut pio, &target::receive());
    pio.set_pins(REQ, true);
    pio.set_pindirs(REQ, true);
    firmware_start(&mut pio, 1, cfg, l.origin);
    assert!(!asserted(pio.pads(IDLE), REQ), "forced jmp");
    pio.exec(1, 0xE080); // set pindirs, 0
    pio.exec(1, 0xE000); // set pins, 0
    assert!(!asserted(pio.pads(IDLE), REQ), "forced set");
    for _ in 0..50 {
        pio.step(IDLE);
        assert!(!asserted(pio.pads(IDLE), REQ), "no count pushed yet");
    }
    let (sl, scfg) = load(&mut pio, &target::send());
    firmware_start(&mut pio, 0, scfg, sl.origin);
    assert!(!asserted(pio.pads(IDLE), REQ), "send program start");
}

#[test]
fn tgt_26_receive_calls_with_restarts_keep_every_byte() {
    // The engine reads a CDB as its first byte, then the rest; MESSAGE OUT
    // comes byte by byte. Each call restarts the state machine.
    let bytes = [0xC0, 0x12, 0x00, 0x00, 0x00, 0x24, 0x00];
    for (ack, release) in [(3, 3), (20, 2), (2, 40)] {
        let (words, trace) =
            run_receive_calls(&bytes, &[1, 1, 5], Initiator::new(ack, release), 1, true);
        assert_eq!(words, bytes.map(bus::to_levels), "ACK after {ack}");
        assert_eq!(trace.edges(REQ, true).len(), 7, "one REQ per byte");
    }
}

#[test]
fn tgt_25_send_after_receive_needs_the_receiver_stopped() {
    // After a receive, SM1 stalls at `out x, 32 side 1` and keeps driving
    // REQ released; a send on SM0 only reaches the bus with SM1 disabled.
    let mut pio = Pio::new();
    let (rl, rcfg) = load(&mut pio, &target::receive());
    let (sl, scfg) = load(&mut pio, &target::send());
    pio.set_pins(REQ, true);
    pio.set_pindirs(REQ | DATA, true);
    firmware_start(&mut pio, 1, rcfg, rl.origin);
    for stop_receiver in [false, true] {
        if stop_receiver {
            pio.set_enabled(1, false);
        }
        firmware_start(&mut pio, 0, scfg, sl.origin);
        pio.push(0, u32::from(bus::to_levels(0x5A)));
        let mut req_seen = false;
        for _ in 0..100 {
            pio.step(IDLE);
            req_seen |= asserted(pio.pads(IDLE), REQ);
        }
        assert_eq!(req_seen, stop_receiver, "receiver stopped: {stop_receiver}");
    }
}

#[test]
fn tgt_25_forced_data_pin_switching_works_with_autopull() {
    // SM0 holds the send or sync_req configuration (autopull at 9 bits)
    // when the firmware switches the data pins with forced instructions.
    for program in [target::send(), target::sync_req()] {
        let mut pio = Pio::new();
        let (l, cfg) = load(&mut pio, &program);
        pio.start(0, cfg, l.origin);
        pio.set_enabled(0, false);
        for &i in &target::DATA_DRIVE {
            pio.exec(0, i);
        }
        let (level, dir) = pio.driven();
        assert_eq!(dir & DATA, DATA, "data pins driven");
        assert_eq!(level & DATA, DATA, "at released levels");
        assert!(!asserted(pio.pads(IDLE), REQ), "REQ untouched");
        for &i in &target::DATA_RELEASE {
            pio.exec(0, i);
        }
        assert_eq!(pio.driven().1 & DATA, 0, "data pins released");
    }
}
