//! Core 1: the CYW43439 driver, the WiFi network stack and the station
//! link (WEB-30, WEB-33, WEB-34, WEB-42, NET-11, NET-13).

use core::fmt::Write as _;
use core::net::Ipv4Addr;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, Ordering};

use cyw43::{
    A4, Aligned, Control, JoinAuth, JoinError, JoinOptions, PowerManagementMode, ScanOptions,
    ScanType,
};
use embassy_executor::Spawner;
use embassy_futures::select::{Either, Either3, Either4, select, select3, select4};
use embassy_net::{
    Config, ConfigV6, DhcpConfig, Ipv4Cidr, Ipv6Cidr, Stack, StackResources, StaticConfigV4,
    StaticConfigV6,
};
use embassy_rp::interrupt::{self, InterruptExt, Priority};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer, with_deadline, with_timeout};
use heapless::String;
use spork_config::settings::WifiSecurity;
use spork_led::Pattern;

use super::HTTP_WORKERS;
use super::radio::{Prepared, Settings};
use crate::say;
use crate::web::http::{Buffers, WIFI_RX_BUF, WIFI_TX_BUF, worker};
use crate::web::net::link_local;
use crate::web::{CsCell, Identity, note};

/// The chip's firmware, packed in blocks by `build.rs` (PLT-120), its
/// regulatory data and the module's NVRAM (`firmware/cyw43/`), read from
/// the flash.
#[unsafe(link_section = ".flash_rodata.cyw43_fw")]
pub(super) static FW: Aligned<
    A4,
    [u8; include_bytes!(concat!(env!("OUT_DIR"), "/43439A0.pack")).len()],
> = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/43439A0.pack")));
#[unsafe(link_section = ".flash_rodata.cyw43_clm")]
pub(super) static CLM: Aligned<A4, [u8; include_bytes!("../../cyw43/43439A0_clm.bin").len()]> =
    Aligned(*include_bytes!("../../cyw43/43439A0_clm.bin"));
#[unsafe(link_section = ".flash_rodata.cyw43_nvram")]
pub(super) static NVRAM: Aligned<A4, [u8; include_bytes!("../../cyw43/nvram_rp2040.bin").len()]> =
    Aligned(*include_bytes!("../../cyw43/nvram_rp2040.bin"));

/// The chip's firmware for the start-up, unpacked a block at a time
/// into `buf`, which is free memory of the region while the chip starts.
pub(super) struct Packed<'a> {
    blocks: spork_inflate::Blocks<'static>,
    buf: &'a mut Aligned<A4, [u8; spork_inflate::BLOCK]>,
}

impl<'a> Packed<'a> {
    pub(super) fn new(
        packed: &'static [u8],
        buf: &'a mut Aligned<A4, [u8; spork_inflate::BLOCK]>,
    ) -> Self {
        Packed {
            blocks: spork_inflate::Blocks::new(packed),
            buf,
        }
    }
}

impl cyw43::Firmware for Packed<'_> {
    fn next(&mut self) -> Option<Result<&[u8], ()>> {
        Some(match self.blocks.next(self.buf)? {
            Ok(n) => Ok(&self.buf[..n]),
            Err(e) => {
                defmt::error!("WiFi: the chip's firmware does not unpack: {}", e as u8);
                Err(())
            }
        })
    }
}

/// Sockets of the WiFi stack: the HTTP workers, mDNS, NTP and the DHCP
/// client.
const SOCKETS: usize = HTTP_WORKERS + 3;

/// First wait before joining again; it doubles after each failed attempt
/// up to [`RETRY_MAX`] (NET-12), and the device keeps retrying (WEB-33).
const RETRY_FIRST: Duration = Duration::from_secs(10);
const RETRY_MAX: Duration = Duration::from_secs(300);
/// A join that has not completed by then is given up and retried; the
/// log names the security setting (NET-13).
const JOIN_TIMEOUT: Duration = Duration::from_secs(30);
/// Time after the join by which DHCP should have given an address.
const DHCP_TIMEOUT: Duration = Duration::from_secs(30);

/// The WiFi IPv4 address as u32, 0 while there is none.
pub static ADDRESS: AtomicU32 = AtomicU32::new(0);

