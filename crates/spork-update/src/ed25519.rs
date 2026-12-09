//! Ed25519 signature verification (RFC 8032) for the release signature
//! (PLT-114b), small enough for the RP2040's main firmware region.
//!
//! The field and group arithmetic follow TweetNaCl (public domain):
//! sixteen 16-bit limbs in `i64`, the unified addition law, which also
//! doubles. The check runs in steps ([`Verify::step`]), so the firmware
//! serves the bus between them; it computes `[s]B - [k]A` bit by bit, both
//! scalars in one pass, and compares the result with `R`. Verification
//! needs no constant time: everything it handles is public.
//!
//! The larger functions are not inlined: with link-time optimisation
//! they would be, and compiled at the caller's optimisation level, which
//! unrolls their loops to tens of KB.

use crate::sha::Sha512;

type Gf = [i64; 16];

const GF0: Gf = [0; 16];
const GF1: Gf = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const D: Gf = [
    0x78a3, 0x1359, 0x4dca, 0x75eb, 0xd8ab, 0x4141, 0x0a4d, 0x0070, 0xe898, 0x7779, 0x4079, 0x8cc7,
    0xfe73, 0x2b6f, 0x6cee, 0x5203,
];
const D2: Gf = [
    0xf159, 0x26b2, 0x9b94, 0xebd6, 0xb156, 0x8283, 0x149a, 0x00e0, 0xd130, 0xeef3, 0x80f2, 0x198e,
    0xfce7, 0x56df, 0xd9dc, 0x2406,
];
const BX: Gf = [
    0xd51a, 0x8f25, 0x2d60, 0xc956, 0xa7b2, 0x9525, 0xc760, 0x692c, 0xdc5c, 0xfdd6, 0xe231, 0xc0a4,
    0x53fe, 0xcd6e, 0x36d3, 0x2169,
];
const BY: Gf = [
    0x6658, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666,
    0x6666, 0x6666, 0x6666, 0x6666,
];
/// X·Y of the base point, its T coordinate with Z = 1.
const BT: Gf = [
    0xdda3, 0xa5b7, 0x8ab3, 0x6dde, 0x52f5, 0x7751, 0x9f80, 0x20f0, 0xe37d, 0x64ab, 0x4e8e, 0x66ea,
    0x7665, 0xd78b, 0x5f0f, 0x6787,
];
/// The base point B.
const BASE: [Gf; 4] = [BX, BY, GF1, BT];
/// A square root of -1.
const SQRTM1: Gf = [
    0xa0b0, 0x4a0e, 0x1b27, 0xc4ee, 0xe478, 0xad2f, 0x1806, 0x2f43, 0xd7a7, 0x3dfb, 0x0099, 0x2b4d,
    0xdf0b, 0x4fc1, 0x2480, 0x2b83,
];
/// The group order L, little-endian.
const L: [i64; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
];

fn carry(o: &mut Gf) {
    for i in 0..16 {
        o[i] += 1 << 16;
        let c = o[i] >> 16;
        if i < 15 {
            o[i + 1] += c - 1;
        } else {
            o[0] += 38 * (c - 1);
        }
        o[i] -= c << 16;
    }
}

fn add(a: &Gf, b: &Gf) -> Gf {
    core::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: &Gf, b: &Gf) -> Gf {
    core::array::from_fn(|i| a[i] - b[i])
}

#[inline(never)]
fn mul(a: &Gf, b: &Gf) -> Gf {
    let mut t = [0i64; 31];
    for i in 0..16 {
        for j in 0..16 {
            t[i + j] += a[i] * b[j];
        }
    }
    for i in 0..15 {
        t[i] += 38 * t[i + 16];
    }
    let mut o: Gf = core::array::from_fn(|i| t[i]);
    carry(&mut o);
    carry(&mut o);
    o
}

fn sq(a: &Gf) -> Gf {
    mul(a, a)
}

