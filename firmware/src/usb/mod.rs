//! The USB device of every board (PLT-USB): its identity, the state
//! changes it records, and the serial console (PLT-102).
//!
//! On the RP2040, core 1 runs a device with the CDC ACM console alone from
//! the start of boot (`core1`, PLT-101). On the RP2350, the web interface
//! builds the composite device around the same console (`web::net`).

pub mod console;
#[cfg(feature = "rp2040")]
mod core1;

use core::sync::atomic::{AtomicU32, Ordering};

use embassy_rp::peripherals::USB;
use embassy_rp::usb::Driver;
use embassy_time::Instant;
use embassy_usb::Handler;

#[cfg(feature = "rp2040")]
pub use core1::{NET_STACK_BYTES, Usb, core1_stack_unused, start};

/// pid.codes VID and the product's PID (OQ-WEB-5).
const USB_VID: u16 = 0x1209;
const USB_PID: u16 = 0xA711;

pub type UsbDriver = Driver<'static, USB>;

/// Milliseconds since boot when the host configured the USB device, 0 before.
pub static USB_CONFIGURED_MS: AtomicU32 = AtomicU32::new(0);

pub fn now_ms() -> u32 {
    Instant::now().as_millis() as u32
}

/// The device descriptor's settings, the same on both chips: a
/// bus-powered composite device with interface association descriptors.
pub fn device_config(serial: &'static str) -> embassy_usb::Config<'static> {
    let mut config = embassy_usb::Config::new(USB_VID, USB_PID);
    config.manufacturer = Some("scsi-spork");
    config.product = Some("scsi-spork");
    config.serial_number = Some(serial);
    config.max_power = 100;
    config.max_packet_size_0 = 64;
    config.composite_with_iads = true;
    config.device_class = 0xEF;
    config.device_sub_class = 0x02;
    config.device_protocol = 0x01;
    config
}

/// Records USB state changes on the console.
pub struct UsbEvents;

impl Handler for UsbEvents {
    fn reset(&mut self) {
        crate::say!("USB bus reset");
    }

    fn configured(&mut self, configured: bool) {
        if configured {
            USB_CONFIGURED_MS.store(now_ms().max(1), Ordering::Relaxed);
            crate::say!("USB configured by the host");
        } else {
            USB_CONFIGURED_MS.store(0, Ordering::Relaxed);
            crate::say!("USB deconfigured");
        }
    }
}
