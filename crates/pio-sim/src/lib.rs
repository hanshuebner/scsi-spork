//! Cycle-level simulator of one RP2040/RP2350 PIO block, for host tests of
//! PIO programs.
//!
//! The model follows the RP2040 datasheet, chapter 3 (PIO):
//!
//! - 32 instruction slots, four state machines, 4-entry TX and RX FIFOs.
//! - Each state machine executes one instruction per cycle; a stalled
//!   instruction repeats; the delay of an instruction starts after it
//!   completes. Side-set takes effect on every cycle an instruction
//!   executes, stalled cycles included, and holds through its delay.
//! - Pin outputs and directions are shared registers; when several state
//!   machines write a pin in the same cycle the highest-numbered one wins.
//! - Inputs pass a two-flop synchronizer, so a state machine sees the pad
//!   level of two cycles earlier (unless bypassed).
//! - `TXSTALL` is set on every cycle a state machine stalls on an empty TX
//!   FIFO (blocking `pull`, or `out` with autopull); `RXSTALL` likewise for
//!   a full RX FIFO.
//!
//! State machines run at the system clock divided by an integer. Not
//! modelled: `exec` destinations, `irq wait`, FIFO joining and
//! the RP2350 additions (`wait jmppin`, `mov pindirs`, FIFO random access).

use std::collections::VecDeque;

const FIFO_DEPTH: usize = 4;

/// Shift register settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shift {
    /// Autopush/autopull threshold in bits, 1–32.
    pub threshold: u8,
    /// Shift towards bit 0.
    pub right: bool,
    /// Autopush (ISR) or autopull (OSR).
    pub auto: bool,
}

impl Default for Shift {
    fn default() -> Self {
        Shift {
            threshold: 32,
            right: true,
            auto: false,
        }
    }
}

/// Side-set settings of a program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideSet {
    /// Bits of the delay/side-set field used for side-set, including the
    /// enable bit of an optional side-set.
    pub bits: u8,
    pub optional: bool,
    /// Side-set writes pin directions instead of levels.
    pub pindirs: bool,
}

/// State machine configuration (the SMx_EXECCTRL, SMx_SHIFTCTRL and
/// SMx_PINCTRL fields this simulator models).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SmConfig {
    pub wrap_bottom: u8,
    pub wrap_top: u8,
    pub side_set: SideSet,
    pub side_set_base: u8,
    pub out_base: u8,
    pub out_count: u8,
    pub set_base: u8,
    pub set_count: u8,
    pub in_base: u8,
    pub jmp_pin: u8,
    pub shift_in: Shift,
    pub shift_out: Shift,
    /// FJOIN_TX: an 8-entry TX FIFO and no RX FIFO.
    pub join_tx: bool,
    /// Integer clock divider; 0 and 1 run at the system clock.
    pub clock_divider: u16,
    /// EXECCTRL STATUS_SEL and STATUS_N: `mov status` reads all ones while
    /// the TX (or, with `status_rx`, the RX) FIFO holds fewer than
    /// `status_n` words, zero otherwise.
    pub status_rx: bool,
    pub status_n: u8,
}

/// Where a program was loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loaded {
    /// Address of the first instruction.
    pub origin: u8,
    pub len: u8,
    pub wrap_bottom: u8,
    pub wrap_top: u8,
    pub side_set: SideSet,
}

