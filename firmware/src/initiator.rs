//! Initiator mode (`docs/requirements/initiator.md`) on the board's pins
//! (`board::current::bus::ini`):
//! the pins turned around (INI-101), the bus driven by the CPU
//! (INI-010 to INI-019), and the imaging loop of `spork-initiator` writing
//! image files to the card.
//!
//! Commands, messages and status run on the CPU, byte by byte; DATA IN
//! runs on PIO 0 state machines 0 and 1 with DMA (INI-016), in the place
//! of the target programs, while WiFi keeps state machine 3 (INI-103).

use core::sync::atomic::{AtomicBool, Ordering};

use embassy_rp::interrupt::InterruptExt as _;
use embassy_rp::pac;
use embassy_time::{Duration, Instant, Timer};
use spork_fs::{FreeCounter, FsType, TapeFileStore, Volume};
use spork_initiator::bus::{BusError, InitiatorBus, Next, Phase};
use spork_initiator::image::{Buffers, Existing, FileError, Files, ImageFile};
use spork_initiator::imaging::{self, Settings, State};
use spork_initiator::probe::Kind;
use spork_initiator::probe::NotReady;
use spork_initiator::{JobEnd, Seen};

use crate::storage::SdHandle;
use crate::textlog::{log_debug, log_info};

// The pins in initiator mode (PLT-020, INI-101). Levels are active low:
// a pin reads 0 while its signal is asserted, and writing 0 asserts it.
use crate::board::current::bus::ini::*;
const DBP: u32 = DB0 + 8;
const OUTPUTS: u32 =
    1 << DATA_DIR | 1 << SEL_OUT | 1 << ACK_OUT | 1 << BSY_OUT | HELD_HIGH | ROLE_LOW | ROLE_HIGH;
const INPUTS: u32 = 1 << CD | 1 << REQ | 1 << BSY_IN | 1 << IO | 1 << MSG;

#[cfg(feature = "rp2040")]
const SIO_FUNC: u8 = pac::io::vals::Gpio0ctrlFuncsel::SIO_0 as u8;
#[cfg(feature = "rp2350")]
const SIO_FUNC: u8 = pac::io::vals::Gpio0ctrlFuncsel::SIOB_PROC_0 as u8;

/// CPU cycles per microsecond.
fn cycles_us() -> u32 {
    embassy_rp::clocks::clk_sys_freq() / 1_000_000
}

fn delay_us(us: u32) {
    crate::spin::cycles(us * cycles_us());
}

#[inline(always)]
fn levels() -> u32 {
    pac::SIO.gpio_in(0).read()
}

#[inline(always)]
fn asserted(levels: u32, pin: u32) -> bool {
    levels & (1 << pin) == 0
}

#[inline(always)]
fn assert(pin: u32, on: bool) {
    if on {
        pac::SIO.gpio_out(0).value_clr().write_value(1 << pin);
    } else {
        pac::SIO.gpio_out(0).value_set().write_value(1 << pin);
    }
}

/// Puts `byte` with odd parity on the data bus and drives it.
fn drive(byte: u8) {
    // Asserted bits are 0 at the pins; DBP is asserted when the data
    // has an even number of asserted bits, so the total is odd.
    let parity = byte.count_ones() % 2 == 0;
    let value = !((u32::from(byte) | u32::from(parity) << 8) << DB0) & DB_MASK;
    let out = pac::SIO.gpio_out(0);
    out.value_set().write_value(value);
    out.value_clr().write_value(!value & DB_MASK);
    pac::SIO.gpio_oe(0).value_set().write_value(DB_MASK);
    assert_high(DATA_DIR);
}

fn assert_high(pin: u32) {
    pac::SIO.gpio_out(0).value_set().write_value(1 << pin);
}

/// Stops driving the data bus.
fn release_data() {
    pac::SIO.gpio_out(0).value_clr().write_value(1 << DATA_DIR);
    pac::SIO.gpio_oe(0).value_clr().write_value(DB_MASK);
}

/// The byte on the data bus and whether its parity is odd.
fn data(levels: u32) -> (u8, bool) {
    let bits = (!levels & DB_MASK) >> DB0;
    ((bits & 0xFF) as u8, bits.count_ones() % 2 == 1)
}

/// Spins at most this often on a handshake line before the clock is
/// read: about a millisecond at 200 MHz.
const SPINS: u32 = 1 << 16;

/// The levels once REQ is asserted while BSY stays; `None` when it does
/// not come within [`SPINS`] polls or BSY drops (the caller then polls
/// with `req_in`, which tells these apart).
#[inline(always)]
fn req_fast() -> Option<u32> {
    for _ in 0..SPINS {
        let l = levels();
        if asserted(l, REQ) {
            return Some(l);
        }
        if !asserted(l, BSY_IN) {
            return None;
        }
    }
    None
}

/// Waits for the target to release REQ after ACK (INI-014); `false`
/// after 10 s.
#[inline(always)]
fn req_released() -> bool {
    for _ in 0..SPINS {
        if !asserted(levels(), REQ) {
            return true;
        }
    }
    let start = Instant::now();
    while asserted(levels(), REQ) {
        if start.elapsed() > Duration::from_secs(10) {
            return false;
        }
    }
    true
}

/// The phase the control lines show; `None` for MSG without C/D.
fn phase(l: u32) -> Option<Phase> {
    let (msg, cd, io) = (asserted(l, MSG), asserted(l, CD), asserted(l, IO));
    Some(match (msg, cd, io) {
        (false, false, false) => Phase::DataOut,
        (false, false, true) => Phase::DataIn,
        (false, true, false) => Phase::Command,
        (false, true, true) => Phase::Status,
        (true, true, false) => Phase::MessageOut,
        (true, true, true) => Phase::MessageIn,
        _ => return None,
    })
}

/// PLT-011: GPIO16 and GPIO17 read high without the internal pulls when
/// the board's I2C pull-ups are fitted, from revision 2023_09a on, the
/// revisions that can run initiator mode (INI-104). A closed image switch
/// (DSK-120) holds GPIO16 low against its pull-up; it then stays low with
/// the internal pull-up as well, which an open pin does not.
pub fn supported() -> bool {
    // The Basic board has no such revisions; its GPIO 16 and 17 are DB0
    // and DB1.
    if cfg!(feature = "basic") {
        return true;
    }
    let pads = [16usize, 17];
    let saved = pads.map(|p| pac::PADS_BANK0.gpio(p).read());
    for p in pads {
        pac::PADS_BANK0.gpio(p).modify(|w| {
            w.set_ie(true);
            w.set_pue(false);
            w.set_pde(false);
            // The RP2350 isolates its pads after reset: they read 0.
            #[cfg(feature = "rp2350")]
            w.set_iso(false);
        });
    }
    delay_us(100);
    let l = levels();
    pac::PADS_BANK0.gpio(16).modify(|w| w.set_pue(true));
    delay_us(100);
    let held_low = levels() & (1 << 16) == 0;
    for (p, s) in pads.iter().zip(saved) {
        pac::PADS_BANK0.gpio(*p).write_value(s);
    }
    (l & (1 << 16) != 0 || held_low) && l & (1 << 17) != 0
}

/// The bus in initiator mode.
pub struct InitiatorPins {
    /// Bytes with a parity error count as errors (`InitiatorParity`,
    /// INI-015).
    parity: bool,
    /// Phase misreads, for the debug log (INI-012).
    misreads: u32,
    /// The card and the (empty) targets, for the web interface's jobs
    /// served while the imaging waits (INI-007).
    card: &'static mut crate::boot::Card,
    targets: &'static mut crate::boot::Targets,
    /// The hardware receive path (INI-016).
    accel: Option<Accel>,
}

/// A request was served since the image files last read the card: they
/// mount it again before the next file is created.
static CARD_TOUCHED: AtomicBool = AtomicBool::new(false);

