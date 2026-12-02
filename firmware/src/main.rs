//! scsi-spork firmware entry point.

#![no_std]
#![no_main]

#[allow(dead_code, reason = "pin table used as drivers land")]
mod board;
mod boot;
mod phy;
mod profile;
mod ram_image;
mod sd_card;
mod sdio;
#[cfg(feature = "rp2350")]
mod stack;
mod storage;
mod tapes;
mod textlog;
mod unit;
mod usb;
#[cfg(feature = "rp2350")]
mod web;

use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_rp::peripherals::{DMA_CH0, DMA_CH1, PIO0, PIO1};
use embassy_rp::{bind_interrupts, dma, pio};
use embassy_time::{Instant, Timer};
use profile::Stage;
use scsi_target::{BusError, HostMode, SELECTION_DELAY_AUTO, Selection, selection_delay_us};
use static_cell::ConstStaticCell;
use textlog::{log_info, log_warn};
use {defmt_rtt as _, panic_probe as _};

use phy::{Pins, ResetSense, V2TargetPhy};
use spork_config::Board;
use spork_config::identity::Platform;

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    PIO1_IRQ_0 => pio::InterruptHandler<PIO1>;
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>;
});

/// Target ID of the RAM disk the test rig uses; it takes precedence over
/// an image on the card for this ID.
const RAMDISK_ID: u8 = 3;

/// Size of the RAM disk image: what the chip's RAM holds next to the
/// firmware's own buffers.
#[cfg(feature = "rp2040")]
const RAMDISK_BYTES: usize = 64 * 1024;
#[cfg(feature = "rp2350")]
const RAMDISK_BYTES: usize = 128 * 1024;

/// Zero-initialized in place, so the image never passes through the stack.
/// Highest SD clock in high speed.
const SD_MAX_HZ: u32 = 50_000_000;

static IMAGE: ConstStaticCell<[u8; RAMDISK_BYTES]> = ConstStaticCell::new([0; RAMDISK_BYTES]);

/// How often the card slot is checked (PLT-058).
const SLOT_CHECK: embassy_time::Duration = embassy_time::Duration::from_secs(5);

/// The v2 board: 8 IDs, narrow bus (PLT-).
const BOARD: Board = Board {
    ids: 8,
    max_width: 0,
    cd_audio_default: true,
};

/// Identity parts that depend on the platform (CFG-050, DSK-10).
const PLATFORM: Platform<'static> = Platform {
    apple_disk_product: b"scsi-spork Pico",
    revision: b"2026",
};
const FIRMWARE_ID: &[u8] = concat!("scsi-spork", "v", env!("CARGO_PKG_VERSION")).as_bytes();

