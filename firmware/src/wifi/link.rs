//! Core 1: the CYW43439 driver, the WiFi network stack and the station
//! link (WEB-30, WEB-33, WEB-34, WEB-42, NET-11, NET-13).

use core::fmt::Write as _;
use core::future::Future;
use core::net::Ipv4Addr;
use core::pin::Pin;
use core::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use cyw43::{A4, Aligned, Control, JoinAuth, JoinError, JoinOptions, PowerManagementMode};
use embassy_executor::Spawner;
use embassy_net::{
    Config, ConfigV6, DhcpConfig, Ipv4Cidr, Ipv6Cidr, Stack, StackResources, StaticConfigV4,
    StaticConfigV6,
};
use embassy_rp::interrupt::{self, InterruptExt, Priority};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use heapless::String;
use spork_config::settings::WifiSecurity;

use super::HTTP_WORKERS;
use super::radio::{Prepared, Settings};
use super::region::Region;
use crate::say;
use crate::web::http::{Buffers, worker};
use crate::web::net::link_local;
use crate::web::{Identity, note};

/// The chip's firmware, its regulatory data and the module's NVRAM
/// (`firmware/cyw43/`), read from the flash.
#[unsafe(link_section = ".flash_rodata.cyw43_fw")]
static FW: Aligned<A4, [u8; include_bytes!("../../cyw43/43439A0.bin").len()]> =
    Aligned(*include_bytes!("../../cyw43/43439A0.bin"));
#[unsafe(link_section = ".flash_rodata.cyw43_clm")]
static CLM: Aligned<A4, [u8; include_bytes!("../../cyw43/43439A0_clm.bin").len()]> =
    Aligned(*include_bytes!("../../cyw43/43439A0_clm.bin"));
#[unsafe(link_section = ".flash_rodata.cyw43_nvram")]
static NVRAM: Aligned<A4, [u8; include_bytes!("../../cyw43/nvram_rp2040.bin").len()]> =
    Aligned(*include_bytes!("../../cyw43/nvram_rp2040.bin"));

/// Sockets of the WiFi stack: the HTTP workers, mDNS and the DHCP client.
const SOCKETS: usize = HTTP_WORKERS + 2;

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

/// The station link for the status page (WEB-80): 0 off, 1 joining,
/// 2 joined, 3 the last attempt failed for [`WHY`] and the next one waits.
pub static STATE: AtomicU8 = AtomicU8::new(0);
/// Why the last attempt failed: an index into [`WHYS`].
pub static WHY: AtomicU8 = AtomicU8::new(0);

/// The reasons a join fails (NET-13).
pub const WHYS: [&str; 4] = [
    "network not found",
    "authentication failed; check [wifi] password and [wifi] security",
    "connection failed",
    "no answer within 30 s; check [wifi] security",
];

/// A future of the WiFi link, placed in the region and pinned there.
type Job = Pin<&'static mut dyn Future<Output = ()>>;

/// Jobs: the driver, the network stack, mDNS and the HTTP workers.
const JOBS: usize = HTTP_WORKERS + 3;

/// Runs one job. The futures live in the WiFi region, so the task storage
/// outside it holds only the reference (OQ-WEB-13).
#[embassy_executor::task(pool_size = JOBS)]
async fn job_task(job: Job) {
    job.await
}

/// Places `fut` in the region and runs it in a task of its own.
fn spawn_job<F: Future<Output = ()> + 'static>(
    spawner: Spawner,
    region: &mut Region,
    fut: impl FnOnce() -> F,
) {
    let f: &'static mut F = region.take(fut);
    // SAFETY: the region is never freed and the future never moves out of
    // it, so it stays pinned.
    let job: Job = unsafe { Pin::new_unchecked(f) };
    spawner.spawn(job_task(job).unwrap());
}

/// A text log line from core 1.
macro_rules! log {
    ($($arg:tt)*) => {
        note(format_args!($($arg)*))
    };
}

