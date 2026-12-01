//! scsi-spork firmware entry point.

#![no_std]
#![no_main]

#[allow(dead_code, reason = "pin table used as drivers land")]
mod board;
mod phy;
mod ramdisk;

use defmt::{info, warn};
use embassy_executor::Spawner;
use embassy_rp::peripherals::{DMA_CH0, DMA_CH1, PIO0};
use embassy_rp::{bind_interrupts, dma, pio};
use embassy_time::Timer;
use scsi_target::{
    BusDelays, BusError, HostMode, SELECTION_DELAY_AUTO, Selection, Target, TargetConfig,
    selection_delay_us,
};
use static_cell::StaticCell;
use {defmt_rtt as _, panic_probe as _};

use phy::{Pins, ResetSense, V2TargetPhy};
use ramdisk::{BLOCK, BLOCKS, RamDisk};

bind_interrupts!(struct Irqs {
    PIO0_IRQ_0 => pio::InterruptHandler<PIO0>;
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>;
});

/// Target ID of the bring-up RAM disk, until configuration is read from SD.
const RAMDISK_ID: u8 = 3;

static DISK: StaticCell<[[u8; BLOCK]; BLOCKS]> = StaticCell::new();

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

    let config = TargetConfig {
        id: RAMDISK_ID,
        sync: Some(phy::SYNC_LIMITS),
        scsi2: true,
        report_unit_attention: true,
        delays: BusDelays::default(),
    };
    let mut target = Target::new(config, RamDisk::new(DISK.init([[0; BLOCK]; BLOCKS])));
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
    loop {
        if reset {
            target.bus_reset();
            last_mode = None;
            // TGT-32: ignore the bus for 2 ms.
            Timer::after_millis(2).await;
            reset = false;
        }
        let data = match phy.wait_selection(id_mask).await {
            Ok(d) => d,
            Err(e) => {
                reset = e == BusError::Reset;
                continue;
            }
        };
        let delay = selection_delay_us(SELECTION_DELAY_AUTO, last_mode);
        let atn = match phy.respond(delay).await {
            Ok(atn) => atn,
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
        if let Err(e) = target.run(&mut phy, sel).await {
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
