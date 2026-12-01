//! Seeded random-input testing for the host tests of the `no_std` crates:
//! a xorshift PRNG, byte mutators, and an iteration driver that names the
//! seed of a failing iteration and aborts on a hang.
//!
//! Every iteration runs with its own seed, derived from the base seed and
//! the iteration number, so a failure reproduces on its own. Environment:
//!
//! | Variable | Meaning |
//! |---|---|
//! | `SPORK_FUZZ_ITERS` | Iterations per target; unset, each target runs its small default so `cargo test` stays fast |
//! | `SPORK_FUZZ_SEED` | Base seed (decimal or `0x` hex); default fixed |
//! | `SPORK_FUZZ_REPLAY` | Runs only the iteration with this seed, without catching its panic |
//! | `SPORK_FUZZ_HANG_SECS` | Seconds one iteration may take before the process aborts as hung (default 60) |
//! | `SPORK_FUZZ_KEEP_GOING` | Collects every distinct panic location and fails at the end |
//!
//! Long runs: `SPORK_FUZZ_ITERS=10000000 cargo test --release -p <crate>
//! --test fuzz -- --nocapture`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Xorshift64* generator.
#[derive(Clone, Debug)]
pub struct Rng(u64);

/// Values at the edges of integer ranges and field widths.
const INTERESTING: [u64; 22] = [
    0,
    1,
    2,
    3,
    4,
    7,
    8,
    0x10,
    0x7F,
    0x80,
    0xFF,
    0x100,
    0x200,
    0x7FFF,
    0x8000,
    0xFFFF,
    0x1_0000,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
    0x1_0000_0000,
    u64::MAX,
];

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(splitmix(seed) | 1)
    }

    pub fn u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn u32(&mut self) -> u32 {
        (self.u64() >> 32) as u32
    }

    pub fn u8(&mut self) -> u8 {
        (self.u64() >> 56) as u8
    }

    /// Uniform in `0..n`; `n` > 0.
    pub fn below(&mut self, n: u64) -> u64 {
        self.u64() % n
    }

    /// Uniform in `0..n` as `usize`; `n` > 0.
    pub fn index(&mut self, n: usize) -> usize {
        self.below(n as u64) as usize
    }

    /// Uniform in `lo..=hi`.
    pub fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi - lo + 1)
    }

    /// True with probability 1/`n`.
    pub fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    pub fn bool(&mut self) -> bool {
        self.u64() & 1 != 0
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.index(items.len())]
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.u8()).collect()
    }

    /// A number biased toward edge values, small values and powers of
    /// two, near them by ±1.
    pub fn number(&mut self) -> u64 {
        let v = match self.below(6) {
            0 => *self.pick(&INTERESTING),
            1 => self.below(16),
            2 => self.below(512),
            3 => 1u64 << self.below(64),
            4 => self.u64() >> self.below(64),
            _ => self.u64(),
        };
        match self.below(8) {
            0 => v.wrapping_add(1),
            1 => v.wrapping_sub(1),
            _ => v,
        }
    }

    /// A length in `0..=max`, biased toward short ones.
    pub fn len(&mut self, max: usize) -> usize {
        let cap = match self.below(4) {
            0 => 8,
            1 => 64,
            2 => 1024,
            _ => max,
        }
        .min(max);
        self.index(cap + 1)
    }
}

/// Applies 1 to 8 random mutations to `data`, keeping it at most `max`
/// bytes long. `dict` holds tokens of the input language to insert or
/// write over the data.
pub fn mutate(rng: &mut Rng, data: &mut Vec<u8>, dict: &[&[u8]], max: usize) {
    let n = 1 + rng.below(8);
    for _ in 0..n {
        let len = data.len();
        match rng.below(12) {
            0 if len > 0 => {
                let i = rng.index(len);
                data[i] ^= 1 << rng.below(8);
            }
            1 if len > 0 => {
                let i = rng.index(len);
                data[i] = rng.u8();
            }
            2 if len > 0 => {
                let i = rng.index(len);
                data[i] = *rng.pick(&[0, 1, 2, 0x7F, 0x80, 0xFF, b'\n', b'\r', b' ', b'"']);
            }
            3 => {
                let i = rng.index(len + 1);
                let add = rng.len(16);
                let bytes = rng.bytes(add);
                data.splice(i..i, bytes);
            }
            4 if len > 0 => {
                let i = rng.index(len);
                let j = (i + rng.len(len - i)).min(len);
                data.drain(i..j);
            }
            5 if len > 0 => {
                let i = rng.index(len);
                let j = (i + rng.len(len - i)).min(len);
                let copy = data[i..j].to_vec();
                let at = rng.index(len + 1);
                data.splice(at..at, copy);
            }
            6 | 7 if !dict.is_empty() => {
                let tok = *rng.pick(dict);
                let i = rng.index(len + 1);
                data.splice(i..i, tok.iter().copied());
            }
            8 if !dict.is_empty() && len > 0 => {
                let tok = *rng.pick(dict);
                let i = rng.index(len);
                let j = (i + tok.len()).min(len);
                data.splice(i..j, tok.iter().copied());
            }
            9 if len > 0 => {
                let i = rng.index(len);
                let width = *rng.pick(&[1usize, 2, 4, 8]);
                let v = rng.number();
                let b = if rng.bool() {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                };
                let b = if rng.bool() {
                    &b[..width]
                } else {
                    &b[8 - width..]
                };
                let j = (i + width).min(len);
                data[i..j].copy_from_slice(&b[..j - i]);
            }
            10 if len > 0 => {
                data.truncate(rng.index(len));
            }
            _ if len > 1 => {
                let i = rng.index(len);
                let j = rng.index(len);
                data.swap(i, j);
            }
            _ => data.push(rng.u8()),
        }
    }
    data.truncate(max);
}