impl InitiatorPins {
    /// Takes the SCSI pins from the target PHY's state machines and turns
    /// them around (INI-002, INI-101): SEL, ACK and BSY become outputs,
    /// C/D, REQ, BSY, I/O and MSG inputs.
    pub fn enter(
        parity: bool,
        card: &'static mut crate::boot::Card,
        targets: &'static mut crate::boot::Targets,
        slots: u32,
        parity_area: &'static mut [u8],
    ) -> InitiatorPins {
        // The target PHY's state machines 0 to 2 stop through the atomic
        // clear alias: core 1's WiFi driver uses state machine 3.
        let ctrl = pac::PIO0.ctrl().as_ptr() as usize;
        // SAFETY: the clear alias of PIO0 CTRL, 0x3000 above it.
        unsafe { core::ptr::write_volatile((ctrl + 0x3000) as *mut u32, 0b0111) };
        embassy_rp::interrupt::PIO0_IRQ_1.disable();
        // Outputs at their inactive level before they are enabled.
        let out = pac::SIO.gpio_out(0);
        out.value_set()
            .write_value(1 << SEL_OUT | 1 << ACK_OUT | 1 << BSY_OUT | HELD_HIGH);
        out.value_clr()
            .write_value(1 << DATA_DIR | ROLE_LOW | ROLE_HIGH);
        const ROLES: u32 = HELD_HIGH | ROLE_LOW | ROLE_HIGH;
        let roles = (0..32).filter(|p| (ROLES >> p) & 1 == 1);
        for pin in (DB0..=DBP)
            .chain([
                DATA_DIR, CD, REQ, BSY_IN, SEL_OUT, IO, ACK_OUT, BSY_OUT, MSG,
            ])
            .chain(roles)
        {
            pac::IO_BANK0
                .gpio(pin as usize)
                .ctrl()
                .write(|w| w.set_funcsel(SIO_FUNC));
            pac::PADS_BANK0.gpio(pin as usize).modify(|w| {
                w.set_ie(true);
                w.set_pue(true);
                w.set_pde(false);
            });
        }
        let oe = pac::SIO.gpio_oe(0);
        oe.value_clr().write_value(DB_MASK | INPUTS);
        oe.value_set().write_value(OUTPUTS);
        // The initiator's drivers take the levels just set (the Basic
        // board's INI_DIR).
        out.value_set().write_value(ROLE_HIGH);
        let accel = Accel::new(slots, parity_area);
        if accel.is_none() {
            log_info!("Initiator: no PIO instructions free; DATA IN runs on the CPU");
        }
        InitiatorPins {
            parity,
            misreads: 0,
            card,
            targets,
            accel,
        }
    }

    fn release_all(&mut self) {
        release_data();
        assert(SEL_OUT, false);
        assert(ACK_OUT, false);
        assert(BSY_OUT, false);
    }

    /// Waits for REQ in a confirmed phase, or for `phase` to end; `None`
    /// on bus free or a phase other than `phase`.
    async fn req_in(&mut self, phase: Phase) -> Result<Option<u32>, BusError> {
        let start = Instant::now();
        loop {
            let l = levels();
            if asserted(l, REQ) {
                return Ok((self::phase(l) == Some(phase)).then_some(l));
            }
            if !asserted(l, BSY_IN) {
                return Ok(None);
            }
            if start.elapsed() > Duration::from_secs(10) {
                return Err(BusError::Timeout);
            }
            if start.elapsed() > Duration::from_millis(1) {
                embassy_futures::yield_now().await;
            }
        }
    }

    /// The handshake of one byte from the target (INI-014).
    fn ack_in(&self) -> Result<(u8, bool), BusError> {
        let l = levels();
        let (b, ok) = data(l);
        assert(ACK_OUT, true);
        let start = Instant::now();
        while asserted(levels(), REQ) {
            if start.elapsed() > Duration::from_secs(10) {
                assert(ACK_OUT, false);
                return Err(BusError::Timeout);
            }
        }
        assert(ACK_OUT, false);
        Ok((b, ok || !self.parity))
    }
}

impl InitiatorBus for InitiatorPins {
    async fn select(&mut self, target: u8, initiator: u8, _atn: bool) -> Result<bool, BusError> {
        // 1. Bus free for a settle plus a bus free delay.
        let start = Instant::now();
        loop {
            if !asserted(levels(), BSY_IN) {
                delay_us(2);
                if !asserted(levels(), BSY_IN) {
                    break;
                }
            }
            if start.elapsed() > Duration::from_secs(1) {
                log_debug!("Initiator: bus is busy");
                return Ok(false);
            }
            embassy_futures::yield_now().await;
        }
        // 2. BSY, and yield to anyone else on the data bus.
        assert(BSY_OUT, true);
        let watch = Instant::now();
        while watch.elapsed() < Duration::from_micros(10) {
            if !asserted(levels(), DB0) && data(levels()).0 != 0 {
                log_debug!("Initiator: bus is busy");
                self.release_all();
                return Ok(false);
            }
        }
        // 3. SEL, the two IDs, BSY released.
        assert(SEL_OUT, true);
        delay_us(5);
        drive(1 << target | 1 << initiator);
        delay_us(5);
        assert(BSY_OUT, false);
        // 4. Up to 250 ms for the target's BSY.
        let wait = Instant::now();
        loop {
            delay_us(2);
            if asserted(levels(), BSY_IN) {
                break;
            }
            if wait.elapsed() > Duration::from_millis(250) {
                // The selection time-out procedure (SCSI-2 6.1.3.1 b).
                release_data();
                delay_us(200);
                let answered = asserted(levels(), BSY_IN);
                if !answered {
                    assert(SEL_OUT, false);
                    return Ok(false);
                }
                break;
            }
            if wait.elapsed() > Duration::from_millis(1) {
                Timer::after_micros(100).await;
            }
        }
        // 5. Two deskew delays, then the data bus and SEL go.
        delay_us(1);
        release_data();
        assert(SEL_OUT, false);
        Ok(true)
    }

    async fn next(&mut self) -> Result<Next, BusError> {
        let start = Instant::now();
        let mut free_since: Option<Instant> = None;
        loop {
            let l = levels();
            if asserted(l, REQ) {
                free_since = None;
                delay_us(1);
                let l2 = levels();
                match (phase(l), phase(l2)) {
                    (Some(a), Some(b)) if a == b && asserted(l2, REQ) => return Ok(Next::Phase(a)),
                    _ => {
                        self.misreads += 1;
                        if self.misreads <= 20 || self.misreads % 100 == 0 {
                            log_debug!("Initiator: phase misread ({})", self.misreads);
                        }
                    }
                }
            } else if !asserted(l, BSY_IN)
                && !asserted(l, CD)
                && !asserted(l, IO)
                && !asserted(l, MSG)
            {
                // INI-013: free for more than 100 µs.
                let since = *free_since.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_micros(100) {
                    return Ok(Next::BusFree);
                }
            } else {
                free_since = None;
            }
            // The command's own time-out (START STOP UNIT takes up to
            // 60 s, INI-031).
            if start.elapsed() > Duration::from_secs(90) {
                return Err(BusError::Timeout);
            }
            if start.elapsed() > Duration::from_millis(1) {
                embassy_futures::yield_now().await;
            }
        }
    }

    async fn receive(&mut self, phase: Phase, buf: &mut [u8]) -> Result<usize, BusError> {
        let mut n = 0;
        let mut parity_error = false;
        if let Some(accel) = &mut self.accel
            && phase == Phase::DataIn
            && buf.len() >= ACCEL_MIN
            && buf.as_ptr() as usize % 4 == 0
        {
            let (got, odd) = accel.receive(buf).await?;
            n = got;
            parity_error = !(odd || !self.parity);
        }
        while n < buf.len() {
            // Up to 512 bytes in a tight loop: REQ is polled without the
            // clock, which is read only when the target is slow; then the
            // card write of the previous batch goes on (INI-050) while the
            // target waits for the next ACK.
            let end = (n + 512 - n % 512).min(buf.len());
            while n < end {
                let Some(l) = req_fast() else {
                    // Slow target: the polling of `req_in` with its
                    // timeout and yields.
                    if self.req_in(phase).await?.is_none() {
                        break;
                    }
                    continue;
                };
                if self::phase(l) != Some(phase) {
                    break;
                }
                let (b, ok) = data(l);
                assert(ACK_OUT, true);
                if !req_released() {
                    assert(ACK_OUT, false);
                    return Err(BusError::Timeout);
                }
                assert(ACK_OUT, false);
                parity_error |= !(ok || !self.parity);
                buf[n] = b;
                n += 1;
            }
            if n < end {
                break;
            }
            embassy_futures::yield_now().await;
        }
        if parity_error {
            return Err(BusError::Parity);
        }
        Ok(n)
    }

    async fn message_in(&mut self, _atn: &mut dyn FnMut(u8) -> bool) -> Result<u8, BusError> {
        // Without an ATN output the message is taken as it is (INI-100,
        // INI-021).
        if self.req_in(Phase::MessageIn).await?.is_none() {
            return Err(BusError::Timeout);
        }
        let (b, ok) = self.ack_in()?;
        if !ok {
            return Err(BusError::Parity);
        }
        Ok(b)
    }

