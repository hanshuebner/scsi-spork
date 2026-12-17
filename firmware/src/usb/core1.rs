//! RP2040: core 1 runs the USB device with the serial console from the
//! start of boot (PLT-101), so the console enumerates and shows the log
//! while core 0 initializes the card and serves the SCSI bus. When the
//! board configuration gives the region of BCF-48 to the USB network
//! link, the device carries the CDC-NCM network adapter too, and core 1
//! runs the link once core 0 hands the region over (WEB-25, WEB-26); when
//! it gives the region to WiFi on a W module, core 1 runs the WiFi link
//! (WEB-1, WEB-34).
//!
//! Core 1's stack is 12 KiB: on the RP2040 the scratch banks SCRATCH_A
//! and SCRATCH_B and the 4 KiB of main RAM below them (`memory/rp2040.x`);
//! starting the WiFi network stack takes 7.9 KiB of it. With the USB
//! network link it is the last 16 KiB of the region instead (WEB-26): a
//! poll of the network stack takes more than 5 KiB of stack, and the USB
//! interrupt and its executor come on top of it.

use core::mem::size_of;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

use embassy_executor::{Executor, InterruptExecutor, Spawner};
use embassy_rp::Peri;
use embassy_rp::interrupt::{InterruptExt, Priority};
use embassy_rp::multicore::{Stack as CoreStack, spawn_core1};
use embassy_rp::peripherals::{CORE1, USB, WATCHDOG};
use embassy_rp::usb::{Driver, InterruptHandler};
use embassy_rp::{bind_interrupts, interrupt};
use embassy_usb::class::cdc_acm::{self, CdcAcmClass};
use embassy_usb::class::cdc_ncm::{self, CdcNcmClass};
use embassy_usb::{Builder, UsbDevice};
use heapless::String;
use static_cell::StaticCell;

use super::{UsbDriver, UsbEvents, device_config};
use crate::region::Use;

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

/// Core 1's stack with WiFi: 13,012 bytes measured with web requests and
/// NTP, plus the 25 % of PLT-154. Its tasks run through `dyn Future` in
/// the RAM region, which tools/stack-depth.py cannot follow; the debug
/// log reports the bytes never used. At 12 KiB it ran into PERSIST and
/// the top of core 0's stack.
const CORE1_STACK_BYTES: usize = 16 * 1024 + 512;
static CORE1_STACK: static_cell::ConstStaticCell<CoreStack<CORE1_STACK_BYTES>> =
    static_cell::ConstStaticCell::new(CoreStack::new());
const FILL: u8 = 0xA5;

/// Bytes at the end of the region that core 1's stack takes while the USB
/// network link holds the region (WEB-26).
pub const NET_STACK_BYTES: usize = 16 * 1024;
/// The stack placed in those bytes, aligned as `spawn_core1` needs.
type NetStack = CoreStack<{ NET_STACK_BYTES - 32 }>;

/// Core 1's stack in use: its bottom and length.
static STACK_AT: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static STACK_LEN: AtomicUsize = AtomicUsize::new(0);

/// The lowest bytes of core 1's stack: `spawn_core1` makes them a guard
/// region of the memory protection unit, which faults on any access from
/// core 1, so a stack overflow traps.
const GUARD: usize = 32;

/// Bytes of core 1's stack never used, above the guard.
pub fn core1_stack_unused() -> usize {
    let p = STACK_AT.load(Ordering::Relaxed);
    if p.is_null() {
        return 0;
    }
    // SAFETY: reads bytes of the stack from above the guard up to the
    // first one a frame has written; the stack grows down from the top.
    unsafe {
        (GUARD..STACK_LEN.load(Ordering::Relaxed))
            .take_while(|&i| p.add(i).read_volatile() == FILL)
            .count()
    }
}

static EXECUTOR: StaticCell<Executor> = StaticCell::new();
/// Runs the USB device task ahead of the console and the network: the
/// device has to take its new address within 2 ms of SET_ADDRESS, while
/// a poll of the network stack from the flash can take longer. Its wakers
/// run on core 1 (USB interrupt, the class tasks), where the software
/// interrupt is enabled.
static USB_EXECUTOR: InterruptExecutor = InterruptExecutor::new();

#[interrupt]
unsafe fn SWI_IRQ_0() {
    crate::core1_mark(0x400);
    // SAFETY: the interrupt of USB_EXECUTOR, started on core 1.
    unsafe { USB_EXECUTOR.on_interrupt() }
    crate::core1_mark(0x401);
}
static SERIAL: StaticCell<String<16>> = StaticCell::new();

/// The peripherals core 1 uses.
pub struct Usb {
    pub core1: Peri<'static, CORE1>,
    pub usb: Peri<'static, USB>,
    pub watchdog: Peri<'static, WATCHDOG>,
}

/// Starts core 1 with the USB device; `serial` is its serial number
/// string, `region` the use the region of BCF-48 goes to, `net_stack` the
/// end of the region for core 1's stack while the USB link holds it.
pub fn start(p: Usb, serial: String<16>, region: Use, net_stack: Option<&'static mut [u8]>) {
    let serial: &'static str = SERIAL.init(serial).as_str();
    match net_stack {
        Some(mem) => {
            let at = mem.as_mut_ptr().align_offset(32);
            assert!(at + size_of::<NetStack>() <= mem.len());
            // SAFETY: the bytes lie in `mem`, which core 1 owns from now
            // on, and are aligned for the stack.
            let stack = unsafe { &mut *mem.as_mut_ptr().add(at).cast::<NetStack>() };
            launch(p, stack, serial, region);
        }
        None => launch(p, CORE1_STACK.take(), serial, region),
    }
}

