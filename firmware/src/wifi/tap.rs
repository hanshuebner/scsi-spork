//! Core 1: between the CYW43439's driver and the board's network stack
//! while a network device is served (NET-51). Each received frame goes to
//! the stack, to the device's receive ring, or to both; the frames the
//! host sent go to the chip between the stack's own.

use core::sync::atomic::Ordering;
use core::task::Context;

use embassy_net::driver::{Capabilities, Driver, HardwareAddress, LinkState, RxToken, TxToken};
use spork_net::split::{Board, split};

use crate::netdev;

/// Longest frame the stack takes: the chip's MTU.
const FRAME: usize = 1514;

/// The driver `D` with the network device's frames taken out and put in.
pub struct Tap<D: Driver> {
    inner: D,
    mac: [u8; 6],
    ipv6: [[u8; 16]; 1],
    groups: [[u8; 6]; 3],
    /// A frame for the stack, copied out of the driver's token.
    frame: [u8; FRAME],
}

impl<D: Driver> Tap<D> {
    /// `groups`: the multicast groups the stack joined.
    pub fn new(inner: D, mac: [u8; 6], ipv6: [u8; 16], groups: [[u8; 6]; 3]) -> Self {
        Tap {
            inner,
            mac,
            ipv6: [ipv6],
            groups,
            frame: [0; FRAME],
        }
    }
}

/// Moves the host's frames to the chip while it takes them.
fn send_host<D: Driver>(inner: &mut D, cx: &mut Context, rings: &netdev::Rings) {
    netdev::TX_WAKER.register(cx.waker());
    while let Some(f) = rings.tx.front() {
        let Some(t) = inner.transmit(cx) else { return };
        t.consume(f.len(), |b| b.copy_from_slice(f));
        rings.tx.pop();
    }
}

/// A received frame: the driver's own, or a copy.
pub enum Rx<'a, R> {
    Inner(R),
    Copy(&'a mut [u8]),
}

impl<R: RxToken> RxToken for Rx<'_, R> {
    fn consume<T, F: FnOnce(&mut [u8]) -> T>(self, f: F) -> T {
        match self {
            Rx::Inner(r) => r.consume(f),
            Rx::Copy(b) => f(b),
        }
    }
}

impl<D: Driver> Driver for Tap<D> {
    type RxToken<'a>
        = Rx<'a, D::RxToken<'a>>
    where
        Self: 'a;
    type TxToken<'a>
        = D::TxToken<'a>
    where
        Self: 'a;

    fn receive(&mut self, cx: &mut Context) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let Tap {
            inner,
            mac,
            ipv6,
            groups,
            frame,
        } = self;
        let Some(rings) = netdev::rings() else {
            return inner.receive(cx).map(|(r, t)| (Rx::Inner(r), t));
        };
        send_host(inner, cx, rings);
        let (rx, tx) = inner.receive(cx)?;
        let address = super::link::ADDRESS.load(Ordering::Relaxed);
        let board = Board {
            ipv4: (address != 0).then(|| address.to_be_bytes()),
            ipv6: &ipv6[..],
            groups: &groups[..],
        };
        let len = rx.consume(|f| {
            let d = split(f, *mac, &board, netdev::host_group);
            if d.host() {
                let _ = rings.rx.push_received(f);
            }
            if d.board() && f.len() <= FRAME {
                frame[..f.len()].copy_from_slice(f);
                Some(f.len())
            } else {
                None
            }
        });
        match len {
            Some(n) => Some((Rx::Copy(&mut frame[..n]), tx)),
            None => {
                // Not the stack's: the runner polls again for the next.
                cx.waker().wake_by_ref();
                None
            }
        }
    }

    fn transmit(&mut self, cx: &mut Context) -> Option<Self::TxToken<'_>> {
        if let Some(rings) = netdev::rings() {
            send_host(&mut self.inner, cx, rings);
        }
        self.inner.transmit(cx)
    }

    fn link_state(&mut self, cx: &mut Context) -> LinkState {
        self.inner.link_state(cx)
    }

    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn hardware_address(&self) -> HardwareAddress {
        self.inner.hardware_address()
    }
}
