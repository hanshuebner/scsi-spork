//! The DNS lookups of the NTP client (PLT-196): one A query per server
//! name, over UDP, and the first address of the answer with its TTL.

/// Largest query: header, a name of 253 characters and the question.
pub const QUERY_MAX: usize = 12 + 255 + 4;

/// Writes an A query for `name` with `id` into `out`; returns its length,
/// or `None` for a name that is not a host name.
pub fn query(id: u16, name: &str, out: &mut [u8; QUERY_MAX]) -> Option<usize> {
    if name.is_empty() || name.len() > 253 {
        return None;
    }
    out[..12].copy_from_slice(&[
        (id >> 8) as u8,
        id as u8,
        0x01, // RD
        0x00,
        0,
        1, // QDCOUNT
        0,
        0,
        0,
        0,
        0,
        0,
    ]);
    let mut n = 12;
    for label in name.trim_end_matches('.').split('.') {
        let l = label.len();
        if l == 0
            || l > 63
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        out[n] = l as u8;
        out[n + 1..n + 1 + l].copy_from_slice(label.as_bytes());
        n += 1 + l;
    }
    out[n..n + 5].copy_from_slice(&[0, 0, 1, 0, 1]); // root, type A, class IN
    Some(n + 5)
}

/// The first A record of the reply to query `id`, with its TTL in
/// seconds.
pub fn answer(reply: &[u8], id: u16) -> Option<([u8; 4], u32)> {
    if reply.len() < 12 || u16::from_be_bytes([reply[0], reply[1]]) != id {
        return None;
    }
    // A response, without error.
    if reply[2] & 0x80 == 0 || reply[3] & 0x0F != 0 {
        return None;
    }
    let qd = u16::from_be_bytes([reply[4], reply[5]]);
    let an = u16::from_be_bytes([reply[6], reply[7]]);
    let mut p = 12;
    for _ in 0..qd {
        p = skip_name(reply, p)? + 4;
    }
    for _ in 0..an {
        p = skip_name(reply, p)?;
        let rr = reply.get(p..p + 10)?;
        let ty = u16::from_be_bytes([rr[0], rr[1]]);
        let class = u16::from_be_bytes([rr[2], rr[3]]);
        let ttl = u32::from_be_bytes([rr[4], rr[5], rr[6], rr[7]]);
        let len = u16::from_be_bytes([rr[8], rr[9]]) as usize;
        let data = reply.get(p + 10..p + 10 + len)?;
        if ty == 1 && class == 1 && len == 4 {
            return Some(([data[0], data[1], data[2], data[3]], ttl));
        }
        p += 10 + len;
    }
    None
}

/// The offset after the name at `p` (labels or a compression pointer).
fn skip_name(m: &[u8], mut p: usize) -> Option<usize> {
    loop {
        let l = *m.get(p)?;
        match l {
            0 => return Some(p + 1),
            l if l & 0xC0 == 0xC0 => return Some(p + 2),
            l => p += 1 + l as usize,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_196_query_for_a_host_name() {
        let mut q = [0u8; QUERY_MAX];
        let n = query(0xBEEF, "pool.ntp.org", &mut q).unwrap();
        assert_eq!(
            &q[..n],
            b"\xBE\xEF\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x04pool\x03ntp\x03org\x00\x00\x01\x00\x01"
        );
        assert!(query(1, "bad name", &mut q).is_none());
        assert!(query(1, "", &mut q).is_none());
    }

    #[test]
    fn plt_196_first_a_record_with_compression() {
        let mut q = [0u8; QUERY_MAX];
        let n = query(7, "pool.ntp.org", &mut q).unwrap();
        let mut r = q[..n].to_vec();
        r[2] = 0x81;
        r[3] = 0x80;
        r[7] = 2; // two answers: a CNAME, then an A record
        // CNAME pointing at the question name.
        r.extend([0xC0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xC0, 12]);
        // A 192.0.2.7, TTL 300.
        r.extend([0xC0, 12, 0, 1, 0, 1, 0, 0, 1, 44, 0, 4, 192, 0, 2, 7]);
        assert_eq!(answer(&r, 7), Some(([192, 0, 2, 7], 300)));
        assert_eq!(answer(&r, 8), None);
        // An error code.
        r[3] = 0x83;
        assert_eq!(answer(&r, 7), None);
        // Cut short.
        r[3] = 0x80;
        assert_eq!(answer(&r[..r.len() - 2], 7), None);
    }
}
