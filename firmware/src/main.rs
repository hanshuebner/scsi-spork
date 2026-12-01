//! scsi-spork firmware entry point.

#![no_std]
#![no_main]

#[allow(dead_code, reason = "pin table used as drivers land")]
mod board;
mod phy;
mod profile;
mod ram_image;

use defmt::{info, warn};
use embassy_executor::Spawner;
use embassy_rp::peripherals::{DMA_CH0, DMA_CH1, PIO0};
use embassy_rp::{bind_interrupts, dma, pio};
use embassy_time::{Instant, Timer};
use profile::Stage;
use scsi_target::{
    BusDelays, BusError, HostMode, SELECTION_DELAY_AUTO, Selection, Target, TargetConfig,
    selection_delay_us,
};
use static_cell::ConstStaticCell;
use {defmt_rtt as _, panic_probe as _};

use phy::{Pins, ResetSense, V2TargetPhy};
use ram_image::{RamImage, TimerDelay};
use spork_config::identity::{Platform, identity};
use spork_config::{Board, DeviceType, Settings};
use spork_disk::{Disk, DiskConfig};

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>;
});

/// Target ID of the RAM disk, until images come from the SD card.
const RAMDISK_ID: u8 = 3;

/// Size of the RAM disk image: what the chip's RAM holds next to the
/// firmware's own buffers.
#[cfg(feature = "rp2040")]
const RAMDISK_BYTES: usize = 64 * 1024;
#[cfg(feature = "rp2350")]
const RAMDISK_BYTES: usize = 256 * 1024;

/// Zero-initialized in place, so the image never passes through the stack.
static IMAGE: ConstStaticCell<[u8; RAMDISK_BYTES]> = ConstStaticCell::new([0; RAMDISK_BYTES]);

/// The v2 board: 8 IDs, narrow bus (PLT-).
const BOARD: Board = Board {
    ids: 8,
    max_width: 0,
    cd_audio_default: true,
};

/// Identity parts that depend on the platform (CFG-050, DSK-10).
const PLATFORM: Platform<'static> = Platform {
    apple_disk_product: b"BlueSCSI Pico",
    revision: b"2026",
};
const FIRMWARE_ID: &[u8] = concat!("scsi-spork", "v", env!("CARGO_PKG_VERSION")).as_bytes();

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_rp::init(Default::default());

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
    );

    // Built-in defaults until bluescsi.ini is read from the SD card (CFG-002).
    let settings = Settings::defaults(BOARD);
    let system = &settings.system;
    let device = &settings.devices[usize::from(RAMDISK_ID)];
    let config = TargetConfig {
        id: RAMDISK_ID,
        // MaxSyncSpeed below 5 keeps transfers asynchronous (TGT-36).
        sync: (system.max_sync_speed >= 5).then_some(phy::SYNC_LIMITS),
        scsi2: system.enable_scsi2,
        report_unit_attention: system.enable_unit_attention,
        delays: BusDelays {
            bus_free: system.bus_free_delay_us,
            phase_change: system.phase_change_delay_us,
            data_phase: system.data_phase_delay_us,
        },
    };
    let disk_config = DiskConfig::from_settings(
        system,
        device,
        DeviceType::Fixed,
        512,
        identity(
            device,
            DeviceType::Fixed,
            system.quirks,
            PLATFORM,
            b"RAMDISK",
        ),
        FIRMWARE_ID,
    );
    let image = RamImage::new(IMAGE.take());
    let disk: Disk<_, _> = Disk::new(disk_config, Some(image), TimerDelay);
    let mut target = Target::new(config, disk);
    let ids = [RAMDISK_ID];
    let id_mask = ids.iter().fold(0u8, |m, &id| m | 1 << id);

    info!(
        "scsi-spork {} on BlueSCSI v2 Desktop, RAM disk on ID {}",
        env!("CARGO_PKG_VERSION"),
        RAMDISK_ID
    );

    // TGT-34: start with a bus reset cycle.
    let mut last_mode: Option<HostMode> = None;
    let mut reset = true;
    let mut mark = Instant::now();
    loop {
        if reset {
            target.bus_reset();
            last_mode = None;
            // TGT-32: ignore the bus for 2 ms.
            Timer::after_millis(2).await;
            reset = false;
        }
        let data = match phy.wait_selection(id_mask).await {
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
        let Some(sel) = Selection::decode(u16::from(data), atn, &ids) else {
            continue;
        };
        // TGT-17 to TGT-19.
        last_mode = Some(if atn && config.scsi2 {
            HostMode::Scsi2
        } else {
            HostMode::Scsi1
        });
        let result = target.run(&mut phy, sel).await;
        mark = phy.prof.end_connection(mark, 1024);
        if let Err(e) = result {
            warn!("selection by {} ended with {}", sel.initiator, e);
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
