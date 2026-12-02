//! Addresses of the device's network links.

use core::net::Ipv6Addr;

/// fe80::/64 address with the modified EUI-64 interface ID of `mac`
/// (WEB-44, RFC 4291 appendix A).
pub fn link_local(m: [u8; 6]) -> Ipv6Addr {
    Ipv6Addr::new(
        0xfe80,
        0,
        0,
        0,
        u16::from_be_bytes([m[0] ^ 0x02, m[1]]),
        u16::from_be_bytes([m[2], 0xff]),
        u16::from_be_bytes([0xfe, m[3]]),
        u16::from_be_bytes([m[4], m[5]]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_44_link_local_from_the_mac() {
        assert_eq!(
            link_local([0x28, 0xcd, 0xc1, 0x0a, 0x0b, 0x0c]),
            "fe80::2acd:c1ff:fe0a:b0c".parse::<Ipv6Addr>().unwrap()
        );
        // The universal/local bit flips.
        assert_eq!(
            link_local([0x02, 0x01, 0, 0, 0, 1]),
            "fe80::1:ff:fe00:1".parse::<Ipv6Addr>().unwrap()
        );
    }
}
