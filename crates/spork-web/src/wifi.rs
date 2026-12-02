//! The security of a WiFi network from its scan result (WEB-155): the
//! information elements of the beacon name the key management, IEEE
//! 802.11-2020 9.4.2.24 (RSN element) and the WPA vendor element
//! (OUI 00:50:F2, type 1).

/// Bits of [`ie_summary`].
pub const WPA: u8 = 1 << 0;
/// RSN element with pre-shared key management (AKM 2 or 6).
pub const RSN_PSK: u8 = 1 << 1;
/// RSN element with SAE (AKM 8 or 24): WPA3 personal.
pub const RSN_SAE: u8 = 1 << 2;
/// RSN element with 802.1X key management: enterprise networks.
pub const RSN_8021X: u8 = 1 << 3;
/// An RSN element of any key management.
pub const RSN: u8 = 1 << 4;

const IE_RSN: u8 = 48;
const IE_VENDOR: u8 = 221;
const OUI_IEEE: [u8; 3] = [0x00, 0x0f, 0xac];
const OUI_MS_WPA: [u8; 4] = [0x00, 0x50, 0xf2, 0x01];

/// Sums up the information elements `ies` of a scan result in one byte
/// of the flags above. A truncated element ends the walk.
pub fn ie_summary(mut ies: &[u8]) -> u8 {
    let mut flags = 0;
    while let [id, len, rest @ ..] = ies {
        let len = usize::from(*len);
        let Some(body) = rest.get(..len) else {
            break;
        };
        match *id {
            IE_RSN => flags |= RSN | rsn_akms(body),
            IE_VENDOR if body.starts_with(&OUI_MS_WPA) => flags |= WPA,
            _ => {}
        }
        ies = &rest[len..];
    }
    flags
}

/// The key management flags of an RSN element body: version, group
/// cipher, the pairwise cipher list and the AKM list.
fn rsn_akms(body: &[u8]) -> u8 {
    let list = |b: &[u8]| -> Option<(usize, usize)> {
        let n = usize::from(u16::from_le_bytes([*b.first()?, *b.get(1)?]));
        Some((n, 2 + 4 * n))
    };
    let Some(after_group) = body.get(6..) else {
        return 0;
    };
    let Some((_, skip)) = list(after_group) else {
        return 0;
    };
    let Some(akm) = after_group.get(skip..) else {
        return 0;
    };
    let Some((n, _)) = list(akm) else {
        return 0;
    };
    let mut flags = 0;
    for suite in akm[2..].chunks_exact(4).take(n) {
        if suite[..3] != OUI_IEEE {
            continue;
        }
        flags |= match suite[3] {
            2 | 6 => RSN_PSK,
            8 | 24 => RSN_SAE,
            1 | 3 | 5 | 11 | 12 => RSN_8021X,
            _ => 0,
        };
    }
    flags
}

/// The security of a network, as the Board tab names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Open,
    Wep,
    Wpa,
    Wpa2,
    /// WPA2 and WPA3 (transition mode).
    Wpa2Wpa3,
    Wpa3,
    Enterprise,
}

impl Security {
    /// From the summary of [`ie_summary`] and the privacy bit of the
    /// capability field.
    pub fn of(summary: u8, privacy: bool) -> Self {
        let psk = summary & RSN_PSK != 0;
        let sae = summary & RSN_SAE != 0;
        if summary & RSN != 0 {
            return match (psk, sae) {
                (true, true) => Security::Wpa2Wpa3,
                (false, true) => Security::Wpa3,
                (true, false) => Security::Wpa2,
                (false, false) if summary & RSN_8021X != 0 => Security::Enterprise,
                (false, false) => Security::Wpa2,
            };
        }
        if summary & WPA != 0 {
            Security::Wpa
        } else if privacy {
            Security::Wep
        } else {
            Security::Open
        }
    }

    /// The name in the API and on the page.
    pub fn name(self) -> &'static str {
        match self {
            Security::Open => "open",
            Security::Wep => "wep",
            Security::Wpa => "wpa",
            Security::Wpa2 => "wpa2",
            Security::Wpa2Wpa3 => "wpa3-wpa2",
            Security::Wpa3 => "wpa3",
            Security::Enterprise => "enterprise",
        }
    }
}

