//! WiFi on W modules (Pico W, Pico 2 W): detection of the module
//! (PLT-010, BRD-2), the CYW43439 on PIO 0 beside the SCSI programs
//! (WEB-38), and the web interface over WiFi (WEB-30 to WEB-34, WEB-40 to
//! WEB-44).
//!
//! Core 0 detects the module at boot and decides from the board
//! configuration whether WiFi runs ([`wanted`]). WiFi and the RAM disk
//! share one buffer, which the board configuration gives to one of them
//! at boot (BCF-48): the driver state, the network stack and the buffers
//! of the WiFi link are placed in it ([`region::Region`]). When WiFi runs,
//! core 0 sets up the gSPI program on PIO 0 state machine 3 with DMA
//! channel 5 ([`prepare`]); only then is the chip powered (WEB-39). Core 1
//! loads the chip's firmware, joins `[wifi] ssid` (BCF-52), obtains its
//! address by DHCP with the host name or sets the static one, and runs
//! mDNS and the HTTP workers on the WiFi interface ([`spawn`]). Without
//! a network or a web password the chip stays off until the Board tab
//! looks for networks or joins one (WEB-154 to WEB-157); the station link
//! scans and changes networks on its requests.
//!
//! The code of this module runs from the flash (`memory/rp2350.x`).

mod link;
mod mdns;
mod region;
pub mod report;

use embassy_rp::Peri;
use embassy_rp::adc::{self, Adc};
use embassy_rp::gpio::Pull;
use embassy_rp::peripherals::{ADC, PIN_29};
use spork_config::board::{BoardConfig, Hw};

use crate::textlog::{log_info, log_warn};

/// HTTP workers on the WiFi link: two on both chips (WEB-16,
/// OQ-WEB-14).
pub const HTTP_WORKERS: usize = 2;

/// ADC reading of GPIO29 below which the CYW43439's clock line holds the
/// pin low: a W module (PLT-010).
const WIRELESS_BELOW: u16 = 200;

/// Detects a W module by reading GPIO29 on ADC channel 3 once (PLT-010):
/// on a W module the CYW43439's clock line holds it low, on other modules
/// it carries VSYS/3. The pad's settings are restored afterwards.
pub fn detect(adc: Peri<'_, ADC>, pin: Peri<'_, PIN_29>) -> bool {
    let pad = embassy_rp::pac::PADS_BANK0.gpio(29);
    let saved = pad.read();
    let raw = {
        let mut adc = Adc::new_blocking(adc, adc::Config::default());
        let mut ch = adc::Channel::new_pin(pin, Pull::None);
        adc.blocking_read(&mut ch).unwrap_or(u16::MAX)
    };
    pad.write_value(saved);
    let wireless = raw < WIRELESS_BELOW;
    MODULE.store(wireless, core::sync::atomic::Ordering::Relaxed);
    log_info!(
        "Module: {} (GPIO29 reads {})",
        if wireless {
            "wireless (CYW43439)"
        } else {
            "without WiFi"
        },
        raw
    );
    wireless
}

/// Decides at boot whether WiFi runs and takes the RAM disk's buffer
/// (BCF-48, BRD-3, WEB-32, WEB-39, NET-3), and logs why it does not.
pub fn wanted(wireless: bool, board: &BoardConfig, hw: Hw) -> bool {
    let link = board.wifi(hw);
    if !wireless {
        if link.is_some() {
            log_warn!("WiFi off: [wifi] ssid is set, but this module has no WiFi chip");
        }
        return false;
    }
    match link {
        None => log_info!("WiFi: no [wifi] ssid on the board"),
        Some(l) if !l.serves_web() => log_info!("WiFi waits for [web] password; chip off"),
        Some(_) => {}
    }
    if let Some(r) = board.ramdisk(hw) {
        log_warn!(
            "WiFi off: the RAM disk at SCSI ID {} holds the RAM WiFi needs; \
             unset ramdisk.id for WiFi (BCF-48)",
            r.id
        );
        return false;
    }
    true
}

