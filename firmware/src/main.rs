//! scsi-spork firmware entry point.

#![no_std]
#![no_main]
// The Basic board's build is ported in stages: it compiles the v2
// Desktop's initiator, audio, UART log and installer without starting
// them (`board`).
#![cfg_attr(feature = "basic", allow(dead_code, unused_imports))]

mod agreements;
#[cfg(feature = "rp2350")]
mod audio;
mod bcf;
mod board;
mod boot;
mod buttons;
mod cardfile;
mod cardreader;
mod cdroms;
mod cell;
mod clock;
mod convert;
#[allow(dead_code, reason = "pin table used as drivers land")]
#[cfg(feature = "diag-bootsel")]
mod diag;
mod initiator;
mod latency;
mod led;
mod media;
#[cfg(feature = "rp2350")]
mod netdev;
mod overlays;
mod phy;
mod printers;
mod profile;
mod ram_image;
mod region;
mod romdrive;
mod rst_meter;
mod sd_card;
mod sdio;
mod speed;
mod spin;
mod stack;
mod storage;
mod supply;
mod tapes;
mod textlog;
mod uartlog;
mod unit;
mod update;
mod usb;
mod web;
mod wifi;

/// Records progress mark `n` of core 1 for the diagnostic build
/// (`diag::mark`); nothing in other builds.
#[inline(always)]
pub(crate) fn core1_mark(_n: u32) {
    #[cfg(feature = "diag-bootsel")]
    diag::mark(_n);
}

use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_rp::peripherals::{DMA_CH0, DMA_CH1, DMA_CH5, PIO0, PIO1};
use embassy_rp::{bind_interrupts, dma, pio};
use embassy_time::{Instant, Timer};
use latency::Step;
#[cfg(not(feature = "diag-bootsel"))]
use panic_probe as _;
use profile::Stage;
use scsi_target::{BusError, HostMode, Selection, selection_delay_us};
use static_cell::ConstStaticCell;
use textlog::{log_info, log_warn};

#[cfg(not(feature = "basic"))]
use phy::ResetSense;
use phy::{Pins, PioTargetPhy};
use spork_config::Board;
use spork_config::identity::Platform;

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    PIO1_IRQ_0 => pio::InterruptHandler<PIO1>;
    #[cfg(feature = "rp2350")]
    PIO2_IRQ_0 => pio::InterruptHandler<embassy_rp::peripherals::PIO2>;
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>,
        dma::InterruptHandler<DMA_CH5>;
});

/// Size of the RAM disk image: what the chip's RAM holds next to the
/// firmware's own buffers.
#[cfg(feature = "rp2040")]
const RAMDISK_BYTES: usize = 64 * 1024;
/// The audio output's buffers come out of it (PLT-143).
#[cfg(feature = "rp2350")]
const RAMDISK_BYTES: usize = 128 * 1024 - if audio::BUILT { audio::BYTES } else { 0 };

/// Zero-initialized in place, so the image never passes through the stack.
/// Highest SD clock in high speed.
const SD_MAX_HZ: u32 = 50_000_000;

static IMAGE: ConstStaticCell<[u8; RAMDISK_BYTES]> = ConstStaticCell::new([0; RAMDISK_BYTES]);

/// How often the card slot is checked while the bus is free (PLT-058,
/// OQ-WEB-9): a status read each second while a card answers, a mount
/// attempt every 5 s while none does.
const SLOT_CHECK: embassy_time::Duration = embassy_time::Duration::from_secs(1);
const SLOT_RETRY: embassy_time::Duration = embassy_time::Duration::from_secs(5);

/// The v2 board: 8 IDs, narrow bus (PLT-).
const BOARD: Board = Board {
    ids: 8,
    max_width: 0,
    cd_audio_default: true,
};

/// Board facts of the board configuration (BCF-21, BCF-41).
const HW: spork_config::board::Hw = spork_config::board::Hw {
    ids: BOARD.ids,
    ramdisk_max: RAMDISK_BYTES as u32,
};

/// Identity parts that depend on the platform (CFG-050, DSK-10).
const PLATFORM: Platform<'static> = Platform {
    apple_disk_product: b"scsi-spork Pico",
    revision: b"2026",
};
/// The INQUIRY firmware identification `spork <board> <yymmdd>` (TGT-97)
/// of the module without and with Wi-Fi.
#[cfg(feature = "rp2040")]
const FIRMWARE_IDS: [&[u8]; 2] = [
    concat!("spork Pico ", env!("SPORK_BUILD_YYMMDD")).as_bytes(),
    concat!("spork PicoW ", env!("SPORK_BUILD_YYMMDD")).as_bytes(),
];
#[cfg(feature = "pico2")]
const FIRMWARE_IDS: [&[u8]; 2] = [
    concat!("spork Pico2 ", env!("SPORK_BUILD_YYMMDD")).as_bytes(),
    concat!("spork Pico2W ", env!("SPORK_BUILD_YYMMDD")).as_bytes(),
];

/// The Basic board has the WiFi module's footprint, not fitted (HWB-30).
#[cfg(feature = "basic")]
const FIRMWARE_IDS: [&[u8]; 2] = [
    concat!("spork Basic ", env!("SPORK_BUILD_YYMMDD")).as_bytes(),
    concat!("spork BasicW ", env!("SPORK_BUILD_YYMMDD")).as_bytes(),
];

/// A Wi-Fi module was detected at start-up.
static WIRELESS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The firmware identification for the detected module (TGT-97).
fn firmware_id() -> &'static [u8] {
    FIRMWARE_IDS[usize::from(WIRELESS.load(core::sync::atomic::Ordering::Relaxed))]
}

