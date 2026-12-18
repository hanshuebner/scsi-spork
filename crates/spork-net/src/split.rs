//! Received frames between the board's network stack and the host behind
//! a network device, which share the WiFi link's MAC address (NET-51).

const ETHERTYPE_IPV4: u16 = 0x0800;
const ETHERTYPE_ARP: u16 = 0x0806;
const ETHERTYPE_IPV6: u16 = 0x86DD;
const UDP: u8 = 17;
const DHCP_CLIENT_PORT: u16 = 68;

/// The board's addresses on the WiFi link.
#[derive(Clone, Copy, Debug, Default)]
pub struct Board<'a> {
    /// Its IPv4 address, `None` before DHCP gave one.
    pub ipv4: Option<[u8; 4]>,
    /// Its IPv6 addresses (the link-local one).
    pub ipv6: &'a [[u8; 16]],
    /// The multicast groups its stack joined (mDNS, solicited-node).
    pub groups: &'a [[u8; 6]],
}

/// Where a received frame goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Dest {
    Board,
    Host,
    Both,
    Neither,
}

impl Dest {
    fn of(board: bool, host: bool) -> Dest {
        match (board, host) {
            (true, true) => Dest::Both,
            (true, false) => Dest::Board,
            (false, true) => Dest::Host,
            (false, false) => Dest::Neither,
        }
    }

    pub fn board(self) -> bool {
        matches!(self, Dest::Board | Dest::Both)
    }

    pub fn host(self) -> bool {
        matches!(self, Dest::Host | Dest::Both)
    }
}

/// The IPv4 all-hosts group, which every host receives.
const ALL_HOSTS: [u8; 6] = [0x01, 0x00, 0x5e, 0x00, 0x00, 0x01];

fn be16(f: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*f.get(at)?, *f.get(at + 1)?]))
}