pub use link::{SCAN, SCANNED, START, with_networks};

/// The module has a WiFi chip (PLT-010).
pub static MODULE: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

/// The WiFi link's host name (WEB-30, WEB-40).
pub static HOSTNAME: crate::web::CsCell<heapless::String<32>> =
    crate::web::CsCell::new(heapless::String::new());

/// WiFi has its buffer and the chip on PIO 0 at hand (WEB-154).
pub static READY: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

/// The WiFi settings for the link: the board's network, else the
/// card's WiFi keys (BCF-32); also without a network, when the chip waits
/// for the Board tab (WEB-155).
#[inline(never)]
pub fn link(board: &BoardConfig, hw: Hw) -> spork_config::board::WifiLink<'_> {
    use spork_config::board::{Key, Val, WifiLink};
    use spork_config::settings::WifiSecurity;
    // On the RP2040 only the board's own network enables WiFi (BCF-48).
    let card = crate::bcf::card()
        .map(|c| &c.wifi)
        .filter(|_| cfg!(feature = "rp2350"));
    if board.wifi(hw).is_none() && card.is_some_and(|c| !c.ssid.is_empty()) {
        log_info!("WiFi: the network comes from the SD card's [wifi] keys (BCF-32)");
    }
    board.wifi_or_card(card, hw).unwrap_or_else(|| {
        let s = |k| match board.value(k, hw) {
            Some(Val::Str(s)) => s,
            _ => &b""[..],
        };
        WifiLink {
            ssid: b"",
            passphrase: b"",
            security: WifiSecurity::Wpa2,
            mac: None,
            hostname: s(Key::WebHostname),
            web_password: s(Key::WebPassword),
            web_enabled: matches!(board.value(Key::WebEnabled, hw), Some(Val::Bool(true))),
            static_address: None,
        }
    })
}

/// Joins the board's network at once, starting the chip when it waits
/// (WEB-156); false when WiFi has no buffer and chip at hand, so a
/// restart starts it.
pub fn join_now(board: &BoardConfig, hw: Hw) -> bool {
    use core::sync::atomic::Ordering;
    let Some(l) = board.wifi(hw) else {
        return false;
    };
    if !READY.load(Ordering::Relaxed) {
        return false;
    }
    START.signal(());
    fn text(b: &[u8]) -> &str {
        core::str::from_utf8(b).unwrap_or("")
    }
    link::request_join(|j| {
        j.ssid.clear();
        j.passphrase.clear();
        let _ = j.ssid.push_str(text(l.ssid));
        let _ = j.passphrase.push_str(text(l.passphrase));
        j.security = l.security;
    })
}
#[cfg(feature = "rp2350")]
pub use radio::spawn;
#[cfg(feature = "rp2040")]
pub use radio::spawn_when_decided;
pub use radio::{Parts, decided, prepare};

mod radio {
    use core::net::Ipv4Addr;

    use cyw43_pio::{DEFAULT_CLOCK_DIVIDER, PioSpi};
    use embassy_executor::Spawner;
    use embassy_rp::Peri;
    use embassy_rp::dma;
    use embassy_rp::gpio::{Level, Output};
    use embassy_rp::peripherals::{PIN_23, PIN_24, PIN_25, PIN_29, PIO0};
    use embassy_rp::pio::{Common, Irq, StateMachine};
    use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
    use embassy_sync::signal::Signal;
    use heapless::String;
    use spork_config::board::WifiLink;
    use spork_config::settings::WifiSecurity;
    use static_cell::StaticCell;

    use super::region::Region;
    use crate::textlog::log_info;
    use crate::web::{CsCell, Identity};

    pub type Spi = PioSpi<'static, PIO0, 3>;

    /// PIO 0 state machine 3 with IRQ flag 0, the module's WiFi pins and
    /// DMA channel 5 (PLT-152, WEB-38).
    pub struct Parts {
        pub sm: StateMachine<'static, PIO0, 3>,
        pub irq: Irq<'static, PIO0, 0>,
        /// WL_ON: powers the chip.
        pub pwr: Peri<'static, PIN_23>,
        /// gSPI data in and out.
        pub dio: Peri<'static, PIN_24>,
        pub cs: Peri<'static, PIN_25>,
        pub clk: Peri<'static, PIN_29>,
        pub dma: dma::Channel<'static>,
    }

