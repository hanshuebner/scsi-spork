//! The Basic board's arbitration and reselection program in the PIO
//! simulator (HW-15, HW-15a, HWB-3; SCSI-2 6.1.2, 6.1.4.1), with a model
//! of the board's bus chips and of other devices on the bus.
//!
//! One simulator cycle is one PIO clock. Minimum times are checked at
//! `PIO_MAX_HZ` (6.41 ns per cycle), maximum times at
//! `arbitration::MIN_HZ` (8.33 ns per cycle).

mod common;

use common::load;
use pio_sim::Pio;
use scsi_core::bus;
use spork_pio::PIO_MAX_HZ;
use spork_pio::basic::arbitration::{self, ABORT, CONNECTED, HIGHER, LOST, MIN_HZ, SKIP};
use spork_pio::basic::{
    ARB_EN, BSY_IN, BSY_OUT, CD, DATA_BASE, DB_DIR, IO, MSG, REQ, RST_OUT, SEL_IN, SEL_OUT, TGT_DIR,
};

const IDLE: u32 = u32::MAX;
const DATA: u32 = (bus::WORD_MASK as u32) << DATA_BASE;

/// Cycles at the fastest PIO clock that cover at least `ns`.
fn at_least(ns: u64) -> u64 {
    (ns * u64::from(PIO_MAX_HZ)).div_ceil(1_000_000_000)
}

/// Cycles at the slowest PIO clock that stay within `ns`.
fn at_most(ns: u64) -> u64 {
    ns * u64::from(MIN_HZ) / 1_000_000_000
}

/// Bus lines, true = asserted; `db` holds DB0–DB7 in bits 0–7, DBP in 8.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Lines {
    bsy: bool,
    sel: bool,
    io: bool,
    db: u16,
}

impl Lines {
    fn or(self, o: Lines) -> Lines {
        Lines {
            bsy: self.bsy | o.bsy,
            sel: self.sel | o.sel,
            io: self.io | o.io,
            db: self.db | o.db,
        }
    }
}

/// What the board puts on the bus for the GPIO levels `out`: the BSY and
/// SEL drivers, the ID driver addressed with `id`, the data transceiver
/// and the target half of the role transceiver.
fn board(out: u32, id: u8) -> Lines {
    let low = |pin: u8| out >> pin & 1 == 0;
    let mut db = 0;
    if !low(ARB_EN) {
        db |= 1 << id;
    }
    if !low(DB_DIR) {
        db |= !(out >> DATA_BASE) as u16 & bus::WORD_MASK;
    }
    Lines {
        bsy: low(BSY_OUT),
        sel: low(SEL_OUT),
        io: !low(TGT_DIR) && low(IO),
        db,
    }
}

/// The reselected initiator: answers SEL and I/O with its ID bit and BSY
/// released by asserting BSY after `answer` cycles (`None`: never), and
/// releases BSY once SEL is released.
struct Initiator {
    id: u8,
    answer: Option<u64>,
    seen: Option<u64>,
    bsy: bool,
}

impl Initiator {
    fn step(&mut self, now: u64, bus: Lines) -> Lines {
        let reselected = bus.sel && bus.io && bus.db & 1 << self.id != 0;
        if self.bsy {
            if !bus.sel {
                self.bsy = false;
            }
        } else if reselected && !bus.bsy && self.seen.is_none() {
            self.seen = Some(now);
        }
        if let (Some(seen), Some(answer)) = (self.seen, self.answer) {
            if now == seen + answer {
                self.bsy = true;
            }
        }
        Lines {
            bsy: self.bsy,
            ..Lines::default()
        }
    }
}

struct Run {
    /// The board's own lines and the whole bus, per cycle.
    ours: Vec<Lines>,
    bus: Vec<Lines>,
    pio: Pio,
    origin: u8,
}

impl Run {
    /// First cycle at or after `from` where `f` holds for our lines.
    fn first(&self, from: usize, f: impl Fn(&Lines) -> bool) -> Option<usize> {
        self.ours[from..].iter().position(f).map(|i| i + from)
    }

    fn pc(&self) -> u8 {
        self.pio.pc(0) - self.origin
    }
}

