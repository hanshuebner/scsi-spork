//! mDNS responder on the WiFi link (WEB-40, WEB-41, WEB-44): A and AAAA
//! answers for `<hostname>.local` and the unique `spork-XXXX.local`, and
//! DNS-SD for `_http._tcp` on port 80. It starts once the interface has an
//! IPv4 address and starts again when the address changes; each start
//! announces the records at once, after 1 s and after 3 s (RFC 6762 8.3).

use core::net::{Ipv4Addr, Ipv6Addr};

use edge_mdns::buf::VecBufAccess;
use edge_mdns::domain::base::Ttl;
use edge_mdns::host::{Host, Service, ServiceAnswers};
use edge_mdns::io::{IPV6_DEFAULT_SOCKET, Mdns};
use edge_mdns::{HostAnswersMdnsHandler, NoHostAnswers};
use edge_nal::UdpSplit;
use edge_nal_embassy::{Udp, UdpBuffers};
use embassy_futures::select::{Either3, select3};
use embassy_net::Stack;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::Timer;

use super::radio::Settings;
use super::region::Region;
use crate::say;
use crate::web::Identity;
use crate::web::mdns::{Logged, XorShift};

/// The UDP socket's and the responder's buffers, in the WiFi region.
pub struct Buffers {
    udp: UdpBuffers<1, 1472, 1472, 4>,
    recv: VecBufAccess<NoopRawMutex, 1500>,
    send: VecBufAccess<NoopRawMutex, 1500>,
}

impl Buffers {
    pub fn take(region: &mut Region) -> &'static mut Self {
        region.take(|| Buffers {
            udp: UdpBuffers::new(),
            recv: VecBufAccess::new(),
            send: VecBufAccess::new(),
        })
    }
}

fn address(stack: Stack<'_>) -> Option<Ipv4Addr> {
    stack.config_v4().map(|c| c.address.address())
}

pub async fn run(
    stack: Stack<'static>,
    id: &'static Identity,
    s: &'static Settings,
    ip6: Ipv6Addr,
    b: &'static mut Buffers,
) -> ! {
    let udp = Udp::new(stack, &b.udp);
    loop {
        let ip = loop {
            if let Some(ip) = address(stack) {
                break ip;
            }
            Timer::after_millis(500).await;
        };
        let mut socket =
            match edge_mdns::io::bind(&udp, IPV6_DEFAULT_SOCKET, Some(ip), Some(0)).await {
                Ok(socket) => socket,
                Err(e) => {
                    say!("mDNS on WiFi: bind failed: {:?}", e);
                    Timer::after_secs(1).await;
                    continue;
                }
            };
        let (recv, send) = socket.split();
        let ttl = Ttl::from_secs(60);
        let host = Host {
            hostname: s.hostname.as_str(),
            ipv4: ip,
            ipv6: ip6,
            ttl,
        };
        let unique = Host {
            hostname: id.unique_name.as_str(),
            ipv4: ip,
            ipv6: ip6,
            ttl,
        };
        let service = Service {
            name: id.unique_name.as_str(),
            priority: 1,
            weight: 5,
            service: "_http",
            protocol: "_tcp",
            port: 80,
            service_subtypes: &[],
            txt_kvs: &[("path", "/")],
        };
        let service_answers = ServiceAnswers::new(&unique, &service);
        let answers = NoHostAnswers.chain(&host).chain(&service_answers);
        let signal = Signal::<NoopRawMutex, ()>::new();
        let mdns = Mdns::<_, _, _, _, _, NoopRawMutex>::new(
            Some(ip),
            Some(0),
            recv,
            send,
            &b.recv,
            &b.send,
            XorShift(id.chip_id | 2),
            &signal,
        );
        say!(
            "mDNS on WiFi: {}.local and {}.local at {}",
            s.hostname.as_str(),
            id.unique_name.as_str(),
            ip
        );
        let changed = async {
            while address(stack) == Some(ip) {
                Timer::after_millis(500).await;
            }
        };
        let announce = async {
            for wait in [1, 2] {
                Timer::after_secs(wait).await;
                signal.signal(());
            }
            core::future::pending::<()>().await
        };
        let run = mdns.run(Logged(HostAnswersMdnsHandler::new(&answers)));
        match select3(run, changed, announce).await {
            Either3::First(Err(e)) => {
                say!("mDNS on WiFi: error {:?}, restarting", e);
                Timer::after_secs(1).await;
            }
            Either3::Second(()) => say!("mDNS on WiFi: address changed, restarting"),
            _ => {}
        }
    }
}