    async fn send(&mut self, phase: Phase, data: &[u8]) -> Result<usize, BusError> {
        let mut n = 0;
        while n < data.len() {
            if self.req_in(phase).await?.is_none() {
                break;
            }
            drive(data[n]);
            // At least 100 ns of setup (INI-014).
            crate::spin::cycles(cycles_us() / 8);
            assert(ACK_OUT, true);
            let start = Instant::now();
            while asserted(levels(), REQ) {
                if start.elapsed() > Duration::from_secs(10) {
                    break;
                }
            }
            release_data();
            assert(ACK_OUT, false);
            n += 1;
        }
        Ok(n)
    }

    fn set_atn(&mut self, _on: bool) {}

    fn has_atn(&self) -> bool {
        false
    }

    async fn reset(&mut self) -> bool {
        // INI-018: v2 boards have no RST driver.
        log_info!("Bus reset not possible on this board");
        self.release_all();
        let _ = self.wait_bus_free().await;
        false
    }

    async fn wait_bus_free(&mut self) -> Result<u32, BusError> {
        self.release_all();
        let start = Instant::now();
        let mut extra = 0;
        while start.elapsed() < Duration::from_secs(10) {
            let l = levels();
            if !asserted(l, BSY_IN) {
                return Ok(extra);
            }
            if asserted(l, REQ) {
                // A byte the target still wants handled (INI-019).
                if asserted(l, IO) {
                    let _ = self.ack_in();
                } else {
                    drive(0);
                    crate::spin::cycles(cycles_us() / 8);
                    assert(ACK_OUT, true);
                    while asserted(levels(), REQ) && start.elapsed() < Duration::from_secs(10) {}
                    release_data();
                    assert(ACK_OUT, false);
                }
                extra += 1;
            } else {
                embassy_futures::yield_now().await;
            }
        }
        Err(BusError::Timeout)
    }

    async fn delay_ms(&mut self, ms: u32) {
        Timer::after_millis(u64::from(ms)).await;
    }

    /// Waits `ms` between probes and serves the web interface and the
    /// console meanwhile (INI-007).
    async fn idle_ms(&mut self, ms: u32) {
        crate::web::open_gate();
        let end = Instant::now() + Duration::from_millis(u64::from(ms));
        loop {
            serve_requests(self.card, self.targets);
            let now = Instant::now();
            if now >= end {
                break;
            }
            let _ = embassy_time::with_timeout(
                (end - now).min(Duration::from_millis(20)),
                crate::web::service::wait(),
            )
            .await;
        }
        stop_serving(self.card, self.targets);
    }

    fn now_ms(&self) -> u64 {
        Instant::now().as_millis()
    }
}

/// The image files on the card.
pub struct CardFiles {
    vol: Volume,
    card: SdHandle,
    free: u64,
}

/// An image being written (INI-044, OQ-PLT-27): a disk image holds its
/// whole cluster chain from the start, a tape image grows in steps of
/// [`GROWTH`] ahead of the data; closing frees the clusters behind the
/// data and records the size.
pub struct Output {
    store: TapeFileStore<SdHandle, { crate::storage::EXTENTS }>,
    /// End of the data written.
    end: u64,
}

/// The step a growing tape image is extended by: one cluster chain
/// update, directory entry and free count per step instead of per record
/// (INI-050, OQ-PLT-27).
const GROWTH: u64 = 1 << 20;

impl ImageFile for Output {
    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), FileError> {
        use spork_disk::ImageStore as _;
        let end = offset + data.len() as u64;
        if end > self.store.size() {
            self.store
                .reserve(end.next_multiple_of(GROWTH))
                .await
                .map_err(|_| FileError)?;
        }
        let r = self.store.write(offset, data).await.map_err(|_| FileError);
        self.end = self.end.max(end);
        r
    }

    async fn flush(&mut self) -> Result<(), FileError> {
        use spork_disk::ImageStore as _;
        self.store.flush().await.map_err(|_| FileError)
    }

    async fn set_len(&mut self, len: u64) -> Result<(), FileError> {
        use spork_tape::TapeImage as _;
        self.end = self.end.min(len);
        self.store.truncate(len).await.map_err(|_| FileError)
    }
}

fn path(name: &str) -> heapless::Vec<u8, { 1 + spork_initiator::image::NAME_MAX }> {
    let mut p = heapless::Vec::new();
    let _ = p.push(b'/');
    let _ = p.extend_from_slice(name.as_bytes());
    p
}

impl CardFiles {
    /// The card at `vol`, with its free space counted.
    pub async fn new(vol: Volume, mut card: SdHandle) -> CardFiles {
        let mut sector = [0u8; 512];
        let clusters = match FreeCounter::hint(&vol, &mut card, &mut sector).await {
            Ok(Some(n)) => u64::from(n),
            _ => {
                let mut c = FreeCounter::new();
                loop {
                    match c.step(&vol, &mut card, &mut sector).await {
                        Ok(Some(n)) => break u64::from(n),
                        Ok(None) => {}
                        Err(_) => break 0,
                    }
                }
            }
        };
        CardFiles {
            vol,
            card,
            free: clusters * vol.cluster_bytes(),
        }
    }
}

impl Files for CardFiles {
    type File = Output;

    async fn exists(&mut self, name: &str) -> bool {
        matches!(
            self.vol.lookup(&mut self.card, &path(name)).await,
            Ok(Some(_))
        )
    }

    async fn delete(&mut self, name: &str) -> Result<(), FileError> {
        self.vol
            .remove(&mut self.card, &path(name))
            .await
            .map_err(|_| FileError)
    }

    async fn create(
        &mut self,
        name: &str,
        size: u64,
        preallocate: bool,
    ) -> Result<Output, FileError> {
        // A request changed the card meanwhile: its volume and free space
        // are read again.
        // One writer of `false` (this task); the RP2040 has no atomic swap.
        if CARD_TOUCHED.load(Ordering::Relaxed) {
            CARD_TOUCHED.store(false, Ordering::Relaxed);
            if let Ok(vol) = Volume::mount(&mut self.card).await {
                *self = CardFiles::new(vol, self.card).await;
            }
        }
        let vol = self.vol;
        if self.exists(name).await {
            self.delete(name).await?;
        }
        // The whole image is allocated (OQ-PLT-27); on exFAT it is
        // preallocated with its size, on FAT32 the directory shows size 0
        // until the file is closed, so an interrupted copy is not taken
        // for an image (INI-044).
        let mut c = vol
            .create_file(&mut self.card, b"/", name.as_bytes(), size)
            .await
            .map_err(|_| FileError)?;
        if preallocate {
            vol.set_valid_size(&mut self.card, &mut c.entry, size)
                .await
                .map_err(|_| FileError)?;
        } else if size > 0 {
            vol.record_size(&mut self.card, &c.entry, 0)
                .await
                .map_err(|_| FileError)?;
        }
        self.free = self.free.saturating_sub(size);
        let out = TapeFileStore::open(&vol, self.card, c.entry)
            .await
            .map(|store| Output { store, end: 0 })
            .map_err(|_| FileError)?;
        Ok(out)
    }

    async fn close(&mut self, file: Output) -> Result<(), FileError> {
        use spork_disk::ImageStore as _;
        let mut f = file;
        // The clusters behind the data go and the size is recorded
        // (OQ-PLT-27).
        let cut = f.store.finish(f.end).await.map_err(|_| FileError);
        f.store.flush().await.map_err(|_| FileError).and(cut)
    }

    fn free(&self) -> u64 {
        self.free
    }

    fn exfat(&self) -> bool {
        self.vol.fs_type() == FsType::ExFat
    }
}

/// The initiator's log lines go to the text log; the LED shows the
/// progress (INI-060) and the probe (INI-031).
pub struct TextLog;

impl spork_initiator::Log for TextLog {
    fn info(&mut self, line: core::fmt::Arguments<'_>) {
        log_info!("{}", line);
    }

    fn debug(&mut self, line: core::fmt::Arguments<'_>) {
        log_debug!("{}", line);
    }

    fn progress(&mut self, done: u64, total: u64) {
        // INI-060: on for (done / total) of 256 ms, 50 to 206 ms; set at
        // each batch, which comes several times a second.
        let on = (done * 256 / total.max(1)).clamp(50, 206);
        crate::led::active(Instant::now().as_millis() % 256 < on);
        critical_section::with(|cs| {
            if let Some(j) = VIEW.borrow_ref_mut(cs).job.as_mut() {
                j.done = done;
            }
        });
    }