#[inline(never)]
fn pack(n: &Gf) -> [u8; 32] {
    let mut t = *n;
    carry(&mut t);
    carry(&mut t);
    carry(&mut t);
    for _ in 0..2 {
        let mut m = [0i64; 16];
        m[0] = t[0] - 0xffed;
        for i in 1..15 {
            m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
        let borrow = (m[15] >> 16) & 1;
        m[14] &= 0xffff;
        if borrow == 0 {
            t = m;
        }
    }
    let mut o = [0u8; 32];
    for i in 0..16 {
        o[2 * i] = t[i] as u8;
        o[2 * i + 1] = (t[i] >> 8) as u8;
    }
    o
}

fn unpack(n: &[u8; 32]) -> Gf {
    let mut o: Gf = core::array::from_fn(|i| i64::from(n[2 * i]) | i64::from(n[2 * i + 1]) << 8);
    o[15] &= 0x7fff;
    o
}

fn parity(a: &Gf) -> u8 {
    pack(a)[0] & 1
}

#[inline(never)]
fn pow2523(i: &Gf) -> Gf {
    let mut c = *i;
    for a in (0..=250).rev() {
        c = sq(&c);
        if a != 1 {
            c = mul(&c, i);
        }
    }
    c
}

#[inline(never)]
fn inv(i: &Gf) -> Gf {
    let mut c = *i;
    for a in (0..=253).rev() {
        c = sq(&c);
        if a != 2 && a != 4 {
            c = mul(&c, i);
        }
    }
    c
}

/// A point in extended coordinates (X, Y, Z, T).
type Point = [Gf; 4];

const IDENTITY: Point = [GF0, GF1, GF1, GF0];

/// `p + q`; also `p + p`.
#[inline(never)]
fn point_add(p: &Point, q: &Point) -> Point {
    let a = mul(&sub(&p[1], &p[0]), &sub(&q[1], &q[0]));
    let b = mul(&add(&p[0], &p[1]), &add(&q[0], &q[1]));
    let c = mul(&mul(&p[3], &q[3]), &D2);
    let d = mul(&p[2], &q[2]);
    let d = add(&d, &d);
    let (e, f, g, h) = (sub(&b, &a), sub(&d, &c), add(&d, &c), add(&b, &a));
    [mul(&e, &f), mul(&h, &g), mul(&g, &f), mul(&e, &h)]
}

#[inline(never)]
fn point_pack(p: &Point) -> [u8; 32] {
    let zi = inv(&p[2]);
    let x = mul(&p[0], &zi);
    let y = mul(&p[1], &zi);
    let mut r = pack(&y);
    r[31] ^= parity(&x) << 7;
    r
}

/// The negation of the point encoded in `p`, if it is one.
#[inline(never)]
fn unpack_neg(p: &[u8; 32]) -> Option<Point> {
    let y = unpack(p);
    let num = sq(&y);
    let den = mul(&num, &D);
    let num = sub(&num, &GF1);
    let den = add(&GF1, &den);
    let den2 = sq(&den);
    let den4 = sq(&den2);
    let den6 = mul(&den4, &den2);
    let t = mul(&mul(&den6, &num), &den);
    let t = pow2523(&t);
    let t = mul(&mul(&mul(&t, &num), &den), &den);
    let mut x = mul(&t, &den);
    let chk = mul(&sq(&x), &den);
    if pack(&chk) != pack(&num) {
        x = mul(&x, &SQRTM1);
    }
    let chk = mul(&sq(&x), &den);
    if pack(&chk) != pack(&num) {
        return None;
    }
    if parity(&x) == p[31] >> 7 {
        x = sub(&GF0, &x);
    }
    let t = mul(&x, &y);
    Some([x, y, GF1, t])
}

/// `x` (64 bytes, little-endian) modulo L.
#[inline(never)]
fn mod_l(x: &mut [i64; 64]) -> [u8; 32] {
    for i in (32..64).rev() {
        let mut c = 0;
        let mut j = i - 32;
        while j < i - 12 {
            x[j] += c - 16 * x[i] * L[j - (i - 32)];
            c = (x[j] + 128) >> 8;
            x[j] -= c << 8;
            j += 1;
        }
        x[j] += c;
        x[i] = 0;
    }
    let mut c = 0;
    for j in 0..32 {
        x[j] += c - (x[31] >> 4) * L[j];
        c = x[j] >> 8;
        x[j] &= 255;
    }
    for j in 0..32 {
        x[j] -= c * L[j];
    }
    let mut r = [0u8; 32];
    for i in 0..32 {
        x[i + 1] += x[i] >> 8;
        r[i] = x[i] as u8;
    }
    r
}

/// Whether the scalar `s` (little-endian) is below L (RFC 8032, 5.1.7).
fn below_l(s: &[u8; 32]) -> bool {
    for i in (0..32).rev() {
        let l = L[i] as u8;
        if s[i] != l {
            return s[i] < l;
        }
    }
    false
}

/// A verification in progress.
#[derive(Clone)]
pub struct Verify {
    neg_a: Point,
    acc: Point,
    k: [u8; 32],
    s: [u8; 32],
    r: [u8; 32],
    bit: u16,
}

impl Verify {
    /// Starts the check of `sig` over `msg` with the public key `pk`;
    /// `None` when the key or the signature is malformed.
    #[inline(never)]
    pub fn new(pk: &[u8; 32], sig: &[u8; 64], msg: &[u8]) -> Option<Verify> {
        let mut r = [0u8; 32];
        let mut s = [0u8; 32];
        r.copy_from_slice(&sig[..32]);
        s.copy_from_slice(&sig[32..]);
        if !below_l(&s) {
            return None;
        }
        let neg_a = unpack_neg(pk)?;
        let mut h = Sha512::new();
        h.update(&r);
        h.update(pk);
        h.update(msg);
        let h = h.finalize();
        let mut x = [0i64; 64];
        for (x, b) in x.iter_mut().zip(h.iter()) {
            *x = i64::from(*b);
        }
        let k = mod_l(&mut x);
        Some(Verify {
            neg_a,
            acc: IDENTITY,
            k,
            s,
            r,
            bit: 256,
        })
    }

    /// Works through up to `bits` of the 256 scalar bits; the outcome once
    /// every bit is done.
    #[inline(never)]
    pub fn step(&mut self, bits: u16) -> Option<bool> {
        for _ in 0..bits {
            if self.bit == 0 {
                break;
            }
            self.bit -= 1;
            let (byte, shift) = (usize::from(self.bit / 8), self.bit % 8);
            self.acc = point_add(&self.acc, &self.acc);
            if self.k[byte] >> shift & 1 != 0 {
                self.acc = point_add(&self.acc, &self.neg_a);
            }
            if self.s[byte] >> shift & 1 != 0 {
                self.acc = point_add(&self.acc, &BASE);
            }
        }
        (self.bit == 0).then(|| point_pack(&self.acc) == self.r)
    }

    /// The whole check at once.
    pub fn run(mut self) -> bool {
        loop {
            if let Some(ok) = self.step(256) {
                return ok;
            }
        }
    }
}

/// Whether `sig` signs `msg` with `pk`.
pub fn verify(pk: &[u8; 32], sig: &[u8; 64], msg: &[u8]) -> bool {
    Verify::new(pk, sig, msg).is_some_and(Verify::run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_compact::{KeyPair, Seed};

    fn hex<const N: usize>(s: &str) -> [u8; N] {
        core::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
    }

    #[test]
    fn plt_114b_base_point_t_is_x_times_y() {
        assert_eq!(pack(&mul(&BX, &BY)), pack(&BT));
    }

    #[test]
    fn plt_114b_rfc_8032_test_vectors() {
        // RFC 8032, 7.1, TEST 1 (empty message) and TEST 2 (one byte).
        let pk1 = hex::<32>("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        let sig1 = hex::<64>(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
        );
        assert!(verify(&pk1, &sig1, b""));
        let pk2 = hex::<32>("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c");
        let sig2 = hex::<64>(
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        );
        assert!(verify(&pk2, &sig2, &[0x72]));
        assert!(!verify(&pk2, &sig2, &[0x73]));
        assert!(!verify(&pk1, &sig2, &[0x72]));
    }

    #[test]
    fn plt_114b_agrees_with_a_reference_implementation() {
        let mut seed = [1u8; 32];
        for n in 0..24u8 {
            seed[0] = n;
            seed[7] = n.wrapping_mul(37);
            let kp = KeyPair::from_seed(Seed::new(seed));
            let msg = [n; 32];
            let sig = kp.sk.sign(msg, None);
            assert!(verify(&kp.pk, &sig, &msg), "key {n}");
            let mut bad = *sig;
            bad[usize::from(n) % 64] ^= 1 << (n % 8);
            assert_eq!(
                verify(&kp.pk, &bad, &msg),
                kp.pk
                    .verify(msg, &ed25519_compact::Signature::new(bad))
                    .is_ok(),
                "key {n}, flipped bit"
            );
        }
    }

    #[test]
    fn plt_114b_steps_give_the_same_outcome() {
        let kp = KeyPair::from_seed(Seed::new([9; 32]));
        let sig = kp.sk.sign(b"image digest", None);
        let mut v = Verify::new(&kp.pk, &sig, b"image digest").unwrap();
        let mut steps = 0;
        let ok = loop {
            steps += 1;
            if let Some(ok) = v.step(16) {
                break ok;
            }
        };
        assert!(ok);
        assert_eq!(steps, 16);
    }

    #[test]
    fn plt_114b_s_not_below_l_is_refused() {
        let kp = KeyPair::from_seed(Seed::new([3; 32]));
        let sig = kp.sk.sign(b"m", None);
        let mut big = *sig;
        // S + L, the same point but a non-canonical scalar.
        let mut c = 0u16;
        for i in 0..32 {
            let v = u16::from(big[32 + i]) + L[i] as u16 + c;
            big[32 + i] = v as u8;
            c = v >> 8;
        }
        assert!(!verify(&kp.pk, &big, b"m"));
    }
}
