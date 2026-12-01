//! Synchronous DATA IN and DATA OUT with the v2 target programs in the PIO
//! simulator (docs/requirements/target-core.md, TGT-27, TGT-28, TGT-37,
//! TGT-38).
//!
//! The rig mirrors the firmware: SM0 runs `sync_req` with its delays
//! patched for the period, SM1 runs `sync_ack` with the input synchronizers
//! of the data pins and ACK bypassed, and two DMA channels paced by SM1's
//! RX FIFO move one SM1 word out (to the buffer or nowhere) and one word
//! into SM0 (data or a token) per ACK, after `offset` words preloaded into
//! SM0. One cycle is 6.67 ns (150 MHz).

mod common;

use std::collections::VecDeque;

use common::load;
use pio_sim::Pio;
use scsi_core::bus;
use spork_pio::sync::{SyncTiming, class, sync_timing};
use spork_pio::v2_desktop::target::{
    SYNC_REQ_ASSERT, SYNC_REQ_NEGATE, SYNC_REQ_SIDE_SET_BITS, sync_ack, sync_req,
};
use spork_pio::v2_desktop::{OACK_IACK, OREQ_IREQ};
use spork_pio::with_delay;

const REQ: u32 = 1 << OREQ_IREQ;
const ACK: u32 = 1 << OACK_IACK;
const DATA: u32 = bus::WORD_MASK as u32;
const IDLE: u32 = u32::MAX;
const HZ: u32 = 150_000_000;