/// The station link for the status page (WEB-80, WEB-154): 0 off, 1
/// joining, 2 joined, 3 the last attempt failed for [`WHY`] and the next
/// one waits, 4 on without a network, 5 off after a fault of the chip
/// named by [`WHY`].
pub static STATE: AtomicU8 = AtomicU8::new(0);
/// The joined network asked for a passphrase (NET-35).
pub static SECURED: AtomicBool = AtomicBool::new(false);
/// The network device's host added a multicast address (NET-22); the
/// station link passes it to the chip.
pub static GROUPS_CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Signal strength of the joined network in dBm, 0 while not joined.
pub static RSSI: AtomicI32 = AtomicI32::new(0);
/// The network joined or being joined.
pub static CURRENT: CsCell<String<32>> = CsCell::new(String::new());
/// Ends the driver's task after a failed start, which powers the chip
/// down (WEB-39).
static STOP: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Longest start of the chip: firmware load, CLM and configuration.
const START_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the signal strength of the joined network is read.
const RSSI_EVERY: Duration = Duration::from_secs(5);
/// The web interface listens on WiFi (WEB-32).
pub static SERVING: AtomicBool = AtomicBool::new(false);

/// Powers the chip when the board waits without a network (WEB-155).
pub static START: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// Asks the station link for a scan (WEB-155); [`SCANNED`] answers.
pub static SCAN: Signal<CriticalSectionRawMutex, ()> = Signal::new();
pub static SCANNED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// A network to join at once (WEB-156).
pub struct Join {
    pub ssid: String<32>,
    pub passphrase: String<64>,
    pub security: WifiSecurity,
}

/// A network to join waits in [`NEXT`] (WEB-156).
pub static JOIN: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// A restart asks to leave the network first (NET-13c); [`LEFT`] tells
/// it the chip has left.
static LEAVE: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static LEFT: AtomicBool = AtomicBool::new(false);

/// Before a restart: leaves the joined network, so the access point ends
/// the association at once instead of keeping it until it times out
/// (NET-13c). Waits at most 300 ms; returns at once when not joined.
pub fn leave_before_restart() {
    if STATE.load(Ordering::Relaxed) != 2 {
        return;
    }
    LEFT.store(false, Ordering::Relaxed);
    LEAVE.signal(());
    let until = Instant::now() + Duration::from_millis(300);
    while !LEFT.load(Ordering::Relaxed) && Instant::now() < until {
        core::hint::spin_loop();
    }
}
/// The next network to join, in the WiFi region; `None` while WiFi has
/// not started.
static NEXT: CsCell<Option<&'static mut Join>> = CsCell::new(None);

/// Asks the station link to join `fill`'s network; false while WiFi has
/// not started.
pub fn request_join(fill: impl FnOnce(&mut Join)) -> bool {
    let ok = NEXT.with(|n| match n.as_deref_mut() {
        Some(j) => {
            fill(j);
            true
        }
        None => false,
    });
    if ok {
        JOIN.signal(());
    }
    ok
}

/// The network [`request_join`] left.
fn next_network() -> Join {
    NEXT.with(|n| {
        let j = n.as_deref().expect("set before the station link runs");
        Join {
            ssid: j.ssid.clone(),
            passphrase: j.passphrase.clone(),
            security: j.security,
        }
    })
}

/// One network a scan found (WEB-155).
#[derive(Clone, Copy)]
pub struct Found {
    pub ssid: [u8; 32],
    pub len: u8,
    /// Signal strength in dBm.
    pub rssi: i16,
    pub channel: u8,
    /// The access point's address, for the network device (NET-30); the
    /// RP2040's WiFi region has no room for it.
    #[cfg(feature = "rp2350")]
    pub bssid: [u8; 6],
    /// The network asks for a password.
    pub protected: bool,
    /// Its key management, from the information elements.
    pub security: spork_web::wifi::Security,
}

/// The networks of the last scan, strongest first; the list lives in the
/// WiFi region.
pub type Networks = heapless::Vec<Found, 24>;
static NETWORKS: CsCell<Option<&'static mut Networks>> = CsCell::new(None);

/// Runs `f` on the networks of the last scan; `None` while WiFi has not
/// started.
pub fn with_networks<R>(f: impl FnOnce(&Networks) -> R) -> Option<R> {
    NETWORKS.with(|n| n.as_deref().map(f))
}
/// Why the last attempt failed: an index into [`WHYS`].
pub static WHY: AtomicU8 = AtomicU8::new(0);

