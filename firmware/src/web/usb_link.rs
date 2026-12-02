//! What the USB network link is on both chips (WEB-20 to WEB-24): its
//! addresses, the network configuration, the URL report and the link
//! watch. The RP2350 runs it with static buffers (`net`); the RP2040 runs
//! it in the region of BCF-48 while that region holds it (`net_rp2040`,
//! WEB-25, WEB-26).

use core::net::Ipv6Addr;

use embassy_net::{ConfigV6, Ipv4Cidr, Ipv6Cidr, Stack, StaticConfigV4, StaticConfigV6};
use embassy_time::{Duration, Instant, Timer};

use super::{Identity, mdns};
use crate::say;

/// Ethernet MTU of the link: 1500 bytes of payload plus the 14-byte header.
pub const MTU: usize = 1514;

/// Locally administered MAC address from the chip ID; `tag` tells the
/// host side (0) and the device side (1) apart.
pub fn mac_address(chip_id: u64, tag: u8) -> [u8; 6] {
    let b = chip_id.to_le_bytes();
    [0x02, tag, b[0], b[1], b[2], b[3]]
}

/// fe80::/64 address with the modified EUI-64 interface ID of `mac`
/// (WEB-44).
pub(crate) fn link_local(m: [u8; 6]) -> Ipv6Addr {
    spork_web::net::link_local(m)
}

/// The device's fixed addresses and no gateway (WEB-22, WEB-23).
pub fn config(id: &Identity) -> embassy_net::Config {
    let mut c = embassy_net::Config::ipv4_static(StaticConfigV4 {
        address: Ipv4Cidr::new(id.device_ip, 24),
        gateway: None,
        dns_servers: heapless::Vec::new(),
    });
    c.ipv6 = ConfigV6::Static(StaticConfigV6 {
        address: Ipv6Cidr::new(id.device_ip6, 64),
        gateway: None,
        dns_servers: heapless::Vec::new(),
    });
    c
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

/// Logs link state changes of the network interface. When the link comes
/// up, mDNS announces the names three times, 1 s and 2 s apart (RFC 6762
/// 8.3), so the computer resolves them without asking first.
pub async fn link_watch(stack: Stack<'static>, id: &Identity) -> ! {
    let mut up = false;
    let mut announce_at: [Option<Instant>; 3] = [None; 3];
    loop {
        if stack.is_link_up() != up {
            up = !up;
            say!("USB network link {}", if up { "up" } else { "down" });
            if up {
                announce_urls(id);
                let now = Instant::now();
                announce_at = [
                    Some(now),
                    Some(now + Duration::from_secs(1)),
                    Some(now + Duration::from_secs(3)),
                ];
            } else {
                announce_at = [None; 3];
            }
        }
        for at in announce_at.iter_mut() {
            if at.is_some_and(|t| Instant::now() >= t) {
                *at = None;
                mdns::ANNOUNCE.signal(());
            }
        }
        Timer::after_millis(200).await;
    }
}
