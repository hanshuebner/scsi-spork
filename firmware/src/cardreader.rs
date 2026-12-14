//! USB card-reader mode (PLT-102 to PLT-107): the board presents the SD
//! card, or its disk images, as USB mass storage instead of serving the
//! SCSI bus.
//!
//! The mode is a start-up mode (PLT-057b, OQ-PLT-26): the console's `m`
//! key or the first start after power-up writes the magic to watchdog
//! scratch register 0 and restarts; the next start loads the card as
//! usual, then starts USB with the console and a mass-storage interface
//! instead of the network functions, and runs [`serve`] instead of the
//! bus loop. Core 1 runs the bulk-only transport ([`task`]); core 0 reads
//! and writes the blocks it asks for in the idle transfer buffer. Ejecting
//! every LUN, a missing card or a console restart restarts the board
//! normally; scratch register 1 marks the power-up as done, so the mode
//! is entered at most once per power-up.

use core::cell::Cell;
use core::future::Future;
use core::mem::MaybeUninit;
use core::pin::Pin;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::Relaxed};
use core::task::{Context, Poll};

use crate::textlog::{log_info, log_warn};
use critical_section::Mutex;
use embassy_futures::select::{Either3, select3};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use embassy_usb::Builder;
use embassy_usb::Handler;
use embassy_usb::control::{InResponse, OutResponse, Recipient, Request, RequestType};
use embassy_usb::driver::{Endpoint, EndpointError, EndpointIn, EndpointOut};
use embassy_usb::types::{InterfaceNumber, StringIndex};
use spork_disk::ImageStore;
use spork_fs::BlockDevice;
use spork_msc::{
    Blocks, Cbw, Identity, Lun, MAX_LUNS, Msc, Plan, REPLY_MAX, Status, Transfer, csw, transfer,
};
use static_cell::StaticCell;

use crate::boot::Targets;
use crate::storage::{SdHandle, SharedCard};
use crate::unit::Unit;
use crate::usb::UsbDriver;

/// Scratch register 0: enter card-reader mode at the next start (PLT-102).
const MAGIC: u32 = 0x005E_EDED;
/// Scratch register 1: the decision of this power-up was taken (PLT-103).
const DECIDED: u32 = 0x5EED_0D0E;

const PACKET: usize = 64;
/// The end of the transfer buffer holds core 1's transport state, so it
/// takes no static RAM of its own.
const STATE_BYTES: usize = 2048;
const REQ_GET_MAX_LUN: u8 = 0xfe;
const REQ_BULK_ONLY_RESET: u8 = 0xff;
/// The card is flushed this long after the last write (PLT-104).
const FLUSH_AFTER: Duration = Duration::from_millis(500);
/// The card's presence is checked this often (PLT-104).
const CHECK_EVERY: Duration = Duration::from_secs(5);

type EpIn = <UsbDriver as embassy_usb::driver::Driver<'static>>::EndpointIn;
type EpOut = <UsbDriver as embassy_usb::driver::Driver<'static>>::EndpointOut;

/// This start runs card-reader mode.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// The settings of the load (PLT-103, PLT-105).
#[derive(Clone, Copy)]
struct Wanted {
    enable: bool,
    wait_ms: u32,
    present_images: bool,
}

static WANTED: Mutex<Cell<Wanted>> = Mutex::new(Cell::new(Wanted {
    enable: false,
    wait_ms: 1000,
    present_images: false,
}));

/// The LUNs core 0 presents, published before core 1 starts USB.
#[derive(Clone, Copy)]
struct Table {
    luns: [Lun; MAX_LUNS],
    count: u8,
}

const NO_LUN: Lun = Lun {
    block_size: 512,
    blocks: 0,
    read_only: true,
};

static TABLE: Mutex<Cell<Table>> = Mutex::new(Cell::new(Table {
    luns: [NO_LUN; MAX_LUNS],
    count: 0,
}));

/// Work core 1 hands to core 0.
#[derive(Clone, Copy)]
enum Job {
    Read(Blocks),
    Write(Blocks),
    /// Every LUN is ejected (PLT-106).
    Ejected,
}