/// Pins the first 2 KiB of the XIP cache's lines as SRAM at `FAST_RAM`
/// (memory/rp2350.x) and copies the `.fast_text` section there. The other 14 KiB keep caching the flash, where start-up
/// code and the web interface on core 1 run. Runs from RAM.
#[cfg(feature = "rp2350")]
pub(crate) fn fast_ram_init() {
    const FAST_RAM: usize = 0x13FF_C000;
    const FAST_RAM_SIZE: usize = 2 * 1024;
    const MAINTENANCE: usize = 0x1800_0000;
    const PIN: usize = 7;
    const XIP_UNCACHED: usize = 0x1400_0000;
    unsafe extern "C" {
        static mut __sfast: u32;
        static __efast: u32;
        static __sifast: u32;
    }
    // SAFETY: maintenance writes only change the cache's state; the pinned
    // lines at FAST_RAM back the .fast_text section, which nothing uses
    // before this copy. The load image is read through the uncached XIP
    // window, so it takes no cache line.
    unsafe {
        for offset in (0..FAST_RAM_SIZE).step_by(8) {
            let line = (FAST_RAM + offset) & 0x03FF_FFFF;
            core::ptr::write_volatile((MAINTENANCE + line + PIN) as *mut u8, 0);
        }
        let mut dst = &raw mut __sfast;
        let end = (&raw const __efast).cast_mut();
        let mut src = ((&raw const __sifast as usize & 0x03FF_FFFF) + XIP_UNCACHED) as *const u32;
        while dst < end {
            dst.write_volatile(src.read_volatile());
            dst = dst.add(1);
            src = src.add(1);
        }
    }
    cortex_m::asm::dsb();
    cortex_m::asm::isb();
}

/// The RP2040's system PLL: 12 MHz / 1 × 100 / (6 × 1), VCO 1200 MHz,
/// 200 MHz (5 ns cycle). The reference divider stays 1 because the PLL
/// needs a reference of at least 5 MHz. `SPORK_SYS_MHZ` picks another
/// clock of PLT-045 for the speed grade measurements (CFG-140, never
/// released): 133, 150 or 250 MHz.
#[cfg(feature = "rp2040")]
const RP2040_PLL: embassy_rp::clocks::PllConfig = {
    use embassy_rp::clocks::PllConfig;
    let (fbdiv, post_div1, post_div2) = match SYS_MHZ {
        133 => (133, 6, 2),
        150 => (125, 5, 2),
        250 => (125, 6, 1),
        200 => (100, 6, 1),
        _ => panic!("SPORK_SYS_MHZ: 133, 150, 200 or 250 on the RP2040"),
    };
    PllConfig {
        refdiv: 1,
        fbdiv,
        post_div1,
        post_div2,
    }
};

// The PLL limits of the RP2040 datasheet, which embassy-rp asserts at
// start-up: reference 5 to 800 MHz, VCO 750 to 1600 MHz, feedback divider
// 16 to 320, post dividers 1 to 7 with the second not above the first.
#[cfg(feature = "rp2040")]
const _: () = {
    let p = RP2040_PLL;
    let reference = 12_000_000 / p.refdiv as u32;
    let vco = reference * p.fbdiv as u32;
    assert!(reference >= 5_000_000 && reference <= 800_000_000);
    assert!(vco >= 750_000_000 && vco <= 1_600_000_000);
    assert!(p.fbdiv >= 16 && p.fbdiv <= 320);
    assert!(p.post_div1 >= 1 && p.post_div1 <= 7);
    assert!(p.post_div2 >= 1 && p.post_div2 <= p.post_div1);
};

/// The system clock in MHz: 150 on the RP2350, 200 on the RP2040, or
/// `SPORK_SYS_MHZ` for measurements (OQ-PLT-25, CFG-140).
const SYS_MHZ: u32 = match option_env!("SPORK_SYS_MHZ") {
    Some(v) => {
        let b = v.as_bytes();
        let mut n = 0;
        let mut i = 0;
        while i < b.len() {
            n = n * 10 + (b[i] - b'0') as u32;
            i += 1;
        }
        n
    }
    None if cfg!(feature = "rp2040") => 200,
    None => 150,
};

/// The system clock: 150 MHz on the RP2350, where the Fast-20 period 18
/// (72 ns) is exactly 11 PIO cycles (OQ-PLT-12); 200 MHz on the RP2040
/// ([`RP2040_PLL`], core at 1.15 V), the PIO at half of it.
fn clock_config() -> embassy_rp::config::Config {
    #[cfg(feature = "rp2350")]
    let config = if SYS_MHZ == 150 {
        embassy_rp::config::Config::default()
    } else {
        // OQ-PLT-25 experiment, never released: the SD clock above
        // 30 MHz needs a faster system clock; at 250 MHz the SCSI PIO runs
        // at 125 MHz, where the Fast-20 period 18 is 9 cycles.
        use embassy_rp::clocks::{ClockConfig, CoreVoltage};
        let mut clocks = match ClockConfig::system_freq(SYS_MHZ * 1_000_000) {
            Ok(c) => c,
            Err(_) => panic!("no PLL setting for SPORK_SYS_MHZ"),
        };
        clocks.core_voltage = CoreVoltage::V1_20;
        embassy_rp::config::Config::new(clocks)
    };
    #[cfg(feature = "rp2040")]
    let config = {
        use embassy_rp::clocks::{ClockConfig, CoreVoltage};
        let mut clocks = ClockConfig::crystal(12_000_000);
        if let Some(xosc) = &mut clocks.xosc {
            xosc.sys_pll = Some(RP2040_PLL);
        }
        // PLT-043; 250 MHz is a measurement at 1.20 V.
        clocks.core_voltage = if SYS_MHZ > 200 {
            CoreVoltage::V1_20
        } else {
            CoreVoltage::V1_15
        };
        embassy_rp::config::Config::new(clocks)
    };
    config
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    #[cfg(feature = "rp2350")]
    fast_ram_init();
    stack::guard();
    let running = OutOfLine::new(startup()).await;
    if cardreader::active() {
        OutOfLine::new(cardreader::serve(
            running.card.shared(),
            &mut running.targets,
        ))
        .await
    }
    // INI-002: initiator mode images the bus instead of serving targets.
    if let Some((s, parity)) = initiator::requested() {
        // SAFETY: no target runs and the PHY is stopped from here on.
        let buf = unsafe { storage::SharedBuffer::scratch() };
        OutOfLine::new(initiator::run(
            s,
            parity,
            &mut running.card,
            &mut running.targets,
            buf,
            core::mem::take(&mut running.initiator_extra),
            running.phy.initiator_pio(),
        ))
        .await
    }
    OutOfLine::new(serve_bus(running)).await
}