fn launch<const N: usize>(
    p: Usb,
    stack: &'static mut CoreStack<N>,
    serial: &'static str,
    region: Use,
) {
    // The top holds the start-up frame core 0 writes.
    stack.mem[..N - 256].fill(FILL);
    STACK_AT.store(stack.mem.as_mut_ptr(), Ordering::Relaxed);
    STACK_LEN.store(N, Ordering::Relaxed);
    let Usb {
        core1,
        usb,
        watchdog,
    } = p;
    spawn_core1(core1, stack, move || {
        crate::core1_mark(1);
        let executor = EXECUTOR.init(Executor::new());
        executor.run(|spawner| {
            spawner.spawn(main_task(spawner, usb, watchdog, serial, region).unwrap())
        })
    });
}

/// A value handed from core 1's thread executor to its interrupt executor.
struct OnCore1<T>(T);

// SAFETY: both executors run on core 1, so the value stays on the core
// that built it.
unsafe impl<T> Send for OnCore1<T> {}

#[embassy_executor::task]
async fn usb_task(device: OnCore1<UsbDevice<'static, UsbDriver>>) -> ! {
    let OnCore1(mut device) = device;
    crate::core1_mark(3);
    device.run().await
}

#[embassy_executor::task]
async fn main_task(
    spawner: Spawner,
    usb: Peri<'static, USB>,
    watchdog: Peri<'static, WATCHDOG>,
    serial: &'static str,
    region: Use,
) {
    crate::core1_mark(2);
    #[cfg(feature = "diag-bootsel")]
    spawner.spawn(heartbeat_task().unwrap());
    // The configuration descriptor takes 75 bytes with the CDC ACM
    // function alone, 163 with the CDC-NCM function beside it, and 23
    // more with the launch drive (USB-1).
    static CONFIG_DESC: StaticCell<[u8; 192]> = StaticCell::new();
    static BOS_DESC: StaticCell<[u8; 32]> = StaticCell::new();
    static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
    let mut builder = Builder::new(
        Driver::new(usb, Irqs),
        device_config(serial),
        CONFIG_DESC.init([0; 192]),
        BOS_DESC.init([0; 32]),
        &mut [],
        CONTROL_BUF.init([0; 64]),
    );
    static USB_EVENTS: StaticCell<UsbEvents> = StaticCell::new();
    builder.handler(USB_EVENTS.init(UsbEvents));
    let id = crate::web::net::identity(region == Use::Usb);
    static ACM_STATE: StaticCell<cdc_acm::State> = StaticCell::new();
    // Card-reader mode: the console and the card, no network
    // (PLT-104, PLT-107).
    if crate::cardreader::active() {
        let acm = CdcAcmClass::new(&mut builder, ACM_STATE.init(cdc_acm::State::new()), 64);
        let class = crate::cardreader::Class::new(&mut builder);
        interrupt::SWI_IRQ_0.set_priority(Priority::P3);
        let usb_spawner = USB_EXECUTOR.start(interrupt::SWI_IRQ_0);
        usb_spawner.spawn(usb_task(OnCore1(builder.build())).unwrap());
        embassy_futures::join::join(
            crate::web::console::run(acm, id, watchdog),
            crate::cardreader::run(class),
        )
        .await;
        return;
    }
    // The network adapter takes interfaces 0 and 1, as on the RP2350
    // (USB-1).
    static NCM_STATE: StaticCell<cdc_ncm::State> = StaticCell::new();
    let ncm = (region == Use::Usb).then(|| {
        CdcNcmClass::new(
            &mut builder,
            NCM_STATE.init(cdc_ncm::State::new()),
            crate::web::usb_link::mac_address(id.chip_id, 0),
            64,
        )
    });
    let acm = CdcAcmClass::new(&mut builder, ACM_STATE.init(cdc_acm::State::new()), 64);
    // The launch drive follows the console (USB-1).
    let drive = crate::web::launch::LaunchDrive::new(&mut builder, id);
    interrupt::SWI_IRQ_0.set_priority(Priority::P3);
    let usb_spawner = USB_EXECUTOR.start(interrupt::SWI_IRQ_0);
    usb_spawner.spawn(usb_task(OnCore1(builder.build())).unwrap());
    spawner.spawn(crate::web::launch::launch_task(drive).unwrap());
    // On a W module the start-up WiFi scan runs before the USB link
    // takes the region (WEB-155a).
    if region == Use::Usb && crate::wifi::MODULE.load(Ordering::Relaxed) {
        spawner.spawn(crate::wifi::boot_scan::task().unwrap());
    }
    spawner.spawn(region_task(spawner, id, ncm).unwrap());
    crate::web::console::run(acm, id, watchdog).await
}

/// The diagnostic build's heartbeat of core 1's thread executor
/// (`diag::beat`).
#[cfg(feature = "diag-bootsel")]
#[embassy_executor::task]
async fn heartbeat_task() {
    crate::core1_mark(6);
    loop {
        crate::diag::beat();
        embassy_time::Timer::after_millis(100).await;
    }
}

/// Starts the use of the region once core 0 hands it over: the USB
/// network link, after the start-up WiFi scan on a W module
/// (WEB-155a), or the WiFi link.
#[embassy_executor::task]
async fn region_task(
    spawner: Spawner,
    id: &'static crate::web::Identity,
    ncm: Option<CdcNcmClass<'static, UsbDriver>>,
) {
    crate::core1_mark(4);
    crate::region::wait_decided().await;
    crate::core1_mark(5);
    match ncm {
        Some(ncm) => {
            crate::wifi::boot_scan::wait().await;
            crate::web::net::spawn(spawner, ncm, id)
        }
        None => crate::wifi::spawn(spawner, id),
    }
}
