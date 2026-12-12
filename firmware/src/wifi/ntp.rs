//! The NTP client on the WiFi link (PLT-192 to PLT-196): SNTP to
//! `pool.ntp.org`, resolved through the DNS servers DHCP gave, at once
//! when the link has its address and then every hour, on core 1. One UDP
//! socket carries both the DNS queries and the SNTP requests.

use embassy_net::udp::{PacketMetadata, UdpSocket};
use embassy_net::{IpAddress, IpEndpoint, Ipv4Address, Stack};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use spork_time::sntp::{self, Schedule};
use spork_time::{Source, dns};

/// Servers when `[time] ntp-servers` is empty and DHCP named none
/// (PLT-192).
const DEFAULT_SERVER: &str = "pool.ntp.org";
/// The local port of the socket.
const PORT: u16 = 50123;
/// Wait for a reply (PLT-194, PLT-196).
const REPLY: Duration = Duration::from_secs(2);
/// Longest time a resolved address is used (PLT-196).
const CACHE_MAX_MS: u64 = 3_600_000;

/// Bytes of a DNS answer kept: pool.ntp.org's four A records take about
/// 130; a longer answer is cut, and its first record still counts.
const ANSWER: usize = 320;

/// The socket's buffers and the work space of a lookup, in the WiFi
/// region; the task's future holds only references, so it stays small
/// in the RP2040's full region.
pub struct Buffers {
    rx_meta: [PacketMetadata; 1],
    rx: [u8; ANSWER],
    tx_meta: [PacketMetadata; 1],
    tx: [u8; dns::QUERY_MAX],
    work: [u8; dns::QUERY_MAX],
}

impl Buffers {
    pub fn new() -> Self {
        Buffers {
            rx_meta: [PacketMetadata::EMPTY; 1],
            rx: [0; ANSWER],
            tx_meta: [PacketMetadata::EMPTY; 1],
            tx: [0; dns::QUERY_MAX],
            work: [0; dns::QUERY_MAX],
        }
    }
}

fn now_ms() -> u64 {
    Instant::now().as_millis()
}

pub async fn run(stack: Stack<'static>, b: &'static mut Buffers) -> ! {
    let work = &mut b.work;
    let mut socket = UdpSocket::new(stack, &mut b.rx_meta, &mut b.rx, &mut b.tx_meta, &mut b.tx);
    let _ = socket.bind(PORT);
    let mut schedule: Option<Schedule> = None;
    // The resolved server and when that answer expires.
    let mut cached: Option<(Ipv4Address, u64)> = None;
    loop {
        let Some(cfg) = stack.config_v4() else {
            // No address: the next one starts a new round (PLT-194).
            schedule = None;
            Timer::after_secs(1).await;
            continue;
        };
        let now = now_ms();
        let s = schedule.get_or_insert(Schedule::start(now));
        if now < s.due_ms {
            // Looks at the address once a second meanwhile.
            Timer::after_millis((s.due_ms - now).min(1000)).await;
            continue;
        }
        let server = match cached {
            Some((ip, until)) if now < until => Some(ip),
            _ => {
                cached = resolve(&mut socket, work, &cfg.dns_servers, DEFAULT_SERVER).await;
                cached.map(|(ip, _)| ip)
            }
        };
        let ok = match server {
            Some(ip) => request(&mut socket, ip).await,
            None => false,
        };
        if ok {
            s.succeeded(now_ms());
        } else {
            // The address may have moved on: resolve again next round.
            cached = None;
            s.failed(now_ms());
        }
    }
}

/// An A lookup of `name`: three tries of 2 s per server (PLT-196).
async fn resolve(
    socket: &mut UdpSocket<'_>,
    work: &mut [u8; dns::QUERY_MAX],
    servers: &[Ipv4Address],
    name: &str,
) -> Option<(Ipv4Address, u64)> {
    for &server in servers {
        let to = IpEndpoint::new(IpAddress::Ipv4(server), 53);
        for _ in 0..3 {
            let id = Instant::now().as_ticks() as u16;
            let n = dns::query(id, name, work)?;
            if socket.send_to(&work[..n], to).await.is_err() {
                continue;
            }
            let deadline = Instant::now() + REPLY;
            while let Ok(Ok((len, meta))) = with_timeout(
                deadline.saturating_duration_since(Instant::now()),
                socket.recv_from(&mut work[..]),
            )
            .await
            {
                if meta.endpoint != to {
                    continue;
                }
                if let Some((ip, ttl)) = dns::answer(&work[..len], id) {
                    let ms = (u64::from(ttl) * 1000).min(CACHE_MAX_MS);
                    return Some((Ipv4Address::from(ip), now_ms() + ms));
                }
            }
        }
    }
    defmt::debug!("NTP: {} does not resolve", name);
    None
}

/// One SNTP exchange with `server`; offers an accepted time to the clock.
async fn request(socket: &mut UdpSocket<'_>, server: Ipv4Address) -> bool {
    let to = IpEndpoint::new(IpAddress::Ipv4(server), 123);
    let t1 = Instant::now().as_micros();
    let packet = sntp::request(t1);
    if socket.send_to(&packet, to).await.is_err() {
        return false;
    }
    let mut reply = [0u8; sntp::LEN];
    let deadline = Instant::now() + REPLY;
    while let Ok(Ok((len, meta))) = with_timeout(
        deadline.saturating_duration_since(Instant::now()),
        socket.recv_from(&mut reply),
    )
    .await
    {
        if meta.endpoint != to {
            continue;
        }
        let t4 = Instant::now().as_micros();
        match sntp::accept(&reply[..len], t1, t1, t4) {
            Ok(utc_us) => {
                let late = Instant::now().as_micros() - t4;
                crate::clock::offer(Source::Ntp, (utc_us + late as i64) / 1000);
                return true;
            }
            Err(e) => {
                defmt::debug!("NTP: reply refused: {}", defmt::Debug2Format(&e));
                return false;
            }
        }
    }
    false
}
