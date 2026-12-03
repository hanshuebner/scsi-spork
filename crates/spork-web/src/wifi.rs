//! The security of a WiFi network from its scan result (WEB-155): the
//! information elements of the beacon name the key management, IEEE
//! 802.11-2020 9.4.2.24 (RSN element) and the WPA vendor element
//! (OUI 00:50:F2, type 1). The result of the start-up scan in a fixed
//! buffer (WEB-155a).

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

impl Security {
    const ALL: [Security; 7] = [
        Security::Open,
        Security::Wep,
        Security::Wpa,
        Security::Wpa2,
        Security::Wpa2Wpa3,
        Security::Wpa3,
        Security::Enterprise,
    ];

    /// The security [`Security::name`] names.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    fn index(self) -> u8 {
        Self::ALL.iter().position(|&s| s == self).unwrap_or(0) as u8
    }
}

/// One network of a scan result (WEB-155).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Net<'a> {
    pub ssid: &'a [u8],
    /// Signal strength in dBm.
    pub rssi: i8,
    pub channel: u8,
    /// The network asks for a password.
    pub protected: bool,
    pub security: Security,
}

/// Bytes of a record beside its name: length, signal, channel, flags.
const RECORD: usize = 4;
/// Flag bit of a protected network; the low bits hold the security.
const PROTECTED: u8 = 0x80;

/// The result of the start-up scan (WEB-155a) in `N` bytes: each
/// network once with its strongest signal, strongest first, as many as
/// fit. A record is the name's length, the name, the signal, the
/// channel and a flags byte.
pub struct BootScan<const N: usize> {
    buf: [u8; N],
    used: usize,
}

impl<const N: usize> Default for BootScan<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> BootScan<N> {
    pub const fn new() -> Self {
        Self {
            buf: [0; N],
            used: 0,
        }
    }