/// The reasons a join fails (NET-13), then the chip faults that turn
/// WiFi off (state 5).
pub const WHYS: [&str; 7] = [
    "network not found",
    "authentication failed; check [wifi] password and [wifi] security",
    "connection failed",
    "no answer within 30 s; check [wifi] security",
    "the password must have 8 to 63 characters or be a 64-digit hexadecimal key",
    "the WiFi chip did not answer",
    "the WiFi chip did not start (firmware or configuration)",
];
const WHY_PASSPHRASE: u8 = 4;
const WHY_NO_ANSWER: u8 = 5;
const WHY_NO_START: u8 = 6;

/// A text log line from core 1.
macro_rules! log {
    ($($arg:tt)*) => {
        note(format_args!($($arg)*))
    };
}

fn join_options(j: &Join) -> JoinOptions<'_> {
    if j.passphrase.is_empty() {
        return JoinOptions::new_open();
    }
    let mut o = JoinOptions::new(j.passphrase.as_bytes());
    // NET-7: WPA2 is the WPA/WPA2 mixed mode with TKIP and AES.
    (o.auth, o.cipher_tkip) = match j.security {
        WifiSecurity::Wpa2 => (JoinAuth::Wpa2, true),
        WifiSecurity::Wpa2Aes => (JoinAuth::Wpa2, false),
        WifiSecurity::Wpa3 => (JoinAuth::Wpa3, false),
        WifiSecurity::Wpa3Wpa2 => (JoinAuth::Wpa2Wpa3, false),
    };
    o
}

/// Multicast groups the chip passes up: mDNS on IPv4 and IPv6 (WEB-40,
/// WEB-44) and the solicited-node group of the link-local address, so
/// neighbor discovery finds it.
fn multicast(mac: [u8; 6]) -> [[u8; 6]; 3] {
    [
        [0x01, 0x00, 0x5e, 0x00, 0x00, 0xfb],
        [0x33, 0x33, 0x00, 0x00, 0x00, 0xfb],
        [0x33, 0x33, 0xff, mac[3], mac[4], mac[5]],
    ]
}