    fn probing(&mut self, on: bool) {
        crate::led::active(on);
    }

    fn seen(&mut self, id: u8, seen: Seen<'_>) {
        let slot = usize::from(id);
        if slot >= 8 {
            return;
        }
        let mut d = NO_DEV;
        d.state = match seen {
            Seen::NoResponse => DevState::NoResponse,
            Seen::NotReady => DevState::NotReady,
            Seen::NoDevice => DevState::NoDevice,
            Seen::Unsupported(t) => {
                d.device_type = t;
                DevState::Unsupported
            }
            Seen::Failed => DevState::Failed,
            Seen::Found(t) => {
                d.device_type = t.identity.device_type;
                d.kind = Some(t.kind);
                d.vendor = t.identity.vendor;
                d.product = t.identity.product;
                d.sectors = t.sectors;
                d.sector_size = t.sector_size;
                DevState::Found
            }
            Seen::Waiting(i, kind, why, cap) => {
                d.device_type = i.device_type;
                d.kind = Some(kind);
                d.vendor = i.vendor;
                d.product = i.product;
                (d.sectors, d.sector_size) = cap;
                // The capacity a fixed medium had when it was ready.
                let was = critical_section::with(|cs| VIEW.borrow_ref(cs).devs[slot]);
                if d.sectors == 0
                    && kind == Kind::Disk
                    && was.kind == d.kind
                    && was.vendor == d.vendor
                    && was.product == d.product
                {
                    (d.sectors, d.sector_size) = (was.sectors, was.sector_size);
                }
                match why {
                    NotReady::Stopped if starting(id) => DevState::Starting,
                    NotReady::Stopped => DevState::Stopped,
                    NotReady::Starting => DevState::Starting,
                    NotReady::NoMedium => DevState::NoMedium,
                    NotReady::Other => DevState::Waiting,
                }
            }
        };
        critical_section::with(|cs| VIEW.borrow_ref_mut(cs).devs[slot] = d);
    }

    fn job(&mut self, id: u8, name: &str, total: u64, unit: u32) {
        let mut n = heapless::String::new();
        let _ = n.push_str(name);
        let now = Instant::now().as_millis();
        critical_section::with(|cs| {
            let mut v = VIEW.borrow_ref_mut(cs);
            // A job started from the web page can be stopped while its
            // device gets ready.
            if v.job.as_ref().is_none_or(|j| j.end != End::Running) {
                STOP.borrow(cs).set(false);
                DISCARD.borrow(cs).set(false);
            }
            v.job = Some(Job {
                id,
                name: n,
                total,
                unit,
                done: 0,
                bad: 0,
                started_ms: now,
                ended_ms: 0,
                end: End::Running,
            });
        });
    }

    fn job_done(&mut self, _id: u8, end: JobEnd) {
        let now = Instant::now().as_millis();
        critical_section::with(|cs| {
            if let Some(j) = VIEW.borrow_ref_mut(cs).job.as_mut() {
                j.ended_ms = now;
                j.end = match end {
                    JobEnd::Done { bad } => {
                        j.bad = bad;
                        End::Done
                    }
                    JobEnd::Stopped { deleted: false } => End::Stopped,
                    JobEnd::Stopped { deleted: true } => End::Deleted,
                    JobEnd::Failed => End::Failed,
                };
            }
        });
    }

    fn stop_requested(&mut self) -> bool {
        critical_section::with(|cs| STOP.borrow(cs).replace(false))
    }

    fn discard_requested(&mut self) -> bool {
        critical_section::with(|cs| DISCARD.borrow(cs).replace(false))
    }
}

/// The log of looking at the bus while nothing is imaged (INI-005): a
/// line when a device appears, gets ready or goes.
struct Watch;

impl spork_initiator::Log for Watch {
    fn info(&mut self, _: core::fmt::Arguments<'_>) {}

    fn debug(&mut self, _: core::fmt::Arguments<'_>) {}

    fn seen(&mut self, id: u8, seen: Seen<'_>) {
        let dev = || critical_section::with(|cs| VIEW.borrow_ref(cs).devs[usize::from(id & 7)]);
        let was = dev();
        TextLog.seen(id, seen);
        let is = dev();
        if is == was {
            return;
        }
        let text = |b| core::str::from_utf8(spork_web::json::trimmed(b)).unwrap_or("?");
        match is.state {
            DevState::Found => log_info!(
                "SCSI ID {}: {} {}, {} MiB",
                id,
                text(&is.vendor),
                text(&is.product),
                is.sectors * u64::from(is.sector_size) / (1024 * 1024)
            ),
            s if s.answers() => log_info!(
                "SCSI ID {}: {} {}, {}",
                id,
                text(&is.vendor),
                text(&is.product),
                match s {
                    DevState::Stopped => "stopped",
                    DevState::Starting => "starting",
                    DevState::NoMedium => "no medium",
                    _ => "not ready",
                }
            ),
            DevState::Unsupported => {
                log_info!(
                    "SCSI ID {}: device type {} is not imaged",
                    id,
                    is.device_type
                )
            }
            _ if was.state.answers() => log_info!("SCSI ID {} no longer answers", id),
            _ => {}
        }
    }
}

// ---- The imaging as the web page shows it (WEB-176 to WEB-178) ----

/// A probed ID's state (WEB-176).
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DevState {
    Unprobed,
    NoResponse,
    NotReady,
    NoDevice,
    Unsupported,
    Failed,
    Found,
    /// It answers and is not ready, for a reason it does not give.
    Waiting,
    Stopped,
    Starting,
    NoMedium,
}

impl DevState {
    /// A device that can be imaged is there.
    fn answers(self) -> bool {
        matches!(
            self,
            DevState::Found
                | DevState::Waiting
                | DevState::Stopped
                | DevState::Starting
                | DevState::NoMedium
        )
    }

    pub fn key(self) -> &'static str {
        match self {
            DevState::Unprobed => "unprobed",
            DevState::NoResponse => "none",
            DevState::NotReady => "not-ready",
            DevState::NoDevice => "no-device",
            DevState::Unsupported => "unsupported",
            DevState::Failed => "failed",
            DevState::Found => "found",
            DevState::Waiting => "waiting",
            DevState::Stopped => "stopped",
            DevState::Starting => "starting",
            DevState::NoMedium => "no-medium",
        }
    }
}

/// What a probe saw at an ID.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Dev {
    pub state: DevState,
    pub device_type: u8,
    pub kind: Option<Kind>,
    pub vendor: [u8; 8],
    pub product: [u8; 16],
    pub sectors: u64,
    pub sector_size: u32,
}

const NO_DEV: Dev = Dev {
    state: DevState::Unprobed,
    device_type: 0,
    kind: None,
    vendor: [0; 8],
    product: [0; 16],
    sectors: 0,
    sector_size: 0,
};

/// How a job ended; `Running` while it runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum End {
    Running,
    Done,
    Stopped,
    /// Stopped, and the image deleted.
    Deleted,
    Failed,
}

/// The running or last imaging job (WEB-176).
pub struct Job {
    pub id: u8,
    pub name: heapless::String<{ spork_initiator::image::NAME_MAX }>,
    /// Sectors, or 0 for a tape, whose length is not known.
    pub total: u64,
    /// Bytes per unit of `total` and `done`.
    pub unit: u32,
    pub done: u64,
    pub bad: u64,
    pub started_ms: u64,
    pub ended_ms: u64,
    pub end: End,
}

/// The imaging's state for the web page; core 0 writes it, core 1 reads.
pub struct View {
    /// Initiator mode runs.
    pub active: bool,
    /// Every device found is imaged without being asked (INI-005).
    pub auto: bool,
    pub devs: [Dev; 8],
    pub job: Option<Job>,
    /// Free bytes on the card, `None` without a card.
    pub free: Option<u64>,
    pub initiator_id: u8,
}

pub static VIEW: critical_section::Mutex<core::cell::RefCell<View>> =
    critical_section::Mutex::new(core::cell::RefCell::new(View {
        active: false,
        auto: true,
        devs: [NO_DEV; 8],
        job: None,
        free: None,
        initiator_id: 7,
    }));

/// A copy the web page asked for (WEB-177).
pub struct Req {
    pub id: u8,
    pub name: heapless::String<{ spork_initiator::image::NAME_MAX }>,
    pub vhd: bool,
}

