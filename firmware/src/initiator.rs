//! Initiator mode on the v2 board (`docs/requirements/initiator.md`):
//! the pins turned around (INI-101), the bus driven by the CPU
//! (INI-010 to INI-019), and the imaging loop of `spork-initiator` writing
//! image files to the card.
//!
//! The handshakes run on the CPU, byte by byte, which is fast enough for
//! the asynchronous transfers of initiator mode (INI-106); the PIO read
//! accelerator of INI-016 is not used, so WiFi keeps its state machine
//! (INI-103 does not apply).

use embassy_rp::interrupt::InterruptExt as _;
use embassy_rp::pac;
use embassy_time::{Duration, Instant, Timer};
use spork_fs::{FreeCounter, FsType, TapeFileStore, Volume};
use spork_initiator::bus::{BusError, InitiatorBus, Next, Phase};
use spork_initiator::image::{Existing, FileError, Files, ImageFile};
use spork_initiator::imaging::{self, Settings, State};

use crate::storage::SdHandle;
use crate::textlog::{log_debug, log_info};

// The pins in initiator mode (PLT-020, INI-101). Levels are active low:
// a pin reads 0 while its signal is asserted, and writing 0 asserts it.
const DB_MASK: u32 = 0x1FF; // DB0–DB7, DBP
const DBP: u32 = 8;
const DATA_DIR: u32 = 9; // high: the board drives the data bus
const CD: u32 = 18;
const REQ: u32 = 19;
const BSY_IN: u32 = 20;
const SEL_OUT: u32 = 21;
const IO: u32 = 22;
const ACK_OUT: u32 = 26;
const BSY_OUT: u32 = 27;
const MSG: u32 = 28;
const OUTPUTS: u32 = 1 << DATA_DIR | 1 << SEL_OUT | 1 << ACK_OUT | 1 << BSY_OUT;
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
    cortex_m::asm::delay(us * cycles_us());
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
    let value = !(u32::from(byte) | u32::from(parity) << DBP) & DB_MASK;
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
    let bits = !levels & DB_MASK;
    ((bits & 0xFF) as u8, bits.count_ones() % 2 == 1)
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
/// revisions that can run initiator mode (INI-104).
pub fn supported() -> bool {
    let pads = [16usize, 17];
    let saved = pads.map(|p| pac::PADS_BANK0.gpio(p).read());
    for p in pads {
        pac::PADS_BANK0.gpio(p).modify(|w| {
            w.set_ie(true);
            w.set_pue(false);
            w.set_pde(false);
        });
    }
    delay_us(100);
    let l = levels();
    for (p, s) in pads.iter().zip(saved) {
        pac::PADS_BANK0.gpio(*p).write_value(s);
    }
    l & (1 << 16) != 0 && l & (1 << 17) != 0
}

/// The bus in initiator mode.
pub struct V2Bus {
    /// Bytes with a parity error count as errors (`InitiatorParity`,
    /// INI-015).
    parity: bool,
    /// Phase misreads, for the debug log (INI-012).
    misreads: u32,
}