/// Brings the chip up and runs the station link; the rest of the WiFi
/// link runs in the tasks it spawns.
#[embassy_executor::task]
pub async fn start_task(spawner: Spawner, p: Prepared, id: &'static Identity) {
    // The PIO and DMA interrupts that wake the driver also reach core 1,
    // so the driver does not wait while core 0 has interrupts masked.
    for irq in [crate::board::current::radio::IRQ, interrupt::DMA_IRQ_0] {
        irq.set_priority(Priority::P3);
        // SAFETY: their handlers (main.rs) only wake wakers and clear
        // status bits, which is harmless on either core.
        unsafe { irq.enable() };
    }
    let Prepared {
        pwr,
        spi,
        settings,
        mut region,
    } = p;
    // The slot of the next network exists before the chip starts, so a
    // join request can start it (WEB-156).
    let next = region.take(|| Join {
        ssid: String::new(),
        passphrase: String::new(),
        security: WifiSecurity::Wpa2,
    });
    NEXT.with(|n| *n = Some(next));
    #[cfg(feature = "rp2350")]
    if crate::netdev::active() {
        crate::netdev::place_rings(&mut region);
    }
    // The RP2040's mailbox lives in the WiFi region (WEB-56).
    #[cfg(feature = "rp2040")]
    crate::web::set_mailbox(region.take(|| [0u32; crate::web::MAILBOX_BYTES / 4]));
    // Without a network or a web password the chip stays off until the
    // Board tab looks for networks or joins one (WEB-39, WEB-155).
    // NET-53: a network device starts the chip in any case.
    if (settings.ssid.is_empty() || settings.web_password.is_empty()) && !net_device() {
        // WEB-43: the status names the network that waits for a password.
        CURRENT.with(|c| c.clone_from(&settings.ssid));
        START.wait().await;
    }
    let started = Instant::now();
    cyw43::set_ie_summary(spork_web::wifi::ie_summary);
    let state = region.take(cyw43::State::new);
    // A chip that does not answer or start leaves WiFi off; dropping the
    // driver returns WL_ON to its reset state, input with pull-down, which
    // powers the chip down (WEB-39).
    // SAFETY: any bytes are a valid buffer.
    let buf = unsafe { region.scratch::<Aligned<A4, [u8; spork_inflate::BLOCK]>>() };
    let mut fw = Packed::new(&FW[..], buf);
    let (device, mut control, runner) =
        match with_timeout(START_TIMEOUT, cyw43::new(state, pwr, spi, &mut fw, &NVRAM)).await {
            Ok(Ok(parts)) => parts,
            Ok(Err(())) => return chip_fault(WHY_NO_START),
            Err(_) => return chip_fault(WHY_NO_ANSWER),
        };
    region.spawn(spawner, || async move {
        let _ = select(runner.run(), STOP.wait()).await;
    });
    let configured = with_timeout(START_TIMEOUT, async {
        control.init(&CLM[..]).await?;
        if let Some(mac) = effective_mac(settings.mac) {
            control.set_address(mac).await;
        }
        control
            .set_power_management(PowerManagementMode::None)
            .await;
        let mac = control.address().await;
        for m in multicast(mac) {
            let _ = control.add_multicast_address(m).await;
        }
        Ok::<_, ()>(mac)
    })
    .await;
    let mac = match configured {
        Ok(Ok(mac)) => mac,
        Ok(Err(())) => {
            STOP.signal(());
            return chip_fault(WHY_NO_START);
        }
        Err(_) => {
            STOP.signal(());
            return chip_fault(WHY_NO_ANSWER);
        }
    };
    // The chip's GPIO 0 is the module's LED (PLT-080, NET-14). The Basic
    // board's LEDs are its own (HWB-51).
    #[cfg(not(feature = "basic"))]
    crate::led::attach_cyw43();
    crate::led::queue(Pattern::NET_INIT);
    log!(
        "WiFi: CYW43439 up in {} ms, MAC {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        started.elapsed().as_millis(),
        mac[0],
        mac[1],
        mac[2],
        mac[3],
        mac[4],
        mac[5]
    );

    let ip6 = link_local(mac);
    let mut config = match settings.static_address {
        Some([address, netmask, gateway]) => Config::ipv4_static(StaticConfigV4 {
            address: Ipv4Cidr::new(address, prefix_len(netmask)),
            gateway: Some(gateway),
            dns_servers: heapless::Vec::new(),
        }),
        None => {
            let mut dhcp = DhcpConfig::default();
            let mut host = String::new();
            let _ = host.push_str(settings.hostname.as_str());
            dhcp.hostname = Some(host);
            // NET-52: beside a network device, which shares the MAC
            // address, the board names itself to the DHCP server.
            #[cfg(feature = "rp2350")]
            if net_device() {
                let mut client = heapless::Vec::new();
                let _ = client.push(0);
                let _ = client.extend_from_slice(crate::bcf::unique_name().as_bytes());
                dhcp.client_id = Some(client);
            }
            Config::dhcpv4(dhcp)
        }
    };
    config.ipv6 = ConfigV6::Static(StaticConfigV6 {
        address: Ipv6Cidr::new(ip6, 64),
        gateway: None,
        dns_servers: heapless::Vec::new(),
    });
    let resources = region.take(StackResources::<SOCKETS>::new);
    // NET-51: with a network device the frames pass the tap.
    #[cfg(feature = "rp2350")]
    let device = region.take(|| super::tap::Tap::new(device, mac, ip6.octets(), multicast(mac)));
    let (stack, mut net_runner) = embassy_net::new(device, config, resources, id.chip_id ^ 0x3713);
    region.spawn(spawner, || async move {
        net_runner.run().await;
    });

    // Over WiFi the web interface needs its password (WEB-32); the
    // workers wait while none is set, and take a new one at once.
    for _ in 0..HTTP_WORKERS {
        // SAFETY: a `Buffers` is byte arrays, valid as zeros.
        let b = unsafe { region.take_zeroed::<Buffers<WIFI_RX_BUF, WIFI_TX_BUF>>() };
        region.spawn(spawner, || async move {
            worker(stack, id, b, Some(b"")).await;
        });
    }
    SERVING.store(true, Ordering::Relaxed);
    let networks = region.take(Networks::new);
    NETWORKS.with(|n| *n = Some(networks));
    let mdns = region.take(crate::web::mdns::Buffers::new);
    region.spawn(spawner, || async move {
        super::mdns::run(stack, id, settings, ip6, mdns).await;
    });
    let ntp = region.take(super::ntp::Buffers::new);
    region.spawn(spawner, || async move {
        super::ntp::run(stack, ntp).await;
    });
    log!(
        "WiFi: {} of {} bytes of the WiFi region in use",
        region.used(),
        region.len()
    );

    station(control, stack, id, settings).await
}