/// Polls the future it wraps from a function of its own, which the
/// compiler keeps out of the caller. The wrapped future's code then sits
/// in a section named after it, which `memory/rp2350.x` places in flash
/// or in RAM, and its frame is on the stack only while it is polled.
/// For futures awaited to their end: the wrapped future is not dropped,
/// so the caller carries no drop code for its states.
pub(crate) struct OutOfLine<F>(core::mem::ManuallyDrop<F>);

impl<F> OutOfLine<F> {
    pub(crate) fn new(f: F) -> Self {
        Self(core::mem::ManuallyDrop::new(f))
    }
}

impl<F: core::future::Future> core::future::Future for OutOfLine<F> {
    type Output = F::Output;

    #[inline(never)]
    fn poll(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<F::Output> {
        // SAFETY: the wrapped future is pinned with `self` and never moved
        // out of it.
        unsafe { self.map_unchecked_mut(|s| &mut *s.0) }.poll(cx)
    }
}

/// What the bus loop runs with, in a static: the main task's frame then
/// holds no copy of it on its way from [`startup`] to [`serve_bus`].
/// PIO 0's shared part, the radio's parts and the region's spare buffer
/// stay owned for the firmware's lifetime.
#[cfg_attr(feature = "rp2040", unsafe(link_section = ".scratch_data"))]
static RUNNING: static_cell::StaticCell<Running> = static_cell::StaticCell::new();

/// The radio until its link starts: the v2 Desktop's parts, whose gSPI
/// program goes into PIO 0 only when WiFi takes the region; the Basic
/// board's bus, set up to find the module (`wifi::answers`).
#[cfg(not(feature = "basic"))]
type RadioParts = wifi::Parts;
#[cfg(feature = "basic")]
type RadioParts = wifi::Radio;

#[cfg(not(feature = "basic"))]
fn radio_bus(parts: wifi::Parts, common: &mut pio::Common<'static, PIO0>) -> wifi::Radio {
    parts.radio(common)
}
#[cfg(feature = "basic")]
fn radio_bus(radio: wifi::Radio, _: &mut pio::Common<'static, PIO0>) -> wifi::Radio {
    radio
}

/// The board's bus PHY.
type BusPhy = PioTargetPhy<'static>;

struct Running {
    phy: BusPhy,
    card: boot::Card,
    targets: boot::Targets,
    buttons: buttons::Buttons,
    supply: supply::Supply,
    _common: pio::Common<'static, PIO0>,
    _radio: Option<RadioParts>,
    /// PIO 2, the Basic board's radio block.
    #[cfg(feature = "basic")]
    _radio_common: pio::Common<'static, embassy_rp::peripherals::PIO2>,
    _spare: Option<&'static mut [u8]>,
    /// The end of the RAM region in initiator mode (RP2350).
    initiator_extra: &'static mut [u8],
}

/// PLT-003: why the chip started, from the watchdog's reason register: the
/// firmware's own restarts trigger the watchdog (`bcf::restart`), a
/// watchdog timeout means a restart that did not come in time or a hang,
/// and neither is power-on, the reset pin or a debugger's reset.
#[inline(never)]
fn log_start_cause() {
    let r = embassy_rp::pac::WATCHDOG.reason().read();
    log_info!(
        "Start: {}",
        if r.force() {
            "restart by the firmware"
        } else if r.timer() {
            "watchdog timeout"
        } else {
            "power-on, reset or debugger"
        }
    );
}

/// Start-up: the chip, the board configuration, the PHY, the card and
/// its targets, the web interface. Polled through [`OutOfLine`], so it
/// runs from the flash on the RP2350 (`memory/rp2350.x`) and its frame
/// exists only while it runs.
async fn startup() -> &'static mut Running {
    let p = embassy_rp::init(clock_config());
    profile::start_cycles();
    #[cfg(feature = "diag-bootsel")]
    diag::arm();
    let (flash, flash_bytes, _serial) = bcf::flash_init(p.FLASH);
    #[cfg(feature = "diag-bootsel")]
    diag::stage(10);
    log_info!(
        "scsi-spork {} on {}",
        env!("SPORK_VERSION"),
        board::current::NAME
    );
    log_info!(
        "System clock {} kHz",
        embassy_rp::clocks::clk_sys_freq() / 1000
    );
    log_start_cause();
    #[cfg(not(feature = "basic"))]
    let mut pin29 = p.PIN_29;
    #[cfg(feature = "diag-bootsel")]
    diag::stage(20);
    #[cfg_attr(feature = "basic", allow(unused_mut))]
    let mut adc = p.ADC;
    #[cfg(not(feature = "basic"))]
    let wireless = wifi::detect(adc.reborrow(), pin29.reborrow());
    // HWB-30: the Basic board has the RM2 module's footprint; a fitted
    // module answers on its bus.
    #[cfg(feature = "basic")]
    let (wireless, basic_radio, radio_common) = {
        let mut pio2 = p.PIO2;
        let (mut pwr, mut dio, mut cs, mut clk, mut dma5) =
            (p.PIN_43, p.PIN_40, p.PIN_41, p.PIN_42, p.DMA_CH5);
        let found = wifi::answers(
            pio2.reborrow(),
            pwr.reborrow(),
            dio.reborrow(),
            cs.reborrow(),
            clk.reborrow(),
            dma5.reborrow(),
        )
        .await;
        let pio::Pio {
            mut common,
            sm0,
            irq0,
            ..
        } = pio::Pio::new(pio2, Irqs);
        let radio = if found {
            log_info!("WiFi: RM2 module found");
            Some(
                wifi::Parts {
                    sm: sm0,
                    irq: irq0,
                    pwr,
                    dio,
                    cs,
                    clk,
                    dma: dma::Channel::new(dma5, Irqs),
                }
                .radio(&mut common),
            )
        } else {
            log_info!("WiFi: no RM2 module fitted");
            None
        };
        (found, radio, common)
    };
    // PLT-077: the first reading goes to the log at start-up.
    let supply = supply::Supply::new(adc, p.ADC_TEMP_SENSOR);
    WIRELESS.store(wireless, core::sync::atomic::Ordering::Relaxed);
    // The board configuration comes first: it decides the bus reset
    // sensing, the RAM disk, passthrough (BCF-90) and the use of the RAM
    // region (BCF-48), and with it the USB device's functions.
    #[cfg(feature = "diag-bootsel")]
    diag::stage(30);
    bcf::init(flash, flash_bytes);
    // PLT-040: the board configuration's speed grade, before anything that
    // runs from the system clock starts.
    speed::apply(bcf::board(), HW);
    romdrive::init(flash_bytes);
    // PLT-103: card-reader mode takes no region, and its USB device
    // starts after the load, with the LUNs known.
    let card_reader = cardreader::at_start();
    let holder = if card_reader {
        region::Use::Unused
    } else {
        region::decide(wireless, bcf::board(), HW)
    };
    // The whole region goes to the start-up: the SD measurement and, on
    // the RP2040, the card load as its stack (PLT-057b); its use gets it
    // afterwards.
    let image: &'static mut [u8] = IMAGE.take();
    // The USB console runs on core 1 from here on (PLT-101). With the USB
    // network link core 1's stack is the end of the region (WEB-26), so
    // it starts after the card load.
    #[cfg(feature = "rp2040")]
    let mut usb_parts = Some(usb::Usb {
        core1: p.CORE1,
        usb: p.USB,
        watchdog: p.WATCHDOG,
    });
    #[cfg(feature = "rp2040")]
    if holder != region::Use::Usb && !card_reader {
        usb::start(usb_parts.take().unwrap(), _serial.clone(), holder, None);
    }
    #[cfg(not(feature = "basic"))]
    let (reset_sense, buttons) = {
        // GPIO17 is the RST input with reset sensing mode 1, else eject
        // button 1 (PLT-090).
        #[cfg_attr(feature = "rp2040", allow(unused_mut))]
        let (reset_sense, mut button1) = match bcf::board().reset_sensing(HW) {
            1 => (ResetSense::Gpio17(p.PIN_17), None),
            2 => (ResetSense::Off, Some(p.PIN_17)),
            _ => (ResetSense::Shared, Some(p.PIN_17)),
        };
        // PLT-011: from revision 2023_09a on, GPIO16 and GPIO17 have I2C
        // pull-ups; before it GPIO16 carries the log (PLT-075a), and the bus
        // has another pin map (PLT-021), which this firmware does not serve.
        // SPORK_UART_LOOPBACK: the rig's check of the UART log on a newer
        // board, with the output looped back inside the UART.
        let loopback = option_env!("SPORK_UART_LOOPBACK").is_some();
        #[cfg_attr(feature = "rp2040", allow(unused_mut))]
        let mut button2 = if loopback || !initiator::supported() {
            uartlog::start(p.UART0, p.PIN_16, loopback);
            textlog::log_debug!("I2C not supported on this rev of hardware");
            if !loopback {
                log_warn!(
                    "Board revision before 2023_09a: its SCSI bus uses another pin map \
                     (PLT-021), which this firmware does not serve; the log goes to UART0 TX \
                     on GPIO16 at 115200 baud"
                );
            }
            None
        } else {
            log_info!("I2C Supported");
            Some(p.PIN_16)
        };
        // The CD audio output's loopback build plays on GPIO 16 and 17
        // (PLT-140).
        #[cfg(feature = "rp2350")]
        let audio_parts = if audio::BUILT {
            match (button2.take(), button1.take()) {
                (Some(data), Some(bclk)) => Some(audio::Parts {
                    pio: p.PIO2,
                    data,
                    bclk,
                    dma: (p.DMA_CH6, p.DMA_CH7, p.DMA_CH8, p.DMA_CH9),
                }),
                _ => {
                    log_warn!(
                        "CD audio: GPIO 16 and 17 are taken (reset sensing, UART log); no output"
                    );
                    None
                }
            }
        } else {
            None
        };
        let buttons = buttons::Buttons::new(button1, button2);
        #[cfg(feature = "rp2350")]
        if let Some(parts) = audio_parts {
            audio::start(parts);
        }
        (reset_sense, buttons)
    };
    // The Basic board has no eject buttons, no shared RST input and no
    // CD audio output; its UART log is not started (HWB-50).
    #[cfg(feature = "basic")]
    let buttons = buttons::Buttons::new(None, None);

