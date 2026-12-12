//! SNTP version 4 (RFC 4330): the request, the checks on a reply and the
//! clock offset (PLT-192, PLT-193), and the schedule of requests
//! (PLT-194).

/// Bytes of an SNTP packet without extensions.
pub const LEN: usize = 48;

/// Seconds from 1900-01-01 (NTP era 0) to 1970-01-01.
const UNIX_EPOCH: i64 = 2_208_988_800;

/// The request: version 4, mode 3 (client), with `nonce` as the transmit
/// timestamp, which the server returns as the originate timestamp
/// (PLT-193). Any value works; the firmware uses its monotonic count.
pub fn request(nonce: u64) -> [u8; LEN] {
    let mut p = [0u8; LEN];
    p[0] = 4 << 3 | 3;
    p[40..48].copy_from_slice(&nonce.to_be_bytes());
    p
}

/// Why a reply was refused (PLT-193).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Short,
    NotServer,
    Stratum,
    Unsynchronized,
    Originate,
    RoundTrip,
}

/// UTC microseconds of an NTP timestamp; a seconds field below 2^31
/// counts in era 1, after 2036-02-07 (PLT-193).
pub fn ntp_to_unix_us(ts: [u8; 8]) -> i64 {
    let secs = u32::from_be_bytes([ts[0], ts[1], ts[2], ts[3]]);
    let frac = u32::from_be_bytes([ts[4], ts[5], ts[6], ts[7]]);
    let era = if secs < 0x8000_0000 { 1i64 << 32 } else { 0 };
    let s = i64::from(secs) + era - UNIX_EPOCH;
    s * 1_000_000 + ((u64::from(frac) * 1_000_000) >> 32) as i64
}

/// Checks `reply` to a request with `nonce` sent at monotonic `t1_us`,
/// received at `t4_us` (PLT-193), and returns the UTC microseconds at
/// `t4_us`: `t4 + ((t2 − t1) + (t3 − t4)) / 2`.
pub fn accept(reply: &[u8], nonce: u64, t1_us: u64, t4_us: u64) -> Result<i64, Refused> {
    if reply.len() < LEN {
        return Err(Refused::Short);
    }
    if reply[0] & 7 != 4 {
        return Err(Refused::NotServer);
    }
    if !(1..=15).contains(&reply[1]) {
        return Err(Refused::Stratum);
    }
    if reply[0] >> 6 == 3 {
        return Err(Refused::Unsynchronized);
    }
    if reply[24..32] != nonce.to_be_bytes() {
        return Err(Refused::Originate);
    }
    if t4_us.saturating_sub(t1_us) > 1_000_000 {
        return Err(Refused::RoundTrip);
    }
    let t2 = ntp_to_unix_us(reply[32..40].try_into().unwrap());
    let t3 = ntp_to_unix_us(reply[40..48].try_into().unwrap());
    let offset = ((t2 - t1_us as i64) + (t3 - t4_us as i64)) / 2;
    Ok(t4_us as i64 + offset)
}

/// When the next round of requests is due (PLT-194): at once when a link
/// gets its address, then every hour; after a round in which every
/// server failed, 1 min, doubling up to 1 h.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schedule {
    /// Monotonic milliseconds of the next round.
    pub due_ms: u64,
    retry_ms: u64,
}

const HOUR_MS: u64 = 3_600_000;
const RETRY_FIRST_MS: u64 = 60_000;

impl Schedule {
    /// A link got its address at `now_ms`.
    pub const fn start(now_ms: u64) -> Schedule {
        Schedule {
            due_ms: now_ms,
            retry_ms: RETRY_FIRST_MS,
        }
    }

    /// A server answered in the round that ended at `now_ms`.
    pub fn succeeded(&mut self, now_ms: u64) {
        self.due_ms = now_ms + HOUR_MS;
        self.retry_ms = RETRY_FIRST_MS;
    }