static JOB: Signal<CriticalSectionRawMutex, Job> = Signal::new();
/// Core 0's answer to a read or write: it worked.
static DONE: Signal<CriticalSectionRawMutex, bool> = Signal::new();
/// The transfer buffer: core 0 owns it from [`JOB`] to [`DONE`], core 1
/// otherwise.
static BUF: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static BUF_LEN: AtomicUsize = AtomicUsize::new(0);

fn scratch(n: usize) -> embassy_rp::pac::common::Reg<u32, embassy_rp::pac::common::RW> {
    let w = embassy_rp::pac::WATCHDOG;
    match n {
        0 => w.scratch0(),
        _ => w.scratch1(),
    }
}

/// The console's `m`: card-reader mode after the next restart (PLT-102).
pub fn request() {
    scratch(0).write_value(MAGIC);
}

/// Early in the start-up: takes the request of [`request`] (cleared on
/// reading, PLT-103) and decides whether this start runs card-reader
/// mode. A request also counts as this power-up's decision.
pub fn at_start() -> bool {
    let requested = scratch(0).read() == MAGIC;
    if requested {
        scratch(0).write_value(0);
        scratch(1).write_value(DECIDED);
        ACTIVE.store(true, Relaxed);
    }
    requested
}

/// This start runs card-reader mode.
pub fn active() -> bool {
    ACTIVE.load(Relaxed)
}

/// Records the settings of the load (PLT-103, PLT-105).
pub fn note_settings(s: &spork_config::settings::SystemSettings<'_>) {
    let w = Wanted {
        enable: s.enable_usb_mass_storage,
        wait_ms: s.usb_mass_storage_wait_period_ms,
        present_images: s.usb_mass_storage_present_images,
    };
    critical_section::with(|cs| WANTED.borrow(cs).set(w));
}

fn wanted() -> Wanted {
    critical_section::with(|cs| WANTED.borrow(cs).get())
}

/// Initiator mode came first (PLT-103): the start-up then restarts
/// normally.
pub fn cancel() {
    if ACTIVE.load(Relaxed) {
        ACTIVE.store(false, Relaxed);
        log_info!("USB mass storage mode skipped: initiator mode is enabled");
    }
}

/// The first start after power-up, once the USB device runs: enters
/// card-reader mode through a restart when the settings ask for it and a
/// host enumerates the device in time (PLT-103). Returns otherwise.
pub async fn decide(wireless: bool) {
    if scratch(1).read() == DECIDED {
        return;
    }
    scratch(1).write_value(DECIDED);
    let w = wanted();
    if !(w.enable || w.present_images) || crate::initiator::requested().is_some() {
        return;
    }
    // VBUS on GPIO24 of a module without WiFi; a W module has it on the
    // WiFi chip, so there the enumeration alone decides (OQ-PLT-26).
    if !wireless && embassy_rp::pac::SIO.gpio_in(0).read() & (1 << 24) == 0 {
        return;
    }
    let end = Instant::now() + Duration::from_millis(w.wait_ms.into());
    while !crate::usb::USB_CONFIGURED.load(Relaxed) {
        if Instant::now() >= end {
            crate::textlog::log_debug!(
                "USB mass storage: no enumeration within {} ms; raise USBMassStorageWaitPeriod to wait longer",
                w.wait_ms
            );
            return;
        }
        Timer::after_millis(10).await;
    }
    request();
    // Scratch register 1 stays set: after the mode, the start is normal.
    crate::bcf::restart(crate::bcf::Restart::Normal);
}

/// Where a LUN's blocks are (core 0).
#[derive(Clone, Copy)]
enum Backend {
    Card,
    Target(usize),
}

/// The disk of target `i` that card-reader mode can present (PLT-105).
fn presentable(targets: &mut Targets, i: usize) -> Option<Lun> {
    let Unit::Disk(d) = targets.targets.get_mut(i)?.unit_mut() else {
        return None;
    };
    use spork_config::DeviceType::*;
    if !matches!(
        d.config().device_type,
        Fixed | Removable | MagnetoOptical | Zip100
    ) {
        return None;
    }
    let read_only = d.image()?.read_only();
    Some(Lun {
        block_size: d.block_size(),
        blocks: d.capacity(),
        read_only,
    })
}

