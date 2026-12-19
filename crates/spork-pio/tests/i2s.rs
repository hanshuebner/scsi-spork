//! The I2S program against a DAC model at the pads (HW-42, PLT-140), and
//! the loopback receiver against the same stream.

mod common;

use pio_sim::Pio;
use spork_pio::i2s::{self, TX_ENTRY};

const DATA: u8 = 16;
const BCLK: u8 = DATA + 1;
const WS: u8 = DATA + 2;
const TX_SM: usize = 0;
const CAPTURE_SM: usize = 1;
/// System cycles per PIO cycle of the transmitter in the test.
const DIVIDER: u16 = 4;

/// A Philips I2S receiver: samples DATA at rising BCLK edges; a word
/// starts one bit clock after WS changes, left while WS is low.
#[derive(Default)]
struct Dac {
    last_bclk: bool,
    last_ws: Option<bool>,
    /// Bits of the word being received and its channel.
    bits: u32,
    count: u32,
    channel_right: bool,
    receiving: bool,
    left: Option<u16>,
    frames: Vec<u32>,
}

impl Dac {
    fn pads(&mut self, pads: u32) {
        let bclk = pads >> BCLK & 1 != 0;
        let rising = bclk && !self.last_bclk;
        self.last_bclk = bclk;
        if !rising {
            return;
        }
        let ws = pads >> WS & 1 != 0;
        let bit = pads >> DATA & 1;
        if self.receiving && self.count < 16 {
            self.bits = self.bits << 1 | bit;
            self.count += 1;
            if self.count == 16 {
                let word = self.bits as u16;
                if self.channel_right {
                    if let Some(l) = self.left.take() {
                        self.frames.push(u32::from(l) << 16 | u32::from(word));
                    }
                } else {
                    self.left = Some(word);
                }
            }
        }
        // A WS change at this edge: the next edge carries the MSB of the
        // channel WS now names.
        if self.last_ws.is_some_and(|w| w != ws) {
            self.receiving = true;
            self.channel_right = ws;
            self.bits = 0;
            self.count = 0;
        }
        self.last_ws = Some(ws);
    }
}

fn frames(n: usize) -> Vec<u32> {
    (0..n as u32)
        .map(|k| {
            let l = (k.wrapping_mul(0x9E37) ^ 0x8001) as i16;
            let r = (k.wrapping_mul(0x7F4A) ^ 0x4002) as i16;
            i2s::frame(l, r)
        })
        .collect()
}

/// Runs the transmitter with `sent` queued (and the receiver beside it),
/// returning what the DAC and the receiver got.
fn run(sent: &[u32]) -> (Vec<u32>, Vec<u32>, Pio) {
    let mut pio = Pio::new();
    // The firmware drives the pins low before it starts either machine.
    pio.set_pindirs(1 << DATA | 1 << BCLK | 1 << WS, true);
    let (cl, mut cc) = common::load(&mut pio, &i2s::capture(DATA));
    cc.clock_divider = 1;
    pio.start(CAPTURE_SM, cc, cl.origin);
    let (tl, mut tc) = common::load(&mut pio, &i2s::tx(DATA));
    tc.out_base = DATA;
    tc.out_count = 1;
    tc.clock_divider = DIVIDER;
    pio.set_pindirs(1 << DATA | 1 << BCLK | 1 << WS, true);
    pio.start(TX_SM, tc, tl.origin + TX_ENTRY);
    let mut dac = Dac::default();
    let mut captured = Vec::new();
    let mut queue = sent.iter().copied();
    let cycles = (sent.len() as u64 + 2) * 64 * u64::from(DIVIDER);
    for _ in 0..cycles {
        while pio.tx_level(TX_SM) < 8 {
            match queue.next() {
                Some(w) => {
                    pio.push(TX_SM, w);
                }
                None => break,
            }
        }
        pio.step(0);
        dac.pads(pio.pads(0));
        while let Some(w) = pio.pull(CAPTURE_SM) {
            captured.push(w);
        }
    }
    (dac.frames, captured, pio)
}

#[test]
fn plt_140_i2s_frames_reach_the_dac_in_order() {
    let sent = frames(40);
    let (dac, captured, _) = run(&sent);
    // The DAC locks on at the first WS edge, inside the first frame, and
    // takes a frame once its right LSB is out, in the next frame's first
    // bit time: all frames but the first and the last.
    assert_eq!(dac[..], sent[1..1 + dac.len()]);
    assert!(dac.len() >= sent.len() - 2, "{} frames", dac.len());
    assert_eq!(captured[..], sent[..captured.len()]);
    assert!(
        captured.len() >= sent.len() - 1,
        "{} frames",
        captured.len()
    );
}

#[test]
fn plt_140_bclk_runs_32_clocks_per_frame_with_ws_half_and_half() {
    let mut pio = Pio::new();
    let (tl, mut tc) = common::load(&mut pio, &i2s::tx(DATA));
    tc.clock_divider = 1;
    pio.set_pindirs(1 << DATA | 1 << BCLK | 1 << WS, true);
    pio.start(TX_SM, tc, tl.origin + TX_ENTRY);
    for w in frames(8) {
        pio.push(TX_SM, w);
    }
    let mut rising = 0;
    let mut ws_high = 0;
    let mut last = 0u32;
    // Four frames after the entry bit time.
    for _ in 0..(2 + 4 * 64) {
        pio.step(0);
        let p = pio.pads(0);
        if p >> BCLK & 1 == 1 && last >> BCLK & 1 == 0 {
            rising += 1;
            ws_high += p >> WS & 1;
        }
        last = p;
    }
    assert_eq!(rising, 1 + 4 * 32);
    // The entry bit time has WS low; then 16 of every 32 bit clocks high.
    assert_eq!(ws_high, 4 * 16);
}

#[test]
fn plt_046_divider_gives_the_audio_rate() {
    // 200.4 MHz: 71.0 within 0.02 %.
    let (i, f) = i2s::divider(200_400_000);
    let rate = 200_400_000.0 / (f64::from(i) + f64::from(f) / 256.0) / 64.0;
    assert!((rate - 44_100.0).abs() / 44_100.0 < 1e-4, "{rate}");
    // 150 MHz: the fractional divider keeps the average rate.
    let (i, f) = i2s::divider(150_000_000);
    assert_eq!(i, 53);
    let rate = 150_000_000.0 / (f64::from(i) + f64::from(f) / 256.0) / 64.0;
    assert!((rate - 44_100.0).abs() / 44_100.0 < 2e-4, "{rate}");
}
