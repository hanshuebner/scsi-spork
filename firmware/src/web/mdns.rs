//! mDNS responder on the USB link.
//!
//! Answers A queries for `spork.local` and the unique `spork-XXXX.local`,
//! and DNS-SD queries for an `_http._tcp` service on port 80. Each answered
//! query is counted and logged. The records are announced unsolicited at
//! start and whenever [`ANNOUNCE`] is signalled (the link came up), so a
//! computer that plugs the device in again resolves the names at once.

use core::sync::atomic::Ordering;

use edge_mdns::buf::VecBufAccess;
use edge_mdns::domain::base::Ttl;
use edge_mdns::host::{Host, Service, ServiceAnswers};
use edge_mdns::io::{IPV6_DEFAULT_SOCKET, Mdns};
use edge_mdns::{
    Continuation, HostAnswersMdnsHandler, MdnsError, MdnsHandler, MdnsRequest, MdnsResponse,
    NoHostAnswers,
};
use edge_nal::UdpSplit;
use edge_nal_embassy::{Udp, UdpBuffers};
use embassy_net::Stack;
use embassy_sync::blocking_mutex::raw::{CriticalSectionRawMutex, NoopRawMutex};
use embassy_sync::signal::Signal;
#[cfg(feature = "rp2350")]
use static_cell::StaticCell;

use super::Identity;
use super::net::MDNS_ANSWERS;
use crate::{say, say_debug};

/// Sends the unsolicited announcement of the records.
pub static ANNOUNCE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// The UDP socket's and the responder's buffers: static on the RP2350,
/// in the region of BCF-48 on the RP2040 and for the WiFi link.
pub struct Buffers {
    pub(crate) udp: UdpBuffers<1, PACKET, PACKET, 4>,
    pub(crate) recv: VecBufAccess<NoopRawMutex, MESSAGE>,
    pub(crate) send: VecBufAccess<NoopRawMutex, MESSAGE>,
}

/// The largest mDNS packet handled. On the RP2040 the WiFi region is
/// full, and the NTP client (PLT-192) takes what the smaller buffers
/// leave: our answers are a few hundred bytes; a query longer than this
/// (a long known-answer list) goes unanswered.
#[cfg(feature = "rp2040")]
const PACKET: usize = 1100;
#[cfg(not(feature = "rp2040"))]
const PACKET: usize = 1472;
const MESSAGE: usize = PACKET + 28;

impl Buffers {
    pub fn new() -> Self {
        Buffers {
            udp: UdpBuffers::new(),
            recv: VecBufAccess::new(),
            send: VecBufAccess::new(),
        }
    }
}

/// Seeded from the chip ID; mDNS uses it only to spread its reply delays.
pub(crate) struct XorShift(pub(crate) u64);

impl rand_core::TryRng for XorShift {
    type Error = core::convert::Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        Ok(self.try_next_u64()? as u32)
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        Ok(x)
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
        for chunk in dst.chunks_mut(8) {
            let v = self.try_next_u64()?.to_le_bytes();
            chunk.copy_from_slice(&v[..chunk.len()]);
        }
        Ok(())
    }
}

/// Counts and logs the queries the inner handler answers.
pub(crate) struct Logged<H>(pub(crate) H);

impl<H: MdnsHandler> Logged<H> {
    fn note(request: &MdnsRequest<'_>, response: &MdnsResponse<'_>) {
        if let MdnsRequest::Request {
            legacy, multicast, ..
        } = request
            && !matches!(response, MdnsResponse::None)
        {
            let n = MDNS_ANSWERS.fetch_add(1, Ordering::Relaxed) + 1;
            say_debug!(
                "mDNS: answered query #{} ({}{})",
                n,
                if *multicast { "multicast" } else { "unicast" },
                if *legacy { ", legacy port" } else { "" }
            );
        }
    }
}

impl<H: MdnsHandler> MdnsHandler for Logged<H> {
    fn handle<'a>(
        &mut self,
        request: MdnsRequest<'_>,
        response_buf: &'a mut [u8],
    ) -> Result<MdnsResponse<'a>, MdnsError> {
        let r = self.0.handle(request.clone(), response_buf)?;
        Self::note(&request, &r);
        Ok(r)
    }

    fn handle_part<'a>(
        &mut self,
        request: MdnsRequest<'_>,
        current: Continuation,
        response_buf: &'a mut [u8],
    ) -> Result<MdnsResponse<'a>, MdnsError> {
        let r = self.0.handle_part(request.clone(), current, response_buf)?;
        if current == Continuation::FIRST {
            Self::note(&request, &r);
        }
        Ok(r)
    }
}

#[cfg(feature = "rp2350")]
#[embassy_executor::task]
pub async fn mdns_task(stack: Stack<'static>, id: &'static Identity) -> ! {
    static BUFFERS: StaticCell<Buffers> = StaticCell::new();
    run(stack, id, BUFFERS.init(Buffers::new())).await
}

/// The responder on the USB link at the device's fixed address.
pub async fn run(stack: Stack<'static>, id: &'static Identity, b: &'static Buffers) -> ! {
    let udp = Udp::new(stack, &b.udp);
    let mut socket = edge_mdns::io::bind(&udp, IPV6_DEFAULT_SOCKET, Some(id.device_ip), Some(0))
        .await
        .unwrap();
    let (recv, send) = socket.split();

    let ttl = Ttl::from_secs(60);
    let host = Host {
        hostname: id.hostname,
        ipv4: id.device_ip,
        ipv6: id.device_ip6,
        ttl,
    };
    let unique = Host {
        hostname: id.unique_name.as_str(),
        ipv4: id.device_ip,
        ipv6: id.device_ip6,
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

    let mdns = Mdns::<_, _, _, _, _, CriticalSectionRawMutex>::new(
        Some(id.device_ip),
        Some(0),
        recv,
        send,
        &b.recv,
        &b.send,
        XorShift(id.chip_id | 1),
        &ANNOUNCE,
    );

    say!(
        "mDNS responder for {}.local and {}.local",
        id.hostname,
        id.unique_name.as_str()
    );
    loop {
        if let Err(e) = mdns
            .run(Logged(HostAnswersMdnsHandler::new(&answers)))
            .await
        {
            say!("mDNS: error {:?}, restarting", e);
            embassy_time::Timer::after_secs(1).await;
        }
    }
}
