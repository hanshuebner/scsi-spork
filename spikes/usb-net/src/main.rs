//! USB network link spike for a bare Pico 2.
//!
//! The Pico enumerates as a composite USB device: a CDC-NCM network adapter
//! and a CDC ACM serial console. On the network link it runs a DHCP server
//! that hands the computer one address with no router and no DNS server,
//! an mDNS responder for `spork.local` and `spork-XXXX.local` with a DNS-SD
//! `_http._tcp` record, and an HTTP server with a test page, a status
//! endpoint and upload and download endpoints for throughput measurements.
//! The console prints every event with a timestamp; `i` prints the status.
//! A read-only mass-storage volume, the launch drive, holds a file that
//! opens the device's web page.

#![no_std]
#![no_main]

mod console;
mod dhcp;
mod http;
mod launch;
mod mdns;

use core::fmt::Write as _;
use core::net::{Ipv4Addr, Ipv6Addr};
use core::sync::atomic::{AtomicU32, Ordering};

use embassy_executor::Spawner;
use embassy_net::{
    ConfigV6, Ipv4Cidr, Ipv6Cidr, Stack, StackResources, StaticConfigV4, StaticConfigV6,
};
use embassy_rp::bind_interrupts;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::{Driver, InterruptHandler};
use embassy_time::Instant;
use embassy_usb::class::cdc_acm::{self, CdcAcmClass};
use embassy_usb::class::cdc_ncm::embassy_net::{Device, Runner, State as NetState};
use embassy_usb::class::cdc_ncm::{self, CdcNcmClass};
use embassy_usb::{Builder, Handler, UsbDevice};
use heapless::String;
use static_cell::StaticCell;
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

/// Ethernet MTU of the link: 1500 bytes of payload plus the 14-byte header.
pub const MTU: usize = 1514;

/// pid.codes test VID/PID, for this spike only.
const USB_VID: u16 = 0x1209;
const USB_PID: u16 = 0x0001;

/// Addresses and names of this device, fixed at start-up.
pub struct Identity {
    pub chip_id: u64,
    pub serial: String<16>,
    pub hostname: &'static str,
    pub unique_name: String<16>,
    pub device_ip: Ipv4Addr,
    /// IPv6 link-local address, so that mDNS can answer AAAA queries.
    pub device_ip6: Ipv6Addr,
    pub host_ip: Ipv4Addr,
}

pub static IDENTITY: StaticCell<Identity> = StaticCell::new();

/// Milliseconds since boot when the host configured the USB device, 0 before.
pub static USB_CONFIGURED_MS: AtomicU32 = AtomicU32::new(0);
/// HTTP requests served.
pub static HTTP_REQUESTS: AtomicU32 = AtomicU32::new(0);
/// mDNS queries answered.
pub static MDNS_ANSWERS: AtomicU32 = AtomicU32::new(0);
/// Address last handed out by the DHCP server, as u32, 0 before.
pub static DHCP_LEASED: AtomicU32 = AtomicU32::new(0);

pub fn now_ms() -> u32 {
    Instant::now().as_millis() as u32
}

/// Milliseconds since the host configured the USB device.
pub fn since_configured_ms() -> Option<u32> {
    match USB_CONFIGURED_MS.load(Ordering::Relaxed) {
        0 => None,
        t => Some(now_ms().wrapping_sub(t)),
    }
}

/// Records USB state changes on the console.
struct UsbEvents;

impl Handler for UsbEvents {
    fn reset(&mut self) {
        say!("USB bus reset");
    }

    fn configured(&mut self, configured: bool) {
        if configured {
            USB_CONFIGURED_MS.store(now_ms().max(1), Ordering::Relaxed);
            say!("USB configured by the host");
        } else {
            USB_CONFIGURED_MS.store(0, Ordering::Relaxed);
            say!("USB deconfigured");
        }
    }
}

type UsbDriver = Driver<'static, USB>;

#[embassy_executor::task]
async fn usb_task(mut device: UsbDevice<'static, UsbDriver>) -> ! {
    device.run().await
}

#[embassy_executor::task]
async fn ncm_task(runner: Runner<'static, UsbDriver, MTU>) -> ! {
    runner.run().await
}

#[embassy_executor::task]
async fn net_task(mut runner: embassy_net::Runner<'static, Device<'static, MTU>>) -> ! {
    runner.run().await
}

/// Locally administered MAC address from the chip ID; `tag` tells the
/// host side (0) and the device side (1) apart.
fn mac_address(chip_id: u64, tag: u8) -> [u8; 6] {
    let b = chip_id.to_le_bytes();
    [0x02, tag, b[0], b[1], b[2], b[3]]
}

/// fe80::/64 address with the modified EUI-64 interface ID of `mac`.
fn link_local(mac: [u8; 6]) -> Ipv6Addr {
    let m = mac;
    Ipv6Addr::new(
        0xfe80,
        0,
        0,
        0,
        u16::from_be_bytes([m[0] ^ 0x02, m[1]]),
        u16::from_be_bytes([m[2], 0xff]),
        u16::from_be_bytes([0xfe, m[3]]),
        u16::from_be_bytes([m[4], m[5]]),
    )
}

