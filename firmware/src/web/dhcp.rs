//! DHCP server on the USB link.
//!
//! Hands the computer one address from a small range starting at the host
//! address, with a subnet mask and no router or DNS server, so the
//! computer keeps its default route and name resolution on its other
//! interfaces. Every reply is logged.

use core::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use core::sync::atomic::Ordering;

use edge_dhcp::server::{Server, ServerOptions};
use edge_dhcp::{DhcpOption, MessageType, Options, Packet};
use edge_nal::{UdpBind, UdpReceive, UdpSend};
use edge_nal_embassy::{Udp, UdpBuffers};
use embassy_net::Stack;
#[cfg(feature = "rp2350")]
use static_cell::StaticCell;

use super::Identity;
use super::net::DHCP_LEASED;
use crate::say;

const SERVER_PORT: u16 = 67;
const CLIENT_PORT: u16 = 68;
const LEASE_SECS: u32 = 3600;

fn message_name(t: MessageType) -> &'static str {
    match t {
        MessageType::Discover => "DISCOVER",
        MessageType::Offer => "OFFER",
        MessageType::Request => "REQUEST",
        MessageType::Decline => "DECLINE",
        MessageType::Ack => "ACK",
        MessageType::Nak => "NAK",
        MessageType::Release => "RELEASE",
        MessageType::Inform => "INFORM",
    }
}

fn message_type(p: &Packet) -> Option<MessageType> {
    p.options.iter().find_map(|o| match o {
        DhcpOption::MessageType(t) => Some(t),
        _ => None,
    })
}

/// The UDP socket's buffers: static on the RP2350, in the region of
/// BCF-48 on the RP2040.
pub type Buffers = UdpBuffers<1, 1024, 1024, 2>;

#[cfg(feature = "rp2350")]
#[embassy_executor::task]
pub async fn dhcp_task(stack: Stack<'static>, id: &'static Identity) -> ! {
    static BUFFERS: StaticCell<Buffers> = StaticCell::new();
    run(stack, id, BUFFERS.init(UdpBuffers::new())).await
}

/// The server on the USB link.
pub async fn run(stack: Stack<'static>, id: &'static Identity, b: &'static Buffers) -> ! {
    let udp = Udp::new(stack, b);
    let mut socket = udp
        .bind(SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::UNSPECIFIED,
            SERVER_PORT,
        )))
        .await
        .unwrap();

    let mut server = Server::<_, 4>::new_with_et(id.device_ip);
    let o = id.host_ip.octets();
    server.range_start = id.host_ip;
    server.range_end = Ipv4Addr::new(o[0], o[1], o[2], o[3] + 7);
    let mut options = ServerOptions::new(id.device_ip, None);
    options.lease_duration_secs = LEASE_SECS;

    say!(
        "DHCP server on {}, range {} - {}",
        id.device_ip,
        server.range_start,
        server.range_end
    );

    let mut buf = [0u8; 768];
    let mut out = [0u8; 768];
    loop {
        let (len, _remote) = match socket.receive(&mut buf).await {
            Ok(r) => r,
            Err(_) => continue,
        };
        let request = match Packet::decode(&buf[..len]) {
            Ok(r) => r,
            Err(_) => {
                say!("DHCP: undecodable packet of {} bytes", len);
                continue;
            }
        };
        let mac = &request.chaddr;
        let req_type = message_type(&request).map(message_name).unwrap_or("?");

        let mut opt_buf = Options::buf();
        let Some(reply) = server.handle_request(&mut opt_buf, &options, &request) else {
            say!(
                "DHCP: {} from {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, no reply",
                req_type,
                mac[0],
                mac[1],
                mac[2],
                mac[3],
                mac[4],
                mac[5]
            );
            continue;
        };
        let reply_type = message_type(&reply).map(message_name).unwrap_or("?");
        let yiaddr = reply.yiaddr;

        let dest = if !request.ciaddr.is_unspecified() && !request.broadcast {
            request.ciaddr
        } else {
            Ipv4Addr::BROADCAST
        };
        let data = match reply.encode(&mut out) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let sent = socket
            .send(SocketAddr::V4(SocketAddrV4::new(dest, CLIENT_PORT)), data)
            .await;
        if reply_type == "ACK"
            && DHCP_LEASED.swap(u32::from(yiaddr), Ordering::Relaxed) != u32::from(yiaddr)
        {
            super::note(format_args!("USB link: computer at {yiaddr}"));
            super::net::announce_urls(id);
        }
        say!(
            "DHCP: {} from {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} -> {} {} to {}{}",
            req_type,
            mac[0],
            mac[1],
            mac[2],
            mac[3],
            mac[4],
            mac[5],
            reply_type,
            yiaddr,
            dest,
            if sent.is_ok() { "" } else { " (send failed)" }
        );
    }
}