fn env_u64(name: &str) -> Option<u64> {
    let v = std::env::var(name).ok()?;
    let v = v.trim();
    match v.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => v.parse().ok(),
    }
}

/// Whether `SPORK_FUZZ_ITERS` asks for a long run.
pub fn long_run() -> bool {
    env_u64("SPORK_FUZZ_ITERS").is_some()
}

thread_local! {
    static LAST_PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

static HOOK: Once = Once::new();

/// Records the location of each panic for the keep-going summary.
fn install_hook() {
    HOOK.call_once(|| {
        let default = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let loc = info
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()))
                .unwrap_or_default();
            let msg = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_default();
            let first = LAST_PANIC.with(|p| p.borrow_mut().replace(format!("{loc}: {msg}")));
            if first.is_none() && std::env::var_os("SPORK_FUZZ_KEEP_GOING").is_none() {
                default(info);
            }
        }));
    });
}

/// Runs `f` for `SPORK_FUZZ_ITERS` iterations (else `default_iters`),
/// each with a fresh [`Rng`]. A panic names the iteration seed for
/// `SPORK_FUZZ_REPLAY`; an iteration that runs longer than
/// `SPORK_FUZZ_HANG_SECS` aborts the process with its seed.
pub fn run(name: &str, default_iters: u64, mut f: impl FnMut(&mut Rng)) {
    if let Some(seed) = env_u64("SPORK_FUZZ_REPLAY") {
        eprintln!("fuzz {name}: replaying seed {seed:#x}");
        f(&mut Rng::new(seed));
        return;
    }
    install_hook();
    let iters = env_u64("SPORK_FUZZ_ITERS").unwrap_or(default_iters);
    let base = env_u64("SPORK_FUZZ_SEED").unwrap_or(0x5EED);
    let hang = Duration::from_secs(env_u64("SPORK_FUZZ_HANG_SECS").unwrap_or(60));
    let keep_going = std::env::var_os("SPORK_FUZZ_KEEP_GOING").is_some();
    let verbose = long_run();

    let progress = Arc::new(AtomicU64::new(0));
    let current = Arc::new(AtomicU64::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let watchdog = {
        let (progress, current, done) = (progress.clone(), current.clone(), done.clone());
        let name = name.to_string();
        std::thread::spawn(move || {
            let start = Instant::now();
            let mut last = (u64::MAX, Instant::now());
            let mut report = Instant::now();
            while !done.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(200));
                let p = progress.load(Ordering::Relaxed);
                if p != last.0 {
                    last = (p, Instant::now());
                } else if last.1.elapsed() > hang {
                    eprintln!(
                        "fuzz {name}: iteration {p} hangs (> {}s), replay with \
                         SPORK_FUZZ_REPLAY={:#x}",
                        hang.as_secs(),
                        current.load(Ordering::Relaxed)
                    );
                    std::process::abort();
                }
                if verbose && report.elapsed() > Duration::from_secs(300) {
                    report = Instant::now();
                    eprintln!(
                        "fuzz {name}: {p} iterations in {}s",
                        start.elapsed().as_secs()
                    );
                }
            }
        })
    };

    let start = Instant::now();
    let mut failures: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for i in 0..iters {
        let seed = splitmix(base.wrapping_add(i));
        current.store(seed, Ordering::Relaxed);
        progress.store(i, Ordering::Relaxed);
        LAST_PANIC.with(|p| p.borrow_mut().take());
        let r = panic::catch_unwind(AssertUnwindSafe(|| f(&mut Rng::new(seed))));
        if let Err(e) = r {
            let what = LAST_PANIC
                .with(|p| p.borrow_mut().take())
                .unwrap_or_else(|| "unknown panic".into());
            if !keep_going {
                done.store(true, Ordering::Relaxed);
                eprintln!(
                    "fuzz {name}: iteration {i} panicked, replay with SPORK_FUZZ_REPLAY={seed:#x}"
                );
                panic::resume_unwind(e);
            }
            let loc = what.split(": ").next().unwrap_or("").to_string();
            let entry = failures.entry(loc).or_insert((0, seed));
            if entry.0 == 0 {
                eprintln!("fuzz {name}: SPORK_FUZZ_REPLAY={seed:#x}: {what}");
            }
            entry.0 += 1;
        }
    }
    done.store(true, Ordering::Relaxed);
    let _ = watchdog.join();
    if verbose {
        eprintln!(
            "fuzz {name}: {iters} iterations in {:.1}s",
            start.elapsed().as_secs_f64()
        );
    }
    if !failures.is_empty() {
        for (loc, (count, seed)) in &failures {
            eprintln!("fuzz {name}: {count} panics at {loc}, first SPORK_FUZZ_REPLAY={seed:#x}");
        }
        panic!("fuzz {name}: {} distinct panic locations", failures.len());
    }
}
