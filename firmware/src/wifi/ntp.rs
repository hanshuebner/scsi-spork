//! The NTP client on the WiFi link (PLT-192 to PLT-196): SNTP to the
//! servers of `[time] ntp-servers`, or else those of DHCP option 42 and
//! then `pool.ntp.org`; names resolve through the DNS servers DHCP gave.
//! A round runs at once when the link has its address and then every
//! hour, on core 1. One UDP socket carries both the DNS queries and the
//! SNTP requests.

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

/// A server of a round (PLT-192): the `i`th of `[time] ntp-servers`, an
/// address of DHCP option 42, or `pool.ntp.org`.
#[derive(Clone, Copy, PartialEq)]
enum Server {
    Configured(u8),
    Dhcp(Ipv4Address),
    Default,
}

/// The `i`th server of a round, `None` after the last.
fn server(i: usize, dhcp: &[Ipv4Address]) -> Option<Server> {
    let configured = crate::clock::with_ntp_server(0, |n| n.is_some());
    if configured {
        return crate::clock::with_ntp_server(i, |n| n.map(|_| Server::Configured(i as u8)));
    }
    match dhcp.get(i) {
        Some(&ip) => Some(Server::Dhcp(ip)),
        None if i == dhcp.len() => Some(Server::Default),
        None => None,
    }
}

pub async fn run(stack: Stack<'static>, b: &'static mut Buffers) -> ! {
    let work = &mut b.work;
    let mut socket = UdpSocket::new(stack, &mut b.rx_meta, &mut b.rx, &mut b.tx_meta, &mut b.tx);
    let _ = socket.bind(PORT);
    let mut schedule: Option<Schedule> = None;
    let mut generation = crate::clock::ntp_generation();
    // The server of the last accepted time, its address and when that
    // answer expires: the next round asks it first (PLT-196).
    let mut cached: Option<(Server, Ipv4Address, u64)> = None;
    loop {
        let Some(cfg) = stack.config_v4() else {
            // No address: the next one starts a new round (PLT-194).
            schedule = None;
            Timer::after_secs(1).await;
            continue;
        };
        let g = crate::clock::ntp_generation();
        if g != generation {
            // A new server list starts a new round at once (BCF-55).
            generation = g;
            schedule = None;
            cached = None;
        }
        let now = now_ms();
        let s = schedule.get_or_insert(Schedule::start(now));
        if now < s.due_ms {
            // Looks at the address and the list once a second meanwhile.
            Timer::after_millis((s.due_ms - now).min(1000)).await;
            continue;
        }
        let dhcp = embassy_net::dhcp_ntp_servers();
        let mut ok = false;
        if let Some((server, ip, until)) = cached
            && now < until
        {
            ok = request(&mut socket, ip).await;
            if !ok {
                cached = None;
            } else {
                cached = Some((server, ip, until));
            }
        }
        let mut i = 0;
        while !ok && let Some(server) = server(i, &dhcp) {
            i += 1;
            let found = match server {
                Server::Dhcp(ip) => Some((ip, u64::MAX)),
                Server::Configured(n) => {
                    let literal = crate::clock::with_ntp_server(usize::from(n), |s| {
                        s.and_then(|s| core::str::from_utf8(s).ok()?.parse::<Ipv4Address>().ok())
                    });
                    match literal {
                        Some(ip) => Some((ip, u64::MAX)),
                        None => resolve(&mut socket, work, &cfg.dns_servers, Some(n)).await,
                    }
                }
                Server::Default => resolve(&mut socket, work, &cfg.dns_servers, None).await,
            };
            if let Some((ip, until)) = found
                && request(&mut socket, ip).await
            {
                ok = true;
                cached = Some((server, ip, until));
            }
        }
        if ok {
            s.succeeded(now_ms());
        } else {
            s.failed(now_ms());
        }
    }
}

/// An A lookup of the `n`th configured server, or of `pool.ntp.org`:
/// three tries of 2 s per DNS server (PLT-196).
async fn resolve(
    socket: &mut UdpSocket<'_>,
    work: &mut [u8; dns::QUERY_MAX],
    servers: &[Ipv4Address],
    n: Option<u8>,
) -> Option<(Ipv4Address, u64)> {
    for &server in servers {
        let to = IpEndpoint::new(IpAddress::Ipv4(server), 53);
        for _ in 0..3 {
            let id = Instant::now().as_ticks() as u16;
            // The name is read anew for each query: the task keeps no copy.
            let len = match n {
                Some(n) => crate::clock::with_ntp_server(usize::from(n), |s| {
                    dns::query(id, core::str::from_utf8(s?).ok()?, work)
                }),
                None => dns::query(id, DEFAULT_SERVER, work),
            }?;
            if socket.send_to(&work[..len], to).await.is_err() {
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
    defmt::debug!("NTP: server {} does not resolve", n);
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
