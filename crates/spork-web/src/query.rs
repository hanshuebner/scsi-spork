//! Query strings of the API (WEB-145, WEB-164 to WEB-171): values with
//! `%XX` and `+` decoded into a caller's buffer.

/// The raw values of `key` in `query`, in order.
pub fn raw<'q>(query: &'q [u8], key: &'q [u8]) -> impl Iterator<Item = &'q [u8]> + 'q {
    query.split(|&b| b == b'&').filter_map(move |kv| {
        let eq = kv.iter().position(|&b| b == b'=')?;
        (&kv[..eq] == key).then(|| &kv[eq + 1..])
    })
}

/// `v` decoded into `out`: `+` is a space, `%XX` a byte. `None` when it
/// does not fit.
pub fn decode<'o>(v: &[u8], out: &'o mut [u8]) -> Option<&'o [u8]> {
    let mut n = 0;
    let mut i = 0;
    while i < v.len() {
        let b = match v[i] {
            b'+' => b' ',
            b'%' if i + 2 < v.len() => {
                let hex = |c: u8| (c as char).to_digit(16);
                match (hex(v[i + 1]), hex(v[i + 2])) {
                    (Some(h), Some(l)) => {
                        i += 2;
                        (h * 16 + l) as u8
                    }
                    _ => b'%',
                }
            }
            b => b,
        };
        *out.get_mut(n)? = b;
        n += 1;
        i += 1;
    }
    Some(&out[..n])
}

/// The first value of `key`, decoded into `out`.
pub fn text<'o>(query: &[u8], key: &[u8], out: &'o mut [u8]) -> Option<&'o [u8]> {
    let v = raw(query, key).next()?;
    decode(v, out)
}

/// The first value of `key` as a number.
pub fn number(query: &[u8], key: &[u8]) -> Option<u64> {
    let v = raw(query, key).next()?;
    core::str::from_utf8(v).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_164_query_values_are_decoded() {
        let q = b"dir=%2Fdisc+s&from=128&keep=a&keep=%2Fb%3F";
        let mut buf = [0u8; 32];
        assert_eq!(text(q, b"dir", &mut buf), Some(&b"/disc s"[..]));
        assert_eq!(number(q, b"from"), Some(128));
        assert_eq!(raw(q, b"keep").count(), 2);
        let mut buf = [0u8; 32];
        assert_eq!(decode(b"%2Fb%3F", &mut buf), Some(&b"/b?"[..]));
        let mut small = [0u8; 2];
        assert_eq!(text(q, b"dir", &mut small), None);
        assert_eq!(number(q, b"to"), None);
    }
}
