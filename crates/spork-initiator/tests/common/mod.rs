//! The initiator against the real target engine on the host: a wire
//! carries phases, bytes and ATN between an [`InitiatorBus`] and the
//! [`TargetPhy`] the engine serves; both sides run as tasks on one
//! executor.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use embassy_futures::yield_now;
use scsi_target::{BusDelays, BusError, LogicalUnit, Phase, Selection, Target, TargetPhy};
use spork_disk::{ImageStore, StoreError};
use spork_initiator::bus::{InitiatorBus, Next};
use spork_initiator::image::{FileError, Files, ImageFile};
use spork_initiator::log::Log;

/// Polls without progress before a test declares the bus hung.
const HANG: u32 = 1_000_000;

#[derive(Default)]
pub struct State {
    selection: Option<Selection>,
    busy: bool,
    phase: Option<Phase>,
    /// Bytes the target offers in `phase`.
    offer: VecDeque<u8>,
    /// Bytes the target asks for in `phase`, and what it got.
    want: usize,
    got: VecDeque<u8>,
    atn: bool,
    /// Counts target actions, so the initiator sees when it moved on.
    seq: u64,
    /// Selections seen, for tests.
    pub selections: Vec<Selection>,
}

#[derive(Clone, Default)]
pub struct Wire(pub Rc<RefCell<State>>);

/// The target's end of the wire.
pub struct TargetEnd {
    wire: Wire,
}

impl TargetPhy for TargetEnd {
    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<(), BusError> {
        {
            let mut s = self.wire.0.borrow_mut();
            s.phase = Some(phase);
            s.want = buf.len();
            s.got.clear();
            s.seq += 1;
        }
        loop {
            {
                let mut s = self.wire.0.borrow_mut();
                if s.got.len() >= buf.len() {
                    for b in buf.iter_mut() {
                        *b = s.got.pop_front().unwrap();
                    }
                    s.want = 0;
                    return Ok(());
                }
            }
            yield_now().await;
        }
    }

    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<(), BusError> {
        {
            let mut s = self.wire.0.borrow_mut();
            s.phase = Some(phase);
            s.want = 0;
            s.offer.extend(data);
            s.seq += 1;
        }
        loop {
            if self.wire.0.borrow().offer.is_empty() {
                return Ok(());
            }
            yield_now().await;
        }
    }

    fn atn(&self) -> bool {
        self.wire.0.borrow().atn
    }

    fn set_transfer_mode(&mut self, _period: u8, _offset: u8, _width: u8) {}

    fn set_delays(&mut self, _delays: BusDelays) {}

    async fn release(&mut self) {
        let mut s = self.wire.0.borrow_mut();
        s.phase = None;
        s.busy = false;
        s.want = 0;
        s.seq += 1;
    }
}

/// Serves `target` on its ID forever: waits for a selection of it and
/// runs the engine.
pub async fn serve<L: LogicalUnit>(wire: Wire, id: u8, mut target: Target<L>) {
    let mut phy = TargetEnd { wire: wire.clone() };
    loop {
        let sel = {
            let mut s = wire.0.borrow_mut();
            match s.selection {
                Some(sel) if sel.target == id => {
                    s.selection = None;
                    s.busy = true;
                    s.seq += 1;
                    Some(sel)
                }
                _ => None,
            }
        };
        match sel {
            Some(sel) => {
                let _ = target.run(&mut phy, sel).await;
                let mut s = wire.0.borrow_mut();
                s.busy = false;
                s.phase = None;
                s.seq += 1;
            }
            None => yield_now().await,
        }
    }
}

/// The initiator's end of the wire.
pub struct Bus {
    pub wire: Wire,
    pub atn_output: bool,
    pub now: u64,
    pub resets: u32,
}

impl Bus {
    pub fn new(wire: Wire) -> Self {
        Bus {
            wire,
            atn_output: true,
            now: 0,
            resets: 0,
        }
    }

    fn seq(&self) -> u64 {
        self.wire.0.borrow().seq
    }

    /// Yields until the target acts.
    async fn wait_move(&self, seq: u64) {
        for _ in 0..HANG {
            if self.seq() != seq {
                return;
            }
            yield_now().await;
        }
        panic!("the target stopped moving");
    }
}

impl InitiatorBus for Bus {
    async fn select(&mut self, target: u8, initiator: u8, atn: bool) -> Result<bool, BusError> {
        {
            let mut s = self.wire.0.borrow_mut();
            let sel = Selection {
                target,
                initiator: Some(initiator),
                atn: atn && self.atn_output,
            };
            s.atn = sel.atn;
            s.selection = Some(sel);
            s.selections.push(sel);
        }
        for _ in 0..1000 {
            yield_now().await;
            if self.wire.0.borrow().busy {
                return Ok(true);
            }
        }
        let mut s = self.wire.0.borrow_mut();
        s.selection = None;
        s.atn = false;
        Ok(false)
    }