/// Runs the program for `id` reselecting `ini` for `cycles`, with the
/// other devices' lines given per cycle by `others`.
fn run(id: u8, ini: &mut Initiator, cycles: u64, others: impl Fn(u64) -> Lines) -> Run {
    let mut pio = Pio::new();
    let (l, cfg) = load(&mut pio, &arbitration::reselect());
    let [skip, higher] = arbitration::patch(id);
    pio.write_instr(l.origin + SKIP, skip);
    pio.write_instr(l.origin + HIGHER, higher);
    // What the firmware sets up: drivers released, directions low, I/O
    // prepared low with C/D, MSG and REQ high behind the role transceiver.
    let controls = 1 << SEL_OUT | 1 << BSY_OUT | 1 << ARB_EN | 1 << DB_DIR | 1 << TGT_DIR;
    let phase = 1 << IO | 1 << CD | 1 << MSG | 1 << REQ;
    pio.set_pins(controls | phase | 1 << RST_OUT, false);
    pio.set_pins(
        1 << SEL_OUT | 1 << BSY_OUT | 1 << CD | 1 << MSG | 1 << REQ,
        true,
    );
    pio.set_pindirs(controls | phase, true);
    pio.start(0, cfg, l.origin);
    assert!(pio.push(0, arbitration::word(id, ini.id)));

    let mut r = Run {
        ours: Vec::new(),
        bus: Vec::new(),
        pio,
        origin: l.origin,
    };
    let mut last = Lines::default();
    for now in 0..cycles {
        let out = r.pio.pads(IDLE);
        let ours = board(out, id);
        let theirs = others(now).or(ini.step(now, last));
        let bus = ours.or(theirs);
        let mut ext = IDLE & !DATA | u32::from(!bus.db & bus::WORD_MASK) << DATA_BASE;
        if bus.bsy {
            ext &= !(1 << BSY_IN);
        }
        if bus.sel {
            ext &= !(1 << SEL_IN);
        }
        r.ours.push(ours);
        r.bus.push(bus);
        last = bus;
        r.pio.step(ext);
    }
    r
}

fn never() -> Initiator {
    Initiator {
        id: 7,
        answer: None,
        seen: None,
        bsy: false,
    }
}

fn answering(id: u8, after: u64) -> Initiator {
    Initiator {
        id,
        answer: Some(after),
        seen: None,
        bsy: false,
    }
}

fn free(_: u64) -> Lines {
    Lines::default()
}

/// Another device arbitrating with `id` from cycle `at` on.
fn arbitrating(id: u8, at: u64) -> impl Fn(u64) -> Lines {
    move |t| {
        if t >= at {
            Lines {
                bsy: true,
                db: 1 << id,
                ..Lines::default()
            }
        } else {
            Lines::default()
        }
    }
}

#[test]
fn hw_15a_reselection_runs_to_the_connection() {
    let mut ini = answering(2, 30);
    let r = run(5, &mut ini, 6000, free);
    assert_eq!(r.pc(), CONNECTED);
    let end = *r.ours.last().unwrap();
    assert!(
        end.bsy && !end.sel && end.io,
        "BSY and I/O held, SEL released: {end:?}"
    );
    assert_eq!(
        end.db,
        !bus::to_levels(0x24) & bus::WORD_MASK,
        "IDs 5 and 2 with parity"
    );
    assert!(!ini.bsy, "the initiator released BSY after SEL");
}

#[test]
fn hw_15a_bus_free_then_arbitration_timing() {
    let r = run(3, &mut never(), 3000, free);
    let bsy = r.first(0, |l| l.bsy).unwrap() as u64;
    // BUS FREE from cycle 0: a bus settle delay plus the bus free delay.
    assert!(bsy >= at_least(400 + 800), "BSY at cycle {bsy}");
    assert!(
        bsy <= at_most(400 + 1800),
        "within the bus set delay of BUS FREE"
    );
    let id = r.first(0, |l| l.db & 1 << 3 != 0).unwrap() as u64;
    assert_eq!(id, bsy, "ID bit with BSY");
    assert!(
        r.ours.iter().all(|l| l.db & 0x100 == 0 || l.io),
        "DBP left alone in arbitration"
    );
    let sel = r.first(bsy as usize, |l| l.sel).unwrap() as u64;
    assert!(
        sel - bsy >= at_least(2400),
        "SEL after the arbitration delay"
    );
}

#[test]
fn hw_15a_busy_bus_delays_arbitration() {
    // BSY held by others until cycle 500, then a 600 ns gap, then BSY again
    // until 2000: the board arbitrates only after the last release.
    let gap = at_least(600);
    let others = move |t: u64| Lines {
        bsy: t < 500 || (500 + gap..2000).contains(&t),
        ..Lines::default()
    };
    let r = run(1, &mut never(), 5000, others);
    let bsy = r.first(0, |l| l.bsy).unwrap() as u64;
    assert!(bsy >= 2000 + at_least(1200), "BSY at cycle {bsy}");
}

#[test]
fn hw_15a_sel_on_the_bus_blocks_bus_free() {
    let others = |t: u64| Lines {
        sel: t < 1000,
        ..Lines::default()
    };
    let r = run(1, &mut never(), 4000, others);
    let bsy = r.first(0, |l| l.bsy).unwrap() as u64;
    assert!(bsy >= 1000 + at_least(1200));
}

#[test]
fn hw_15_hw_15a_higher_id_wins_for_every_pair() {
    for ours in 0..8u8 {
        for theirs in (0..8u8).filter(|&t| t != ours) {
            // The other device asserts BSY and its ID with the board.
            let r0 = run(ours, &mut never(), 400, free);
            let at = r0.first(0, |l| l.bsy).unwrap() as u64;
            let r = run(ours, &mut never(), 4000, arbitrating(theirs, at));
            let won = r.first(0, |l| l.sel).is_some();
            assert_eq!(won, ours > theirs, "ID {ours} against {theirs}");
            if !won {
                assert_eq!(r.pc(), LOST);
                assert_eq!(*r.ours.last().unwrap(), Lines::default(), "all released");
            }
        }
    }
}

