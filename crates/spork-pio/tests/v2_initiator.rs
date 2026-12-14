//! The v2 Desktop initiator-mode receive program in the PIO simulator,
//! against a simulated target (docs/requirements/initiator.md, INI-014 to
//! INI-016).
//!
//! Pad levels are active low like the bus: an asserted line reads 0.

mod common;

use common::load;
use pio_sim::Pio;
use scsi_core::bus;
use spork_pio::v2_desktop::{OACK_IACK, OCD_ISEL, OREQ_IREQ, initiator};

const REQ: u32 = 1 << OREQ_IREQ;
const ACK: u32 = 1 << OACK_IACK;
const CD: u32 = 1 << OCD_ISEL;
const DATA: u32 = bus::WORD_MASK as u32;
const IDLE: u32 = u32::MAX;

fn asserted(pads: u32, line: u32) -> bool {
    pads & line == 0
}

/// A target sending bytes in DATA IN, then (optionally) one STATUS byte
/// with C/D asserted.
struct Target {
    bytes: Vec<u8>,
    /// Index of the byte on the bus.
    at: usize,
    /// The status byte that follows the data, with C/D asserted.
    status: Option<u8>,
    /// Cycles from putting a byte on the bus to asserting REQ.
    setup: u64,
    state: State,
    since: u64,
    /// Bytes the initiator acknowledged.
    acked: usize,
}

#[derive(PartialEq)]
enum State {
    Setup,
    Requesting,
    Releasing,
}

impl Target {
    fn new(bytes: &[u8], status: Option<u8>, setup: u64) -> Self {
        Target {
            bytes: bytes.to_vec(),
            at: 0,
            status,
            setup,
            state: State::Setup,
            since: 0,
            acked: 0,
        }
    }

    /// The byte on the bus and whether it is the status byte.
    fn current(&self) -> Option<(u8, bool)> {
        match self.bytes.get(self.at) {
            Some(&b) => Some((b, false)),
            None if self.at == self.bytes.len() => self.status.map(|s| (s, true)),
            None => None,
        }
    }

    /// External levels this cycle, given the pads of this cycle.
    fn step(&mut self, now: u64, pads: u32) -> u32 {
        let Some((byte, status)) = self.current() else {
            return IDLE;
        };
        let ack = asserted(pads, ACK);
        match self.state {
            State::Setup if now - self.since >= self.setup && !ack => {
                self.state = State::Requesting;
            }
            State::Requesting if ack => {
                self.acked += 1;
                self.state = State::Releasing;
            }
            State::Releasing if !ack => {
                self.at += 1;
                self.state = State::Setup;
                self.since = now;
            }
            _ => {}
        }
        let mut levels = IDLE & !DATA | u32::from(bus::to_levels(byte));
        if status {
            levels &= !CD;
        }
        if self.state == State::Requesting {
            levels &= !REQ;
        }
        levels
    }
}

/// Runs both programs for one count of `count` bytes; returns the bytes
/// from [`initiator::receive`]'s words (levels inverted, as the input
/// inverter does on the board), the parity bits from
/// [`initiator::parity`]'s words, and the PIO with both origins.
fn run(target: &mut Target, count: usize, cycles: u64) -> (Vec<u8>, Vec<bool>, Pio, u8, u8) {
    let mut pio = Pio::new();
    let (l0, cfg0) = load(&mut pio, &initiator::receive());
    let (l1, cfg1) = load(&mut pio, &initiator::parity());
    pio.set_pins(ACK, true);
    pio.set_pindirs(ACK, true);
    pio.start(1, cfg1, l1.origin);
    pio.start(0, cfg0, l0.origin);
    pio.push(1, count as u32 - 1);
    pio.push(0, count as u32 - 1);
    let (mut data, mut par) = (Vec::new(), Vec::new());
    for now in 0..cycles {
        if let Some(w) = pio.pull(0) {
            data.push(w);
        }
        if let Some(w) = pio.pull(1) {
            par.push(w);
        }
        let ext = target.step(now, pio.pads(IDLE));
        pio.step(ext);
    }
    let bytes = data.iter().flat_map(|w| (!w).to_le_bytes()).collect();
    let bits = par
        .iter()
        .flat_map(|&w| (0..32).map(move |i| (!w >> i) & 1 == 1))
        .collect();
    (bytes, bits, pio, l0.origin, l1.origin)
}

#[test]
fn ini_016_receive_moves_bytes_and_parity_in_step() {
    let data: Vec<u8> = (0..=255u8).rev().collect();
    let mut t = Target::new(&data, None, 2);
    let (bytes, bits, _, _, _) = run(&mut t, data.len(), 100_000);
    assert_eq!(t.acked, data.len());
    assert_eq!(bytes, data);
    assert_eq!(bits.len(), data.len());
    for (b, dbp) in bytes.iter().zip(&bits) {
        assert_eq!(
            (b.count_ones() + u32::from(*dbp)) % 2,
            1,
            "odd parity of {b:#04x}"
        );
    }
}

#[test]
fn ini_016_receive_releases_ack_and_stalls_after_the_count() {
    let data = [0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    // The target offers more bytes than the count: the programs take
    // exactly the count and leave ACK released.
    let more: Vec<u8> = data.iter().copied().chain([0x99, 0xAA, 0xBB]).collect();
    let mut t = Target::new(&more, None, 2);
    let (bytes, _, pio, o0, o1) = run(&mut t, data.len(), 20_000);
    assert_eq!(t.acked, data.len());
    assert_eq!(bytes, data);
    assert!(!asserted(pio.pads(IDLE), ACK));
    assert_eq!(pio.pc(0), o0, "stalled on the next count");
    assert_eq!(pio.pc(1), o1, "stalled on the next count");
}

#[test]
fn ini_016_receive_stops_without_ack_when_the_phase_changes() {
    // Four data bytes, then STATUS: the status byte is not acknowledged
    // and both programs loop at their stop instruction.
    let data = [0xA1u8, 0xB2, 0xC3, 0xD4];
    let mut t = Target::new(&data, Some(0x02), 2);
    let (_, _, pio, o0, o1) = run(&mut t, 9, 20_000);
    assert_eq!(t.acked, data.len());
    assert_eq!(pio.pc(0), o0 + initiator::STOP);
    assert_eq!(pio.pc(1), o1 + initiator::STOP);
    assert!(!asserted(pio.pads(IDLE), ACK));
    // X holds the bytes still expected, minus one, in both.
    assert_eq!(pio.x(0) as usize, 9 - 1 - data.len());
    assert_eq!(pio.x(1) as usize, 9 - 1 - data.len());
}

#[test]
fn ini_016_receive_uses_the_board_pins() {
    // The program text names GPIO 19 for REQ.
    assert_eq!(OREQ_IREQ, 19);
    let (r, p) = (initiator::receive(), initiator::parity());
    assert_eq!(r.side_set_base, Some(OACK_IACK));
    assert_eq!((r.jmp_pin, p.jmp_pin), (Some(OCD_ISEL), Some(OCD_ISEL)));
    assert_eq!(p.in_base, 8, "DBP");
    assert_eq!((r.program.code.len(), p.program.code.len()), (7, 7));
}