/// Logs a fault of the chip and leaves WiFi off; the USB link and the
/// console keep running.
fn chip_fault(why: u8) {
    WHY.store(why, Ordering::Relaxed);
    STATE.store(5, Ordering::Relaxed);
    log!(
        "WiFi off: {}; the chip is powered down until the next restart",
        WHYS[usize::from(why)]
    );
}

fn prefix_len(netmask: Ipv4Addr) -> u8 {
    u32::from(netmask).leading_ones() as u8
}

/// Sets the module LED while a change is due (PLT-081); returns when to
/// look again. The station link's waits end by then, so the LED follows
/// core 0's state while the link waits.
async fn set_led(control: &mut Control<'static>) -> Instant {
    loop {
        match crate::led::look() {
            Ok(high) => control.gpio_set(0, high).await,
            Err(at) => return at,
        }
    }
}

/// Joins the network and joins again whenever the link is lost (WEB-33);
/// between the attempts it scans when asked (WEB-155) and changes to the
/// network the Board tab sends (WEB-156).
async fn station(
    mut control: Control<'static>,
    stack: Stack<'static>,
    id: &Identity,
    s: &Settings,
) -> ! {
    let mut net = Join {
        ssid: s.ssid.clone(),
        passphrase: s.passphrase.clone(),
        security: s.security,
    };
    let mut retry = RETRY_FIRST;
    'join: loop {
        if net.ssid.is_empty() {
            STATE.store(4, Ordering::Relaxed);
            let led = crate::OutOfLine::new(set_led(&mut control)).await;
            match select3(Timer::at(led), SCAN.wait(), JOIN.wait()).await {
                Either3::First(()) => {}
                Either3::Second(()) => scan(&mut control).await,
                Either3::Third(()) => net = next_network(),
            }
            continue;
        }
        let ssid = net.ssid.clone();
        CURRENT.with(|c| c.clone_from(&ssid));
        let why = if spork_web::wifi::passphrase_problem(net.passphrase.as_bytes()).is_some() {
            // The chip would refuse it; no attempt is made.
            WHY_PASSPHRASE
        } else {
            say!("WiFi: joining \"{}\"", ssid.as_str());
            STATE.store(1, Ordering::Relaxed);
            // NET-14: the join's blink starts with the join; the join
            // holds the chip, so the LED keeps this level until it
            // returns (PLT-081).
            crate::led::queue(Pattern::NET_JOIN);
            crate::OutOfLine::new(set_led(&mut control)).await;
            join_once(&mut control, &net, &ssid).await
        };
        if why == JOINED {
            retry = RETRY_FIRST;
            SECURED.store(!net.passphrase.is_empty(), Ordering::Relaxed);
            log!("WiFi: joined \"{}\"", ssid.as_str());
            STATE.store(2, Ordering::Relaxed);
            crate::led::queue(Pattern::NET_JOINED);
            let mut last = None;
            let joined = Instant::now();
            let mut warned = false;
            let mut rssi_at = Instant::now();
            loop {
                host_groups(&mut control).await;
                if Instant::now() >= rssi_at {
                    RSSI.store(control.get_rssi().await, Ordering::Relaxed);
                    rssi_at = Instant::now() + RSSI_EVERY;
                }
                let led = crate::OutOfLine::new(set_led(&mut control)).await;
                match select4(
                    with_deadline(
                        led.min(rssi_at),
                        select(
                            while_joined(stack, id, s, &mut last, joined, &mut warned),
                            GROUPS_CHANGED.wait(),
                        ),
                    ),
                    SCAN.wait(),
                    JOIN.wait(),
                    LEAVE.wait(),
                )
                .await
                {
                    Either4::First(Ok(Either::First(()))) => break,
                    Either4::First(Ok(Either::Second(()))) => {}
                    Either4::First(Err(_)) => {}
                    Either4::Second(()) => scan(&mut control).await,
                    Either4::Fourth(()) => {
                        control.leave().await;
                        LEFT.store(true, Ordering::Relaxed);
                        // The restart follows.
                        core::future::pending::<()>().await;
                    }
                    Either4::Third(()) => {
                        control.leave().await;
                        ADDRESS.store(0, Ordering::Relaxed);
                        RSSI.store(0, Ordering::Relaxed);
                        net = next_network();
                        continue 'join;
                    }
                }
            }
            log!(
                "WiFi: connection to \"{}\" lost, joining again",
                ssid.as_str()
            );
            ADDRESS.store(0, Ordering::Relaxed);
            RSSI.store(0, Ordering::Relaxed);
            continue;
        }
        WHY.store(why, Ordering::Relaxed);
        STATE.store(3, Ordering::Relaxed);
        log!(
            "WiFi: joining \"{}\" failed: {}; next attempt in {} s",
            ssid.as_str(),
            WHYS[usize::from(why)],
            retry.as_secs()
        );
        let next = Instant::now() + retry;
        loop {
            let led = crate::OutOfLine::new(set_led(&mut control)).await;
            match select3(Timer::at(led.min(next)), SCAN.wait(), JOIN.wait()).await {
                Either3::First(()) if Instant::now() < next => continue,
                Either3::First(()) => retry = (retry * 2).min(RETRY_MAX),
                Either3::Second(()) => scan(&mut control).await,
                Either3::Third(()) => {
                    net = next_network();
                    retry = RETRY_FIRST;
                }
            }
            break;
        }
    }
}