    #[cfg(not(feature = "basic"))]
    let (mut common, mut phy, mut radio) = {
        let pio::Pio {
            mut common,
            sm0,
            sm1,
            sm2,
            sm3: _sm3,
            irq0: _irq0,
            ..
        } = pio::Pio::new(p.PIO0, Irqs);
        let phy = PioTargetPhy::new(
            &mut common,
            (sm0, sm1, sm2),
            dma::Channel::new(p.DMA_CH0, Irqs),
            dma::Channel::new(p.DMA_CH1, Irqs),
            Pins {
                db: (
                    p.PIN_0, p.PIN_1, p.PIN_2, p.PIN_3, p.PIN_4, p.PIN_5, p.PIN_6, p.PIN_7, p.PIN_8,
                ),
                data_dir: p.PIN_9,
                cd_sel: p.PIN_18,
                req: p.PIN_19,
                msg_bsy: p.PIN_20,
                sel_rst: p.PIN_21,
                io: p.PIN_22,
                ack: p.PIN_26,
                bsy: p.PIN_27,
                atn_msg: p.PIN_28,
                reset: reset_sense,
            },
            // SAFETY: the chunk buffers go to the PHY alone; boot and card
            // insertion use them as scratch only while the bus is free.
            unsafe { storage::phy_words() },
        );

        let mut radio = Some(wifi::Parts {
            sm: _sm3,
            irq: _irq0,
            pwr: p.PIN_23,
            dio: p.PIN_24,
            cs: p.PIN_25,
            clk: pin29,
            dma: dma::Channel::new(p.DMA_CH5, Irqs),
        });
        // Without a WiFi chip, GPIO25 is the module's LED (PLT-080).
        if !wireless && let Some(parts) = radio.as_mut() {
            led::attach_gpio(parts.cs.reborrow());
        }
        (common, phy, radio)
    };
    // The Basic board's bus on GPIO 0 to 24 (HWB-3, HWB-5); its radio,
    // when fitted, is on PIO 2, and its status LED is GPIO37 (HWB-51).
    #[cfg(feature = "basic")]
    let (mut common, mut phy, mut radio) = {
        let pio::Pio {
            mut common,
            sm0,
            sm1,
            sm2,
            ..
        } = pio::Pio::new(p.PIO0, Irqs);
        let phy = PioTargetPhy::new(
            &mut common,
            (sm0, sm1, sm2),
            dma::Channel::new(p.DMA_CH0, Irqs),
            dma::Channel::new(p.DMA_CH1, Irqs),
            Pins {
                db: (
                    p.PIN_16, p.PIN_17, p.PIN_18, p.PIN_19, p.PIN_20, p.PIN_21, p.PIN_22, p.PIN_23,
                    p.PIN_24,
                ),
                tgt_dir: p.PIN_0,
                io: p.PIN_1,
                cd: p.PIN_2,
                msg: p.PIN_3,
                req: p.PIN_4,
                ack: p.PIN_5,
                atn: p.PIN_6,
                ini_dir: p.PIN_7,
                rst_in: p.PIN_8,
                sel_in: p.PIN_9,
                bsy_in: p.PIN_10,
                rst_out: p.PIN_11,
                sel_out: p.PIN_12,
                bsy_out: p.PIN_13,
                arb_en: p.PIN_14,
                db_dir: p.PIN_15,
            },
            // SAFETY: as on the v2 Desktop.
            unsafe { storage::phy_words() },
        );
        led::attach_gpio(p.PIN_37);
        (common, phy, basic_radio)
    };