/// Where the frame `f`, received on the link whose MAC is `mac`, goes
/// (NET-51); `host_group` tells whether the host added a multicast address
/// (NET-22).
pub fn split(f: &[u8], mac: [u8; 6], board: &Board, host_group: impl Fn(&[u8; 6]) -> bool) -> Dest {
    let Some(dst) = f.get(..6).and_then(|d| <[u8; 6]>::try_from(d).ok()) else {
        return Dest::Neither;
    };
    if dst == [0xff; 6] {
        return Dest::Both;
    }
    if dst[0] & 1 != 0 {
        return Dest::of(
            board.groups.contains(&dst),
            dst == ALL_HOSTS || host_group(&dst),
        );
    }
    if dst != mac {
        return Dest::Neither;
    }
    let to_board = match be16(f, 12) {
        Some(ETHERTYPE_ARP) => match (f.get(38..42), board.ipv4) {
            (Some(target), Some(ip)) => target == ip,
            _ => false,
        },
        Some(ETHERTYPE_IPV4) => {
            let ihl = usize::from(f.get(14).map_or(5, |b| b & 0x0f)) * 4;
            if f.get(23) == Some(&UDP) && be16(f, 14 + ihl + 2) == Some(DHCP_CLIENT_PORT) {
                return Dest::Both;
            }
            match (f.get(30..34), board.ipv4) {
                (Some(d), Some(ip)) => d == ip,
                _ => false,
            }
        }
        Some(ETHERTYPE_IPV6) => f
            .get(38..54)
            .is_some_and(|d| board.ipv6.iter().any(|a| a[..] == *d)),
        _ => false,
    };
    if to_board { Dest::Board } else { Dest::Host }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: [u8; 6] = [0x00, 0x80, 0x19, 0x12, 0x34, 0x56];
    const BOARD_IP: [u8; 4] = [10, 99, 0, 4];
    const LL: [u8; 16] = [
        0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0x02, 0x80, 0x19, 0xff, 0xfe, 0x12, 0x34, 0x56,
    ];
    const GROUPS: [[u8; 6]; 1] = [[0x01, 0x00, 0x5e, 0x00, 0x00, 0xfb]];

    fn board() -> Board<'static> {
        Board {
            ipv4: Some(BOARD_IP),
            ipv6: core::slice::from_ref(&LL),
            groups: &GROUPS,
        }
    }

    fn eth(dst: [u8; 6], ty: u16, payload: &[u8]) -> heapless::Vec<u8, 128> {
        let mut f = heapless::Vec::new();
        f.extend_from_slice(&dst).unwrap();
        f.extend_from_slice(&[0x02, 0, 0, 0, 0, 1]).unwrap();
        f.extend_from_slice(&ty.to_be_bytes()).unwrap();
        f.extend_from_slice(payload).unwrap();
        f
    }

    fn arp(target: [u8; 4]) -> heapless::Vec<u8, 128> {
        let mut p = [0u8; 28];
        p[24..28].copy_from_slice(&target);
        eth(MAC, ETHERTYPE_ARP, &p)
    }

    fn ipv4(dst: [u8; 4], proto: u8, dport: u16) -> heapless::Vec<u8, 128> {
        let mut p = [0u8; 28];
        p[0] = 0x45;
        p[9] = proto;
        p[16..20].copy_from_slice(&dst);
        p[22..24].copy_from_slice(&dport.to_be_bytes());
        eth(MAC, ETHERTYPE_IPV4, &p)
    }

    fn none(_: &[u8; 6]) -> bool {
        false
    }

    #[test]
    fn net_51_arp_for_the_board_goes_to_the_board() {
        assert_eq!(split(&arp(BOARD_IP), MAC, &board(), none), Dest::Board);
        assert_eq!(
            split(&arp([10, 99, 0, 77]), MAC, &board(), none),
            Dest::Host
        );
    }

    #[test]
    fn net_51_ipv4_split_by_destination_address() {
        assert_eq!(
            split(&ipv4(BOARD_IP, 6, 80), MAC, &board(), none),
            Dest::Board
        );
        assert_eq!(
            split(&ipv4([10, 99, 0, 77], 6, 80), MAC, &board(), none),
            Dest::Host
        );
    }

    #[test]
    fn net_51_dhcp_answers_go_to_both() {
        assert_eq!(
            split(&ipv4([10, 99, 0, 77], UDP, 68), MAC, &board(), none),
            Dest::Both
        );
        let before = Board {
            ipv4: None,
            ..board()
        };
        assert_eq!(
            split(&ipv4([255; 4], UDP, 68), MAC, &before, none),
            Dest::Both
        );
        assert_eq!(
            split(&ipv4([10, 99, 0, 77], UDP, 69), MAC, &before, none),
            Dest::Host
        );
    }

    #[test]
    fn net_51_ipv6_to_the_link_local_address_goes_to_the_board() {
        let mut p = [0u8; 40];
        p[24..40].copy_from_slice(&LL);
        assert_eq!(
            split(&eth(MAC, ETHERTYPE_IPV6, &p), MAC, &board(), none),
            Dest::Board
        );
        p[39] ^= 1;
        assert_eq!(
            split(&eth(MAC, ETHERTYPE_IPV6, &p), MAC, &board(), none),
            Dest::Host
        );
    }

    #[test]
    fn net_51_broadcast_to_both_multicast_by_group() {
        assert_eq!(
            split(
                &arp([1, 2, 3, 4])
                    .iter()
                    .enumerate()
                    .map(|(i, &b)| if i < 6 { 0xff } else { b })
                    .collect::<heapless::Vec<u8, 128>>(),
                MAC,
                &board(),
                none
            ),
            Dest::Both
        );
        let mdns = eth(GROUPS[0], ETHERTYPE_IPV4, &[0; 28]);
        assert_eq!(split(&mdns, MAC, &board(), none), Dest::Board);
        assert_eq!(split(&mdns, MAC, &board(), |g| *g == GROUPS[0]), Dest::Both);
        let other = eth([0x09, 0, 0x07, 0xff, 0xff, 0xff], 0x809B, &[0; 28]);
        assert_eq!(split(&other, MAC, &board(), none), Dest::Neither);
        assert_eq!(split(&other, MAC, &board(), |_| true), Dest::Host);
        assert_eq!(
            split(
                &eth(ALL_HOSTS, ETHERTYPE_IPV4, &[0; 28]),
                MAC,
                &board(),
                none
            ),
            Dest::Host
        );
    }

    #[test]
    fn net_51_other_ethertypes_go_to_the_host() {
        assert_eq!(
            split(&eth(MAC, 0x809B, &[0; 28]), MAC, &board(), none),
            Dest::Host
        );
        assert_eq!(
            split(
                &eth([2, 0, 0, 0, 0, 9], 0x0800, &[0; 28]),
                MAC,
                &board(),
                none
            ),
            Dest::Neither
        );
    }
}