/// The LUNs, published for core 1; `None` without a card.
fn luns(
    card: &'static SharedCard,
    targets: &mut Targets,
    backends: &mut [Backend; MAX_LUNS],
) -> Option<u8> {
    let mut t = Table {
        luns: [NO_LUN; MAX_LUNS],
        count: 0,
    };
    if wanted().present_images {
        for i in 0..targets.targets.len() {
            let k = usize::from(t.count);
            if k == MAX_LUNS {
                break;
            }
            let Some(lun) = presentable(targets, i) else {
                continue;
            };
            let (id, l) = (targets.targets[i].id(), targets.targets[i].lun());
            match crate::media::image_path(id, l) {
                Some(p) => log_info!("USB LUN {} => {}", k, spork_log::Text(p)),
                None => log_info!("USB LUN {} => SCSI ID {} LUN {}", k, id, l),
            }
            if lun.block_size != 512 && lun.block_size != 4096 {
                log_warn!(
                    "USB LUN {}: block size {} may not work with every host",
                    k,
                    lun.block_size
                );
            }
            t.luns[k] = lun;
            backends[k] = Backend::Target(i);
            t.count += 1;
        }
        if t.count == 0 {
            log_info!("USB mass storage: no image to present, presenting the SD card");
        }
    }
    if t.count == 0 {
        let sectors = SdHandle(card).sectors();
        if sectors == 0 {
            return None;
        }
        t.luns[0] = Lun {
            block_size: 512,
            blocks: sectors,
            read_only: false,
        };
        backends[0] = Backend::Card;
        t.count = 1;
    }
    critical_section::with(|cs| TABLE.borrow(cs).set(t));
    Some(t.count)
}

fn table() -> Table {
    critical_section::with(|cs| TABLE.borrow(cs).get())
}

/// The LUNs and the transfer buffer for core 1; `false` without a card,
/// after which the board restarts normally. Before core 1 starts USB.
pub fn prepare(card: &'static SharedCard, targets: &mut Targets, buf: &'static mut [u8]) -> bool {
    // The host owns the card's file system now: the log stays on the
    // console (PLT-104).
    crate::textlog::detach();
    let mut backends = [Backend::Card; MAX_LUNS];
    if luns(card, targets, &mut backends).is_none() {
        log_warn!("USB mass storage: no SD card, resuming standard functionality");
        return false;
    }
    BACKENDS_AT.store(BACKENDS.init(backends), Relaxed);
    let (data, state) = buf.split_at_mut(buf.len() - STATE_BYTES);
    STATE.store(state.as_mut_ptr(), Relaxed);
    BUF_LEN.store(data.len(), Relaxed);
    BUF.store(data.as_mut_ptr(), Relaxed);
    log_info!("Entering USB Mass storage mode. Eject the USB disk(s) to exit.");
    crate::led::active(true);
    true
}

static BACKENDS: StaticCell<[Backend; MAX_LUNS]> = StaticCell::new();
static BACKENDS_AT: AtomicPtr<[Backend; MAX_LUNS]> = AtomicPtr::new(core::ptr::null_mut());

/// The transfer buffer.
///
/// # Safety
///
/// The caller owns it now ([`BUF`]).
unsafe fn buffer() -> &'static mut [u8] {
    // SAFETY: [`prepare`] stored the buffer it was given for this mode;
    // the job handshake gives it to one core at a time.
    unsafe { core::slice::from_raw_parts_mut(BUF.load(Relaxed), BUF_LEN.load(Relaxed)) }
}

/// Blocks of `block_size` in one piece of the transfer buffer.
fn piece_blocks(block_size: u32) -> u32 {
    (BUF_LEN.load(Relaxed) as u32 / block_size).max(1)
}