    #[cfg(not(feature = "basic"))]
    let (sd_pwm, sd_pins) = (
        p.PWM_SLICE5,
        sdio::SdPins {
            clk: p.PIN_10,
            cmd: p.PIN_11,
            d0: p.PIN_12,
            d1: p.PIN_13,
            d2: p.PIN_14,
            d3: p.PIN_15,
        },
    );
    #[cfg(feature = "basic")]
    let (sd_pwm, sd_pins) = (
        p.PWM_SLICE4,
        sdio::SdPins {
            clk: p.PIN_25,
            cmd: p.PIN_26,
            d0: p.PIN_27,
            d1: p.PIN_28,
            d2: p.PIN_29,
            d3: p.PIN_30,
        },
    );
    #[cfg(feature = "diag-bootsel")]
    diag::stage(40);
    // DSK-121: the image switch, for the load of the card.
    buttons.read_switch();
    let (card, mut targets, _spare) = OutOfLine::new(boot::start(
        boot::SdPeripherals {
            pio: p.PIO1,
            pwm: sd_pwm,
            pins: sd_pins,
            dma: (p.DMA_CH2, p.DMA_CH3, p.DMA_CH4),
        },
        image,
        holder == region::Use::RamDisk,
    ))
    .await;
    // TGT-34: the card is mounted; the targets start after this.
    boot::start_delay(false).await;
    // The RAM region goes to the use decided above (BCF-48, WEB-25).
    // With the USB network link, core 1's stack is its end (WEB-26), and on
    // a W module the WiFi scan takes the part after the first eighth while
    // it runs, its list the last bytes of that (WEB-155a).
    #[cfg(feature = "rp2040")]
    let _spare = match _spare {
        Some(buffer) if holder == region::Use::Usb => {
            let (head, net_stack) = buffer.split_at_mut(RAMDISK_BYTES - usb::NET_STACK_BYTES);
            if let Some(parts) = usb_parts.take() {
                usb::start(parts, _serial.clone(), holder, Some(net_stack));
            }
            let head = if wireless {
                let (head, rest) = head.split_at_mut(boot::PROBE_BYTES);
                let (work, list) = rest.split_at_mut(rest.len() - wifi::boot_scan::LIST_BYTES);
                if let Some(parts) = radio.take() {
                    wifi::boot_scan::prepare(radio_bus(parts, &mut common), work, list);
                }
                head
            } else {
                head
            };
            web::net::prepare(head);
            None
        }
        s => s,
    };
    // INI-050: initiator mode takes the end of the region for its copy
    // loop; WiFi keeps the rest.
    #[cfg(feature = "rp2350")]
    let (_spare, initiator_extra): (_, &'static mut [u8]) = match _spare {
        Some(buffer) if initiator::requested().is_some() => {
            let (head, tail) = buffer.split_at_mut(buffer.len() - initiator::EXTRA_BYTES);
            (Some(head), tail)
        }
        s => (s, &mut []),
    };
    #[cfg(feature = "rp2040")]
    let initiator_extra: &'static mut [u8] = &mut [];
    let _spare = match _spare {
        Some(buffer) if holder == region::Use::Wifi => {
            if let Some(parts) = radio.take() {
                let link = wifi::link(bcf::board(), HW);
                wifi::prepare(radio_bus(parts, &mut common), buffer, link);
            }
            None
        }
        s => s,
    };
    #[cfg(feature = "diag-bootsel")]
    diag::stage(50);
    region::decided();
    // PLT-103: initiator mode is decided first.
    if cardreader::active() && initiator::requested().is_some() {
        // The request kept the region from WiFi and the USB network; a
        // normal start gives it back (the request is used up).
        cardreader::cancel();
        bcf::restart(bcf::Restart::Normal);
    }
    if cardreader::active() {
        // SAFETY: no target runs and the PHY serves no bus in card-reader
        // mode.
        let buf = unsafe { storage::SharedBuffer::scratch() };
        if !cardreader::prepare(card.shared(), &mut targets, buf) {
            bcf::restart(bcf::Restart::Normal);
        }
    }
    #[cfg(feature = "rp2040")]
    if let Some(parts) = usb_parts.take() {
        usb::start(parts, _serial.clone(), holder, None);
    }