fn join_options(s: &Settings) -> JoinOptions<'_> {
    if s.passphrase.is_empty() {
        return JoinOptions::new_open();
    }
    let mut o = JoinOptions::new(s.passphrase.as_bytes());
    // NET-7: WPA2 is the WPA/WPA2 mixed mode with TKIP and AES.
    (o.auth, o.cipher_tkip) = match s.security {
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
    for irq in [interrupt::PIO0_IRQ_0, interrupt::DMA_IRQ_0] {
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
    let started = Instant::now();
    let state = region.take(cyw43::State::new);
    let (device, mut control, runner) = cyw43::new(state, pwr, spi, &FW, &NVRAM).await;
    spawn_job(spawner, &mut region, || async move {
        runner.run().await;
    });
    control.init(&CLM[..]).await;
    control
        .set_power_management(PowerManagementMode::PowerSave)
        .await;
    let mac = control.address().await;
    for m in multicast(mac) {
        let _ = control.add_multicast_address(m).await;
    }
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
            Config::dhcpv4(dhcp)
        }
    };
    config.ipv6 = ConfigV6::Static(StaticConfigV6 {
        address: Ipv6Cidr::new(ip6, 64),
        gateway: None,
        dns_servers: heapless::Vec::new(),
    });
    let resources = region.take(StackResources::<SOCKETS>::new);
    let (stack, mut net_runner) = embassy_net::new(device, config, resources, id.chip_id ^ 0x3713);
    spawn_job(spawner, &mut region, || async move {
        net_runner.run().await;
    });

    for _ in 0..HTTP_WORKERS {
        let b = region.take(Buffers::new);
        let pw = Some(settings.web_password.as_bytes());
        spawn_job(spawner, &mut region, || async move {
            worker(stack, id, b, pw).await;
        });
    }
    let mdns = super::mdns::Buffers::take(&mut region);
    spawn_job(spawner, &mut region, || async move {
        super::mdns::run(stack, id, settings, ip6, mdns).await;
    });
    log!(
        "WiFi: {} of {} bytes of the WiFi region in use",
        region.used(),
        region.len()
    );

    station(control, stack, id, settings).await
}

fn prefix_len(netmask: Ipv4Addr) -> u8 {
    u32::from(netmask).leading_ones() as u8
}

/// Joins the network and joins again whenever the link is lost (WEB-33).
async fn station(
    mut control: Control<'static>,
    stack: Stack<'static>,
    id: &Identity,
    s: &Settings,
) -> ! {
    let ssid = s.ssid.as_str();
    let mut retry = RETRY_FIRST;
    loop {
        say!("WiFi: joining \"{}\"", ssid);
        STATE.store(1, Ordering::Relaxed);
        let why = match with_timeout(JOIN_TIMEOUT, control.join(ssid, join_options(s))).await {
            Ok(Ok(())) => {
                retry = RETRY_FIRST;
                log!("WiFi: joined \"{}\"", ssid);
                STATE.store(2, Ordering::Relaxed);
                while_joined(stack, id, s).await;
                log!("WiFi: connection to \"{}\" lost, joining again", ssid);
                ADDRESS.store(0, Ordering::Relaxed);
                continue;
            }
            Ok(Err(JoinError::NetworkNotFound)) => 0,
            Ok(Err(JoinError::AuthenticationFailure)) => 1,
            Ok(Err(JoinError::JoinFailure(_))) => 2,
            Err(_) => {
                control.leave().await;
                3
            }
        };
        WHY.store(why, Ordering::Relaxed);
        STATE.store(3, Ordering::Relaxed);
        let why = WHYS[usize::from(why)];
        log!(
            "WiFi: joining \"{}\" failed: {}; next attempt in {} s",
            ssid,
            why,
            retry.as_secs()
        );
        Timer::after(retry).await;
        retry = (retry * 2).min(RETRY_MAX);
    }
}

/// Reports the address and the URLs each time it changes (WEB-42) until
/// the link goes down.
async fn while_joined(stack: Stack<'static>, id: &Identity, s: &Settings) {
    let joined = Instant::now();
    let mut last: Option<Ipv4Cidr> = None;
    let mut warned = false;
    while stack.is_link_up() {
        let now = stack.config_v4().map(|c| c.address);
        if now != last {
            last = now;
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
        if now.is_none() && !warned && joined.elapsed() > DHCP_TIMEOUT {
            warned = true;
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