    /// The networks, strongest first.
    pub fn iter(&self) -> impl Iterator<Item = Net<'_>> {
        let mut at = 0;
        core::iter::from_fn(move || {
            if at >= self.used {
                return None;
            }
            let n = self.net_at(at);
            at += RECORD + n.ssid.len();
            Some(n)
        })
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.used == 0
    }

    fn net_at(&self, at: usize) -> Net<'_> {
        let len = usize::from(self.buf[at]);
        let r = &self.buf[at + 1..at + RECORD + len];
        let flags = r[len + 2];
        Net {
            ssid: &r[..len],
            rssi: r[len] as i8,
            channel: r[len + 1],
            protected: flags & PROTECTED != 0,
            security: Security::ALL
                .get(usize::from(flags & !PROTECTED))
                .copied()
                .unwrap_or(Security::Open),
        }
    }

    /// Offsets of the records.
    fn offsets(&self) -> impl Iterator<Item = usize> + '_ {
        let mut at = 0;
        core::iter::from_fn(move || {
            (at < self.used).then(|| {
                let here = at;
                at += RECORD + usize::from(self.buf[here]);
                here
            })
        })
    }

    fn remove_at(&mut self, at: usize) {
        let size = RECORD + usize::from(self.buf[at]);
        self.buf.copy_within(at + size..self.used, at);
        self.used -= size;
    }

    /// Adds a network the scan found. A name already listed keeps its
    /// stronger signal; a network that hides its name (empty or all
    /// zero bytes) is left out. When the buffer is full, weaker networks
    /// make room for a stronger one, and a weaker one is left out.
    pub fn add(&mut self, net: Net<'_>) {
        let ssid = &net.ssid[..net.ssid.len().min(32)];
        if ssid.iter().all(|&c| c == 0) {
            return;
        }
        let same = self.offsets().find(|&at| self.net_at(at).ssid == ssid);
        if let Some(at) = same {
            if self.net_at(at).rssi >= net.rssi {
                return;
            }
            self.remove_at(at);
        }
        let size = RECORD + ssid.len();
        if size > N {
            return;
        }
        // The weaker records follow the stronger ones; as many of them go
        // as the new one needs, or it stays out.
        let weaker = self.offsets().find(|&at| self.net_at(at).rssi < net.rssi);
        let at = weaker.unwrap_or(self.used);
        if at + size > N {
            return;
        }
        while self.used + size > N {
            let last = self.offsets().last().unwrap_or(0);
            self.used = last;
        }
        self.buf.copy_within(at..self.used, at + size);
        self.buf[at] = ssid.len() as u8;
        self.buf[at + 1..at + 1 + ssid.len()].copy_from_slice(ssid);
        let r = at + 1 + ssid.len();
        self.buf[r] = net.rssi as u8;
        self.buf[r + 1] = net.channel;
        self.buf[r + 2] = net.security.index() | if net.protected { PROTECTED } else { 0 };
        self.used += size;
    }

    /// `{"networks":[{"ssid","rssi","ch","protected","security"}],"boot":true}`
    /// for `GET /api/wifi/scan` (WEB-155a), in at most `max` bytes: the
    /// weakest networks stay out when the text would not fit.
    pub fn write_json(&self, w: &mut impl core::fmt::Write, max: usize) {
        /// Longest entry: a name of 32 characters each escaped as
        /// `\u00XX`, and the other members.
        const ENTRY: usize = 6 * 32 + 96;
        let _ = w.write_str("{\"networks\":[");
        let fit = max.saturating_sub(32) / ENTRY;
        for (i, n) in self.iter().take(fit).enumerate() {
            let _ = w.write_str(if i == 0 { "{\"ssid\":" } else { ",{\"ssid\":" });
            crate::json::string(w, n.ssid);
            let _ = write!(
                w,
                ",\"rssi\":{},\"ch\":{},\"protected\":{},\"security\":\"{}\"}}",
                n.rssi,
                n.channel,
                n.protected,
                n.security.name()
            );
        }
        let _ = w.write_str("],\"boot\":true}");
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

    fn net(ssid: &[u8], rssi: i8) -> Net<'_> {
        Net {
            ssid,
            rssi,
            channel: 6,
            protected: true,
            security: Security::Wpa2Wpa3,
        }
    }

    fn names<const N: usize>(s: &BootScan<N>) -> Vec<(Vec<u8>, i8)> {
        s.iter().map(|n| (n.ssid.to_vec(), n.rssi)).collect()
    }

    #[test]
    fn web_155a_strongest_first_each_name_once() {
        let mut s = BootScan::<1024>::new();
        s.add(net(b"b", -70));
        s.add(net(b"a", -50));
        s.add(net(b"c", -80));
        s.add(net(b"b", -60));
        s.add(net(b"a", -90));
        s.add(net(b"", -10));
        s.add(net(&[0, 0, 0], -10));
        assert_eq!(
            names(&s),
            [
                (b"a".to_vec(), -50),
                (b"b".to_vec(), -60),
                (b"c".to_vec(), -80)
            ]
        );
        let n = s.iter().next().unwrap();
        assert_eq!(
            (n.channel, n.protected, n.security),
            (6, true, Security::Wpa2Wpa3)
        );
        let open = Net {
            ssid: b"o",
            rssi: -40,
            channel: 11,
            protected: false,
            security: Security::Open,
        };
        s.add(open);
        assert_eq!(s.iter().next(), Some(open));
        assert_eq!(s.len(), 4);
    }

    #[test]
    fn web_155a_full_buffer_keeps_the_strongest() {
        // Records of 4 + 8 bytes: four fit in 50 bytes.
        let mut s = BootScan::<50>::new();
        for (i, rssi) in [-60, -50, -70, -40].into_iter().enumerate() {
            s.add(net(std::format!("network{i}").as_bytes(), rssi));
        }
        assert_eq!(s.len(), 4);
        s.add(net(b"network4", -80));
        assert_eq!(s.len(), 4);
        assert!(s.iter().all(|n| n.ssid != b"network4"));
        s.add(net(b"network5", -45));
        let r: Vec<i8> = s.iter().map(|n| n.rssi).collect();
        assert_eq!(r, [-40, -45, -50, -60]);
        // A long name that fits only in place of stronger ones stays out;
        // a stronger one pushes out as many weaker ones as it needs.
        s.add(net(&[b'x'; 32], -55));
        let r: Vec<i8> = s.iter().map(|n| n.rssi).collect();
        assert_eq!(r, [-40, -45, -50, -60]);
        s.add(net(&[b'x'; 32], -42));
        let r: Vec<i8> = s.iter().map(|n| n.rssi).collect();
        assert_eq!(r, [-40, -42]);
        assert!(s.used <= 50);
    }

    #[test]
    fn web_155a_json_carries_the_boot_flag() {
        let mut s = BootScan::<64>::new();
        let mut out = std::string::String::new();
        s.write_json(&mut out, 1000);
        assert_eq!(out, r#"{"networks":[],"boot":true}"#);
        s.add(net(b"q\"x", -51));
        out.clear();
        s.write_json(&mut out, 1000);
        assert_eq!(
            out,
            r#"{"networks":[{"ssid":"q\"x","rssi":-51,"ch":6,"protected":true,"security":"wpa3-wpa2"}],"boot":true}"#
        );
        // The weakest stay out of a text that would not fit; the longest
        // entry fits its budget.
        let mut s = BootScan::<1024>::new();
        for i in 0..200u8 {
            s.add(net(&[1, i], -30 - (i / 4) as i8));
        }
        out.clear();
        s.write_json(&mut out, 2048);
        assert!(out.len() <= 2048, "{}", out.len());
        assert!(out.ends_with("],\"boot\":true}"));
        assert!(out.matches("\"ssid\"").count() >= 6);
        let long = Net {
            ssid: &[1; 32],
            ..net(b"", -30)
        };
        let mut one = BootScan::<64>::new();
        one.add(long);
        out.clear();
        one.write_json(&mut out, 1000);
        assert!(out.len() <= 6 * 32 + 96 + 32, "{}", out.len());
        assert_eq!(Security::from_name("wpa3-wpa2"), Some(Security::Wpa2Wpa3));
        assert_eq!(Security::from_name("x"), None);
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
