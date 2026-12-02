//! RP2040: what the web server reports of the network beside the WiFi
//! link. The RP2040 has no USB network link (WEB-1), so its counters stay
//! at zero and its address is unset; core 1 runs the USB console
//! (`crate::usb`) and starts the WiFi link on a W module.

use core::fmt::Write as _;
use core::net::{Ipv4Addr, Ipv6Addr};
use core::sync::atomic::Ordering;

use heapless::String;
use portable_atomic::AtomicU32;
use static_cell::StaticCell;

use super::Identity;

/// HTTP requests served.
pub static HTTP_REQUESTS: AtomicU32 = AtomicU32::new(0);
/// mDNS queries answered.
pub static MDNS_ANSWERS: AtomicU32 = AtomicU32::new(0);
/// Address handed out on the USB link; the RP2040 has none.
pub static DHCP_LEASED: AtomicU32 = AtomicU32::new(0);

/// Bytes of core 1's stack never used.
pub fn core1_stack_unused() -> usize {
    crate::usb::core1_stack_unused()
}

/// fe80::/64 address with the modified EUI-64 interface ID of `mac`
/// (WEB-44).
pub(crate) fn link_local(m: [u8; 6]) -> Ipv6Addr {
    spork_web::net::link_local(m)
}

static IDENTITY: StaticCell<Identity> = StaticCell::new();

/// The device's names; the addresses of the USB link stay unset.
pub fn identity() -> &'static Identity {
    let chip_id = crate::bcf::UNIQUE_ID.load(Ordering::Relaxed);
    let mut serial = String::<16>::new();
    let _ = write!(serial, "{chip_id:016X}");
    let mut unique_name = String::<16>::new();
    let _ = write!(unique_name, "spork-{:04x}", chip_id & 0xffff);
    IDENTITY.init(Identity {
        chip_id,
        serial,
        hostname: "spork",
        unique_name,
        device_ip: Ipv4Addr::UNSPECIFIED,
        host_ip: Ipv4Addr::UNSPECIFIED,
        device_ip6: Ipv6Addr::UNSPECIFIED,
    })
}
