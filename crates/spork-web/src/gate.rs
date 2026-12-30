//! The gate in front of core 0's job queue (INI-007): the web server on
//! core 1 passes it before it queues a job. In initiator mode core 0
//! closes the gate before it turns to the SCSI bus, once every job let in
//! is done, so no request waits for the end of a copy.

/// The gate's state. Both cores use it inside a critical section.
pub struct Gate {
    closed: bool,
    /// Requests let in: a job each, or an upload with all its pieces.
    inside: u8,
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

impl Gate {
    /// An open gate.
    pub const fn new() -> Self {
        Self {
            closed: false,
            inside: 0,
        }
    }

    /// Core 0 serves jobs from now on.
    pub fn open(&mut self) {
        self.closed = false;
    }

    /// Closes the gate behind the last request; `false` while one is
    /// inside, which core 0 serves first.
    pub fn close(&mut self) -> bool {
        self.closed = self.inside == 0;
        self.closed
    }

    /// A request comes in, and the gate stays open until its
    /// [`Gate::leave`]; `false` when the gate is closed.
    pub fn enter(&mut self) -> bool {
        if !self.closed {
            self.inside += 1;
        }
        !self.closed
    }

    /// A request that [`Gate::enter`] let in is done.
    pub fn leave(&mut self) {
        self.inside = self.inside.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_007_the_gate_closes_only_behind_the_last_request() {
        let mut g = Gate::new();
        assert!(g.enter());
        // The last piece of an upload that ends early: a job inside it.
        assert!(g.enter());
        assert!(!g.close());
        g.leave();
        assert!(!g.close());
        assert!(g.enter());
        g.leave();
        g.leave();
        assert!(g.close());
    }

    #[test]
    fn ini_007_a_closed_gate_lets_nobody_in_and_holds_nothing_for_them() {
        let mut g = Gate::new();
        assert!(g.close());
        assert!(!g.enter());
        g.open();
        assert!(g.close());
        g.open();
        assert!(g.enter());
    }
}