    phy.self_test();
    textlog::log_debug!(
        "Stack: {} bytes never used during start-up",
        stack::unused()
    );
    // TGT-34: the targets are set up and answer after this.
    boot::start_delay(true).await;
    // PLT-057a: the time from reset.
    log_info!(
        "{} targets ready at {} ms",
        targets.ids.len(),
        Instant::now().as_millis()
    );
    textlog::flush();
    web::publish(&card, &targets);
    #[cfg(feature = "rp2350")]
    web::start(p.CORE1, p.USB, p.WATCHDOG);
    #[cfg(feature = "rp2040")]
    web::start();
    // PLT-103: the first start after power-up may restart into
    // card-reader mode.
    if !cardreader::active() {
        cardreader::decide(wireless).await;
    }
    RUNNING.init(Running {
        phy,
        card,
        targets,
        buttons,
        supply,
        _common: common,
        _radio: radio,
        #[cfg(feature = "basic")]
        _radio_common: radio_common,
        _spare,
        initiator_extra,
    })
}

/// The bus loop: work between commands, selections and the commands
/// themselves. Polled through [`OutOfLine`], so the start-up's frame is
/// gone while it runs; on the RP2350 it runs from RAM with the rest of
/// the SCSI path.
/// When the CD audio output next needs a step (PLT-143).
#[cfg(feature = "rp2350")]
fn audio_deadline() -> Instant {
    audio::deadline()
}

/// The RP2040 has no audio output.
#[cfg(feature = "rp2040")]
fn audio_deadline() -> Instant {
    Instant::MAX
}

