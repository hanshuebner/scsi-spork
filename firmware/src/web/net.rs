//! Core 1: the USB composite device and the network stack (WEB-20 to
//! WEB-24, WEB-40 to WEB-45) in an executor of its own.

use core::fmt::Write as _;
use core::net::{Ipv4Addr, Ipv6Addr};
use core::sync::atomic::{AtomicU32, Ordering};

use embassy_executor::{Executor, InterruptExecutor, Spawner};
use embassy_net::{
    ConfigV6, Ipv4Cidr, Ipv6Cidr, Stack, StackResources, StaticConfigV4, StaticConfigV6,
};
use embassy_rp::Peri;
use embassy_rp::interrupt::{InterruptExt, Priority};
use embassy_rp::multicore::{Stack as CoreStack, spawn_core1};
use embassy_rp::peripherals::{CORE1, USB};
use embassy_rp::usb::{Driver, InterruptHandler};
use embassy_rp::{bind_interrupts, interrupt};
use embassy_time::{Instant, Timer};
use embassy_usb::class::cdc_acm::{self, CdcAcmClass};
use embassy_usb::class::cdc_ncm::embassy_net::{Device, Runner, State as NetState};
use embassy_usb::class::cdc_ncm::{self, CdcNcmClass};
use embassy_usb::{Builder, Handler, UsbDevice};
use heapless::String;
use static_cell::StaticCell;

use super::{Identity, console, dhcp, http, launch, mdns};
use crate::say;

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

/// Ethernet MTU of the link: 1500 bytes of payload plus the 14-byte header.
pub const MTU: usize = 1514;

/// pid.codes test VID/PID until the product has its own (OQ-WEB-5).
const USB_VID: u16 = 0x1209;
const USB_PID: u16 = 0x0001;

/// Stack of core 1: interrupt handlers and the polls of its tasks, whose
/// state lives in static task storage.
const CORE1_STACK_BYTES: usize = 8 * 1024;
static mut CORE1_STACK: CoreStack<CORE1_STACK_BYTES> = CoreStack::new();
const FILL: u8 = 0xA5;

static EXECUTOR: StaticCell<Executor> = StaticCell::new();
/// Runs the USB device task ahead of the network tasks: the device has to
/// take its new address within 2 ms of SET_ADDRESS, while a poll of the
/// network stack from the flash can take longer. Its wakers run on core 1
/// (USB interrupt, the class tasks), where the software interrupt is
/// enabled.
static USB_EXECUTOR: InterruptExecutor = InterruptExecutor::new();

#[interrupt]
unsafe fn SWI_IRQ_0() {
    // SAFETY: the interrupt of USB_EXECUTOR, started on core 1.
    unsafe { USB_EXECUTOR.on_interrupt() }
}
static IDENTITY: StaticCell<Identity> = StaticCell::new();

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

/// Bytes of core 1's stack never used.
pub fn core1_stack_unused() -> usize {
    let p = (&raw const CORE1_STACK).cast::<u8>();
    // SAFETY: reads bytes of the stack from its bottom up to the first one
    // a frame has written; the stack grows down from the top.
    unsafe {
        (0..CORE1_STACK_BYTES)
            .take_while(|&i| p.add(i).read_volatile() == FILL)
            .count()
    }
}