async fn io(
    card: &'static SharedCard,
    targets: &mut Targets,
    backend: Backend,
    write: bool,
    b: Blocks,
) -> bool {
    let bytes = b.bytes() as usize;
    // SAFETY: core 1 handed the buffer over with the job.
    let buf = unsafe { &mut buffer()[..bytes] };
    match backend {
        Backend::Card => {
            let mut h = SdHandle(card);
            if write {
                h.write(b.lba, buf).await.is_ok()
            } else {
                h.read(b.lba, buf).await.is_ok()
            }
        }
        Backend::Target(i) => {
            let Some(Unit::Disk(d)) = targets.targets.get_mut(i).map(|t| t.unit_mut()) else {
                return false;
            };
            let Some(img) = d.image_mut() else {
                return false;
            };
            let at = b.lba * u64::from(b.block_size);
            if write {
                img.write(at, buf).await.is_ok()
            } else {
                img.read(at, buf).await.is_ok()
            }
        }
    }
}

async fn flush(card: &'static SharedCard, targets: &mut Targets, count: u8) {
    let backends = backends();
    for b in backends.iter().take(usize::from(count)) {
        match *b {
            Backend::Card => {
                let _ = SdHandle(card).flush().await;
            }
            Backend::Target(i) => {
                if let Some(Unit::Disk(d)) = targets.targets.get_mut(i).map(|t| t.unit_mut())
                    && let Some(img) = d.image_mut()
                {
                    let _ = img.flush().await;
                }
            }
        }
    }
}

fn backends() -> &'static [Backend; MAX_LUNS] {
    let p = BACKENDS_AT.load(Relaxed);
    if p.is_null() {
        &[Backend::Card; MAX_LUNS]
    } else {
        // SAFETY: set once from the StaticCell, read-only afterwards.
        unsafe { &*p }
    }
}

/// Core 0's card work while the host owns the card (PLT-104 to PLT-107).
pub async fn serve(card: &'static SharedCard, targets: &mut Targets) -> ! {
    let count = table().count;
    let mut dirty = false;
    let mut flush_at = Instant::MAX;
    let mut led_at = Instant::MAX;
    let mut check_at = Instant::now() + CHECK_EVERY;
    let mut missed = 0u8;
    loop {
        let next = flush_at.min(led_at).min(check_at);
        match select3(JOB.wait(), Timer::at(next), crate::bcf::wait_restart()).await {
            Either3::First(job) => {
                let (write, b) = match job {
                    Job::Write(b) => (true, b),
                    Job::Read(b) => (false, b),
                    Job::Ejected => {
                        if dirty {
                            flush(card, targets, count).await;
                        }
                        log_info!("USB Mass Storage mode exited: resuming standard functionality.");
                        crate::led::active(false);
                        Timer::after_secs(1).await;
                        log_info!("Re-processing filenames and bluescsi.ini config parameters");
                        crate::bcf::restart(crate::bcf::Restart::Normal);
                    }
                };
                // PLT-104: the LED goes off briefly per read and longer
                // per write.
                crate::led::active(false);
                let off = if write { 20 } else { 5 };
                led_at = Instant::now() + Duration::from_millis(off);
                let backend = backends()[usize::from(b.lun) & (MAX_LUNS - 1)];
                let ok = io(card, targets, backend, write, b).await;
                if !ok {
                    log_warn!(
                        "USB LUN {}: {} of {} blocks at {} failed",
                        b.lun,
                        if write { "write" } else { "read" },
                        b.count,
                        b.lba
                    );
                }
                if write {
                    dirty = true;
                    flush_at = Instant::now() + FLUSH_AFTER;
                }
                DONE.signal(ok);
            }
            Either3::Second(()) => {
                let now = Instant::now();
                if now >= led_at {
                    crate::led::active(true);
                    led_at = Instant::MAX;
                }
                if now >= flush_at {
                    flush(card, targets, count).await;
                    dirty = false;
                    flush_at = Instant::MAX;
                }
                if now >= check_at {
                    check_at = now + CHECK_EVERY;
                    if crate::boot::card_answers(card).await {
                        missed = 0;
                    } else {
                        missed += 1;
                        if missed >= 2 {
                            log_warn!("SD card removed, leaving USB mass storage mode");
                            crate::bcf::restart(crate::bcf::Restart::Normal);
                        }
                    }
                }
            }
            Either3::Third(r) => {
                if dirty {
                    flush(card, targets, count).await;
                }
                crate::bcf::restart(r);
            }
        }
    }
}

