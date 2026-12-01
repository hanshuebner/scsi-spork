//! scsi-spork firmware entry point.

#![no_std]
#![no_main]

#[allow(dead_code, reason = "pin table used as drivers land")]
mod board;

use defmt::info;
use embassy_executor::Spawner;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_time::Timer;
use {defmt_rtt as _, panic_probe as _};

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_rp::init(Default::default());

    // Bus idle: BSY released, data transceiver receiving, every other bus
    // GPIO an input without pulls, so the board drives nothing.
    let _obsy = Output::new(p.PIN_27, Level::High);
    let _dir = Output::new(p.PIN_9, Level::Low);
    let _idle = (
        Input::new(p.PIN_0, Pull::None),
        Input::new(p.PIN_1, Pull::None),
        Input::new(p.PIN_2, Pull::None),
        Input::new(p.PIN_3, Pull::None),
        Input::new(p.PIN_4, Pull::None),
        Input::new(p.PIN_5, Pull::None),
        Input::new(p.PIN_6, Pull::None),
        Input::new(p.PIN_7, Pull::None),
        Input::new(p.PIN_8, Pull::None),
        Input::new(p.PIN_18, Pull::None),
        Input::new(p.PIN_19, Pull::None),
        Input::new(p.PIN_20, Pull::None),
        Input::new(p.PIN_21, Pull::None),
        Input::new(p.PIN_22, Pull::None),
        Input::new(p.PIN_26, Pull::None),
        Input::new(p.PIN_28, Pull::None),
    );

    info!(
        "scsi-spork {} on BlueSCSI v2 Desktop, BSY on GPIO {}",
        env!("CARGO_PKG_VERSION"),
        board::v2_desktop::OBSY
    );

    loop {
        Timer::after_secs(10).await;
        info!("alive");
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