/// Starts core 1.
pub fn start(core1: Peri<'static, CORE1>, usb: Peri<'static, USB>) {
    // SAFETY: core 1 is not running yet; this is the one reference.
    let p = &raw mut CORE1_STACK;
    // SAFETY: as above.
    let stack = unsafe { &mut *p };
    // The top holds the start-up frame core 0 writes.
    stack.mem[..CORE1_STACK_BYTES - 256].fill(FILL);
    spawn_core1(core1, stack, move || {
        let executor = EXECUTOR.init(Executor::new());
        executor.run(|spawner| spawner.spawn(main_task(spawner, usb).unwrap()))
    });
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

/// A value handed from core 1's thread executor to its interrupt executor.
struct OnCore1<T>(T);

// SAFETY: both executors run on core 1, so the value stays on the core
// that built it.
unsafe impl<T> Send for OnCore1<T> {}

#[embassy_executor::task]
async fn usb_task(device: OnCore1<UsbDevice<'static, UsbDriver>>) -> ! {
    let OnCore1(mut device) = device;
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

/// fe80::/64 address with the modified EUI-64 interface ID of `mac`
/// (WEB-44).
fn link_local(m: [u8; 6]) -> Ipv6Addr {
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

fn identity() -> &'static Identity {
    let chip_id = embassy_rp::otp::get_chipid().unwrap_or(0);
    let mut serial = String::<16>::new();
    let _ = write!(serial, "{chip_id:016X}");
    let mut unique_name = String::<16>::new();
    let _ = write!(unique_name, "spork-{:04x}", chip_id & 0xffff);
    IDENTITY.init(Identity {
        chip_id,
        serial,
        hostname: "spork",
        unique_name,
        device_ip: Ipv4Addr::new(10, 83, 0, 1),
        host_ip: Ipv4Addr::new(10, 83, 0, 2),
        device_ip6: link_local(mac_address(chip_id, 1)),
    })
}

#[embassy_executor::task]
async fn main_task(spawner: Spawner, usb: Peri<'static, USB>) {
    let id = identity();

    // USB composite device: CDC-NCM network adapter, CDC ACM console and
    // the launch drive.
    let driver = Driver::new(usb, Irqs);
    let mut config = embassy_usb::Config::new(USB_VID, USB_PID);
    config.manufacturer = Some("scsi-spork");
    config.product = Some("scsi-spork");
    config.serial_number = Some(id.serial.as_str());
    config.max_power = 100;
    config.max_packet_size_0 = 64;
    config.composite_with_iads = true;
    config.device_class = 0xEF;
    config.device_sub_class = 0x02;
    config.device_protocol = 0x01;

    // The configuration descriptor takes 186 bytes, the BOS descriptor 12.
    static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
    static BOS_DESC: StaticCell<[u8; 32]> = StaticCell::new();
    static MSOS_DESC: StaticCell<[u8; 32]> = StaticCell::new();
    static CONTROL_BUF: StaticCell<[u8; 128]> = StaticCell::new();
    let mut builder = Builder::new(
        driver,
        config,
        CONFIG_DESC.init([0; 256]),
        BOS_DESC.init([0; 32]),
        MSOS_DESC.init([0; 32]),
        CONTROL_BUF.init([0; 128]),
    );

    static USB_EVENTS: StaticCell<UsbEvents> = StaticCell::new();
    builder.handler(USB_EVENTS.init(UsbEvents));

    static NCM_STATE: StaticCell<cdc_ncm::State> = StaticCell::new();
    let ncm = CdcNcmClass::new(
        &mut builder,
        NCM_STATE.init(cdc_ncm::State::new()),
        mac_address(id.chip_id, 0),
        64,
    );

    static ACM_STATE: StaticCell<cdc_acm::State> = StaticCell::new();
    let acm = CdcAcmClass::new(&mut builder, ACM_STATE.init(cdc_acm::State::new()), 64);

    let drive = launch::LaunchDrive::new(&mut builder, id);

    interrupt::SWI_IRQ_0.set_priority(Priority::P3);
    let usb_spawner = USB_EXECUTOR.start(interrupt::SWI_IRQ_0);
    usb_spawner.spawn(usb_task(OnCore1(builder.build())).unwrap());

    static NET_STATE: StaticCell<NetState<MTU, 2, 2>> = StaticCell::new();
    let (ncm_runner, device) = ncm.into_embassy_net_device::<MTU, 2, 2>(
        NET_STATE.init(NetState::new()),
        mac_address(id.chip_id, 1),
    );
    spawner.spawn(ncm_task(ncm_runner).unwrap());

    // Fixed device address and no gateway (WEB-22, WEB-23).
    let mut net_config = embassy_net::Config::ipv4_static(StaticConfigV4 {
        address: Ipv4Cidr::new(id.device_ip, 24),
        gateway: None,
        dns_servers: heapless::Vec::new(),
    });
    net_config.ipv6 = ConfigV6::Static(StaticConfigV6 {
        address: Ipv6Cidr::new(id.device_ip6, 64),
        gateway: None,
        dns_servers: heapless::Vec::new(),
    });
    // The HTTP workers' sockets, DHCP and mDNS.
    static RESOURCES: StaticCell<StackResources<{ http::WORKERS + 3 }>> = StaticCell::new();
    let (stack, runner) = embassy_net::new(
        device,
        net_config,
        RESOURCES.init(StackResources::new()),
        id.chip_id ^ 0x5eed,
    );
    spawner.spawn(net_task(runner).unwrap());

    spawner.spawn(console::console_task(acm, id).unwrap());
    spawner.spawn(launch::launch_task(drive).unwrap());
    spawner.spawn(dhcp::dhcp_task(stack, id).unwrap());
    spawner.spawn(mdns::mdns_task(stack, id).unwrap());
    for b in http::take_buffers().iter_mut() {
        spawner.spawn(http::http_task(stack, id, b).unwrap());
    }
    link_watch(stack, id).await;
}

/// Logs the URLs the device answers at (WEB-42), to the text log too.
pub fn announce_urls(id: &Identity) {
    super::note(format_args!(
        "Web interface: http://{}/  http://{}.local/  http://{}.local/",
        id.device_ip,
        id.hostname,
        id.unique_name.as_str()
    ));
    say!(
        "URLs: http://{}/  http://{}.local/  http://{}.local/",
        id.device_ip,
        id.hostname,
        id.unique_name.as_str()
    );
}

/// Logs link state changes of the network interface.
async fn link_watch(stack: Stack<'static>, id: &Identity) -> ! {
    let mut up = false;
    loop {
        if stack.is_link_up() != up {
            up = !up;
            say!("USB network link {}", if up { "up" } else { "down" });
            if up {
                announce_urls(id);
            }
        }
        Timer::after_millis(200).await;
    }
}
