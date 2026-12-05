//! The WiFi link's state where the board reports it: the status JSON
//! (WEB-80, WEB-154), the console's `i` key (WEB-43) and the URLs of the
//! launch drive (WEB-42, USB-10).

use core::fmt::Write;
use core::net::Ipv4Addr;
use core::sync::atomic::Ordering;

use heapless::String;

use super::link::{ADDRESS, CURRENT, RSSI, SERVING, STATE, WHY, WHYS};
use super::{HOSTNAME, MODULE, READY};

/// The address of the WiFi link while it is joined, else `None`.
pub fn address() -> Option<Ipv4Addr> {
    let a = ADDRESS.load(Ordering::Relaxed);
    (STATE.load(Ordering::Relaxed) == 2 && a != 0).then(|| Ipv4Addr::from(a))
}

fn hostname() -> String<32> {
    HOSTNAME.with(|h| h.clone())
}

fn ssid() -> String<32> {
    CURRENT.with(|c: &mut String<32>| c.clone())
}

/// Writes the URLs of the web interface over WiFi, `sep` between them
/// (WEB-42); nothing while the link has no address.
pub fn urls(w: &mut impl Write, unique: &str, sep: &str) -> bool {
    let Some(ip) = address() else {
        return false;
    };
    let _ = write!(
        w,
        "http://{ip}/{sep}http://{}.local/{sep}http://{unique}.local/",
        hostname().as_str()
    );
    true
}

/// The `"wifi"` object of `GET /api/status`.
pub fn status_json(w: &mut impl Write, unique: &str) {
    let state = STATE.load(Ordering::Relaxed);
    let why = WHY.load(Ordering::Relaxed);
    let _ = write!(
        w,
        "{{\"module\":{},\"ready\":{},\"serving\":{},\"state\":{},\"why\":{},\"reason\":",
        MODULE.load(Ordering::Relaxed),
        READY.load(Ordering::Relaxed),
        SERVING.load(Ordering::Relaxed) && crate::web::wifi_password_set(),
        state,
        why,
    );
    if matches!(state, 3 | 5) {
        spork_web::json::string(w, WHYS[usize::from(why)].as_bytes());
    } else {
        let _ = w.write_str("null");
    }
    let _ = w.write_str(",\"ssid\":");
    spork_web::json::string(w, ssid().as_bytes());
    let _ = write!(
        w,
        ",\"ip\":\"{}\",\"rssi\":{},\"ioctl_errors\":{},\"rx_held\":{},\"rx_dropped\":{},\"urls\":[",
        Ipv4Addr::from(ADDRESS.load(Ordering::Relaxed)),
        RSSI.load(Ordering::Relaxed),
        cyw43::IOCTL_ERRORS.load(Ordering::Relaxed),
        cyw43::RX_HELD.load(Ordering::Relaxed),
        cyw43::RX_DROPPED.load(Ordering::Relaxed),
    );
    if address().is_some() {
        let _ = w.write_str("\"");
        urls(w, unique, "\",\"");
        let _ = w.write_str("\"");
    }
    let _ = w.write_str("]}");
}

/// The WiFi lines of the console's network status (WEB-43).
pub fn console_text(w: &mut impl Write, unique: &str) {
    let state = STATE.load(Ordering::Relaxed);
    let _ = w.write_str("WiFi         ");
    let ssid = ssid();
    let _ = match state {
        _ if !MODULE.load(Ordering::Relaxed) => w.write_str("no WiFi chip on this module"),
        0 if !READY.load(Ordering::Relaxed) => w.write_str("off"),
        0 if !ssid.is_empty() && !crate::web::wifi_password_set() => write!(
            w,
            "off: \"{}\" is set, [web] password is not (WEB-32)",
            ssid.as_str()
        ),
        0 | 4 => w.write_str("on, no network set"),
        1 => write!(w, "joining \"{}\"", ssid.as_str()),
        2 => match address() {
            Some(ip) => write!(
                w,
                "joined \"{}\", {}, {} dBm",
                ssid.as_str(),
                ip,
                RSSI.load(Ordering::Relaxed)
            ),
            None => write!(w, "joined \"{}\", waiting for DHCP", ssid.as_str()),
        },
        3 => write!(
            w,
            "\"{}\" not joined: {}",
            ssid.as_str(),
            WHYS[usize::from(WHY.load(Ordering::Relaxed))]
        ),
        _ => write!(w, "off: {}", WHYS[usize::from(WHY.load(Ordering::Relaxed))]),
    };
    let _ = w.write_str("\r\n");
    if address().is_some() {
        let _ = w.write_str("WiFi URLs    ");
        urls(w, unique, "  ");
        let _ = w.write_str("\r\n");
    }
}