#[test]
fn hw_15a_loser_releases_within_the_bus_clear_delay() {
    // ID 6 arbitrates with the board (ID 2) and selects after its own
    // arbitration delay.
    let r0 = run(2, &mut never(), 400, free);
    let at = r0.first(0, |l| l.bsy).unwrap() as u64;
    let sel_at = at + at_least(2400);
    let winner = move |t: u64| Lines {
        bsy: t >= at,
        sel: t >= sel_at,
        db: if t >= at { 1 << 6 } else { 0 },
        ..Lines::default()
    };
    let r = run(2, &mut never(), 4000, winner);
    let released = r.first(at as usize, |l| !l.bsy && l.db == 0).unwrap() as u64;
    assert!(
        released <= sel_at + at_most(800),
        "released at {released}, SEL at {sel_at}"
    );
    assert_eq!(r.pc(), LOST);
}

#[test]
fn hw_15a_sel_from_another_device_loses() {
    // A lower ID that asserts SEL during the arbitration delay.
    let r0 = run(4, &mut never(), 400, free);
    let at = r0.first(0, |l| l.bsy).unwrap() as u64;
    let other = move |t: u64| Lines {
        bsy: t >= at,
        sel: t >= at + 100,
        db: if t >= at { 1 } else { 0 },
        ..Lines::default()
    };
    let r = run(4, &mut never(), 4000, other);
    assert_eq!(r.pc(), LOST);
    assert!(r.first(0, |l| l.sel).is_none());
}

#[test]
fn hw_15a_reselection_timing() {
    let mut ini = answering(0, 50);
    let r = run(6, &mut ini, 6000, free);
    let sel = r.first(0, |l| l.sel).unwrap();
    let io = r.first(sel, |l| l.io).unwrap();
    assert!(
        io as u64 - sel as u64 >= at_least(800 + 400),
        "I/O after bus clear + settle"
    );
    let data = r
        .first(sel, |l| l.db == !bus::to_levels(0x41) & bus::WORD_MASK)
        .unwrap();
    assert!(data >= io, "data with or after I/O");
    let released = r.first(data, |l| !l.bsy).unwrap();
    assert!(
        released as u64 - data as u64 >= at_least(90),
        "two deskew delays"
    );
    assert!(
        r.ours[released..]
            .iter()
            .take_while(|l| !l.bsy)
            .all(|l| l.sel && l.io)
    );
    let again = r.first(released, |l| l.bsy).unwrap();
    let ini_bsy = r.bus[released..].iter().position(|l| l.bsy).unwrap() + released;
    assert!(again > ini_bsy, "BSY asserted after the initiator's");
    let sel_off = r.first(again, |l| !l.sel).unwrap();
    assert!(
        sel_off as u64 - again as u64 >= at_least(90),
        "SEL two deskew delays after BSY"
    );
}

#[test]
fn hw_15a_reselection_waits_for_the_initiator_and_aborts() {
    let mut ini = never();
    let mut r = run(1, &mut ini, 20_000, free);
    // Still waiting: SEL, I/O and the data bus held, BSY released.
    let held = *r.ours.last().unwrap();
    assert!(held.sel && held.io && !held.bsy, "{held:?}");
    // The CPU's selection time-out: stop and force the release.
    r.pio.set_enabled(0, false);
    for i in ABORT {
        r.pio.exec(0, i);
    }
    let out = r.pio.pads(IDLE);
    assert_eq!(board(out, 1), Lines::default(), "everything released");
    assert_eq!(r.pio.driven().1 & DATA, 0, "data pins are inputs");
}

#[test]
fn hw_15a_data_pins_stay_inputs_until_the_win() {
    let r = run(3, &mut never(), 400, free);
    assert_eq!(r.pio.driven().1 & DATA, 0);
    assert!(
        r.ours.iter().all(|l| !l.io),
        "I/O released while arbitrating"
    );
}

#[test]
fn hw_15a_patches_for_every_id() {
    for id in 0..8u8 {
        let [skip, higher] = arbitration::patch(id);
        // out null, 8 + id
        assert_eq!(skip & 0xE0E0, 0x6060);
        assert_eq!(skip & 0x1F, u16::from(8 + id));
        if id == 7 {
            assert_eq!(higher, 0xE040, "set y, 0");
        } else {
            assert_eq!(higher & 0xE0E0, 0x6040);
            assert_eq!(higher & 0x1F, u16::from(7 - id));
        }
    }
    // The program text holds the ID 0 patches at those indices.
    let p = arbitration::reselect();
    assert_eq!(
        &p.program.code[usize::from(SKIP)..=usize::from(HIGHER)],
        &arbitration::patch(0)
    );
}