    /// Every server failed in the round that ended at `now_ms`.
    pub fn failed(&mut self, now_ms: u64) {
        self.due_ms = now_ms + self.retry_ms;
        self.retry_ms = (self.retry_ms * 2).min(HOUR_MS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-12 10:00:00 UTC.
    const UNIX: i64 = 1_796_983_200;

    fn ts(unix_s: i64, frac: u32) -> [u8; 8] {
        let s = ((unix_s + UNIX_EPOCH) & 0xFFFF_FFFF) as u32;
        let mut b = [0u8; 8];
        b[..4].copy_from_slice(&s.to_be_bytes());
        b[4..].copy_from_slice(&frac.to_be_bytes());
        b
    }

    fn reply(nonce: u64, t2: [u8; 8], t3: [u8; 8]) -> [u8; LEN] {
        let mut p = [0u8; LEN];
        p[0] = 4 << 3 | 4;
        p[1] = 2;
        p[24..32].copy_from_slice(&nonce.to_be_bytes());
        p[32..40].copy_from_slice(&t2);
        p[40..48].copy_from_slice(&t3);
        p
    }

    #[test]
    fn plt_192_request_is_a_version_4_client_packet() {
        let p = request(0x1122_3344_5566_7788);
        assert_eq!(p[0], 0x23);
        assert_eq!(&p[40..48], &0x1122_3344_5566_7788u64.to_be_bytes());
    }

    #[test]
    fn plt_193_offset_of_rfc_4330() {
        // The server's clock is the board's monotonic count + UNIX s;
        // 40 ms each way, 2 ms in the server.
        let t1 = 5_000_000u64;
        let t2 = ts(UNIX + 5, 0x0A3D_70A4); // +40 ms
        let t3 = ts(UNIX + 5, 0x0F5C_28F6); // +60 ms... server time
        let r = reply(t1, t2, t3);
        let t4 = t1 + 82_000;
        let utc = accept(&r, t1, t1, t4).unwrap();
        // offset = ((40 ms − 0) + (60 ms − 82 ms)) / 2 = 9 ms on top.
        let expected = UNIX * 1_000_000 + 5_000_000 + 82_000 + 9_000;
        assert!((utc - expected).abs() <= 1, "{utc} {expected}");
    }

    #[test]
    fn plt_193_refusals() {
        let ok = reply(7, ts(UNIX, 0), ts(UNIX, 0));
        assert!(accept(&ok, 7, 0, 1000).is_ok());
        assert_eq!(accept(&ok[..47], 7, 0, 1000), Err(Refused::Short));
        assert_eq!(accept(&ok, 8, 0, 1000), Err(Refused::Originate));
        assert_eq!(accept(&ok, 7, 0, 1_000_001), Err(Refused::RoundTrip));
        let mut r = ok;
        r[0] = 4 << 3 | 3;
        assert_eq!(accept(&r, 7, 0, 1000), Err(Refused::NotServer));
        let mut r = ok;
        r[1] = 0;
        assert_eq!(accept(&r, 7, 0, 1000), Err(Refused::Stratum));
        r[1] = 16;
        assert_eq!(accept(&r, 7, 0, 1000), Err(Refused::Stratum));
        let mut r = ok;
        r[0] |= 3 << 6;
        assert_eq!(accept(&r, 7, 0, 1000), Err(Refused::Unsynchronized));
    }

    #[test]
    fn plt_193_era_1_after_2036() {
        // 2040-01-01 00:00:00 UTC is 2,208,988,800 + 2,209,075,200
        // seconds after 1900, past 2^32: the field wraps below 2^31.
        let unix_2040 = 2_209_075_200i64;
        assert_eq!(ntp_to_unix_us(ts(unix_2040, 0)), unix_2040 * 1_000_000);
        assert_eq!(ntp_to_unix_us(ts(UNIX, 0)), UNIX * 1_000_000);
    }

    #[test]
    fn plt_194_schedule() {
        let mut s = Schedule::start(1000);
        assert_eq!(s.due_ms, 1000);
        s.failed(2000);
        assert_eq!(s.due_ms, 62_000);
        s.failed(62_000);
        assert_eq!(s.due_ms, 182_000);
        for _ in 0..10 {
            s.failed(0);
        }
        assert_eq!(s.due_ms, HOUR_MS);
        s.succeeded(5000);
        assert_eq!(s.due_ms, 5000 + HOUR_MS);
        s.failed(0);
        assert_eq!(s.due_ms, 60_000);
    }
}
