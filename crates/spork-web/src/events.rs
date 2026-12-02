//! Live updates (WEB-70 to WEB-73): the state generation, the event
//! request `GET /api/events?gen=N&log=P` and how many requests may wait.

use core::fmt::Write;
use core::sync::atomic::Ordering;

use portable_atomic::AtomicUsize;

/// Longest wait of an event request (WEB-71).
pub const WAIT_MS: u64 = 20_000;

/// How often a waiting request looks at the generation and the log end;
/// well inside the second of WEB-72.
pub const CHECK_MS: u64 = 100;

/// FNV-1a over `bytes`.
pub fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5u32, |h, &b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// The state generation (WEB-70): it counts the changes of the state
/// part of the status snapshot, the part without activity counters and
/// log positions. The snapshot is written anew at every slot check; the
/// generation moves when its state part reads differently.
pub struct Generation {
    hash: Option<u32>,
    value: u32,
}

impl Default for Generation {
    fn default() -> Self {
        Self::new()
    }
}

impl Generation {
    pub const fn new() -> Self {
        Self {
            hash: None,
            value: 0,
        }
    }

    /// Takes the state part of a new snapshot; the generation, 1 for the
    /// first snapshot.
    pub fn observe(&mut self, state: &[u8]) -> u32 {
        let h = fnv1a(state);
        if self.hash != Some(h) {
            self.hash = Some(h);
            self.value = self.value.wrapping_add(1);
        }
        self.value
    }

    pub fn value(&self) -> u32 {
        self.value
    }
}

/// What the page knows: the generation and the log end of its last
/// answer. Without a generation the request answers at once; without `log` new
/// log lines do not end the wait.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Known {
    pub generation: Option<u32>,
    pub log: Option<u64>,
}

impl Known {
    /// The query of `GET /api/events`.
    pub fn parse(query: &str) -> Self {
        let mut k = Known::default();
        for kv in query.split('&') {
            match kv.split_once('=') {
                Some(("gen", v)) => k.generation = v.parse().ok(),
                Some(("log", v)) => k.log = v.parse().ok(),
                _ => {}
            }
        }
        k
    }

    /// The firmware's state differs from what the page knows (WEB-71).
    pub fn changed(&self, generation: u32, log: u64) -> bool {
        self.generation != Some(generation) || self.log.is_some_and(|p| log > p)
    }
}

/// The answer to an event request: the generation, the log end and the
/// boot identifier; `busy` when the request was not allowed to wait
/// (WEB-73).
pub fn answer(out: &mut impl Write, generation: u32, log: u64, boot: u32, busy: bool) {
    let _ = write!(
        out,
        "{{\"gen\":{generation},\"log\":{log},\"boot\":\"{boot:08x}\",\"busy\":{busy}}}"
    );
}

/// Waiting event requests of `workers` HTTP workers allowed at once
/// (WEB-73): half of them, at least one.
pub const fn wait_limit(workers: usize) -> usize {
    if workers >= 2 { workers / 2 } else { 1 }
}

/// Counts the event requests that wait (WEB-73).
pub struct Waiters {
    held: AtomicUsize,
    limit: usize,
}

/// One admitted waiting request; dropping it frees its place.
pub struct Waiting<'a>(&'a Waiters);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.held.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Waiters {
    pub const fn new(limit: usize) -> Self {
        Self {
            held: AtomicUsize::new(0),
            limit,
        }
    }

    /// A place to wait, or `None` when `limit` requests wait already.
    pub fn enter(&self) -> Option<Waiting<'_>> {
        let mut n = self.held.load(Ordering::Acquire);
        while n < self.limit {
            match self
                .held
                .compare_exchange_weak(n, n + 1, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return Some(Waiting(self)),
                Err(now) => n = now,
            }
        }
        None
    }

    pub fn waiting(&self) -> usize {
        self.held.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::String;

    use super::*;

    #[test]
    fn web_70_generation_moves_with_the_state_only() {
        let mut g = Generation::new();
        assert_eq!(g.observe(b"\"card\":{\"present\":true}"), 1);
        assert_eq!(g.observe(b"\"card\":{\"present\":true}"), 1);
        assert_eq!(g.observe(b"\"card\":{\"present\":false}"), 2);
        assert_eq!(g.observe(b"\"card\":{\"present\":false}"), 2);
        assert_eq!(g.observe(b"\"card\":{\"present\":true}"), 3);
        assert_eq!(g.value(), 3);
    }

    #[test]
    fn web_71_query_and_change_rule() {
        let k = Known::parse("gen=4&log=1200");
        assert_eq!(
            k,
            Known {
                generation: Some(4),
                log: Some(1200)
            }
        );
        assert!(!k.changed(4, 1200));
        assert!(k.changed(5, 1200));
        assert!(k.changed(4, 1201));
        // A log end behind P (the page's P from before a restart) is no
        // reason to answer; the boot identifier tells the page.
        assert!(!k.changed(4, 10));
        // Without a generation the request answers at once.
        assert!(Known::parse("").changed(1, 0));
        // Without a log position new lines do not end the wait.
        assert!(!Known::parse("gen=4").changed(4, 99_999));
        assert_eq!(Known::parse("gen=x&log=&foo=1"), Known::default());
    }

    #[test]
    fn web_71_answer_holds_generation_log_end_and_boot_identifier() {
        let mut s = String::new();
        answer(&mut s, 7, 4096, 0xbeef, false);
        assert_eq!(
            s,
            "{\"gen\":7,\"log\":4096,\"boot\":\"0000beef\",\"busy\":false}"
        );
    }

    #[test]
    fn web_73_at_most_half_the_workers_wait() {
        assert_eq!(wait_limit(4), 2);
        assert_eq!(wait_limit(8), 4);
        assert_eq!(wait_limit(1), 1);
        let w = Waiters::new(wait_limit(4));
        let a = w.enter().expect("first");
        let b = w.enter().expect("second");
        assert!(w.enter().is_none(), "third is busy");
        assert_eq!(w.waiting(), 2);
        drop(a);
        let c = w.enter().expect("a place is free again");
        drop(b);
        drop(c);
        assert_eq!(w.waiting(), 0);
    }
}