async fn serve_bus(running: &'static mut Running) -> ! {
    let Running {
        phy,
        card,
        targets,
        buttons,
        supply,
        ..
    } = running;
    // TGT-34: start with a bus reset cycle.
    let mut last_mode: Option<HostMode> = None;
    let mut reset = true;
    // The first reset cycle is start-up's: the agreements from before a
    // restart outlive it (TGT-42a).
    let mut started = false;
    #[cfg(feature = "diag-bootsel")]
    diag::stage(60);
    let mut mark = Instant::now();
    let mut next_check = Instant::now() + SLOT_CHECK;
    // End of the last bus activity, for the board configuration's save
    // (BCF-7, OQ-BCF-1).
    let mut bus_idle_since = Instant::now();
    let mut away = latency::Away::new();
    loop {
        #[cfg(feature = "diag-bootsel")]
        diag::stage(100);
        // PLT-083a: blink code 5 while no card answers and no ROM drive
        // or RAM disk is served.
        let led_at = led::poll(!card.present() && !targets.serves_without_card());
        supply.poll();
        if reset {
            let t = Instant::now();
            web::bus_reset();
            for t in targets.targets.iter_mut() {
                t.bus_reset();
                // CDR-66: a CD-ROM goes back to the first image.
                let (id, lun) = (t.id(), t.lun());
                t.unit_mut().after_command(id, lun);
                if !started && let Some(a) = agreements::restore(id) {
                    t.restore_agreements(&a);
                    log_info!(
                        "SCSI ID {}: transfer agreements kept from before the restart",
                        id
                    );
                }
            }
            // DSK-123: the image of the switch's position.
            buttons.read_switch();
            if started && targets.switch_reset != 0 {
                media::follow_switch(targets.targets, targets.switch_reset);
            }
            if started {
                agreements::clear();
            }
            started = true;
            last_mode = None;
            // TGT-32: ignore the bus for 2 ms.
            Timer::after_millis(2).await;
            reset = false;
            away.done(Step::BusReset, t);
        }
        // One piece of work between commands, then a look at the bus: a
        // selection waits at most for one step (PLT-161), and while the
        // step runs the interrupt answers it with BSY (PLT-161b).
        let bus = targets.bus;
        phy.set_parity_check(bus.parity);
        let delay = selection_delay_us(bus.selection_delay, last_mode, bus.scsi1_delay, bus.xebec);
        phy.arm_early(targets.id_mask(), delay, bus.late_selection || bus.xebec);
        // Armed, a selection gets its answer at once: the time counts as
        // waiting for one (PLT-161b).
        away.waiting();
        let stepped = 'work: {
            // DSK-84: an eject button press, acted on while the bus is
            // free.
            if let Some((button, press)) = buttons.poll(targets.buttons_on, targets.switched != 0) {
                let t = Instant::now();
                media::eject_button(targets.targets, &targets.buttons, button, press);
                web::publish(card, targets);
                away.done(Step::Background, t);
                break 'work true;
            }
            // CD audio: the next sector of the playing drive (PLT-143).
            #[cfg(feature = "rp2350")]
            {
                let t = Instant::now();
                if audio::step(targets.targets) {
                    away.done(Step::Audio, t);
                    break 'work true;
                }
            }
            // The card slot is checked at the next moment the bus
            // is free, also while commands keep arriving (PLT-058).
            if Instant::now() >= next_check {
                let t = Instant::now();
                OutOfLine::new(card.poll(targets)).await;
                buttons.read_switch();
                web::publish(card, targets);
                next_check = Instant::now()
                    + if card.present() {
                        SLOT_CHECK
                    } else {
                        SLOT_RETRY
                    };
                away.done(Step::SlotCheck, t);
                break 'work true;
            }
            // Requests of the web interface (core 1) and line commands of
            // the console are served while the bus is free (WEB-3, BCF-80);
            // a reload sets the targets up again.
            let t = Instant::now();
            let served = web::service::pending().then(|| (web::serve(card, targets), true));
            let served = served
                .or_else(|| bcf::cmd::serve_line(phy.bus_wanted()).map(|reload| (reload, false)));
            if let Some((reload, _web_job)) = served {
                away.done(
                    if _web_job {
                        Step::WebJob
                    } else {
                        Step::LineCommand
                    },
                    t,
                );
                // PLT-057b: a changed configuration loads in the start-up.
                if reload {
                    if _web_job {
                        web::service::restarting(targets);
                    }
                    boot::restart_to_load("the changed configuration");
                }
                if !_web_job {
                    web::publish(card, targets);
                }
                break 'work true;
            }
            // The UART log takes what its FIFO holds (PLT-075a).
            uartlog::step();
            // Pending log lines go to the card one sector per step
            // (PLT-073, PLT-073a).
            let t = Instant::now();
            if textlog::step() {
                away.done(Step::LogFlush, t);
                break 'work true;
            }
            // A board configuration change is saved once the bus has been
            // free for 1 s (BCF-6, BCF-7), and exported in a step of its own.
            if !phy.bus_wanted() || bcf::save_overdue() {
                let t = Instant::now();
                if bcf::save_if_due(bus_idle_since) {
                    away.done(Step::Save, t);
                    break 'work true;
                }
            }
            if !phy.bus_wanted() {
                let t = Instant::now();
                if bcf::export_if_due() {
                    away.done(Step::Export, t);
                    break 'work true;
                }
            }
            // DSK-99: the disk of the last READ reads ahead, a piece at a
            // time while no selection or reset is on the bus.
            if !phy.bus_wanted() {
                let t = Instant::now();
                if unit::read_ahead(targets.targets) {
                    away.done(Step::ReadAhead, t);
                    break 'work true;
                }
            }
            // PLT-122: ROM drive programming, one sector per step; at its
            // end the targets are set up again.
            if !phy.bus_wanted() {
                let t = Instant::now();
                if romdrive::busy() {
                    // The drive leaves the bus before its flash changes.
                    targets.drop_rom();
                }
                if let Some(s) = OutOfLine::new(romdrive::step(card.shared())).await {
                    if s.reload {
                        bcf::cmd::rom_ended();
                        boot::restart_to_load("the programmed ROM drive");
                    }
                    if s.publish {
                        web::publish(card, targets);
                    }
                    away.done(Step::Background, t);
                    break 'work true;
                }
            }
            // PLT-114b: the uploaded firmware image's signature, a step at
            // a time.
            if !phy.bus_wanted() {
                let t = Instant::now();
                if update::step() {
                    away.done(Step::Background, t);
                    break 'work true;
                }
            }
            // WEB-161, WEB-163: free space and blank images, a piece at a
            // time.
            if !phy.bus_wanted() {
                let t = Instant::now();
                if web::service::background(card) {
                    away.done(Step::Background, t);
                    break 'work true;
                }
            }
            false
        };
        // BCF-84.
        if profile::take_request() {
            phy.prof.report();
        }
        let early = phy.disarm_early();
        // PLT-057b: the restart to load comes with the selection answer off;
        // a selection the interrupt answered meanwhile ends in bus free, and
        // the host tries again after the restart.
        if boot::restart_pending() {
            if early.is_some() {
                phy.release_bus();
            }
            // A web answer leaves on core 1 meanwhile (WEB-132, WEB-134).
            web::service::wait_before_restart();
            bcf::restart(bcf::Restart::Normal);
        }
        away.back();
        // After a step the wait returns at once unless SEL or RST is
        // asserted, which it then serves.
        let wake = if stepped && !phy.bus_wanted() {
            Instant::now()
        } else {
            next_check
                .min(textlog::deadline())
                .min(bcf::save_deadline(bus_idle_since))
                .min(bcf::cmd::line_deadline())
                .min(buttons.deadline(targets.buttons_on))
                .min(led_at)
                .min(audio_deadline())
        };
        let selected = if let Some((data, _)) = early {
            Ok(data)
        } else {
            let web_request = select3(web::wait(), bcf::cmd::wait_line(), bcf::wait_restart());
            away.waiting();
            let waited = select(
                phy.wait_selection(targets.id_mask()),
                select(Timer::at(wake), web_request),
            )
            .await;
            away.back();
            match waited {
                Either::First(selected) => selected,
                // BCF-7a: a pending save is written before the restart.
                // The web answer that asked for it (an installation, a
                // restart) leaves on core 1 first, as for PLT-057b.
                Either::Second(Either::Second(Either3::Third(r))) => {
                    crate::spin::cycles(embassy_rp::clocks::clk_sys_freq() / 10 * 3);
                    bcf::restart(r)
                }
                Either::Second(_) => continue,
            }
        };
        bus_idle_since = Instant::now();
        let data = match selected {
            Ok(d) => {
                mark = phy.prof.add(Stage::Idle, mark, 0);
                d
            }
            Err(e) => {
                reset = e == BusError::Reset;
                continue;
            }
        };
        // TGT-16a: more than two ID bits get no answer.
        let Some(mut sel) = Selection::decode(u16::from(data), false, &targets.ids) else {
            if early.is_some() {
                // PLT-161b: the step removed the ID the interrupt answered;
                // bus free once SEL is released.
                if let Err(e) = phy.respond_after_early(bus.xebec).await {
                    reset = e == BusError::Reset;
                }
                phy.release_bus();
            }
            continue;
        };
        let late = bus.late_selection || bus.xebec;
        let answered = match early {
            // PLT-161b: BSY is asserted; SEL is released after it.
            Some((_, atn)) => phy.respond_after_early(bus.xebec).await.map(|()| Some(atn)),
            None => phy.respond(delay, sel.target, late, bus.xebec).await,
        };
        let atn = match answered {
            Ok(Some(atn)) => {
                mark = phy.prof.add(Stage::Respond, mark, 0);
                atn
            }
            Ok(None) => continue,
            Err(e) => {
                reset = e == BusError::Reset;
                continue;
            }
        };
        sel.atn = atn;
        led::active(true);
        // TGT-17 to TGT-19.
        last_mode = Some(if atn && targets.scsi2 {
            HostMode::Scsi2
        } else {
            HostMode::Scsi1
        });
        let Some(target) = targets
            .ids
            .iter()
            .position(|&id| id == sel.target)
            .and_then(|i| targets.targets.get_mut(i))
        else {
            continue;
        };
        spork_log::select(Some(sel.target));
        phy.set_target(sel.target);
        let mut result = target.run(phy, sel).await;
        agreements::save(sel.target, &target.agreements());
        let handoff = target.take_handoff();
        target.unit_mut().after_command(sel.target, 0);
        // TGT-2a, TGT-68: the command runs on the target of its LUN.
        if let Some(h) = handoff
            && let Some(other) = targets.target_of(h.id, h.lun)
        {
            spork_log::select(Some(h.id));
            result = other.run_handoff(phy, sel, h).await;
            other.unit_mut().after_command(h.id, h.lun);
        } else if handoff.is_some() {
            // The map holds only served IDs; bus free all the same.
            scsi_target::TargetPhy::release(phy).await;
        }
        led::active(false);
        away.connection_ended();
        spork_log::select(None);
        mark = phy.prof.end_connection(mark);
        bus_idle_since = Instant::now();
        textlog::command_ended();
        if let Err(e) = result {
            log_warn!("selection by {:?} ended with {:?}", sel.initiator, e);
            // TGT-30: a transfer without progress ends in the bus reset
            // procedure, like RST.
            if matches!(e, BusError::Reset | BusError::Timeout) {
                last_mode = None;
                reset = true;
            }
        }
    }
}