impl Loaded {
    /// A configuration running this program, with every pin setting zero
    /// and default shift settings.
    pub fn config(&self) -> SmConfig {
        SmConfig {
            wrap_bottom: self.wrap_bottom,
            wrap_top: self.wrap_top,
            side_set: self.side_set,
            ..SmConfig::default()
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Sm {
    cfg: SmConfig,
    enabled: bool,
    pc: u8,
    x: u32,
    y: u32,
    isr: u32,
    isr_count: u8,
    osr: u32,
    osr_count: u8,
    tx: VecDeque<u32>,
    rx: VecDeque<u32>,
    delay: u8,
    tx_stall: bool,
    rx_stall: bool,
}

/// Outcome of executing an instruction for one cycle.
enum Step {
    Next,
    Jump(u8),
    Stall,
}

/// Writes `count` bits of `value` to the pin register `levels`, starting
/// at pin `base` and wrapping at 32.
fn write_pins(levels: &mut u32, base: u8, count: u8, value: u32) {
    for k in 0..count {
        let pin = (base + k) % 32;
        let bit = (value >> k) & 1;
        *levels = (*levels & !(1 << pin)) | (bit << pin);
    }
}

/// One PIO block.
#[derive(Clone, Debug)]
pub struct Pio {
    mem: [u16; 32],
    used: u32,
    sms: [Sm; 4],
    out_level: u32,
    out_dir: u32,
    irq: u8,
    /// Pad levels of the last two cycles, newest first.
    sync: [u32; 2],
    sync_bypass: u32,
    cycle: u64,
}

impl Default for Pio {
    fn default() -> Self {
        Self::new()
    }
}

impl Pio {
    pub fn new() -> Self {
        Pio {
            mem: [0; 32],
            used: 0,
            sms: Default::default(),
            out_level: 0,
            out_dir: 0,
            irq: 0,
            sync: [u32::MAX; 2],
            sync_bypass: 0,
            cycle: 0,
        }
    }

    /// Loads a program at its origin, or else at the lowest free address,
    /// relocating jump targets.
    /// Writes instruction memory directly, as the CPU patches a loaded
    /// program.
    pub fn write_instr(&mut self, addr: u8, instr: u16) {
        self.mem[usize::from(addr) % 32] = instr;
    }

    /// The instruction at `addr`.
    pub fn instr(&self, addr: u8) -> u16 {
        self.mem[usize::from(addr) % 32]
    }

    pub fn load<const N: usize>(&mut self, program: &pio::Program<N>) -> Loaded {
        let len = program.code.len() as u8;
        let fits = |o: u8| {
            let mask = ((1u64 << len) - 1) as u32;
            o as usize + len as usize <= 32 && self.used & (mask << o) == 0
        };
        let origin = match program.origin {
            Some(o) => {
                assert!(fits(o), "program does not fit at {o}");
                o
            }
            None => (0..32).find(|&o| fits(o)).expect("no room for the program"),
        };
        for (i, &instr) in program.code.iter().enumerate() {
            let relocated = if instr >> 13 == 0 {
                (instr & !0x1F) | ((instr + u16::from(origin)) & 0x1F)
            } else {
                instr
            };
            self.mem[usize::from(origin) + i] = relocated;
        }
        self.used |= (((1u64 << len) - 1) as u32) << origin;
        let ss = program.side_set;
        Loaded {
            origin,
            len,
            wrap_bottom: program.wrap.target + origin,
            wrap_top: program.wrap.source + origin,
            side_set: SideSet {
                bits: ss.bits(),
                optional: ss.optional(),
                pindirs: ss.pindirs(),
            },
        }
    }

    /// Configures state machine `sm`, restarts it at `pc` and enables it,
    /// with empty FIFOs.
    pub fn start(&mut self, sm: usize, cfg: SmConfig, pc: u8) {
        let s = &mut self.sms[sm];
        s.enabled = false;
        s.tx.clear();
        s.rx.clear();
        s.cfg = cfg;
        self.restart(sm);
        let s = &mut self.sms[sm];
        s.pc = pc;
        s.enabled = true;
    }

    /// SMx_RESTART: clears shift counters, delay and stall state.
    pub fn restart(&mut self, sm: usize) {
        let s = &mut self.sms[sm];
        s.isr = 0;
        s.isr_count = 0;
        s.osr = 0;
        s.osr_count = 32;
        s.delay = 0;
    }

    pub fn set_enabled(&mut self, sm: usize, on: bool) {
        self.sms[sm].enabled = on;
    }

    /// The equivalent of `set pins` executed for each pin in `mask`.
    pub fn set_pins(&mut self, mask: u32, high: bool) {
        self.out_level = if high {
            self.out_level | mask
        } else {
            self.out_level & !mask
        };
    }

    /// The equivalent of `set pindirs` executed for each pin in `mask`.
    pub fn set_pindirs(&mut self, mask: u32, output: bool) {
        self.out_dir = if output {
            self.out_dir | mask
        } else {
            self.out_dir & !mask
        };
    }

    /// SMx_INSTR: executes `instr` at once, as the CPU forces an instruction
    /// into a state machine, whether it is enabled or not. Its side-set
    /// applies; a stall leaves the state machine unchanged; a jump sets the
    /// program counter. The delay field counts as side-set or ignored.
    pub fn exec(&mut self, sm: usize, instr: u16) {
        let inp = self.sync[1];
        let Pio {
            sms,
            out_level,
            out_dir,
            irq,
            ..
        } = self;
        let s = &mut sms[sm];
        side_set(s, instr, out_level, out_dir);
        if let Step::Jump(a) = execute(s, instr, inp, out_level, out_dir, irq, sm) {
            s.pc = a;
        }
    }

    /// Bypasses the input synchronizer for the pins in `mask`.
    pub fn set_input_sync_bypass(&mut self, mask: u32) {
        self.sync_bypass = mask;
    }

    /// Writes to the TX FIFO; `false` when it is full.
    pub fn push(&mut self, sm: usize, word: u32) -> bool {
        let depth = if self.sms[sm].cfg.join_tx {
            2 * FIFO_DEPTH
        } else {
            FIFO_DEPTH
        };
        let tx = &mut self.sms[sm].tx;
        if tx.len() == depth {
            return false;
        }
        tx.push_back(word);
        true
    }

    /// Reads the RX FIFO.
    pub fn pull(&mut self, sm: usize) -> Option<u32> {
        self.sms[sm].rx.pop_front()
    }

    pub fn tx_level(&self, sm: usize) -> usize {
        self.sms[sm].tx.len()
    }

    pub fn rx_level(&self, sm: usize) -> usize {
        self.sms[sm].rx.len()
    }

    /// Reads and clears FDEBUG.TXSTALL for `sm`.
    pub fn take_tx_stall(&mut self, sm: usize) -> bool {
        std::mem::take(&mut self.sms[sm].tx_stall)
    }

    /// Reads and clears FDEBUG.RXSTALL for `sm`.
    pub fn take_rx_stall(&mut self, sm: usize) -> bool {
        std::mem::take(&mut self.sms[sm].rx_stall)
    }

    pub fn pc(&self, sm: usize) -> u8 {
        self.sms[sm].pc
    }

    pub fn x(&self, sm: usize) -> u32 {
        self.sms[sm].x
    }

    /// Cycles run so far.
    pub fn cycle(&self) -> u64 {
        self.cycle
    }

    /// Output levels of the PIO for pins it drives (direction out).
    pub fn driven(&self) -> (u32, u32) {
        (self.out_level, self.out_dir)
    }

    /// Pad levels: the PIO output where the PIO drives a pin, `external`
    /// elsewhere.
    pub fn pads(&self, external: u32) -> u32 {
        (self.out_level & self.out_dir) | (external & !self.out_dir)
    }

    /// Runs one cycle with the pins not driven by the PIO at `external`.
    pub fn step(&mut self, external: u32) {
        let pads = self.pads(external);
        let seen = (self.sync[1] & !self.sync_bypass) | (pads & self.sync_bypass);
        for i in 0..4 {
            self.tick(i, seen);
        }
        self.sync = [pads, self.sync[0]];
        self.cycle += 1;
    }

    fn tick(&mut self, i: usize, inp: u32) {
        let div = u64::from(self.sms[i].cfg.clock_divider.max(1));
        if self.cycle % div != 0 {
            return;
        }
        let Pio {
            mem,
            sms,
            out_level,
            out_dir,
            irq,
            ..
        } = self;
        let sm = &mut sms[i];
        if !sm.enabled {
            return;
        }
        if sm.delay > 0 {
            sm.delay -= 1;
            return;
        }
        let instr = mem[usize::from(sm.pc)];
        let delay = delay_of(sm, instr);
        side_set(sm, instr, out_level, out_dir);

        let step = execute(sm, instr, inp, out_level, out_dir, irq, i);
        match step {
            Step::Stall => {}
            Step::Next => {
                sm.pc = if sm.pc == sm.cfg.wrap_top {
                    sm.cfg.wrap_bottom
                } else {
                    (sm.pc + 1) % 32
                };
                sm.delay = delay;
            }
            Step::Jump(a) => {
                sm.pc = a;
                sm.delay = delay;
            }
        }
    }
}

/// The delay of `instr` under the state machine's side-set settings.
fn delay_of(sm: &Sm, instr: u16) -> u8 {
    let field = ((instr >> 8) & 0x1F) as u8;
    field & ((1u8 << (5 - sm.cfg.side_set.bits)) - 1)
}

/// Applies the side-set of `instr`, if any.
fn side_set(sm: &Sm, instr: u16, out_level: &mut u32, out_dir: &mut u32) {
    let ss = sm.cfg.side_set;
    if ss.bits == 0 {
        return;
    }
    let side = ((instr >> 8) & 0x1F) as u8 >> (5 - ss.bits);
    let (enabled, value, count) = if ss.optional {
        (
            side >> (ss.bits - 1) & 1 == 1,
            side & ((1 << (ss.bits - 1)) - 1),
            ss.bits - 1,
        )
    } else {
        (true, side, ss.bits)
    };
    if enabled {
        let target = if ss.pindirs { out_dir } else { out_level };
        write_pins(target, sm.cfg.side_set_base, count, u32::from(value));
    }
}

fn mask(bits: u8) -> u32 {
    if bits >= 32 {
        u32::MAX
    } else {
        (1 << bits) - 1
    }
}

fn count(field: u16) -> u8 {
    match (field & 0x1F) as u8 {
        0 => 32,
        n => n,
    }
}

fn execute(
    sm: &mut Sm,
    instr: u16,
    inp: u32,
    out_level: &mut u32,
    out_dir: &mut u32,
    irq: &mut u8,
    index: usize,
) -> Step {
    let arg = (instr >> 5) & 0x7;
    let low = instr & 0x1F;
    let in_pins = inp.rotate_right(u32::from(sm.cfg.in_base));
    match instr >> 13 {
        // JMP
        0 => {
            let take = match arg {
                0 => true,
                1 => sm.x == 0,
                2 => {
                    let t = sm.x != 0;
                    sm.x = sm.x.wrapping_sub(1);
                    t
                }
                3 => sm.y == 0,
                4 => {
                    let t = sm.y != 0;
                    sm.y = sm.y.wrapping_sub(1);
                    t
                }
                5 => sm.x != sm.y,
                6 => inp >> sm.cfg.jmp_pin & 1 == 1,
                _ => sm.osr_count < sm.cfg.shift_out.threshold,
            };
            if take {
                Step::Jump(low as u8)
            } else {
                Step::Next
            }
        }
        // WAIT
        1 => {
            let polarity = (instr >> 7) & 1 == 1;
            let index_bits = low as u8;
            let level = match (instr >> 5) & 0x3 {
                0 => inp >> index_bits & 1 == 1,
                1 => in_pins >> index_bits & 1 == 1,
                2 => {
                    let n = irq_index(index_bits, index);
                    let set = *irq >> n & 1 == 1;
                    if set && polarity {
                        *irq &= !(1 << n);
                    }
                    set
                }
                _ => panic!("wait jmppin is not modelled"),
            };
            if level == polarity {
                Step::Next
            } else {
                Step::Stall
            }
        }
        // IN
        2 => {
            let n = count(low);
            let shift = sm.cfg.shift_in;
            if shift.auto && sm.isr_count + n >= shift.threshold && sm.rx.len() == FIFO_DEPTH {
                sm.rx_stall = true;
                return Step::Stall;
            }
            let value = match arg {
                0 => in_pins,
                1 => sm.x,
                2 => sm.y,
                3 => 0,
                5 => {
                    let level = if sm.cfg.status_rx {
                        sm.rx.len()
                    } else {
                        sm.tx.len()
                    };
                    if level < usize::from(sm.cfg.status_n) {
                        u32::MAX
                    } else {
                        0
                    }
                }
                6 => sm.isr,
                7 => sm.osr,
                _ => panic!("reserved IN source"),
            } & mask(n);
            sm.isr = if n == 32 {
                value
            } else if shift.right {
                (sm.isr >> n) | (value << (32 - n))
            } else {
                (sm.isr << n) | value
            };
            sm.isr_count = (sm.isr_count + n).min(32);
            if shift.auto && sm.isr_count >= shift.threshold {
                sm.rx.push_back(sm.isr);
                sm.isr = 0;
                sm.isr_count = 0;
            }
            Step::Next
        }
        // OUT
        3 => {
            let n = count(low);
            let shift = sm.cfg.shift_out;
            if shift.auto && sm.osr_count >= shift.threshold {
                match sm.tx.pop_front() {
                    Some(w) => {
                        sm.osr = w;
                        sm.osr_count = 0;
                    }
                    None => {
                        sm.tx_stall = true;
                        return Step::Stall;
                    }
                }
            }
            let value = if n == 32 {
                let v = sm.osr;
                sm.osr = 0;
                v
            } else if shift.right {
                let v = sm.osr & mask(n);
                sm.osr >>= n;
                v
            } else {
                let v = sm.osr >> (32 - n);
                sm.osr <<= n;
                v
            };
            sm.osr_count = (sm.osr_count + n).min(32);
            match arg {
                0 => write_pins(out_level, sm.cfg.out_base, sm.cfg.out_count, value),
                1 => sm.x = value,
                2 => sm.y = value,
                3 => {}
                4 => write_pins(out_dir, sm.cfg.out_base, sm.cfg.out_count, value),
                5 => return Step::Jump((value & 0x1F) as u8),
                6 => {
                    sm.isr = value;
                    sm.isr_count = n;
                }
                _ => panic!("out exec is not modelled"),
            }
            Step::Next
        }
        // PUSH / PULL
        4 => {
            let if_flag = (instr >> 6) & 1 == 1;
            let block = (instr >> 5) & 1 == 1;
            if instr & 0x80 == 0 {
                if if_flag && sm.isr_count < sm.cfg.shift_in.threshold {
                    return Step::Next;
                }
                if sm.rx.len() == FIFO_DEPTH {
                    if block {
                        sm.rx_stall = true;
                        return Step::Stall;
                    }
                } else {
                    sm.rx.push_back(sm.isr);
                }
                sm.isr = 0;
                sm.isr_count = 0;
            } else {
                if if_flag && sm.osr_count < sm.cfg.shift_out.threshold {
                    return Step::Next;
                }
                match sm.tx.pop_front() {
                    Some(w) => sm.osr = w,
                    None if block => {
                        sm.tx_stall = true;
                        return Step::Stall;
                    }
                    None => sm.osr = sm.x,
                }
                sm.osr_count = 0;
            }
            Step::Next
        }
        // MOV
        5 => {
            let source = match instr & 0x7 {
                0 => in_pins,
                1 => sm.x,
                2 => sm.y,
                3 => 0,
                6 => sm.isr,
                7 => sm.osr,
                _ => panic!("mov source is not modelled"),
            };
            let value = match (instr >> 3) & 0x3 {
                0 => source,
                1 => !source,
                2 => source.reverse_bits(),
                _ => panic!("reserved MOV operation"),
            };
            match arg {
                0 => write_pins(out_level, sm.cfg.out_base, sm.cfg.out_count, value),
                1 => sm.x = value,
                2 => sm.y = value,
                5 => return Step::Jump((value & 0x1F) as u8),
                6 => {
                    sm.isr = value;
                    sm.isr_count = 0;
                }
                7 => {
                    sm.osr = value;
                    sm.osr_count = 0;
                }
                _ => panic!("mov destination is not modelled"),
            }
            Step::Next
        }
        // IRQ
        6 => {
            assert!((instr >> 5) & 1 == 0, "irq wait is not modelled");
            let n = irq_index(low as u8, index);
            if (instr >> 6) & 1 == 1 {
                *irq &= !(1 << n);
            } else {
                *irq |= 1 << n;
            }
            Step::Next
        }
        // SET
        _ => {
            let value = u32::from(low);
            match arg {
                0 => write_pins(out_level, sm.cfg.set_base, sm.cfg.set_count, value),
                1 => sm.x = value,
                2 => sm.y = value,
                4 => write_pins(out_dir, sm.cfg.set_base, sm.cfg.set_count, value),
                _ => panic!("reserved SET destination"),
            }
            Step::Next
        }
    }
}

/// IRQ flag number of an IRQ/WAIT index, with the state machine offset for
/// relative indices (bit 4).
fn irq_index(index: u8, sm: usize) -> u8 {
    if index & 0x10 != 0 {
        (index & 0x4) | ((index + sm as u8) & 0x3)
    } else {
        index & 0x7
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(program: pio::Program<32>) -> (Pio, Loaded) {
        let mut pio = Pio::new();
        let l = pio.load(&program);
        (pio, l)
    }

    #[test]
    fn set_with_side_set_and_delay() {
        let (mut pio, l) = load(
            pio::pio_asm!(
                ".side_set 1 opt",
                "    set pins, 1 side 1 [2]",
                "    set pins, 0",
            )
            .program,
        );
        let mut cfg = l.config();
        cfg.set_base = 4;
        cfg.set_count = 1;
        cfg.side_set_base = 5;
        pio.set_pindirs(0x30, true);
        pio.start(0, cfg, l.origin);
        pio.step(0);
        assert_eq!(pio.pads(0) & 0x30, 0x30);
        // Two delay cycles hold the pins.
        pio.step(0);
        pio.step(0);
        assert_eq!(pio.pads(0) & 0x30, 0x30);
        pio.step(0);
        assert_eq!(pio.pads(0) & 0x30, 0x20, "side-set stays, set pins clears");
    }

    #[test]
    fn wait_sees_inputs_two_cycles_late() {
        let (mut pio, l) = load(pio::pio_asm!("wait 1 gpio 3", "set x, 7").program);
        pio.start(0, l.config(), l.origin);
        pio.step(0);
        pio.step(1 << 3);
        pio.step(1 << 3);
        assert_eq!(pio.pc(0), l.origin, "still waiting");
        pio.step(1 << 3);
        assert_eq!(pio.pc(0), l.origin + 1);
    }

    #[test]
    fn autopull_stalls_and_flags_txstall() {
        let (mut pio, l) = load(pio::pio_asm!(".wrap_target", "out x, 8", ".wrap").program);
        let mut cfg = l.config();
        cfg.shift_out = Shift {
            threshold: 8,
            right: true,
            auto: true,
        };
        pio.start(0, cfg, l.origin);
        pio.step(0);
        assert!(pio.take_tx_stall(0));
        assert!(!pio.take_tx_stall(0), "read clears");
        pio.step(0);
        assert!(pio.take_tx_stall(0), "set again while stalled");
        pio.push(0, 0x1234);
        pio.step(0);
        assert_eq!(pio.x(0), 0x34);
        assert!(!pio.take_tx_stall(0));
    }

    #[test]
    fn autopush_shift_left_keeps_bits_low() {
        let (mut pio, l) = load(pio::pio_asm!(".wrap_target", "in pins, 9", ".wrap").program);
        let mut cfg = l.config();
        cfg.in_base = 0;
        cfg.shift_in = Shift {
            threshold: 9,
            right: false,
            auto: true,
        };
        pio.set_input_sync_bypass(u32::MAX);
        pio.start(0, cfg, l.origin);
        pio.step(0x1A5 | 0xF000);
        assert_eq!(pio.pull(0), Some(0x1A5));
    }

    #[test]
    fn jmp_x_decrement_loops_count_plus_one_times() {
        let (mut pio, l) = load(
            pio::pio_asm!(
                "    set x, 2",
                "lp:",
                "    in null, 1",
                "    jmp x-- lp",
                "    set y, 5",
            )
            .program,
        );
        let mut cfg = l.config();
        cfg.shift_in.threshold = 32;
        pio.start(0, cfg, l.origin);
        // set, three times in + jmp, set: 8 cycles.
        for _ in 0..8 {
            pio.step(0);
        }
        assert_eq!(pio.sms[0].isr_count, 3);
        assert_eq!(pio.sms[0].y, 5);
    }

    #[test]
    fn programs_relocate_jumps() {
        let mut pio = Pio::new();
        let a = pio.load(&pio::pio_asm!("nop", "nop").program);
        let b = pio.load(&pio::pio_asm!("top:", "set x, 1", "jmp top").program);
        assert_eq!(a.origin, 0);
        assert_eq!(b.origin, 2);
        pio.start(0, b.config(), b.origin);
        pio.step(0);
        pio.step(0);
        assert_eq!(pio.pc(0), 2);
    }
}