    async fn next(&mut self) -> Result<Next, BusError> {
        for _ in 0..HANG {
            {
                let s = self.wire.0.borrow();
                if !s.busy && s.selection.is_none() {
                    return Ok(Next::BusFree);
                }
                if let Some(p) = s.phase
                    && (!s.offer.is_empty() || s.want > s.got.len())
                {
                    return Ok(Next::Phase(p));
                }
            }
            yield_now().await;
        }
        panic!("no phase and no bus free");
    }

    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<usize, BusError> {
        let mut n = 0;
        loop {
            let seq = {
                let mut s = self.wire.0.borrow_mut();
                if s.phase != Some(phase) || !s.busy {
                    return Ok(n);
                }
                while n < buf.len()
                    && let Some(b) = s.offer.pop_front()
                {
                    buf[n] = b;
                    n += 1;
                }
                if n == buf.len() || s.want > 0 {
                    return Ok(n);
                }
                s.seq
            };
            self.wait_move(seq).await;
        }
    }

    async fn message_in(&mut self, atn: &mut dyn FnMut(u8) -> bool) -> Result<u8, BusError> {
        loop {
            let seq = {
                let mut s = self.wire.0.borrow_mut();
                if s.phase == Some(Phase::MessageIn)
                    && let Some(b) = s.offer.pop_front()
                {
                    if atn(b) && self.atn_output {
                        s.atn = true;
                    }
                    return Ok(b);
                }
                if s.phase != Some(Phase::MessageIn) || !s.busy {
                    return Err(BusError::Timeout);
                }
                s.seq
            };
            self.wait_move(seq).await;
        }
    }

    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<usize, BusError> {
        let mut n = 0;
        loop {
            let seq = {
                let mut s = self.wire.0.borrow_mut();
                if s.phase != Some(phase) || !s.busy {
                    return Ok(n);
                }
                while n < data.len() && s.want > s.got.len() {
                    s.got.push_back(data[n]);
                    n += 1;
                }
                if n == data.len() {
                    return Ok(n);
                }
                s.seq
            };
            self.wait_move(seq).await;
        }
    }

    fn set_atn(&mut self, on: bool) {
        if self.atn_output {
            self.wire.0.borrow_mut().atn = on;
        }
    }

    fn has_atn(&self) -> bool {
        self.atn_output
    }

    async fn reset(&mut self) -> bool {
        self.resets += 1;
        true
    }

    async fn wait_bus_free(&mut self) -> Result<u32, BusError> {
        let mut extra = 0;
        for _ in 0..HANG {
            {
                let mut s = self.wire.0.borrow_mut();
                if !s.busy {
                    return Ok(extra);
                }
                extra += s.offer.len() as u32;
                s.offer.clear();
            }
            yield_now().await;
        }
        Err(BusError::Timeout)
    }

    async fn delay_ms(&mut self, ms: u32) {
        self.now += u64::from(ms);
    }

    fn now_ms(&self) -> u64 {
        self.now
    }
}

/// An image in memory, shared with the test.
#[derive(Clone, Default)]
pub struct Mem {
    pub data: Rc<RefCell<Vec<u8>>>,
    /// Reads touching this byte offset fail, as a bad sector.
    pub fail_at: Option<u64>,
}

impl Mem {
    pub fn new(bytes: &[u8]) -> Self {
        Mem {
            data: Rc::new(RefCell::new(bytes.to_vec())),
            fail_at: None,
        }
    }
}

impl ImageStore for Mem {
    fn size(&self) -> u64 {
        self.data.borrow().len() as u64
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        if let Some(at) = self.fail_at
            && (offset..offset + buf.len() as u64).contains(&at)
        {
            return Err(StoreError::Read);
        }
        let d = self.data.borrow();
        buf.copy_from_slice(&d[offset as usize..offset as usize + buf.len()]);
        Ok(())
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        let mut d = self.data.borrow_mut();
        let end = offset as usize + data.len();
        if d.len() < end {
            d.resize(end, 0);
        }
        d[offset as usize..end].copy_from_slice(data);
        Ok(())
    }
}

impl spork_tape::TapeImage for Mem {
    async fn truncate(&mut self, len: u64) -> Result<(), StoreError> {
        self.data.borrow_mut().truncate(len as usize);
        Ok(())
    }
}

/// A card in memory for the output files.
#[derive(Clone, Default)]
pub struct Card {
    pub files: Rc<RefCell<HashMap<String, Vec<u8>>>>,
    pub free: u64,
    pub exfat: bool,
}

