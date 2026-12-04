//! RP2040: the USB network link in the region of BCF-48 (WEB-25,
//! WEB-26). Core 1 builds the composite device with the CDC-NCM network
//! adapter at boot when the board configuration gives the region to the
//! USB link (`crate::usb`); once core 0 hands the region over after the
//! card's start-up ([`prepare`]), core 1 places the NCM packet buffers,
//! the network stack, the DHCP server, the mDNS responder, two HTTP
//! workers and the core-0 mailbox in it ([`spawn`]). On a W module it
//! starts after the start-up WiFi scan, which holds the rest of the
//! region until then (WEB-155a).

use core::fmt::Write as _;
use core::net::{Ipv4Addr, Ipv6Addr};
use core::sync::atomic::Ordering;

use embassy_executor::Spawner;
use embassy_net::StackResources;
use embassy_usb::class::cdc_ncm::CdcNcmClass;
use embassy_usb::class::cdc_ncm::embassy_net::State as NetState;
use heapless::String;
use portable_atomic::AtomicU32;
use static_cell::StaticCell;

use super::usb_link::{self, MTU, mac_address};
pub(crate) use super::usb_link::{announce_urls, link_local};
use super::{CsCell, Identity, dhcp, http, mdns};
use crate::region::Region;
use crate::usb::UsbDriver;

/// HTTP requests served.
pub static HTTP_REQUESTS: AtomicU32 = AtomicU32::new(0);
/// mDNS queries answered.
pub static MDNS_ANSWERS: AtomicU32 = AtomicU32::new(0);
/// Address last handed out by the DHCP server, as u32, 0 before.
pub static DHCP_LEASED: AtomicU32 = AtomicU32::new(0);

/// Sockets of the USB link's stack: the HTTP workers, DHCP and mDNS.
const SOCKETS: usize = http::WORKERS + 2;

/// Bytes of core 1's stack never used.
pub fn core1_stack_unused() -> usize {
    crate::usb::core1_stack_unused()
}

static IDENTITY: StaticCell<Identity> = StaticCell::new();

/// The device's names, and the addresses of the USB link when it runs
/// (`usb`).
pub fn identity(usb: bool) -> &'static Identity {
    let chip_id = crate::bcf::UNIQUE_ID.load(Ordering::Relaxed);
    let mut serial = String::<16>::new();
    let _ = write!(serial, "{chip_id:016X}");
    let mut unique_name = String::<16>::new();
    let _ = write!(unique_name, "spork-{:04x}", chip_id & 0xffff);
    let (device_ip, host_ip, device_ip6) = if usb {
        (
            Ipv4Addr::new(10, 83, 0, 1),
            Ipv4Addr::new(10, 83, 0, 2),
            link_local(mac_address(chip_id, 1)),
        )
    } else {
        (
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::UNSPECIFIED,
            Ipv6Addr::UNSPECIFIED,
        )
    };
    IDENTITY.init(Identity {
        chip_id,
        serial,
        hostname: "spork",
        unique_name,
        device_ip,
        host_ip,
        device_ip6,
    })
}

/// The region core 0 handed to the USB link.
static PREPARED: CsCell<Option<Region>> = CsCell::new(None);

/// Hands the region (`buffer`) to the USB link, which core 1 starts in
/// [`spawn`].
pub fn prepare(buffer: &'static mut [u8]) {
    PREPARED.with(|p| *p = Some(Region::new(buffer)));
}

/// Starts the USB link on core 1 in the region core 0 prepared; without
/// one the NCM interface stays down.
pub fn spawn(spawner: Spawner, ncm: CdcNcmClass<'static, UsbDriver>, id: &'static Identity) {
    let Some(mut region) = PREPARED.with(|p| p.take()) else {
        return;
    };
    // The start-up WiFi scan's memory follows the part core 0 handed
    // over (WEB-155a).
    if let Some(more) = crate::wifi::boot_scan::give_back() {
        region.extend(more);
    }
    let state = region.take(NetState::<MTU, 2, 2>::new);
    let (ncm_runner, device) =
        ncm.into_embassy_net_device::<MTU, 2, 2>(state, mac_address(id.chip_id, 1));
    region.spawn(spawner, || async move {
        ncm_runner.run().await;
    });
    let resources = region.take(StackResources::<SOCKETS>::new);
    let (stack, mut runner) =
        embassy_net::new(device, usb_link::config(id), resources, id.chip_id ^ 0x5eed);
    region.spawn(spawner, || async move {
        runner.run().await;
    });
    super::set_mailbox(region.take(|| [0u32; super::MAILBOX_BYTES / 4]));
    let b = region.take(dhcp::Buffers::new);
    region.spawn(spawner, || async move {
        dhcp::run(stack, id, b).await;
    });
    let b = region.take(mdns::Buffers::new);
    region.spawn(spawner, || async move {
        mdns::run(stack, id, b).await;
    });
    for _ in 0..http::WORKERS {
        let b = region.take(http::Buffers::<{ http::RX_BUF }>::new);
        region.spawn(spawner, || async move {
            http::worker(stack, id, b, None).await;
        });
    }
    region.spawn(spawner, || async move {
        usb_link::link_watch(stack, id).await;
    });
    super::note(format_args!(
        "USB network link: {} of {} bytes of the RAM region in use",
        region.used(),
        region.len()
    ));
}
