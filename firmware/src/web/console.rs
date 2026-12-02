//! The network status key of the USB console (`i`, WEB-43) and the
//! console task of the composite device.

use core::fmt::Write as _;
use core::sync::atomic::Ordering;

use embassy_rp::Peri;
use embassy_rp::peripherals::WATCHDOG;
use heapless::String;

use super::Identity;
use super::net::{DHCP_LEASED, HTTP_REQUESTS, MDNS_ANSWERS};
use crate::usb::USB_CONFIGURED_MS;
use crate::usb::console::{self, Acm, Keys};

fn status_text(id: &Identity) -> String<900> {
    let mut s = String::new();
    let leased = DHCP_LEASED.load(Ordering::Relaxed);
    let configured = USB_CONFIGURED_MS.load(Ordering::Relaxed);
    let _ = write!(
        s,
        "\r\n-- network --\r\n\
         names        {}.local  {}.local\r\n\
         device       {}/24  {}\r\n\
         host (DHCP)  {} offered, last lease {}\r\n\
         USB          {}\r\n\
         HTTP         {} requests, mDNS {} answers\r\n\
         URLs         http://{}/  http://{}.local/  http://{}.local/\r\n",
        id.hostname,
        id.unique_name.as_str(),
        id.device_ip,
        id.device_ip6,
        id.host_ip,
        core::net::Ipv4Addr::from(leased),
        if configured == 0 {
            "not configured"
        } else {
            "configured"
        },
        HTTP_REQUESTS.load(Ordering::Relaxed),
        MDNS_ANSWERS.load(Ordering::Relaxed),
        id.device_ip,
        id.hostname,
        id.unique_name.as_str(),
    );
    crate::wifi::report::console_text(&mut s, id.unique_name.as_str());
    let _ = s.push_str("\r\n");
    s
}

/// `i` prints the network status and URLs; so does attaching a terminal.
struct NetKeys(&'static Identity);

impl Keys for NetKeys {
    type Text = String<900>;
    const HELP: &'static str = "  i  network status and URLs\r\n";

    fn key(&self, c: u8) -> Option<String<900>> {
        (c == b'i').then(|| status_text(self.0))
    }

    fn greeting(&self) -> Option<String<900>> {
        Some(status_text(self.0))
    }
}

#[embassy_executor::task]
pub async fn console_task(acm: Acm, id: &'static Identity, watchdog: Peri<'static, WATCHDOG>) -> ! {
    console::run(acm, NetKeys(id), watchdog).await
}
