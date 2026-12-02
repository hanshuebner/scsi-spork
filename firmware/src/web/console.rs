//! The network status key of the USB console (`i`, WEB-43) and the
//! console task of the composite device, on both chips.

use core::fmt::Write as _;
use core::sync::atomic::Ordering;

use embassy_rp::Peri;
use embassy_rp::peripherals::WATCHDOG;
use heapless::String;

use super::Identity;
use super::net::{DHCP_LEASED, HTTP_REQUESTS, MDNS_ANSWERS};
use crate::usb::USB_CONFIGURED_MS;
use crate::usb::console::{self, Acm, Keys};

/// The status text's room.
type Text = String<720>;

fn status_text(id: &Identity) -> Text {
    let mut s = String::new();
    let _ = s.push_str("\r\n-- network --\r\n");
    if let Some(why) = crate::region::usb_off() {
        let _ = write!(s, "USB network  off: {why}\r\n");
    } else {
        usb_text(&mut s, id);
    }
    if crate::region::next() != crate::region::now() {
        let _ = write!(
            s,
            "RAM region   goes to {} after a restart (BCF-48)\r\n",
            crate::region::next().name()
        );
    }
    crate::wifi::report::console_text(&mut s, id.unique_name.as_str());
    let _ = write!(
        s,
        "core 1 stack {} bytes never used\r\n",
        super::net::core1_stack_unused()
    );
    if let Some(why) = crate::region::wifi_off().filter(|_| {
        crate::wifi::MODULE.load(Ordering::Relaxed) && !crate::wifi::READY.load(Ordering::Relaxed)
    }) {
        let _ = write!(s, "             {why}\r\n");
    }
    let _ = s.push_str("\r\n");
    s
}

/// The USB link's lines.
fn usb_text(s: &mut Text, id: &Identity) {
    let leased = DHCP_LEASED.load(Ordering::Relaxed);
    let configured = USB_CONFIGURED_MS.load(Ordering::Relaxed);
    let _ = write!(
        s,
        "names        {}.local  {}.local\r\n\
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
}

/// `i` prints the network status and URLs; so does attaching a terminal.
struct NetKeys(&'static Identity);

impl Keys for NetKeys {
    type Text = Text;
    const HELP: &'static str = "  i  network status and URLs\r\n";

    fn key(&self, c: u8) -> Option<Text> {
        (c == b'i').then(|| status_text(self.0))
    }

    fn greeting(&self) -> Option<Text> {
        Some(status_text(self.0))
    }
}

#[cfg(feature = "rp2350")]
#[embassy_executor::task]
pub async fn console_task(acm: Acm, id: &'static Identity, watchdog: Peri<'static, WATCHDOG>) -> ! {
    run(acm, id, watchdog).await
}

/// The console with the network status key.
pub async fn run(acm: Acm, id: &'static Identity, watchdog: Peri<'static, WATCHDOG>) -> ! {
    console::run(acm, NetKeys(id), watchdog).await
}