/// The class requests of the bulk-only transport (PLT-106).
struct Control {
    iface: InterfaceNumber,
    name: StringIndex,
}

impl Control {
    fn ours(&self, req: &Request) -> bool {
        (req.request_type, req.recipient, req.index)
            == (
                RequestType::Class,
                Recipient::Interface,
                u16::from(self.iface.0),
            )
    }
}

impl Handler for Control {
    fn get_string(&mut self, index: StringIndex, _lang_id: u16) -> Option<&str> {
        (index == self.name).then_some("scsi-spork card reader")
    }

    fn control_out(&mut self, req: Request, _data: &[u8]) -> Option<OutResponse> {
        if !self.ours(&req) {
            return None;
        }
        Some(match req.request {
            REQ_BULK_ONLY_RESET => OutResponse::Accepted,
            _ => OutResponse::Rejected,
        })
    }

    fn control_in<'a>(&'a mut self, req: Request, buf: &'a mut [u8]) -> Option<InResponse<'a>> {
        if !self.ours(&req) {
            return None;
        }
        match req.request {
            REQ_GET_MAX_LUN => {
                buf[0] = table().count.saturating_sub(1);
                Some(InResponse::Accepted(&buf[..1]))
            }
            _ => Some(InResponse::Rejected),
        }
    }
}

/// The mass-storage interface of card-reader mode (PLT-100, PLT-105).
pub struct Class {
    ep_in: EpIn,
    ep_out: EpOut,
}

impl Class {
    /// Adds the interface to the device being built.
    pub fn new(builder: &mut Builder<'static, UsbDriver>) -> Self {
        static CONTROL: StaticCell<Control> = StaticCell::new();
        // Mass storage, SCSI transparent command set, bulk-only transport.
        let mut func = builder.function(0x08, 0x06, 0x50);
        let mut iface = func.interface();
        let number = iface.interface_number();
        let name = iface.string();
        let mut alt = iface.alt_setting(0x08, 0x06, 0x50, Some(name));
        let ep_out = alt.endpoint_bulk_out(None, PACKET as u16);
        let ep_in = alt.endpoint_bulk_in(None, PACKET as u16);
        drop(func);
        builder.handler(CONTROL.init(Control {
            iface: number,
            name,
        }));
        Class { ep_in, ep_out }
    }

    /// Ends a data-in phase of `sent` bytes short of `host`: a
    /// zero-length packet when the last one was full.
    async fn end_in(&mut self, sent: u32, host: u32) -> Result<(), EndpointError> {
        if sent < host && sent % PACKET as u32 == 0 {
            self.ep_in.write(&[]).await?;
        }
        Ok(())
    }

    /// Reads and drops `len` bytes of host data.
    async fn discard(&mut self, mut len: u32) -> Result<(), EndpointError> {
        let mut pkt = [0u8; PACKET];
        while len > 0 {
            let n = self.ep_out.read(&mut pkt).await?;
            len = len.saturating_sub(n as u32);
            if n < PACKET {
                break;
            }
        }
        Ok(())
    }

    /// The read of `b`, a piece at a time; the bytes sent and whether
    /// every block was read.
    async fn read(&mut self, b: Blocks) -> Result<(u32, bool), EndpointError> {
        let per = piece_blocks(b.block_size);
        let mut sent = 0u32;
        let mut done = 0u32;
        while done < b.count {
            let n = per.min(b.count - done);
            let piece = Blocks {
                lba: b.lba + u64::from(done),
                count: n,
                ..b
            };
            JOB.signal(Job::Read(piece));
            if !DONE.wait().await {
                return Ok((sent, false));
            }
            // SAFETY: core 0 handed the buffer back with DONE.
            let data = unsafe { &buffer()[..piece.bytes() as usize] };
            for p in data.chunks(PACKET) {
                self.ep_in.write(p).await?;
            }
            sent += piece.bytes() as u32;
            done += n;
        }
        Ok((sent, true))
    }