impl Card {
    pub fn new() -> Self {
        Card {
            files: Rc::default(),
            free: 1 << 40,
            exfat: true,
        }
    }

    pub fn file(&self, name: &str) -> Vec<u8> {
        self.files
            .borrow()
            .get(name)
            .unwrap_or_else(|| panic!("no file {name}; files: {:?}", self.names()))
            .clone()
    }

    pub fn put(&mut self, name: &str, data: &[u8]) {
        self.files
            .borrow_mut()
            .insert(name.to_string(), data.to_vec());
    }

    pub fn names(&self) -> Vec<String> {
        let mut n: Vec<String> = self.files.borrow().keys().cloned().collect();
        n.sort();
        n
    }
}

pub struct CardFile {
    card: Card,
    name: String,
}

impl ImageFile for CardFile {
    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), FileError> {
        let mut f = self.card.files.borrow_mut();
        let d = f.get_mut(&self.name).ok_or(FileError)?;
        let end = offset as usize + data.len();
        if d.len() < end {
            d.resize(end, 0);
        }
        d[offset as usize..end].copy_from_slice(data);
        Ok(())
    }

    async fn flush(&mut self) -> Result<(), FileError> {
        Ok(())
    }

    async fn set_len(&mut self, len: u64) -> Result<(), FileError> {
        let mut f = self.card.files.borrow_mut();
        f.get_mut(&self.name)
            .ok_or(FileError)?
            .resize(len as usize, 0);
        Ok(())
    }
}

impl Files for Card {
    type File = CardFile;

    async fn exists(&mut self, name: &str) -> bool {
        self.files.borrow().contains_key(name)
    }

    async fn delete(&mut self, name: &str) -> Result<(), FileError> {
        self.files
            .borrow_mut()
            .remove(name)
            .map(|_| ())
            .ok_or(FileError)
    }

    async fn create(
        &mut self,
        name: &str,
        size: u64,
        preallocate: bool,
    ) -> Result<CardFile, FileError> {
        let len = if preallocate { size as usize } else { 0 };
        self.files
            .borrow_mut()
            .insert(name.to_string(), vec![0; len]);
        Ok(CardFile {
            card: self.clone(),
            name: name.to_string(),
        })
    }

    async fn close(&mut self, _file: CardFile) -> Result<(), FileError> {
        Ok(())
    }

    fn free(&self) -> u64 {
        self.free
    }

    fn exfat(&self) -> bool {
        self.exfat
    }
}

/// Keeps every log line, what the probes saw and the jobs; asks for a
/// stop once `stop_after` progress reports have come.
#[derive(Default)]
pub struct Lines {
    pub info: Vec<String>,
    pub debug: Vec<String>,
    pub seen: Vec<(u8, String)>,
    pub jobs: Vec<(u8, String, u64, u32)>,
    pub ends: Vec<(u8, spork_initiator::JobEnd)>,
    pub progress: u32,
    pub stop_after: Option<u32>,
    /// The image of a stopped job is to be deleted.
    pub discard: bool,
}

impl Lines {
    pub fn has(&self, part: &str) -> bool {
        self.info.iter().any(|l| l.contains(part))
    }
}

impl Log for Lines {
    fn info(&mut self, line: std::fmt::Arguments<'_>) {
        self.info.push(line.to_string());
    }

    fn debug(&mut self, line: std::fmt::Arguments<'_>) {
        self.debug.push(line.to_string());
    }

    fn progress(&mut self, _done: u64, _total: u64) {
        self.progress += 1;
    }

    fn seen(&mut self, id: u8, seen: spork_initiator::Seen<'_>) {
        let s = match seen {
            spork_initiator::Seen::Found(t) => format!("found {:?} {}", t.kind, t.sectors),
            other => format!("{other:?}"),
        };
        self.seen.push((id, s));
    }

    fn job(&mut self, id: u8, name: &str, total: u64, unit: u32) {
        self.jobs.push((id, name.to_string(), total, unit));
    }

    fn job_done(&mut self, id: u8, end: spork_initiator::JobEnd) {
        self.ends.push((id, end));
    }

    fn stop_requested(&mut self) -> bool {
        self.stop_after.is_some_and(|n| self.progress >= n)
    }

    fn discard_requested(&mut self) -> bool {
        self.discard
    }
}

/// Runs `initiator` against the targets served by `targets` until it
/// ends.
pub fn run<T, I, R>(targets: T, initiator: I) -> R
where
    T: core::future::Future<Output = ()>,
    I: core::future::Future<Output = R>,
{
    match embassy_futures::block_on(embassy_futures::select::select(targets, initiator)) {
        embassy_futures::select::Either::First(()) => unreachable!("the targets serve forever"),
        embassy_futures::select::Either::Second(r) => r,
    }
}