/// Runs first after reset, in place of `__pre_init`: copies code (and on
/// the RP2350 read-only data) to RAM (see `memory/<chip>.x`), then runs
/// the original `__pre_init`. It stays in flash; volatile word copies keep
/// the compiler from calling `memcpy`, which is not in RAM yet.
///
/// # Safety
///
/// Called once by the reset handler, before RAM is initialized.
#[unsafe(no_mangle)]
#[unsafe(link_section = ".HardFault.ram_text_copy")]
pub unsafe extern "C" fn __wrap___pre_init() {
    #[cfg(feature = "diag-bootsel")]
    diag::check_after_reset();
    unsafe extern "C" {
        static mut __sram_text: u32;
        static __eram_text: u32;
        static __siram_text: u32;
        fn __real___pre_init();
    }
    // SAFETY: the linker script places .ram_text at these addresses in RAM
    // and its load image at `__siram_text` in flash; nothing uses that RAM
    // before this copy.
    unsafe {
        let mut dst = &raw mut __sram_text;
        let end = (&raw const __eram_text).cast_mut();
        let mut src = &raw const __siram_text;
        while dst < end {
            dst.write_volatile(src.read_volatile());
            dst = dst.add(1);
            src = src.add(1);
        }
        #[cfg(feature = "rp2040")]
        scratch_data();
        __real___pre_init();
    }
}

/// Copies the load image of .scratch_data (memory/rp2040.x) into the
/// 12 KiB above PERSIST, as cortex-m-rt does for .data.
#[cfg(feature = "rp2040")]
unsafe fn scratch_data() {
    unsafe extern "C" {
        static mut __sscratch_data: u32;
        static __escratch_data: u32;
        static __siscratch_data: u32;
    }
    // SAFETY: the linker script places .scratch_data at these addresses
    // and its load image at `__siscratch_data`; nothing uses them before
    // this copy.
    unsafe {
        let mut dst = &raw mut __sscratch_data;
        let end = (&raw const __escratch_data).cast_mut();
        let mut src = &raw const __siscratch_data;
        while dst < end {
            dst.write_volatile(src.read_volatile());
            dst = dst.add(1);
            src = src.add(1);
        }
    }
}

#[cfg(feature = "rp2350")]
#[unsafe(link_section = ".start_block")]
#[used]
static IMAGE_DEF: embassy_rp::block::ImageDef = embassy_rp::block::ImageDef::secure_exe();

#[cfg(feature = "rp2350")]
#[unsafe(link_section = ".bi_entries")]
#[used]
static PICOTOOL_ENTRIES: [embassy_rp::binary_info::EntryAddr; 3] = [
    embassy_rp::binary_info::rp_program_name!(c"scsi-spork"),
    embassy_rp::binary_info::rp_program_description!(c"SCSI device emulator"),
    embassy_rp::binary_info::rp_cargo_version!(),
];