impl V2Bus {
    /// Takes the SCSI pins from the target PHY's state machines and turns
    /// them around (INI-002, INI-101): SEL, ACK and BSY become outputs,
    /// C/D, REQ, BSY, I/O and MSG inputs.
    pub fn enter(parity: bool) -> V2Bus {
        // The target PHY's state machines 0 to 2 stop through the atomic
        // clear alias: core 1's WiFi driver uses state machine 3.
        let ctrl = pac::PIO0.ctrl().as_ptr() as usize;
        // SAFETY: the clear alias of PIO0 CTRL, 0x3000 above it.
        unsafe { core::ptr::write_volatile((ctrl + 0x3000) as *mut u32, 0b0111) };
        embassy_rp::interrupt::PIO0_IRQ_1.disable();
        // Outputs at their inactive level before they are enabled.
        let out = pac::SIO.gpio_out(0);
        out.value_set()
            .write_value(1 << SEL_OUT | 1 << ACK_OUT | 1 << BSY_OUT);
        out.value_clr().write_value(1 << DATA_DIR);
        for pin in (0..=DATA_DIR).chain([CD, REQ, BSY_IN, SEL_OUT, IO, ACK_OUT, BSY_OUT, MSG]) {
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
        V2Bus {
            parity,
            misreads: 0,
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

impl InitiatorBus for V2Bus {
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
            if !asserted(levels(), 0) && data(levels()).0 != 0 {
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
        while n < buf.len() {
            if self.req_in(phase).await?.is_none() {
                break;
            }
            let (b, ok) = self.ack_in()?;
            parity_error |= !ok;
            buf[n] = b;
            n += 1;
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
            cortex_m::asm::delay(cycles_us() / 8);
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
                    cortex_m::asm::delay(cycles_us() / 8);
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

/// An image being written: grows with each write (INI-044).
pub struct Output(TapeFileStore<SdHandle, { crate::storage::EXTENTS }>);

impl ImageFile for Output {
    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), FileError> {
        use spork_disk::ImageStore as _;
        self.0.write(offset, data).await.map_err(|_| FileError)
    }

    async fn flush(&mut self) -> Result<(), FileError> {
        use spork_disk::ImageStore as _;
        self.0.flush().await.map_err(|_| FileError)
    }

    async fn set_len(&mut self, len: u64) -> Result<(), FileError> {
        use spork_tape::TapeImage as _;
        self.0.truncate(len).await.map_err(|_| FileError)
    }
}

fn path(name: &str) -> heapless::Vec<u8, 40> {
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
        let vol = self.vol;
        if self.exists(name).await {
            self.delete(name).await?;
        }
        let at = if preallocate { size } else { 0 };
        let mut c = vol
            .create_file(&mut self.card, b"/", name.as_bytes(), at)
            .await
            .map_err(|_| FileError)?;
        if preallocate {
            vol.set_valid_size(&mut self.card, &mut c.entry, at)
                .await
                .map_err(|_| FileError)?;
        }
        self.free = self.free.saturating_sub(at);
        TapeFileStore::open(&vol, self.card, c.entry)
            .await
            .map(Output)
            .map_err(|_| FileError)
    }

    async fn close(&mut self, file: Output) -> Result<(), FileError> {
        use spork_disk::ImageStore as _;
        let mut f = file;
        f.0.flush().await.map_err(|_| FileError)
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
    }

    fn probing(&mut self, on: bool) {
        crate::led::active(on);
    }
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

/// The imaging loop, forever (INI-030, INI-053), on `buf`, the idle
/// transfer RAM the targets would use.
pub async fn run(
    s: Settings,
    parity: bool,
    shared: &'static crate::storage::SharedCard,
    buf: &'static mut [u8],
) -> ! {
    let mut bus = V2Bus::enter(parity);
    log_info!("SCSI Initiator Mode");
    log_info!("InitiatorID set to ID {}", s.cmd.initiator_id);
    if !parity {
        log_info!("Initiator Mode Skipping Parity Check.");
    }
    bus.reset().await;
    crate::led::show(spork_led::Pattern::code(1));
    let mut state = State::default();
    let mut no_card_logged = false;
    loop {
        // INI-003: imaging needs the card.
        let mut handle = SdHandle(shared);
        let vol = match Volume::mount(&mut handle).await {
            Ok(vol) => vol,
            Err(_) => {
                if !no_card_logged {
                    log_info!("No SD card detected, imaging to SD card not possible");
                    no_card_logged = true;
                }
                Timer::after_secs(5).await;
                continue;
            }
        };
        no_card_logged = false;
        let mut files = CardFiles::new(vol, handle).await;
        let mut log = TextLog;
        let done = imaging::pass(&mut bus, &mut files, &mut log, &s, &mut state, buf).await;
        crate::textlog::flush();
        if done {
            // Every ID imaged: the rest of the board keeps running.
            loop {
                Timer::after_secs(3600).await;
            }
        }
    }
}

/// The settings of the imaging from the card's settings (INI-002,
/// INI-037, INI-042, INI-051, INI-055, INI-075).
pub fn settings(s: &spork_config::Settings<'_>) -> Settings {
    let i = &s.system.initiator;
    let mut start_sector = [None; 8];
    for (id, d) in s.devices.iter().enumerate().take(8) {
        start_sector[id] = (d.initiator_start_sector != 0).then_some(d.initiator_start_sector);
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
        // `[SCSI] Density` is not read yet: the drive's default density.
        density: 0,
        start_sector,
    }
}