fn subnet_octet(chip_id: u64) -> u8 {
    if cfg!(feature = "subnet-from-id") {
        // 1..=254 from the chip ID.
        (chip_id % 254) as u8 + 1
    } else {
        0
    }
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let p = embassy_rp::init(Default::default());

    let chip_id = embassy_rp::otp::get_chipid().unwrap_or(0);
    let mut serial = String::<16>::new();
    let _ = write!(serial, "{chip_id:016X}");
    let mut unique_name = String::<16>::new();
    let _ = write!(unique_name, "spork-{:04x}", chip_id & 0xffff);
    let n = subnet_octet(chip_id);
    let identity: &'static Identity = IDENTITY.init(Identity {
        chip_id,
        serial,
        hostname: "spork",
        unique_name,
        device_ip: Ipv4Addr::new(10, 83, n, 1),
        host_ip: Ipv4Addr::new(10, 83, n, 2),
        device_ip6: link_local(mac_address(chip_id, 1)),
    });

    say!(
        "spike-usb-net starting, chip {}, {} / {}.local",
        identity.serial.as_str(),
        identity.hostname,
        identity.unique_name.as_str()
    );

    // USB composite device: CDC-NCM network adapter, CDC ACM console and
    // the launch drive.
    let driver = Driver::new(p.USB, Irqs);
    let mut config = embassy_usb::Config::new(USB_VID, USB_PID);
    config.manufacturer = Some("scsi-spork");
    config.product = Some("spork USB network spike");
    config.serial_number = Some(identity.serial.as_str());
    config.max_power = 100;
    config.max_packet_size_0 = 64;
    config.composite_with_iads = true;
    config.device_class = 0xEF;
    config.device_sub_class = 0x02;
    config.device_protocol = 0x01;

    static CONFIG_DESC: StaticCell<[u8; 512]> = StaticCell::new();
    static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
    static MSOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
    static CONTROL_BUF: StaticCell<[u8; 128]> = StaticCell::new();
    let mut builder = Builder::new(
        driver,
        config,
        CONFIG_DESC.init([0; 512]),
        BOS_DESC.init([0; 256]),
        MSOS_DESC.init([0; 256]),
        CONTROL_BUF.init([0; 128]),
    );

    static USB_EVENTS: StaticCell<UsbEvents> = StaticCell::new();
    builder.handler(USB_EVENTS.init(UsbEvents));

    static NCM_STATE: StaticCell<cdc_ncm::State> = StaticCell::new();
    let host_mac = mac_address(chip_id, 0);
    let device_mac = mac_address(chip_id, 1);
    let ncm = CdcNcmClass::new(
        &mut builder,
        NCM_STATE.init(cdc_ncm::State::new()),
        host_mac,
        64,
    );

    static ACM_STATE: StaticCell<cdc_acm::State> = StaticCell::new();
    let acm = CdcAcmClass::new(&mut builder, ACM_STATE.init(cdc_acm::State::new()), 64);

    let launch = launch::LaunchDrive::new(&mut builder, identity);

    let usb = builder.build();
    spawner.spawn(usb_task(usb).unwrap());

    static NET_STATE: StaticCell<NetState<MTU, 4, 4>> = StaticCell::new();
    let (ncm_runner, device) =
        ncm.into_embassy_net_device::<MTU, 4, 4>(NET_STATE.init(NetState::new()), device_mac);
    spawner.spawn(ncm_task(ncm_runner).unwrap());

    // Network stack with the fixed device address and no gateway.
    let mut net_config = embassy_net::Config::ipv4_static(StaticConfigV4 {
        address: Ipv4Cidr::new(identity.device_ip, 24),
        gateway: None,
        dns_servers: heapless::Vec::new(),
    });
    net_config.ipv6 = ConfigV6::Static(StaticConfigV6 {
        address: Ipv6Cidr::new(identity.device_ip6, 64),
        gateway: None,
        dns_servers: heapless::Vec::new(),
    });
    static RESOURCES: StaticCell<StackResources<12>> = StaticCell::new();
    let (stack, runner) = embassy_net::new(
        device,
        net_config,
        RESOURCES.init(StackResources::new()),
        chip_id ^ 0x5eed,
    );
    spawner.spawn(net_task(runner).unwrap());

    spawner.spawn(console::console_task(acm, identity).unwrap());
    spawner.spawn(launch::launch_task(launch).unwrap());
    spawner.spawn(dhcp::dhcp_task(stack, identity).unwrap());
    spawner.spawn(mdns::mdns_task(stack, identity).unwrap());
    for b in http::take_buffers().iter_mut() {
        spawner.spawn(http::http_task(stack, identity, b).unwrap());
    }

    print_urls(identity);
    link_watch(stack).await;
}

/// Prints the URLs the device answers at.
pub fn print_urls(id: &Identity) {
    say!(
        "URLs: http://{}/  http://{}.local/  http://{}.local/",
        id.device_ip,
        id.hostname,
        id.unique_name.as_str()
    );
}

/// Logs link state changes of the network interface.
async fn link_watch(stack: Stack<'static>) -> ! {
    let mut up = false;
    loop {
        if stack.is_link_up() != up {
            up = !up;
            say!("network link {}", if up { "up" } else { "down" });
        }
        embassy_time::Timer::after_millis(100).await;
    }
}