    /// The write of `b`, a piece at a time; the bytes taken from the host
    /// and whether every block was written.
    async fn write(&mut self, b: Blocks) -> Result<(u32, bool), EndpointError> {
        let per = piece_blocks(b.block_size);
        let mut taken = 0u32;
        let mut done = 0u32;
        let mut ok = true;
        while done < b.count {
            let n = per.min(b.count - done);
            let piece = Blocks {
                lba: b.lba + u64::from(done),
                count: n,
                ..b
            };
            let bytes = piece.bytes() as usize;
            {
                // SAFETY: core 1 owns the buffer between jobs.
                let data = unsafe { &mut buffer()[..bytes] };
                let mut at = 0;
                while at < bytes {
                    let got = self.ep_out.read(&mut data[at..at + PACKET]).await?;
                    at += got;
                    if got < PACKET {
                        break;
                    }
                }
                taken += at as u32;
                if at < bytes {
                    return Ok((taken, false));
                }
            }
            if ok {
                JOB.signal(Job::Write(piece));
                ok = DONE.wait().await;
            }
            done += n;
        }
        Ok((taken, ok))
    }

    async fn transaction(&mut self, msc: &mut Msc) -> Result<(), EndpointError> {
        let mut pkt = [0u8; PACKET];
        let n = self.ep_out.read(&mut pkt).await?;
        let Some(cbw) = Cbw::parse(&pkt[..n]) else {
            return Ok(());
        };
        let mut reply = [0u8; REPLY_MAX];
        let plan = msc.command(&cbw, &mut reply);
        let host = cbw.length;
        let (residue, status) = match transfer(&cbw, &plan) {
            Transfer::Phase { pad } => {
                if cbw.to_host {
                    self.end_in(0, pad).await?;
                } else {
                    self.discard(pad).await?;
                }
                (pad, Status::PhaseError)
            }
            Transfer::Move { .. } => {
                let (moved, ok) = match plan {
                    Plan::DataIn(len) => {
                        self.ep_in.write(&reply[..len]).await?;
                        (len as u32, true)
                    }
                    Plan::Read(b) => self.read(b).await?,
                    Plan::Write(b) => self.write(b).await?,
                    Plan::NoData | Plan::Fail => (0, true),
                };
                if cbw.to_host {
                    self.end_in(moved, host).await?;
                } else if moved < host && !matches!(plan, Plan::Write(_)) {
                    self.discard(host - moved).await?;
                }
                (host - moved, msc.finish(cbw.lun, &plan, ok))
            }
        };
        self.ep_in.write(&csw(cbw.tag, residue, status)).await?;
        if msc.all_ejected() {
            JOB.signal(Job::Ejected);
        }
        Ok(())
    }
}

static STATE: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());

/// A future placed in the transport's part of the transfer buffer.
pub struct Placed<F: 'static>(Pin<&'static mut F>);

impl<F: Future> Future for Placed<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        self.0.as_mut().poll(cx)
    }
}

/// Core 1: the bulk-only transport of card-reader mode. Its state lies
/// in the end of the transfer buffer ([`prepare`]), so it adds only a
/// pointer to the task that runs it.
pub fn run(class: Class) -> Placed<impl Future<Output = ()>> {
    let f = transport(class);
    let at = STATE.load(Relaxed);
    let skip = at.align_offset(core::mem::align_of_val(&f));
    assert!(skip + core::mem::size_of_val(&f) <= STATE_BYTES);
    // SAFETY: [`prepare`] gave core 1 the last STATE_BYTES of the buffer
    // for the rest of the mode; the assertion keeps the future inside
    // them, aligned. It is never moved out, so pinning holds.
    let slot = unsafe { &mut *at.add(skip).cast::<MaybeUninit<_>>() };
    Placed(unsafe { Pin::new_unchecked(MaybeUninit::write(slot, f)) })
}

async fn transport(mut class: Class) {
    let t = table();
    let product: &'static [u8] = if cfg!(feature = "rp2350") {
        b"Pico2"
    } else {
        b"Pico1"
    };
    let mut msc = Msc::new(
        &t.luns[..usize::from(t.count)],
        Identity {
            vendor: b"SPORK",
            product,
            revision: b"1.0",
            removable: true,
        },
    );
    loop {
        class.ep_out.wait_enabled().await;
        while class.transaction(&mut msc).await.is_ok() {}
    }
}