/// Why `passphrase` cannot join a protected network (NET-6), `None`
/// when it can: empty (an open network), 8 to 63 characters, or a
/// 64-digit hexadecimal key.
pub fn passphrase_problem(passphrase: &[u8]) -> Option<&'static str> {
    match passphrase.len() {
        0 | 8..=63 => None,
        64 if passphrase.iter().all(u8::is_ascii_hexdigit) => None,
        64 => Some("a 64-character password must be a hexadecimal key"),
        _ => Some("the password must have 8 to 63 characters"),
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    fn rsn(akms: &[u8]) -> Vec<u8> {
        let mut b = std::vec![1, 0, 0x00, 0x0f, 0xac, 4, 1, 0, 0x00, 0x0f, 0xac, 4];
        b.extend_from_slice(&(akms.len() as u16).to_le_bytes());
        for &a in akms {
            b.extend_from_slice(&[0x00, 0x0f, 0xac, a]);
        }
        b.extend_from_slice(&[0x0c, 0x00]);
        let mut ie = std::vec![IE_RSN, b.len() as u8];
        ie.extend(b);
        ie
    }

    fn beacon(extra: &[&[u8]]) -> Vec<u8> {
        // SSID "lab", rates, DS parameter set, then the given elements.
        let mut v = std::vec![0, 3, b'l', b'a', b'b', 1, 2, 0x82, 0x84, 3, 1, 6];
        for e in extra {
            v.extend_from_slice(e);
        }
        v
    }

    #[test]
    fn web_155_security_from_the_elements() {
        let wpa = [IE_VENDOR, 6, 0x00, 0x50, 0xf2, 0x01, 1, 0];
        let wmm = [IE_VENDOR, 7, 0x00, 0x50, 0xf2, 0x02, 0, 1, 0];
        let cases: [(Vec<u8>, bool, Security); 8] = [
            (beacon(&[]), false, Security::Open),
            (beacon(&[]), true, Security::Wep),
            (beacon(&[&wpa]), true, Security::Wpa),
            (beacon(&[&rsn(&[2])]), true, Security::Wpa2),
            (beacon(&[&wpa, &rsn(&[2])]), true, Security::Wpa2),
            (beacon(&[&rsn(&[8])]), true, Security::Wpa3),
            (beacon(&[&rsn(&[2, 8]), &wmm]), true, Security::Wpa2Wpa3),
            (beacon(&[&rsn(&[1])]), true, Security::Enterprise),
        ];
        for (ies, privacy, want) in cases {
            assert_eq!(Security::of(ie_summary(&ies), privacy), want, "{ies:02x?}");
        }
    }

    #[test]
    fn web_155_broken_elements_end_the_walk() {
        let mut ies = beacon(&[&rsn(&[2])]);
        ies.truncate(ies.len() - 3);
        assert_eq!(ie_summary(&ies), 0);
        // An RSN element too short for its AKM list counts as RSN only.
        assert_eq!(ie_summary(&[IE_RSN, 4, 1, 0, 0x00, 0x0f]), RSN);
        assert_eq!(
            ie_summary(&[IE_RSN, 12, 1, 0, 0, 0x0f, 0xac, 4, 9, 0, 0, 0, 0, 0]),
            RSN
        );
        assert_eq!(ie_summary(&[]), 0);
        assert_eq!(ie_summary(&[48]), 0);
    }

    #[test]
    fn net_6_passphrase_lengths() {
        assert_eq!(passphrase_problem(b""), None);
        assert_eq!(passphrase_problem(b"12345678"), None);
        assert_eq!(passphrase_problem(&[b'a'; 63]), None);
        assert_eq!(passphrase_problem(&[b'f'; 64]), None);
        assert!(passphrase_problem(b"1234567").is_some());
        assert!(passphrase_problem(&[b'g'; 64]).is_some());
        assert!(passphrase_problem(&[b'a'; 65]).is_some());
    }
}