static ASKED: critical_section::Mutex<core::cell::RefCell<Option<Req>>> =
    critical_section::Mutex::new(core::cell::RefCell::new(None));

static STOP: critical_section::Mutex<core::cell::Cell<bool>> =
    critical_section::Mutex::new(core::cell::Cell::new(false));

/// The image of the job that is stopped is to be deleted (INI-006).
static DISCARD: critical_section::Mutex<core::cell::Cell<bool>> =
    critical_section::Mutex::new(core::cell::Cell::new(false));

/// A unit the web page asked to start (`true`) or stop (WEB-177a).
static UNIT: critical_section::Mutex<core::cell::Cell<Option<(u8, bool)>>> =
    critical_section::Mutex::new(core::cell::Cell::new(None));

/// The unit started last, and until when a drive that does not say that
/// it is starting counts as such.
static STARTED: critical_section::Mutex<core::cell::Cell<(u8, u64)>> =
    critical_section::Mutex::new(core::cell::Cell::new((0, 0)));

/// The longest start of a drive, in ms.
const START_MS: u64 = 30_000;

fn starting(id: u8) -> bool {
    let (unit, until) = critical_section::with(|cs| STARTED.borrow(cs).get());
    unit == id && Instant::now().as_millis() < until
}

/// Asks to start or stop the unit of `id` (WEB-177a), refused as [`ask`]
/// refuses a copy.
pub fn ask_unit(id: u8, start: bool) -> Result<(), Refused> {
    critical_section::with(|cs| {
        idle_device(&VIEW.borrow_ref(cs), id)?;
        if ASKED.borrow_ref(cs).is_some() || UNIT.borrow(cs).get().is_some() {
            return Err(Refused::Busy);
        }
        UNIT.borrow(cs).set(Some((id, start)));
        let until = if start {
            Instant::now().as_millis() + START_MS
        } else {
            0
        };
        STARTED.borrow(cs).set((id, until));
        Ok(())
    })
}

/// A device answers at `id`, and the web page may use it now.
fn idle_device(v: &View, id: u8) -> Result<(), Refused> {
    if !v.active {
        return Err(Refused::NotInitiator);
    }
    if id > 7 || id == v.initiator_id || !v.devs[usize::from(id)].state.answers() {
        return Err(Refused::BadId);
    }
    if v.auto || v.job.as_ref().is_some_and(|j| j.end == End::Running) {
        return Err(Refused::Busy);
    }
    Ok(())
}

/// Why a request from the web page was refused.
pub enum Refused {
    NotInitiator,
    Busy,
    BadId,
    BadName,
}

/// Takes a request from the web page (WEB-177): refused outside
/// initiator mode, with automatic imaging, while a job runs, or with one
/// pending.
pub fn ask(r: Req) -> Result<(), Refused> {
    if !spork_fs::valid_name(r.name.as_bytes()) {
        return Err(Refused::BadName);
    }
    critical_section::with(|cs| {
        idle_device(&VIEW.borrow_ref(cs), r.id)?;
        let mut q = ASKED.borrow_ref_mut(cs);
        if q.is_some() {
            return Err(Refused::Busy);
        }
        // The job shows from here on: the device may take a while to get
        // ready (WEB-176).
        STOP.borrow(cs).set(false);
        DISCARD.borrow(cs).set(false);
        VIEW.borrow_ref_mut(cs).job = Some(Job {
            id: r.id,
            name: r.name.clone(),
            total: 0,
            unit: 1,
            done: 0,
            bad: 0,
            started_ms: Instant::now().as_millis(),
            ended_ms: 0,
            end: End::Running,
        });
        *q = Some(r);
        Ok(())
    })
}

/// A job that ended before its copy began failed: the device did not get
/// ready, or the card has no room for it.
fn end_job() {
    let running = critical_section::with(|cs| {
        let v = VIEW.borrow_ref(cs);
        v.job
            .as_ref()
            .and_then(|j| (j.end == End::Running).then_some(j.id))
    });
    if let Some(id) = running {
        spork_initiator::Log::job_done(&mut TextLog, id, JobEnd::Failed);
    }
}

/// Asks the running job to stop after its batch and with `delete` to
/// delete its image (INI-006); `false` when none runs.
pub fn stop(delete: bool) -> bool {
    critical_section::with(|cs| {
        let running = VIEW
            .borrow_ref(cs)
            .job
            .as_ref()
            .is_some_and(|j| j.end == End::Running);
        if running {
            STOP.borrow(cs).set(true);
            DISCARD.borrow(cs).set(delete);
        }
        running
    })
}

/// Initiator mode runs (WEB-176).
pub fn active() -> bool {
    critical_section::with(|cs| VIEW.borrow_ref(cs).active)
}

/// A job runs: the web page offers no configuration (WEB-178).
pub fn busy() -> bool {
    critical_section::with(|cs| {
        let v = VIEW.borrow_ref(cs);
        v.active && v.job.as_ref().is_some_and(|j| j.end == End::Running)
    })
}

/// The web page asks for a copy.
fn asked() -> bool {
    critical_section::with(|cs| ASKED.borrow_ref(cs).is_some())
}

/// The web page asks for a unit's start or stop.
fn unit_asked() -> bool {
    critical_section::with(|cs| UNIT.borrow(cs).get().is_some())
}

fn take_request() -> Option<Req> {
    critical_section::with(|cs| ASKED.borrow_ref_mut(cs).take())
}

fn set_free(free: Option<u64>) {
    critical_section::with(|cs| VIEW.borrow_ref_mut(cs).free = free);
}

/// The imaging asked for by the card's settings, with `InitiatorParity`.
static REQUESTED: critical_section::Mutex<core::cell::Cell<Option<(Settings, bool)>>> =
    critical_section::Mutex::new(core::cell::Cell::new(None));

/// Initiator mode from the card's settings (INI-001): `true` when this
/// board can run it, which then configures no targets.
pub fn request(s: &spork_config::Settings<'_>) -> bool {
    if !supported() {
        log_info!("SCSI Initiator Mode requested but not supported.");
        return false;
    }
    let parity = s.system.initiator.parity;
    let imaging = settings(s);
    critical_section::with(|cs| REQUESTED.borrow(cs).set(Some((imaging, parity))));
    true
}

/// The imaging to run instead of the targets, if the settings asked for
/// it.
pub fn requested() -> Option<(Settings, bool)> {
    critical_section::with(|cs| REQUESTED.borrow(cs).get())
}

/// Closes the gate for the web interface's jobs once the requests let in
/// are served (INI-007), an upload with all its pieces: until it opens,
/// core 1 answers without core 0.
#[inline(always)]
fn stop_serving(card: &mut crate::boot::Card, targets: &mut crate::boot::Targets) {
    while !crate::web::close_gate() {
        serve_requests(card, targets);
    }
}

/// Serves the web interface's jobs and the console's line commands that
/// wait (WEB-3, BCF-80); called between passes, while no image file is
/// open, so file jobs see the card as the imaging left it. A changed
/// configuration loads in the start-up (PLT-057b).
/// Returns whether anything waited.
fn serve_requests(card: &mut crate::boot::Card, targets: &mut crate::boot::Targets) -> bool {
    let mut served = false;
    loop {
        if crate::web::service::pending() {
            served = true;
            CARD_TOUCHED.store(true, Ordering::Relaxed);
            if crate::web::serve(card, targets) {
                crate::web::service::restarting(targets);
                crate::boot::restart_to_load("the changed configuration");
            }
            continue;
        }
        match crate::bcf::cmd::serve_line(false) {
            Some(true) => crate::boot::restart_to_load("the changed configuration"),
            Some(false) => {
                served = true;
                CARD_TOUCHED.store(true, Ordering::Relaxed);
                crate::web::publish(card, targets)
            }
            None => break,
        }
    }
    // A save with apply, the console's restart or a firmware installation
    // (INI-007): no image file is open here. The web answer that asked
    // for it leaves on core 1 first, as in the bus loop.
    let restart = if crate::boot::restart_pending() {
        Some(crate::bcf::Restart::Normal)
    } else {
        crate::bcf::restart_asked()
    };
    if let Some(r) = restart {
        crate::spin::cycles(embassy_rp::clocks::clk_sys_freq() / 10 * 3);
        crate::bcf::restart(r);
    }
    served
}

/// How long [`run`] serves the web interface and the console before it
/// goes on.
enum Until {
    /// It serves what waits.
    Now,
    Time(Instant),
    /// No request came for [`QUIET`], so a transfer of files has the card
    /// and this core to itself, or the web page asks for a copy
    /// (INI-005, WEB-177).
    Quiet,
    /// Nothing is left to do.
    Restart,
}