/// A network device is served (NET-3, NET-53).
fn net_device() -> bool {
    #[cfg(feature = "rp2350")]
    return crate::netdev::active();
    #[cfg(not(feature = "rp2350"))]
    return false;
}

/// The MAC address the chip joins with (NET-9).
fn effective_mac(setting: Option<[u8; 6]>) -> Option<[u8; 6]> {
    #[cfg(feature = "rp2350")]
    return crate::netdev::effective_mac(setting);
    #[cfg(not(feature = "rp2350"))]
    return setting;
}

/// Passes the multicast addresses the network device's host added to the
/// chip (NET-22).
async fn host_groups(control: &mut Control<'static>) {
    #[cfg(feature = "rp2350")]
    {
        static ADDED: AtomicU8 = AtomicU8::new(0);
        let added = usize::from(ADDED.load(Ordering::Relaxed));
        for (i, g) in crate::netdev::host_groups().enumerate().skip(added) {
            let _ = control.add_multicast_address(g).await;
            ADDED.store(i as u8 + 1, Ordering::Relaxed);
        }
    }
    #[cfg(not(feature = "rp2350"))]
    let _ = control;
}

/// How long after a join the link may still read down (NET-13d).
const LINK_UP_GRACE: Duration = Duration::from_secs(3);

/// [`join_once`] joined the network.
const JOINED: u8 = u8::MAX;

/// One attempt to join `net`: [`JOINED`] or the reason of [`WHYS`].
async fn join_once(control: &mut Control<'static>, net: &Join, ssid: &str) -> u8 {
    let mut r = with_timeout(JOIN_TIMEOUT, control.join(ssid, join_options(net))).await;
    // NET-7: `wpa2` is WPA/WPA2 mixed mode. The chip takes one key
    // management at a time and prunes a WPA-only network as an RSN
    // mismatch (status 1), so that network gets a second attempt with WPA.
    if net.security == WifiSecurity::Wpa2 && matches!(r, Ok(Err(JoinError::JoinFailure(1)))) {
        let mut o = join_options(net);
        o.auth = JoinAuth::Wpa;
        r = with_timeout(JOIN_TIMEOUT, control.join(ssid, o)).await;
    }
    match r {
        Ok(Ok(())) => JOINED,
        Ok(Err(JoinError::NetworkNotFound)) => 0,
        Ok(Err(JoinError::AuthenticationFailure)) => 1,
        Ok(Err(JoinError::JoinFailure(status))) => {
            // NET-13a: the chip's status tells a refusal from a weak signal.
            let meaning = match status {
                1 => "failed",
                2 => "timed out",
                4 => "aborted",
                5 => "not acknowledged",
                _ => "other",
            };
            log!(
                "WiFi: the chip ended the join with status {} ({})",
                status,
                meaning
            );
            2
        }
        Err(_) => {
            control.leave().await;
            3
        }
    }
}