    /// The board's WiFi settings, copied at boot: a change takes effect
    /// after a restart (BCF-51).
    pub struct Settings {
        pub ssid: String<32>,
        pub passphrase: String<64>,
        pub security: WifiSecurity,
        pub hostname: String<32>,
        pub web_password: String<64>,
        /// Address, netmask, gateway (WEB-30).
        pub static_address: Option<[Ipv4Addr; 3]>,
        /// `[wifi] mac-address`; `None` keeps the chip's own (NET-8).
        pub mac: Option<[u8; 6]>,
    }

    /// What core 0 hands to core 1.
    pub struct Prepared {
        pub pwr: Output<'static>,
        pub spi: Spi,
        pub settings: &'static Settings,
        pub region: Region,
    }

    // SAFETY: core 0 builds the value and never touches it again; core 1
    // takes it once in `spawn`.
    unsafe impl Send for Prepared {}

    static PREPARED: CsCell<Option<Prepared>> = CsCell::new(None);
    static SETTINGS: StaticCell<Settings> = StaticCell::new();

    fn text<const N: usize>(b: &[u8]) -> String<N> {
        let mut s = String::new();
        let _ = s.push_str(core::str::from_utf8(b).unwrap_or(""));
        s
    }

    /// Loads the gSPI program into PIO 0, powers the chip and hands the
    /// link with `buffer` to core 1, which picks it up in [`spawn`]. For
    /// a board where [`super::wanted`] holds.
    #[inline(never)]
    pub fn prepare(
        common: &mut Common<'static, PIO0>,
        parts: Parts,
        buffer: &'static mut [u8],
        link: WifiLink<'_>,
    ) {
        let settings = SETTINGS.init(Settings {
            ssid: text(link.ssid),
            passphrase: text(link.passphrase),
            security: link.security,
            hostname: text(link.hostname),
            web_password: text(link.web_password),
            static_address: link
                .static_address
                .map(|a| a.map(|[a, b, c, d]| Ipv4Addr::new(a, b, c, d))),
            mac: link.mac,
        });
        let pwr = Output::new(parts.pwr, Level::Low);
        let cs = Output::new(parts.cs, Level::High);
        let spi = PioSpi::new(
            common,
            parts.sm,
            DEFAULT_CLOCK_DIVIDER,
            parts.irq,
            cs,
            parts.dio,
            parts.clk,
            parts.dma,
        );
        let region = Region::new(buffer);
        super::HOSTNAME.with(|h| h.clone_from(&settings.hostname));
        super::READY.store(true, core::sync::atomic::Ordering::Relaxed);
        log_info!(
            "WiFi: CYW43439 on PIO 0 state machine 3, network \"{}\"",
            settings.ssid.as_str()
        );
        PREPARED.with(|p| {
            *p = Some(Prepared {
                pwr,
                spi,
                settings,
                region,
            })
        });
    }

    /// Core 0 has decided at boot whether WiFi runs, and prepared it if
    /// so.
    static DECIDED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

    /// Marks the decision of [`super::wanted`] and [`prepare`] as made.
    pub fn decided() {
        DECIDED.signal(());
    }

    /// Starts the WiFi link on core 1 when core 0 prepared it.
    pub fn spawn(spawner: Spawner, id: &'static Identity) {
        if let Some(p) = PREPARED.with(|p| p.take()) {
            spawner.spawn(super::link::start_task(spawner, p, id).unwrap());
        }
    }

    /// Waits for core 0's decision, then starts the WiFi link if it was
    /// prepared (RP2040, whose core 1 runs before the decision).
    #[cfg(feature = "rp2040")]
    pub async fn spawn_when_decided(spawner: Spawner, id: &'static Identity) {
        DECIDED.wait().await;
        spawn(spawner, id);
    }
}