/// See [`Until::Quiet`].
const QUIET: Duration = Duration::from_millis(300);

/// How long it serves at least between two IDs it looks at (INI-005).
const BETWEEN: Duration = Duration::from_millis(50);

impl Until {
    /// `quiet` is when [`Until::Quiet`] is reached.
    fn reached(&self, quiet: Instant) -> bool {
        match self {
            Until::Now => true,
            Until::Time(t) => Instant::now() >= *t,
            Until::Quiet => Instant::now() >= quiet || asked() || unit_asked(),
            Until::Restart => false,
        }
    }
}

/// The imaging loop, forever (INI-030, INI-053), on `buf`, the idle
/// transfer RAM the targets would use, and `extra`, the end of the RAM
/// region on the RP2350 ([`EXTRA_BYTES`], empty on the RP2040). Between
/// passes, and once every ID
/// is imaged, it serves the web interface and the console's line commands
/// (`serve_requests`).
pub async fn run(
    s: Settings,
    parity: bool,
    card: &'static mut crate::boot::Card,
    targets: &'static mut crate::boot::Targets,
    buf: &'static mut [u8],
    extra: &'static mut [u8],
    pio: u32,
) -> ! {
    let shared = card.shared();
    // The parity bits of the hardware receive path (INI-016) take the end
    // of `extra`, or without it the end of `buf`; the rest are the copy
    // loop's buffers (INI-050).
    let (mut bufs, parity_area) = if extra.len() > PARITY_BYTES {
        let (second, parity_area) = extra.split_at_mut(extra.len() - PARITY_BYTES);
        (Buffers { main: buf, second }, parity_area)
    } else {
        let (main, parity_area) = buf.split_at_mut(buf.len() - PARITY_BYTES);
        (Buffers::one(main), parity_area)
    };
    let mut bus = InitiatorPins::enter(parity, card, targets, pio, parity_area);
    log_info!("SCSI Initiator Mode");
    log_info!("InitiatorID set to ID {}", s.cmd.initiator_id);
    if !parity {
        log_info!("Initiator Mode Skipping Parity Check.");
    }
    bus.reset().await;
    crate::led::show(spork_led::Pattern::code(1));
    // INI-005: every device found, or what the web page starts.
    // After a step of a card conversion the web interface goes on with it
    // (INI-009).
    let auto = !crate::convert::carried_out()
        && crate::bcf::board().initiator_auto_image(crate::convert::mode());
    critical_section::with(|cs| {
        let mut v = VIEW.borrow_ref_mut(cs);
        v.active = true;
        v.auto = auto;
        v.initiator_id = s.cmd.initiator_id;
    });
    if !auto {
        log_info!("Imaging waits for a start from the web page");
    }
    let mut state = State::default();
    let mut no_card_logged = false;
    let mut until = Until::Now;
    let mut quiet = Instant::now();
    // Manual imaging: the ID to look at next, and when the card is looked
    // at for its free space.
    let mut next = 0;
    let mut card_at = Instant::now();
    loop {
        // INI-007: the web interface's jobs and the console's lines run
        // here and in the pass's waits.
        crate::web::open_gate();
        quiet = quiet.max(Instant::now() + BETWEEN);
        loop {
            if serve_requests(bus.card, bus.targets) {
                quiet = Instant::now() + QUIET;
            }
            if until.reached(quiet) {
                break;
            }
            let _ = embassy_time::with_timeout(BETWEEN, crate::web::service::wait()).await;
        }
        // From here on the card is the imaging's.
        stop_serving(bus.card, bus.targets);
        if !auto && !asked() && Instant::now() < card_at {
            // INI-005: one ID after the other, for as long as no copy runs.
            let unit = critical_section::with(|cs| UNIT.borrow(cs).take());
            if let Some((id, start)) = unit {
                crate::OutOfLine::new(imaging::unit(&mut bus, &mut TextLog, &s, id, start)).await;
                next = id;
            }
            if next != s.cmd.initiator_id {
                // Off the frame the web requests are served on (PLT-154).
                crate::OutOfLine::new(imaging::look(&mut bus, &mut Watch, &s, next)).await;
            }
            next = (next + 1) % s.ids;
            until = Until::Quiet;
            continue;
        }
        // INI-003: imaging needs the card.
        let mut handle = SdHandle(shared);
        let vol = match Volume::mount(&mut handle).await {
            Ok(vol) => vol,
            Err(_) => {
                if !no_card_logged {
                    log_info!("No SD card detected, imaging to SD card not possible");
                    no_card_logged = true;
                }
                set_free(None);
                take_request();
                end_job();
                card_at = Instant::now() + Duration::from_secs(5);
                until = if auto {
                    Until::Time(card_at)
                } else {
                    Until::Quiet
                };
                continue;
            }
        };
        no_card_logged = false;
        let mut files = CardFiles::new(vol, handle).await;
        set_free(Some(files.free));
        let mut log = TextLog;
        let mut done = false;
        if auto {
            done = imaging::pass(&mut bus, &mut files, &mut log, &s, &mut state, &mut bufs).await;
        } else {
            // A copy changes the free space, which is counted again.
            let copied = asked();
            if let Some(Req { id, name, vhd }) = take_request() {
                let started = imaging::image_one(
                    &mut bus, &mut files, &mut log, &s, &mut state, &mut bufs, id, &name, vhd,
                )
                .await;
                if !started {
                    log_info!("SCSI ID {} is not ready, nothing imaged", id);
                }
                end_job();
            }
            card_at = if copied { Instant::now() } else { Instant::MAX };
            set_free(Some(files.free));
        }
        crate::textlog::flush();
        until = match (auto, done) {
            (false, _) => Until::Quiet,
            (true, false) => Until::Now,
            // Every ID is imaged.
            (true, true) => Until::Restart,
        };
    }
}

/// The settings of the imaging from the card's settings (INI-002,
/// INI-037, INI-042, INI-051, INI-055, INI-075).
pub fn settings(s: &spork_config::Settings<'_>) -> Settings {
    let i = &s.system.initiator;
    let mut start_sector = [0; 8];
    for (id, d) in s.devices.iter().enumerate().take(8) {
        start_sector[id] = d.initiator_start_sector;
    }
    Settings {
        ids: 8,
        cmd: spork_initiator::Config {
            initiator_id: if i.id > 7 { 7 } else { i.id },
            identify: i.identify,
        },
        vhd: i.vhd,
        handling: match i.image_handling {
            0 => Ok(Existing::Skip),
            1 => Ok(Existing::Number),
            2 => Ok(Existing::Overwrite),
            v => Err(v),
        },
        max_retry: i.max_retry,
        use_read10: i.use_read10,
        density: i.density,
        start_sector,
    }
}

/// The imaging for `GET /api/initiator` (WEB-176): `{"active","auto",
/// "initiator_id","free","now_ms","devs":[{"id","state",…}],
/// "job":{…}|null}`.
pub fn json(w: &mut impl core::fmt::Write) {
    critical_section::with(|cs| {
        let v = VIEW.borrow_ref(cs);
        let _ = write!(
            w,
            "{{\"active\":{},\"auto\":{},\"initiator_id\":{},\"free\":",
            v.active, v.auto, v.initiator_id
        );
        spork_web::json::opt(w, v.free);
        let _ = write!(w, ",\"now_ms\":{},\"devs\":[", Instant::now().as_millis());
        for (id, d) in v.devs.iter().enumerate() {
            let _ = write!(
                w,
                "{}{{\"id\":{id},\"state\":\"{}\"",
                if id == 0 { "" } else { "," },
                d.state.key()
            );
            if d.state.answers() || d.state == DevState::Unsupported {
                let _ = write!(w, ",\"type\":{}", d.device_type);
            }
            if let (true, Some(kind)) = (d.state.answers(), d.kind) {
                let _ = w.write_str(",\"vendor\":");
                spork_web::json::string(w, spork_web::json::trimmed(&d.vendor));
                let _ = w.write_str(",\"product\":");
                spork_web::json::string(w, spork_web::json::trimmed(&d.product));
                let (_, ext) = spork_initiator::image::prefix_ext(kind, false);
                let name = spork_initiator::image::name(kind, false, id as u8, None, 1);
                let _ = write!(
                    w,
                    ",\"kind\":\"{}\",\"sectors\":{},\"sector_size\":{},\"name\":",
                    kind_key(kind),
                    d.sectors,
                    d.sector_size
                );
                spork_web::json::string(w, name.as_str().as_bytes());
                let _ = write!(w, ",\"ext\":\"{ext}\"");
            }
            let _ = w.write_char('}');
        }
        let _ = w.write_str("],\"job\":");
        match &v.job {
            None => {
                let _ = w.write_str("null");
            }
            Some(j) => {
                let _ = write!(w, "{{\"id\":{},\"name\":", j.id);
                spork_web::json::string(w, j.name.as_bytes());
                let _ = write!(
                    w,
                    ",\"total\":{},\"unit\":{},\"done\":{},\"bad\":{},\"started_ms\":{},\
                     \"ended_ms\":{},\"end\":\"{}\"}}",
                    j.total,
                    j.unit,
                    j.done,
                    j.bad,
                    j.started_ms,
                    j.ended_ms,
                    match j.end {
                        End::Running => "running",
                        End::Done => "done",
                        End::Stopped => "stopped",
                        End::Deleted => "deleted",
                        End::Failed => "failed",
                    }
                );
            }
        }
        let _ = w.write_char('}');
    });
}

