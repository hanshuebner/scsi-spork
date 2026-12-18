//! Networks a scan found, as the WiFi vendor commands report them
//! (NET-30, NET-34, NET-35).

/// Bytes of one encoded entry (NET-30).
pub const ENTRY_BYTES: usize = 74;

/// Entries the list keeps (NET-34).
pub const MAX_ENTRIES: usize = 10;

/// One network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub ssid: [u8; 32],
    pub ssid_len: u8,
    pub bssid: [u8; 6],
    /// Signal strength in dBm.
    pub rssi: i8,
    pub channel: u8,
    /// The network uses authentication.
    pub auth: bool,
}

impl Entry {
    pub fn new(ssid: &[u8], bssid: [u8; 6], rssi: i8, channel: u8, auth: bool) -> Self {
        let mut e = Entry {
            bssid,
            rssi,
            channel,
            auth,
            ..Entry::default()
        };
        let n = ssid.len().min(32);
        e.ssid[..n].copy_from_slice(&ssid[..n]);
        e.ssid_len = n as u8;
        e
    }

    pub fn ssid(&self) -> &[u8] {
        &self.ssid[..usize::from(self.ssid_len)]
    }

    /// The packed structure of NET-30: SSID in 64 bytes, NUL-terminated,
    /// BSSID, RSSI, channel, flags (bit 0: authentication), a pad byte.
    pub fn encode(&self) -> [u8; ENTRY_BYTES] {
        let mut out = [0u8; ENTRY_BYTES];
        out[..usize::from(self.ssid_len)].copy_from_slice(self.ssid());
        out[64..70].copy_from_slice(&self.bssid);
        out[70] = self.rssi as u8;
        out[71] = self.channel;
        out[72] = u8::from(self.auth);
        out
    }
}

/// The list of NET-34.
#[derive(Clone, Debug, Default)]
pub struct ScanList {
    entries: heapless::Vec<Entry, MAX_ENTRIES>,
}

impl ScanList {
    pub const fn new() -> Self {
        ScanList {
            entries: heapless::Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Adds a scan result (NET-34): an empty SSID is ignored; the same SSID
    /// keeps one entry, with channel and RSSI of the strongest result, the
    /// BSSID of the latest and the authentication flag of any; a full list
    /// takes a stronger network in RSSI order and drops the weakest.
    pub fn add(&mut self, r: Entry) {
        if r.ssid_len == 0 {
            return;
        }
        if let Some(e) = self.entries.iter_mut().find(|e| e.ssid() == r.ssid()) {
            if r.rssi > e.rssi {
                e.rssi = r.rssi;
                e.channel = r.channel;
            }
            e.bssid = r.bssid;
            e.auth |= r.auth;
            return;
        }
        if !self.entries.is_full() {
            let _ = self.entries.push(r);
            return;
        }
        let Some((weakest, w)) = self
            .entries
            .iter()
            .enumerate()
            .min_by_key(|(_, e)| e.rssi)
            .map(|(i, e)| (i, e.rssi))
        else {
            return;
        };
        if r.rssi <= w {
            return;
        }
        self.entries.remove(weakest);
        let at = self
            .entries
            .iter()
            .position(|e| e.rssi < r.rssi)
            .unwrap_or(self.entries.len());
        let _ = self.entries.insert(at, r);
    }

    /// The answer to SCAN RESULTS for allocation `size` (NET-33): a
    /// big-endian byte count, then whole entries that fit in `size` − 2.
    /// Returns the bytes written to `out`, which holds at least
    /// 2 + 10 × 74 bytes.
    pub fn encode(&self, size: usize, out: &mut [u8]) -> usize {
        let n = self.entries.len().min(size.saturating_sub(2) / ENTRY_BYTES);
        let bytes = n * ENTRY_BYTES;
        out[..2].copy_from_slice(&(bytes as u16).to_be_bytes());
        for (i, e) in self.entries[..n].iter().enumerate() {
            out[2 + i * ENTRY_BYTES..][..ENTRY_BYTES].copy_from_slice(&e.encode());
        }
        2 + bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(ssid: &str, rssi: i8) -> Entry {
        Entry::new(ssid.as_bytes(), [rssi as u8; 6], rssi, 6, false)
    }

    #[test]
    fn net_30_entry_layout() {
        let x = Entry::new(b"lab", [1, 2, 3, 4, 5, 6], -40, 11, true).encode();
        assert_eq!(&x[..4], b"lab\0");
        assert!(x[3..64].iter().all(|&b| b == 0));
        assert_eq!(&x[64..70], &[1, 2, 3, 4, 5, 6]);
        assert_eq!((x[70], x[71], x[72], x[73]), ((-40i8) as u8, 11, 1, 0));
    }

    #[test]
    fn net_34_empty_ssid_ignored_and_same_ssid_merged() {
        let mut l = ScanList::new();
        l.add(e("", -10));
        assert!(l.entries().is_empty());
        l.add(Entry::new(b"a", [1; 6], -60, 1, false));
        l.add(Entry::new(b"a", [2; 6], -50, 6, true));
        l.add(Entry::new(b"a", [3; 6], -70, 11, false));
        let a = l.entries()[0];
        assert_eq!(l.entries().len(), 1);
        assert_eq!((a.rssi, a.channel, a.bssid, a.auth), (-50, 6, [3; 6], true));
    }

    #[test]
    fn net_34_full_list_takes_stronger_in_rssi_order() {
        let mut l = ScanList::new();
        for i in 0..10 {
            l.add(e(&format_args_ssid(i), -50 - i as i8));
        }
        l.add(e("weak", -90));
        assert_eq!(l.entries().len(), 10);
        assert!(l.entries().iter().all(|x| x.ssid() != b"weak"));
        l.add(e("strong", -52));
        assert_eq!(l.entries().len(), 10);
        assert!(l.entries().iter().all(|x| x.rssi != -59));
        let at = l
            .entries()
            .iter()
            .position(|x| x.ssid() == b"strong")
            .unwrap();
        assert_eq!(l.entries()[at - 1].rssi, -52);
        assert_eq!(l.entries()[at + 1].rssi, -53);
    }

    fn format_args_ssid(i: usize) -> heapless::String<8> {
        let mut s = heapless::String::new();
        let _ = s.push_str("n");
        let _ = s.push(char::from(b'0' + i as u8));
        s
    }

    #[test]
    fn net_33_results_whole_entries_with_byte_count() {
        let mut l = ScanList::new();
        l.add(e("a", -40));
        l.add(e("b", -50));
        let mut out = [0u8; 2 + 10 * ENTRY_BYTES];
        assert_eq!(l.encode(2 + 74 + 73, &mut out), 2 + 74);
        assert_eq!(&out[..2], &[0, 74]);
        assert_eq!(l.encode(1000, &mut out), 2 + 148);
        assert_eq!(&out[..2], &[0, 148]);
        assert_eq!(ScanList::new().encode(100, &mut out), 2);
        assert_eq!(&out[..2], &[0, 0]);
    }
}