/// Pins the first 2 KiB of the XIP cache's lines as SRAM at `FAST_RAM`
/// (memory/rp2350.x) and copies the `.fast_text` section there. The other 14 KiB keep caching the flash, where start-up
/// code and the web interface on core 1 run. Runs from RAM.
#[cfg(feature = "rp2350")]
fn fast_ram_init() {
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
/// needs a reference of at least 5 MHz.
#[cfg(feature = "rp2040")]
const RP2040_PLL: embassy_rp::clocks::PllConfig = embassy_rp::clocks::PllConfig {
    refdiv: 1,
    fbdiv: 100,
    post_div1: 6,
    post_div2: 1,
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

/// The system clock: 150 MHz on the RP2350, where the Fast-20 period 18
/// (72 ns) is exactly 11 PIO cycles (OQ-PLT-12); 200 MHz on the RP2040
/// ([`RP2040_PLL`], core at 1.15 V), the PIO at half of it.
fn clock_config() -> embassy_rp::config::Config {
    #[cfg(feature = "rp2350")]
    let config = embassy_rp::config::Config::default();
    #[cfg(feature = "rp2040")]
    let config = {
        use embassy_rp::clocks::{ClockConfig, CoreVoltage};
        let mut clocks = ClockConfig::crystal(12_000_000);
        if let Some(xosc) = &mut clocks.xosc {
            xosc.sys_pll = Some(RP2040_PLL);
        }
        clocks.core_voltage = CoreVoltage::V1_15;
        embassy_rp::config::Config::new(clocks)
    };
    config
}

/// The flash chip's unique ID in hex, the USB serial number on the
/// RP2040. Read before core 1 starts, while nothing else runs from the
/// flash.
#[cfg(feature = "rp2040")]
fn flash_serial(
    flash: embassy_rp::Peri<'static, embassy_rp::peripherals::FLASH>,
) -> heapless::String<16> {
    use core::fmt::Write as _;
    use embassy_rp::flash::{Blocking, Flash};
    const FLASH_BYTES: usize = 2 * 1024 * 1024;
    let mut flash = Flash::<_, Blocking, FLASH_BYTES>::new_blocking(flash);
    let mut id = [0u8; 8];
    let _ = flash.blocking_unique_id(&mut id);
    let mut s = heapless::String::new();
    let _ = write!(s, "{:016X}", u64::from_be_bytes(id));
    s
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    #[cfg(feature = "rp2350")]
    fast_ram_init();
    #[cfg(feature = "rp2350")]
    stack::guard();
    let p = embassy_rp::init(clock_config());
    // The USB console runs on core 1 from here on (PLT-101).
    #[cfg(feature = "rp2040")]
    usb::start(
        usb::Usb {
            core1: p.CORE1,
            usb: p.USB,
            watchdog: p.WATCHDOG,
        },
        flash_serial(p.FLASH),
    );
    log_info!(
        "scsi-spork {} (commit {}) on the v2 Desktop board",
        env!("CARGO_PKG_VERSION"),
        env!("SPORK_COMMIT")
    );
    log_info!(
        "System clock {} kHz",
        embassy_rp::clocks::clk_sys_freq() / 1000
    );

    let mut phy = V2TargetPhy::new(
        pio::Pio::new(p.PIO0, Irqs),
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
        },
        ResetSense::Shared,
        // SAFETY: the chunk buffers go to the PHY alone; boot and card
        // insertion use them as scratch only while the bus is free.
        unsafe { storage::phy_words() },
    );

    let (mut card, mut targets) = boot::start(
        boot::SdPeripherals {
            pio: p.PIO1,
            pwm: p.PWM_SLICE5,
            pins: sdio::SdPins {
                clk: p.PIN_10,
                cmd: p.PIN_11,
                d0: p.PIN_12,
                d1: p.PIN_13,
                d2: p.PIN_14,
                d3: p.PIN_15,
            },
            dma: (p.DMA_CH2, p.DMA_CH3, p.DMA_CH4),
        },
        IMAGE.take(),
    )
    .await;

    phy.self_test();
    #[cfg(feature = "rp2350")]
    textlog::log_debug!(
        "Stack: {} bytes never used during start-up",
        stack::unused()
    );
    log_info!("{} targets ready", targets.ids.len());
    textlog::flush();
    #[cfg(feature = "rp2350")]
    {
        web::publish(&card, &targets);
        web::start(p.CORE1, p.USB, p.WATCHDOG);
    }

    // TGT-34: start with a bus reset cycle.
    let mut last_mode: Option<HostMode> = None;
    let mut reset = true;
    let mut mark = Instant::now();
    let mut next_check = Instant::now() + SLOT_CHECK;
    loop {
        if reset {
            for t in targets.targets.iter_mut() {
                t.bus_reset();
            }
            last_mode = None;
            // TGT-32: ignore the bus for 2 ms.
            Timer::after_millis(2).await;
            reset = false;
        }
        // The card slot is checked every 5 s, at the next moment the bus
        // is free, also while commands keep arriving (PLT-058).
        if Instant::now() >= next_check {
            card.poll(&mut targets).await;
            #[cfg(feature = "rp2350")]
            web::publish(&card, &targets);
            next_check = Instant::now() + SLOT_CHECK;
        }
        // Requests of the web interface (core 1) are served while the
        // bus is free, like the slot check (WEB-3).
        #[cfg(feature = "rp2350")]
        if web::service::pending() {
            if web::serve(&mut card, &mut targets) {
                card.reload(&mut targets).await;
                web::reloaded(&card, &targets);
            }
            continue;
        }
        // Lines logged while the bus is idle reach the card after 2 s
        // (PLT-073).
        let flush_at = textlog::idle_deadline();
        if Instant::now() >= flush_at {
            textlog::flush();
            continue;
        }
        // DSK-99: the disk of the last READ reads ahead, a piece at a time
        // while no selection or reset is on the bus.
        if !phy.bus_wanted() && unit::read_ahead(targets.targets) {
            continue;
        }
        #[cfg(feature = "rp2350")]
        let web_request = web::wait();
        #[cfg(feature = "rp2040")]
        let web_request = core::future::pending::<()>();
        let waited = select(
            phy.wait_selection(targets.id_mask()),
            select(Timer::at(next_check.min(flush_at)), web_request),
        )
        .await;
        let Either::First(selected) = waited else {
            continue;
        };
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
        let delay = selection_delay_us(SELECTION_DELAY_AUTO, last_mode);
        let atn = match phy.respond(delay).await {
            Ok(atn) => {
                mark = phy.prof.add(Stage::Respond, mark, 0);
                atn
            }
            Err(e) => {
                reset = e == BusError::Reset;
                continue;
            }
        };
        let Some(sel) = Selection::decode(u16::from(data), atn, &targets.ids) else {
            continue;
        };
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
        let result = target.run(&mut phy, sel).await;
        spork_log::select(None);
        target.unit_mut().after_command(sel.target);
        mark = phy.prof.end_connection(mark, 1024);
        // New lines go to the card once the bus is free (PLT-073).
        if textlog::due_after_command() {
            textlog::flush();
        }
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

/// Runs first after reset, in place of `__pre_init`: copies code and
/// read-only data to RAM (see `memory/rp2350.x`), then runs embassy-rp's
/// `__pre_init` from there. It stays in flash; volatile word copies keep
/// the compiler from calling `memcpy`, which is not in RAM yet.
///
/// # Safety
///
/// Called once by the reset handler, before RAM is initialized.
#[cfg(feature = "rp2350")]
#[unsafe(no_mangle)]
#[unsafe(link_section = ".HardFault.ram_text_copy")]
pub unsafe extern "C" fn __wrap___pre_init() {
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
        __real___pre_init();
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
