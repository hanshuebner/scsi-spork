//! RP2040: core 1 runs the USB device with the serial console from the
//! start of boot (PLT-101), so the console enumerates and shows the log
//! while core 0 initializes the card and serves the SCSI bus.
//!
//! Core 1's stack is the 4 KiB scratch bank SCRATCH_A (`memory/rp2040.x`),
//! outside the main RAM.

use embassy_executor::{Executor, Spawner};
use embassy_rp::Peri;
use embassy_rp::bind_interrupts;
use embassy_rp::multicore::{Stack as CoreStack, spawn_core1};
use embassy_rp::peripherals::{CORE1, USB, WATCHDOG};
use embassy_rp::usb::{Driver, InterruptHandler};
use embassy_usb::class::cdc_acm::{self, CdcAcmClass};
use embassy_usb::{Builder, UsbDevice};
use heapless::String;
use static_cell::StaticCell;

use super::console::{self, NoKeys};
use super::{UsbDriver, UsbEvents, device_config};

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

const CORE1_STACK_BYTES: usize = 4 * 1024;
#[unsafe(link_section = ".core1_stack")]
static mut CORE1_STACK: CoreStack<CORE1_STACK_BYTES> = CoreStack::new();

static EXECUTOR: StaticCell<Executor> = StaticCell::new();
static SERIAL: StaticCell<String<16>> = StaticCell::new();

/// The peripherals core 1 uses.
pub struct Usb {
    pub core1: Peri<'static, CORE1>,
    pub usb: Peri<'static, USB>,
    pub watchdog: Peri<'static, WATCHDOG>,
}

/// Starts core 1 with the USB device; `serial` is its serial number
/// string.
pub fn start(p: Usb, serial: String<16>) {
    let serial: &'static str = SERIAL.init(serial).as_str();
    let stack = &raw mut CORE1_STACK;
    // SAFETY: core 1 is not running yet; this is the one reference.
    let stack = unsafe { &mut *stack };
    let Usb {
        core1,
        usb,
        watchdog,
    } = p;
    spawn_core1(core1, stack, move || {
        let executor = EXECUTOR.init(Executor::new());
        executor.run(|spawner| spawner.spawn(main_task(spawner, usb, watchdog, serial).unwrap()))
    });
}

#[embassy_executor::task]
async fn usb_task(mut device: UsbDevice<'static, UsbDriver>) -> ! {
    device.run().await
}

#[embassy_executor::task]
async fn main_task(
    spawner: Spawner,
    usb: Peri<'static, USB>,
    watchdog: Peri<'static, WATCHDOG>,
    serial: &'static str,
) {
    // The configuration descriptor of the CDC ACM function takes 75 bytes.
    static CONFIG_DESC: StaticCell<[u8; 128]> = StaticCell::new();
    static BOS_DESC: StaticCell<[u8; 32]> = StaticCell::new();
    static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
    let mut builder = Builder::new(
        Driver::new(usb, Irqs),
        device_config(serial),
        CONFIG_DESC.init([0; 128]),
        BOS_DESC.init([0; 32]),
        &mut [],
        CONTROL_BUF.init([0; 64]),
    );
    static USB_EVENTS: StaticCell<UsbEvents> = StaticCell::new();
    builder.handler(USB_EVENTS.init(UsbEvents));
    static ACM_STATE: StaticCell<cdc_acm::State> = StaticCell::new();
    let acm = CdcAcmClass::new(&mut builder, ACM_STATE.init(cdc_acm::State::new()), 64);
    spawner.spawn(usb_task(builder.build()).unwrap());
    console::run(acm, NoKeys, watchdog).await
}