fn asserted(pads: u32, line: u32) -> bool {
    pads & line == 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dir {
    In,
    Out,
}

/// Initiator behaviour in cycles.
#[derive(Clone, Copy)]
struct Ini {
    /// From seeing REQ asserted to asserting the ACK (DATA IN), or to
    /// putting the byte on the bus (DATA OUT).
    latency: u64,
    /// ACK assertion width.
    width: u64,
    /// Minimum ACK negation between pulses.
    negate: u64,
    /// DATA OUT: data valid before ACK is asserted.
    setup: u64,
    /// DATA OUT: data valid after ACK is asserted.
    hold: u64,
}

const FAST_INI: Ini = Ini {
    latency: 2,
    width: 3,
    negate: 3,
    setup: 2,
    hold: 1,
};

struct Outcome {
    /// Bytes the initiator latched (DATA IN) or the target sampled (DATA OUT).
    bytes: Vec<u8>,
    parity_errors: usize,
    trace: Vec<u32>,
    max_outstanding: usize,
    timing: SyncTiming,
    done: bool,
}

fn run(dir: Dir, bytes: &[u8], period: u8, offset: usize, ini: Ini, dma_latency: u64) -> Outcome {
    let timing = sync_timing(period, HZ).unwrap();
    let mut pio = Pio::new();
    let (rl, mut rcfg) = load(&mut pio, &sync_req());
    let (al, acfg) = load(&mut pio, &sync_ack());
    let patch = |pio: &mut Pio, index: usize, delay: u8| {
        let addr = rl.origin + index as u8;
        let instr = with_delay(pio.instr(addr), SYNC_REQ_SIDE_SET_BITS, delay);
        pio.write_instr(addr, instr);
    };
    patch(&mut pio, SYNC_REQ_NEGATE, timing.negate_delay());
    patch(&mut pio, SYNC_REQ_ASSERT, timing.assert_delay());
    rcfg.clock_divider = timing.divider;
    pio.set_input_sync_bypass(DATA | ACK);
    pio.set_pins(REQ, true);
    let data_dirs = if dir == Dir::In { DATA } else { 0 };
    pio.set_pindirs(REQ | data_dirs, true);

    let word = |b: u8| u32::from(bus::to_levels(b));
    let n = bytes.len();
    let preload = offset.min(n);
    pio.start(1, acfg, al.origin);
    pio.start(0, rcfg, rl.origin);
    pio.set_enabled(0, false);
    for &b in &bytes[..preload] {
        assert!(pio.push(0, word(b)));
    }
    pio.set_enabled(0, true);

    let mut next_word = preload;
    let mut dma_queue: VecDeque<u64> = VecDeque::new();
    let mut sampled = Vec::new();
    let mut latched = Vec::new();
    let mut parity_errors = 0;
    let mut trace = Vec::new();

    // Initiator state.
    let mut req_was = false;
    let mut pending: VecDeque<u64> = VecDeque::new();
    let mut ack = false;
    let mut ack_until = 0;
    let mut last_release = 0;
    let mut data: Option<(u16, u64)> = None; // levels, valid until
    let mut out_next = 0usize;
    let mut reqs = 0usize;
    let mut acks = 0usize;
    let mut max_outstanding = 0;
    let mut done = false;

    for now in 1..400_000u64 {
        let mut ext = IDLE;
        if ack {
            ext &= !ACK;
        }
        if let Some((levels, until)) = data {
            let levels = if now <= until {
                levels
            } else {
                !levels & bus::WORD_MASK
            };
            ext = (ext & !DATA) | u32::from(levels);
        }
        let pads = pio.pads(ext);
        trace.push(pads);

        // The initiator sees REQ.
        let req = asserted(pads, REQ);
        if req && !req_was {
            reqs += 1;
            max_outstanding = max_outstanding.max(reqs - acks);
            if dir == Dir::In {
                match bus::from_levels((pads & DATA) as u16) {
                    Some(b) => latched.push(b),
                    None => parity_errors += 1,
                }
            }
            pending.push_back(now + ini.latency);
        }
        req_was = req;

        // The initiator answers with ACK (and data in DATA OUT).
        if ack && now >= ack_until {
            ack = false;
            last_release = now;
        } else if !ack {
            if let Some(&due) = pending.front() {
                let ready = now >= due && now >= last_release + ini.negate;
                match dir {
                    Dir::In if ready => {
                        pending.pop_front();
                        ack = true;
                        acks += 1;
                        ack_until = now + ini.width;
                    }
                    Dir::Out if ready && data.is_none_or(|(_, u)| now > u) => {
                        // Put the byte out; ACK follows after the setup time.
                        data = Some((bus::to_levels(bytes[out_next]), u64::MAX));
                        out_next += 1;
                        pending.pop_front();
                        pending.push_front(u64::MAX); // placeholder until ACK
                        ack_until = now + ini.setup; // reused: ACK assert time
                    }
                    Dir::Out if due == u64::MAX && now >= ack_until => {
                        pending.pop_front();
                        ack = true;
                        acks += 1;
                        // ACK reaches the bus next cycle; the data stays
                        // valid for `hold` cycles from then on.
                        let (levels, _) = data.unwrap();
                        data = Some((levels, now + ini.hold));
                        ack_until = now + ini.width;
                    }
                    _ => {}
                }
            }
        }

        // DMA: per SM1 word, one word out of SM1 and, after the latency,
        // one word into SM0.
        while let Some(w) = pio.pull(1) {
            match bus::from_levels(w as u16) {
                Some(b) => sampled.push(b),
                None => parity_errors += usize::from(dir == Dir::Out),
            }
            if next_word < n {
                dma_queue.push_back(now + dma_latency);
                next_word += 1;
            }
        }
        while dma_queue.front().is_some_and(|&t| t <= now) {
            dma_queue.pop_front();
            let i = next_word - dma_queue.len() - 1;
            assert!(pio.push(0, word(bytes[i])), "TX FIFO overflow at word {i}");
        }

        pio.step(ext);
        if sampled.len() == n && !ack && pending.is_empty() {
            done = true;
            break;
        }
    }
    if !done {
        eprintln!(
            "stuck: reqs {reqs} acks {acks} sampled {} latched {} pending {:?} ack {ack} \
             next_word {next_word} dma {:?} tx {} rx {} pc0 {} pc1 {}",
            sampled.len(),
            latched.len(),
            pending,
            dma_queue,
            pio.tx_level(0),
            pio.rx_level(1),
            pio.pc(0),
            pio.pc(1),
        );
    }
    Outcome {
        bytes: if dir == Dir::In { latched } else { sampled },
        parity_errors,
        trace,
        max_outstanding,
        timing,
        done,
    }
}

fn edges(trace: &[u32], line: u32, to_asserted: bool) -> Vec<usize> {
    trace
        .windows(2)
        .enumerate()
        .filter(|(_, w)| asserted(w[0], line) != to_asserted && asserted(w[1], line) == to_asserted)
        .map(|(i, _)| i + 1)
        .collect()
}

fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 37 + 11) as u8).collect()
}

#[test]
fn tgt_27_sync_data_in_delivers_every_byte() {
    let bytes = pattern(512);
    let o = run(Dir::In, &bytes, 21, 8, FAST_INI, 2);
    assert!(o.done);
    assert_eq!(o.bytes, bytes);
    assert_eq!(o.parity_errors, 0);
}