/// Scans for networks (WEB-155): each network once, with its strongest
/// signal, strongest first; networks that hide their name are left out.
/// The log names the results, the hidden ones, the results the driver
/// could not parse, the time and the chip's status, so a scan that finds
/// nothing shows why.
async fn scan(control: &mut Control<'static>) {
    NETWORKS.with(|n| n.as_deref_mut().map(heapless::Vec::clear));
    let started = Instant::now();
    let unparsed = cyw43::SCAN_UNPARSED.load(Ordering::Relaxed);
    let (mut results, mut hidden) = (0u32, 0u32);
    // The chip listens for beacons on each channel: an active scan ends
    // at once with status 0 and no results on a Pico W and a Pico 2 W
    // (measured), the passive scan lists the networks.
    let mut opts = ScanOptions::default();
    opts.scan_type = ScanType::Passive;
    let mut scanner = control.scan(opts).await;
    while let Some((b, ies)) = scanner.next_with_summary().await {
        results += 1;
        let len = usize::from(b.ssid_len).min(32);
        if len == 0 || b.ssid[..len].iter().all(|&c| c == 0) {
            hidden += 1;
            continue;
        }
        let found = Found {
            ssid: b.ssid,
            len: len as u8,
            rssi: b.rssi,
            channel: (b.chanspec & 0xff) as u8,
            #[cfg(feature = "rp2350")]
            bssid: b.bssid,
            protected: b.capability & 0x0010 != 0,
            security: spork_web::wifi::Security::of(ies, b.capability & 0x0010 != 0),
        };
        NETWORKS.with(|n| {
            let Some(list) = n.as_deref_mut() else { return };
            match list
                .iter_mut()
                .find(|f| f.ssid[..usize::from(f.len)] == found.ssid[..len])
            {
                Some(f) if f.rssi < found.rssi => *f = found,
                Some(_) => {}
                None => {
                    if list.push(found).is_err()
                        && let Some(weakest) = list.iter_mut().min_by_key(|f| f.rssi)
                        && weakest.rssi < found.rssi
                    {
                        *weakest = found;
                    }
                }
            }
            // Strongest first: the changed entry moves up to its place.
            let mut i = list.len();
            while i > 1 {
                i -= 1;
                if list[i].rssi > list[i - 1].rssi {
                    list.swap(i, i - 1);
                }
            }
        });
    }
    drop(scanner);
    #[cfg(feature = "rp2350")]
    NETWORKS.with(|n| {
        if let Some(list) = n.as_deref() {
            crate::netdev::scanned(list);
        }
    });
    log!(
        "WiFi: scan found {} networks ({} results, {} hidden, {} unparsed) in {} ms, \
         scan status {}",
        NETWORKS.with(|n| n.as_deref().map_or(0, |l| l.len())),
        results,
        hidden,
        cyw43::SCAN_UNPARSED
            .load(Ordering::Relaxed)
            .wrapping_sub(unparsed),
        started.elapsed().as_millis(),
        cyw43::SCAN_STATUS.load(Ordering::Relaxed)
    );
    SCANNED.signal(());
}

/// Reports the address and the URLs each time it changes (WEB-42) until
/// the link goes down.
async fn while_joined(
    stack: Stack<'static>,
    id: &Identity,
    s: &Settings,
    last: &mut Option<Ipv4Cidr>,
    joined: Instant,
    warned: &mut bool,
) {
    // The network stack learns of the join from the driver on its next
    // poll: until then the link reads down, which is no loss (NET-13d).
    if !stack.is_link_up() && joined.elapsed() < LINK_UP_GRACE {
        let _ = with_timeout(LINK_UP_GRACE, stack.wait_link_up()).await;
    }
    while stack.is_link_up() {
        let now = stack.config_v4().map(|c| c.address);
        if now != *last {
            *last = now;
            ADDRESS.store(now.map_or(0, |a| u32::from(a.address())), Ordering::Relaxed);
            if let Some(a) = now {
                let gateway = stack.config_v4().and_then(|c| c.gateway);
                let mut gw = String::<24>::new();
                if let Some(g) = gateway {
                    let _ = write!(gw, ", gateway {g}");
                }
                log!(
                    "WiFi: address {}{} ({})",
                    a,
                    gw.as_str(),
                    if s.static_address.is_some() {
                        "static"
                    } else {
                        "DHCP"
                    }
                );
                announce_urls(a.address(), id, s);
            }
        }
        if now.is_none() && !*warned && joined.elapsed() > DHCP_TIMEOUT {
            *warned = true;
            log!("WiFi: connected, but no address from DHCP after 30 s");
        }
        Timer::after_millis(500).await;
    }
}

/// The URLs of the web interface over WiFi (WEB-42).
fn announce_urls(ip: Ipv4Addr, id: &Identity, s: &Settings) {
    log!(
        "Web interface over WiFi: http://{}/  http://{}.local/  http://{}.local/",
        ip,
        s.hostname.as_str(),
        id.unique_name.as_str()
    );
}