/// `STATUS.TXT` of the launch drive while a copy runs (USB-13).
pub fn status_text(w: &mut impl core::fmt::Write) {
    critical_section::with(|cs| {
        let v = VIEW.borrow_ref(cs);
        let Some(j) = &v.job else { return };
        let _ = write!(w, "The board is copying SCSI ID {} to {}\r\n", j.id, j.name);
        let _ = match (j.total, j.done) {
            (0, 0) => w.write_str("Getting the device ready\r\n"),
            (0, done) => write!(w, "Copied so far: {} bytes\r\n", done * u64::from(j.unit)),
            (total, done) => write!(
                w,
                "Copied so far: {done} of {total} sectors, {} %\r\n",
                done * 100 / total
            ),
        };
    });
    let _ = w.write_str(
        "\r\nThe web interface shows the progress. The board's status and the\r\n\
         configuration files can be read here again after the copy.\r\n",
    );
}

fn kind_key(k: Kind) -> &'static str {
    match k {
        Kind::Disk => "disk",
        Kind::Removable => "removable",
        Kind::Optical => "cdrom",
        Kind::Mo => "mo",
        Kind::Tape => "tape",
    }
}

/// The hardware receive path of INI-016 on PIO 0 state machines 0 and 1
/// and DMA channels 0 and 1, which the target PHY leaves idle in initiator
/// mode; the programs take the instruction slots of the target programs.
/// WiFi keeps state machine 3 and its own slots (INI-103).
///
/// State machine 0 moves the bytes, state machine 1 beside it the parity
/// bits; the input inverter of DB0–DB7 and DBP turns the active-low levels
/// into data while a transfer runs, so the bytes land in place.
struct Accel {
    origin: [u8; 2],
    /// The parity bits of up to `8 × len` bytes, one bit per byte.
    parity: &'static mut [u32],
}

/// Below this many bytes, and for the last bytes of a transfer that make
/// no whole parity word, the CPU takes over.
const ACCEL_MIN: usize = 64;

/// The bytes of copy buffer [`run`] keeps for [`Accel`]'s parity bits.
pub const PARITY_BYTES: usize = 3072;

/// What initiator mode takes from the end of the RP2350's RAM region
/// before WiFi gets the rest (INI-050, INI-103): a second 64 KiB half for
/// the copy loop, so a READ carries the 64 KiB of INI-037, and the parity
/// area. WiFi keeps 62,464 bytes; it places 57,304 and borrows 4 KiB
/// after them while the chip starts.
#[cfg(feature = "rp2350")]
pub const EXTRA_BYTES: usize = 64 * 1024 + PARITY_BYTES;

/// How a hardware transfer ended.
enum Ended {
    /// All bytes.
    Done,
    /// The target left DATA IN after this many bytes.
    PhaseChange(usize),
}

impl Accel {
    /// Loads both programs into the target programs' slots (`slots`, one
    /// bit per instruction) and configures state machines 0 and 1, which
    /// stay disabled until a transfer.
    fn new(slots: u32, parity: &'static mut [u8]) -> Option<Accel> {
        use crate::board::current::initiator;
        let mut free = slots;
        let mut origin = [0u8; 2];
        for (sm, p) in [initiator::receive(), initiator::parity()]
            .iter()
            .enumerate()
        {
            let code = &p.program.code;
            let len = code.len() as u32;
            let need = (1u32 << len) - 1;
            let o = (0..=32 - len).find(|&o| free >> o & need == need)?;
            free &= !(need << o);
            let o = o as u8;
            origin[sm] = o;
            let pio = pac::PIO0;
            for (i, &instr) in code.iter().enumerate() {
                // JMP addresses are relative to the program start.
                let instr = if instr >> 13 == 0 {
                    (instr & !0x1F) | ((instr & 0x1F) + u16::from(o))
                } else {
                    instr
                };
                pio.instr_mem(usize::from(o) + i)
                    .write(|w| w.set_instr_mem(instr));
            }
            let regs = pio.sm(sm);
            // The full system clock: the handshake has no minimum time on
            // this side (the target sets the data before REQ, and ACK stays
            // until REQ is released), and each byte takes six cycles less.
            regs.clkdiv().write(|w| {
                w.set_int(1);
                w.set_frac(0);
            });
            regs.execctrl().write(|w| {
                w.set_wrap_bottom(o + p.program.wrap.target);
                w.set_wrap_top(o + p.program.wrap.source);
                w.set_jmp_pin(CD as u8);
                w.set_side_en(p.side_set_base.is_some());
            });
            regs.shiftctrl().write(|w| {
                w.set_autopush(true);
                w.set_autopull(true);
                w.set_in_shiftdir(true);
                w.set_out_shiftdir(true);
                w.set_push_thresh(0);
                w.set_pull_thresh(0);
            });
            regs.pinctrl().write(|w| {
                w.set_in_base(p.in_base);
                if p.side_set_base.is_some() {
                    w.set_sideset_base(ACK_OUT as u8);
                    w.set_sideset_count(2);
                    w.set_set_base(ACK_OUT as u8);
                    w.set_set_count(1);
                }
            });
        }
        // SAFETY: the parity area is word aligned (the copy buffer is a
        // word array) and its own; whole words only.
        let parity = unsafe {
            core::slice::from_raw_parts_mut(parity.as_mut_ptr().cast::<u32>(), parity.len() / 4)
        };
        Some(Accel { origin, parity })
    }

    fn exec(sm: usize, instr: u16) {
        pac::PIO0.sm(sm).instr().write(|w| w.set_instr(instr));
    }

    /// Enables (`true`) or disables state machines 0 and 1 together, with
    /// their clock dividers restarted, so they run in step.
    fn set_enabled(on: bool) {
        let ctrl = pac::PIO0.ctrl().as_ptr() as usize;
        // The set and clear aliases, 0x2000 and 0x3000 above the register,
        // leave the other state machines (WiFi's) alone.
        let (alias, bits) = if on {
            (0x2000, 0b11 | 0b11 << 8)
        } else {
            (0x3000, 0b11)
        };
        // SAFETY: an atomic alias of PIO0 CTRL.
        unsafe { core::ptr::write_volatile((ctrl + alias) as *mut u32, bits) };
    }

    fn invert_data(on: bool) {
        let over = if on {
            pac::io::vals::Inover::INVERT
        } else {
            pac::io::vals::Inover::NORMAL
        };
        for pin in DB0 as usize..=DBP as usize {
            pac::IO_BANK0
                .gpio(pin)
                .ctrl()
                .modify(|w| w.set_inover(over));
        }
    }

    /// The state machines take ACK from the CPU, released, and the data
    /// pins read inverted.
    fn start(&self) {
        Self::set_enabled(false);
        // set pins, 1; set pindirs, 1: ACK released and driven.
        Self::exec(0, 0xE001);
        Self::exec(0, 0xE081);
        pac::IO_BANK0
            .gpio(ACK_OUT as usize)
            .ctrl()
            .modify(|w| w.set_funcsel(pac::io::vals::Gpio0ctrlFuncsel::PIO0_0 as u8));
        Self::invert_data(true);
        for (sm, &origin) in self.origin.iter().enumerate() {
            Self::drain(sm);
            Self::exec(sm, u16::from(origin));
        }
        Self::set_enabled(true);
    }