#[test]
fn tgt_28_sync_data_in_req_timing() {
    for period in [18, 21, 25, 30, 50, 80] {
        let bytes = pattern(64);
        let o = run(Dir::In, &bytes, period, 8, FAST_INI, 2);
        assert!(o.done, "period {period}");
        let t = o.timing;
        let div = u64::from(t.divider);
        let c = class(period);
        let ps = |cycles: usize| (cycles as u64 * 1_000_000_000_000).div_ceil(u64::from(HZ));
        let falls = edges(&o.trace, REQ, true);
        let rises = edges(&o.trace, REQ, false);
        for (i, (&f, &rise)) in falls.iter().zip(&rises).enumerate() {
            let width = rise - f;
            assert_eq!(
                width as u64,
                u64::from(t.assert_cycles) * div,
                "assertion, period {period}"
            );
            assert!(ps(width) >= u64::from(c.assert_ps));
            if i > 0 {
                assert!(f - rises[i - 1] >= (t.negate_cycles as u64 * div) as usize);
                assert!(ps(f - rises[i - 1]) >= u64::from(c.negate_ps));
                assert!(
                    ps(f - falls[i - 1]) >= u64::from(period) * 4_000,
                    "period {period}"
                );
            }
            let data = o.trace[f] & DATA;
            let stable = o.trace[..f]
                .iter()
                .rev()
                .take_while(|&&p| p & DATA == data)
                .count();
            assert!(
                ps(stable) >= u64::from(c.setup_ps),
                "setup, period {period}"
            );
        }
    }
}

#[test]
fn tgt_28_sync_data_in_runs_at_the_negotiated_period() {
    // With a fast initiator and a deep offset nothing throttles the REQs:
    // every REQ follows the previous one by exactly one period.
    let o = run(Dir::In, &pattern(200), 21, 8, FAST_INI, 2);
    let falls = edges(&o.trace, REQ, true);
    let period = o.timing.cycles() as usize;
    let steady: Vec<usize> = falls.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(steady.iter().all(|&d| d >= period));
    assert!(steady.iter().filter(|&&d| d == period).count() > steady.len() * 9 / 10);
}

#[test]
fn tgt_37_sync_data_in_keeps_within_the_offset() {
    // The initiator answers after 200 cycles, longer than 8 periods, so
    // the target runs into the offset before the first ACK.
    let slow = Ini {
        latency: 200,
        ..FAST_INI
    };
    for offset in 1..=8 {
        for dma_latency in [0, 5, 30] {
            let bytes = pattern(100);
            let o = run(Dir::In, &bytes, 21, offset, slow, dma_latency);
            assert!(o.done, "offset {offset}");
            assert_eq!(o.bytes, bytes);
            assert!(
                o.max_outstanding <= offset,
                "offset {offset}: {}",
                o.max_outstanding
            );
            if dma_latency == 0 {
                assert_eq!(o.max_outstanding, offset, "the offset is used");
            }
        }
    }
}

#[test]
fn tgt_28_sync_data_out_samples_within_the_hold_time() {
    for hold in [1, 2, 4] {
        for setup in [2, 4] {
            let ini = Ini {
                hold,
                setup,
                ..FAST_INI
            };
            let bytes = pattern(300);
            let o = run(Dir::Out, &bytes, 21, 8, ini, 2);
            assert!(o.done, "hold {hold} setup {setup}");
            assert_eq!(o.parity_errors, 0);
            assert_eq!(o.bytes, bytes, "hold {hold} setup {setup}");
            assert!(o.max_outstanding <= 8);
        }
    }
}

#[test]
fn tgt_37_sync_data_out_keeps_within_the_offset() {
    let slow = Ini {
        latency: 50,
        ..FAST_INI
    };
    for offset in [1, 3, 8] {
        let bytes = pattern(64);
        let o = run(Dir::Out, &bytes, 25, offset, slow, 4);
        assert!(o.done);
        assert_eq!(o.bytes, bytes);
        assert!(o.max_outstanding <= offset);
    }
}

#[test]
fn tgt_28_short_ack_pulses_are_counted() {
    // Fast-20 ACK assertion of 15 ns is just over two cycles.
    let ini = Ini {
        width: 2,
        negate: 2,
        ..FAST_INI
    };
    let bytes = pattern(256);
    let o = run(Dir::In, &bytes, 21, 8, ini, 2);
    assert!(o.done);
    assert_eq!(o.bytes, bytes);
    let o = run(Dir::Out, &bytes, 21, 8, ini, 2);
    assert!(o.done);
    assert_eq!(o.bytes, bytes);
}