    /// The CPU takes ACK back, released, and the data pins read levels.
    fn stop(&self) {
        Self::set_enabled(false);
        assert(ACK_OUT, false);
        pac::IO_BANK0
            .gpio(ACK_OUT as usize)
            .ctrl()
            .modify(|w| w.set_funcsel(SIO_FUNC));
        Self::invert_data(false);
        for (sm, &origin) in self.origin.iter().enumerate() {
            Self::exec(sm, u16::from(origin));
            Self::drain(sm);
        }
    }

    fn rx_empty(sm: usize) -> bool {
        pac::PIO0.fstat().read().rxempty() & (1 << sm) != 0
    }

    fn drain(sm: usize) {
        while !Self::rx_empty(sm) {
            let _ = pac::PIO0.rxf(sm).read();
        }
    }

    fn dma_left(ch: usize) -> u32 {
        #[cfg(feature = "rp2040")]
        return pac::DMA.ch(ch).trans_count().read();
        #[cfg(feature = "rp2350")]
        return pac::DMA.ch(ch).trans_count().read().count();
    }

    fn dma_start(ch: usize, to: *mut u32, words: usize) {
        let c = pac::DMA.ch(ch);
        c.read_addr().write_value(pac::PIO0.rxf(ch).as_ptr() as u32);
        c.write_addr().write_value(to as u32);
        #[cfg(feature = "rp2040")]
        c.trans_count().write_value(words as u32);
        #[cfg(feature = "rp2350")]
        c.trans_count().write(|w| {
            w.set_mode(0.into());
            w.set_count(words as u32);
        });
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        c.ctrl_trig().write(|w| {
            w.set_treq_sel(if ch == 0 {
                pac::dma::vals::TreqSel::PIO0_RX0
            } else {
                pac::dma::vals::TreqSel::PIO0_RX1
            });
            w.set_data_size(pac::dma::vals::DataSize::SIZE_WORD);
            w.set_incr_read(false);
            w.set_incr_write(true);
            w.set_chain_to(ch as u8);
            w.set_irq_quiet(true);
            w.set_en(true);
        });
    }

    /// The words channel `ch` wrote from `to` on; after the state
    /// machine stopped, once it took what is left in the FIFO (or ran out
    /// of words), and before the abort, which on the RP2040 resets the
    /// transfer count.
    fn written(ch: usize, to: *mut u32) -> usize {
        while !Self::rx_empty(ch) && pac::DMA.ch(ch).ctrl_trig().read().busy() {}
        (pac::DMA.ch(ch).write_addr().read() - to as u32) as usize / 4
    }

    /// Moves the words left in the FIFO of state machine `ch` after the
    /// `full` ones at `to`, then flushes its partial word and X into the
    /// FIFO; returns the complete words, the partial word and X.
    fn finish(ch: usize, to: *mut u32, mut full: usize, words: usize) -> (usize, u32, u32) {
        while !Self::rx_empty(ch) && full < words {
            // SAFETY: within the transfer's words.
            unsafe { to.add(full).write_volatile(pac::PIO0.rxf(ch).read()) };
            full += 1;
        }
        // push noblock; mov isr, x; push noblock.
        Self::exec(ch, 0x8000);
        Self::exec(ch, 0xA0C1);
        Self::exec(ch, 0x8000);
        let partial = pac::PIO0.rxf(ch).read();
        let x = pac::PIO0.rxf(ch).read();
        (full, partial, x)
    }

    /// Receives `m` bytes (a multiple of 32) into `data`, their parity
    /// bits into the parity area, stopping at a phase change.
    async fn chunk(&mut self, data: *mut u8, m: usize) -> Result<Ended, BusError> {
        let (words, pwords) = (m / 4, m / 32);
        let par = self.parity.as_mut_ptr();
        Self::dma_start(0, data.cast(), words);
        Self::dma_start(1, par, pwords);
        // The follower first, so it waits for the first REQ in step.
        pac::PIO0.txf(1).write_value(m as u32 - 1);
        pac::PIO0.txf(0).write_value(m as u32 - 1);
        let stop_pc = self.origin[0] + crate::board::current::initiator::STOP;
        let mut left = words as u32;
        let mut moved_at = Instant::now();
        let ended = loop {
            let busy = |ch: usize| pac::DMA.ch(ch).ctrl_trig().read().busy();
            if !busy(0) && !busy(1) {
                break None;
            }
            if pac::PIO0.sm(0).addr().read().addr() == stop_pc {
                break Some(Ok(()));
            }
            let now_left = Self::dma_left(0);
            if now_left != left {
                left = now_left;
                moved_at = Instant::now();
            } else if !asserted(levels(), BSY_IN) || moved_at.elapsed() > Duration::from_secs(10) {
                break Some(Err(BusError::Timeout));
            }
            embassy_futures::yield_now().await;
        };
        core::sync::atomic::compiler_fence(Ordering::SeqCst);
        let Some(end) = ended else {
            return Ok(Ended::Done);
        };
        // The state machines stopped (or the transfer failed); the words
        // the channels took and any still in the FIFOs are complete, the
        // ISRs hold the rest.
        Self::set_enabled(false);
        let (full, pfull) = (Self::written(0, data.cast()), Self::written(1, par));
        pac::DMA.chan_abort().write(|w| w.set_chan_abort(0b11));
        while pac::DMA.chan_abort().read().chan_abort() & 0b11 != 0 {}
        end?;
        let (full, partial, x) = Self::finish(0, data.cast(), full, words);
        let (pfull, ppartial, _) = Self::finish(1, par, pfull, pwords);
        let acked = (m - 1).checked_sub(x as usize).ok_or(BusError::Timeout)?;
        let rest = acked - 4 * full.min(acked / 4);
        if full != acked / 4 || pfull != acked / 32 {
            return Err(BusError::Timeout);
        }
        // The partial words' bytes and bits sit at their top.
        for i in 0..rest {
            // SAFETY: acked < m, within `data`.
            unsafe {
                data.add(4 * full + i)
                    .write((partial >> (8 * (4 - rest + i))) as u8)
            };
        }
        let prest = acked % 32;
        if prest > 0 {
            // SAFETY: within the parity words of the transfer.
            unsafe { par.add(pfull).write(ppartial >> (32 - prest)) };
        }
        Ok(Ended::PhaseChange(acked))
    }

    /// `true` when each of the `count` bytes at `data` has odd parity with
    /// its DBP bit in the parity area (INI-015).
    fn parity_ok(&self, data: *const u8, count: usize) -> bool {
        let mut bad = 0u32;
        let words = count / 4;
        for k in 0..words {
            // SAFETY: whole words of the received bytes; word aligned.
            let w = unsafe { data.cast::<u32>().add(k).read() };
            let mut p = w ^ (w >> 4);
            p ^= p >> 2;
            p ^= p >> 1;
            // The four bytes' parities as bits 24–27.
            let nibble = ((p & 0x0101_0101).wrapping_mul(0x0102_0408) >> 24) & 0xF;
            let dbp = (self.parity[k / 8] >> (4 * (k % 8))) & 0xF;
            bad |= nibble ^ dbp ^ 0xF;
        }
        for i in 4 * words..count {
            // SAFETY: the received bytes.
            let b = unsafe { data.add(i).read() };
            let dbp = self.parity[i / 32] >> (i % 32) & 1;
            bad |= (b.count_ones() + dbp + 1) % 2;
        }
        bad == 0
    }

    /// DATA IN into `buf` by hardware, in chunks of what the parity area
    /// covers; returns the bytes received and whether their parity was
    /// odd. Leaves the last bytes that make no whole parity word to the
    /// CPU.
    async fn receive(&mut self, buf: &mut [u8]) -> Result<(usize, bool), BusError> {
        let base = buf.as_mut_ptr();
        let len = buf.len();
        let most = self.parity.len() * 32;
        let mut pos = 0;
        let mut odd = true;
        self.start();
        let r = loop {
            let m = ((len - pos) / 32 * 32).min(most);
            if m < ACCEL_MIN {
                break Ok(());
            }
            // SAFETY: pos + m ≤ len; pos stays a multiple of 32.
            let at = unsafe { base.add(pos) };
            let r = match self.chunk(at, m).await {
                Ok(Ended::Done) => {
                    odd &= self.parity_ok(at, m);
                    pos += m;
                    None
                }
                Ok(Ended::PhaseChange(n)) => {
                    odd &= self.parity_ok(at, n);
                    pos += n;
                    Some(Ok(()))
                }
                Err(e) => Some(Err(e)),
            };
            if let Some(r) = r {
                break r;
            }
        };
        self.stop();
        r.map(|()| (pos, odd))
    }
}
