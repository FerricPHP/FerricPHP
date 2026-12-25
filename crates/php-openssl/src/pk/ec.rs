// Derived from OpenSSL 3.0.13 crypto/ec/ec_lib.c, ec_oct.c, ecp_oct.c,
// ec_asn1.c, ec_curve.c, ec_key.c, ecdsa_ossl.c and ecdh_ossl.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Elliptic curves over prime fields, as libcrypto's `EC_GROUP`,
//! `EC_POINT` and `EC_KEY` give them to `ext/openssl`: the named curves of
//! `ec_curve.c` and explicit (custom) parameters, point encodings
//! (`EC_POINT_oct2point`/`point2oct`), `EC_GROUP_check_named_curve`, key
//! generation, ECDSA with a random nonce and ECDH. Field arithmetic is
//! `crypto-bigint`'s Montgomery form; points are Jacobian, and scalar
//! multiplication is a Montgomery ladder over the bits of the order.
//! Binary-field curves (`sect*`, `c2*`) are listed but not implemented.

use std::cmp::Ordering;
use std::rc::Rc;

use crypto_bigint::modular::{BoxedMontyForm, BoxedMontyParams};
use crypto_bigint::Resize;

use super::asn1::{self, Reader, Writer};
use super::bn::{self, Bn};
use super::err::{self, lib};

include!("curves.rs");

/// `EC_R_*` reasons raised here.
pub mod reason {
    pub const INVALID_ENCODING: u32 = 102;
    pub const INVALID_COMPRESSED_POINT: u32 = 110;
    pub const POINT_IS_NOT_ON_CURVE: u32 = 107;
    pub const INVALID_POINT: u32 = 155;
    pub const UNKNOWN_GROUP: u32 = 129;
    pub const INVALID_CURVE: u32 = 141;
    pub const MISSING_PRIVATE_KEY: u32 = 125;
    pub const INVALID_PRIVATE_KEY: u32 = 123;
    pub const BAD_SIGNATURE: u32 = 156;
    pub const INVALID_FORM: u32 = 104;
    pub const POINT_AT_INFINITY: u32 = 106;
    pub const UNSUPPORTED_FIELD: u32 = 131;
}

fn ec_err(r: u32) {
    err::raise(lib::EC, r);
}

/// An `EC_GROUP` over GF(p).
#[derive(Debug, Clone)]
pub struct Group {
    /// `EC_GROUP_get_curve_name` (0 for explicit parameters).
    pub nid: i32,
    pub p: Bn,
    pub a: Bn,
    pub b: Bn,
    pub gx: Bn,
    pub gy: Bn,
    pub order: Bn,
    pub cofactor: Option<Bn>,
    pub seed: Option<Vec<u8>>,
    /// `EC_GROUP_get_point_conversion_form`: 2, 4 or 6, the form the
    /// generator is encoded in.
    pub form: u8,
    fp: BoxedMontyParams,
}

/// A point in Jacobian coordinates (Z = 0 is the point at infinity).
#[derive(Debug, Clone)]
struct Jac {
    x: BoxedMontyForm,
    y: BoxedMontyForm,
    z: BoxedMontyForm,
}

/// An affine point (`None` coordinates = infinity are never stored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Point {
    pub x: Bn,
    pub y: Bn,
}

/// The OID contents of a curve NID (empty for curves without one).
pub fn oid_bytes(nid: i32) -> Option<&'static [u8]> {
    CURVES.iter().find(|c| c.1 == nid).map(|c| c.2)
}

/// The short name of a curve NID.
pub fn curve_sn(nid: i32) -> Option<&'static str> {
    CURVES.iter().find(|c| c.1 == nid).map(|c| c.0)
}

/// The NID of a curve short name (exact case, as `OBJ_sn2nid`).
pub fn curve_nid(sn: &[u8]) -> i32 {
    CURVES
        .iter()
        .find(|c| c.0.as_bytes() == sn)
        .map_or(0, |c| c.1)
}

/// The NID of a curve OID.
pub fn curve_nid_by_oid(oid: &[u8]) -> i32 {
    CURVES
        .iter()
        .find(|c| !c.2.is_empty() && c.2 == oid)
        .map_or(0, |c| c.1)
}

/// `openssl_get_curve_names()`: every built-in curve, in OpenSSL's order.
pub fn curve_names() -> Vec<String> {
    CURVES.iter().map(|c| c.0.to_owned()).collect()
}

/// `ec_guess_cofactor`: `(p + 1 + n/2) / n`, or 0 when the order is too
/// small for the guess (at most about `lg(4 sqrt(p))` bits).
fn guess_cofactor(p: &Bn, order: &Bn) -> Bn {
    if bn::bits(order) <= bn::bits(p).div_ceil(2) + 3 || bn::is_zero(order) {
        return bn::from_u64(0);
    }
    let t = bn::add(&bn::add(&bn::shr(order, 1), p), &bn::from_u64(1));
    bn::div_rem(&t, order).map_or_else(|| bn::from_u64(0), |(q, _)| q)
}

impl Group {
    #[allow(clippy::too_many_arguments)] // a curve's parameters, as EC_GROUP_new_curve_GFp + set_generator take them
    fn new(
        nid: i32,
        p: Bn,
        a: Bn,
        b: Bn,
        g: (Bn, Bn),
        order: Bn,
        cofactor: Option<Bn>,
        seed: Option<Vec<u8>>,
    ) -> Option<Group> {
        let fp = bn::monty(&p)?;
        // EC_GROUP_set_generator without a cofactor: ec_guess_cofactor.
        let cofactor = cofactor.or_else(|| Some(guess_cofactor(&p, &order)));
        Some(Group {
            nid,
            p,
            a,
            b,
            gx: g.0,
            gy: g.1,
            order,
            cofactor,
            seed,
            form: 4,
            fp,
        })
    }

    /// `EC_GROUP_new_by_curve_name`.
    pub fn by_nid(nid: i32) -> Option<Rc<Group>> {
        thread_local! {
            static CACHE: std::cell::RefCell<Vec<Rc<Group>>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        if let Some(g) = CACHE.with(|c| c.borrow().iter().find(|g| g.nid == nid).cloned()) {
            return Some(g);
        }
        let Some(entry) = CURVES.iter().find(|c| c.1 == nid) else {
            ec_err(reason::UNKNOWN_GROUP);
            return None;
        };
        if entry.3.is_empty() {
            ec_err(reason::UNSUPPORTED_FIELD);
            return None;
        }
        let mut g = Self::from_explicit(entry.3)?;
        g.nid = nid;
        let g = Rc::new(g);
        CACHE.with(|c| c.borrow_mut().push(g.clone()));
        Some(g)
    }

    /// `EC_GROUP_new_curve_GFp(p, a, b)` + `EC_GROUP_set_generator`.
    pub fn custom(
        p: Bn,
        a: Bn,
        b: Bn,
        g: (Bn, Bn),
        order: Bn,
        cofactor: Option<Bn>,
        seed: Option<Vec<u8>>,
    ) -> Option<Group> {
        if bn::bits(&p) < 3 || !bn::is_odd(&p) {
            ec_err(103); // EC_R_INVALID_FIELD
            return None;
        }
        Self::new(0, p, a, b, g, order, cofactor, seed)
    }

    /// `d2i_ECPKParameters` of explicit `ECParameters`.
    pub fn from_explicit(der: &[u8]) -> Option<Group> {
        let mut r = Reader::new(der);
        let mut s = r.sequence().ok()?;
        let _version = s.small_int().ok()?;
        let mut field = s.sequence().ok()?;
        let ft = field.oid().ok()?;
        if ft != [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x01, 0x01] {
            ec_err(reason::UNSUPPORTED_FIELD);
            return None;
        }
        let p = field.uint().ok()?;
        let mut curve = s.sequence().ok()?;
        let a = bn::from_be(curve.octets().ok()?);
        let b = bn::from_be(curve.octets().ok()?);
        let seed = if curve.peek_tag() == Some(asn1::tag::BIT_STRING) {
            Some(curve.bits().ok()?.to_vec())
        } else {
            None
        };
        let base = s.octets().ok()?;
        let order = s.uint().ok()?;
        let cofactor = if s.peek_tag() == Some(asn1::tag::INTEGER) {
            Some(s.uint().ok()?)
        } else {
            None
        };
        let mut g = Self::new(
            0,
            p,
            a,
            b,
            (bn::from_u64(0), bn::from_u64(0)),
            order,
            cofactor,
            seed,
        )?;
        // ossl_ec_group_new_from_ecparameters: the form of the base.
        g.form = base.first().map_or(4, |b| b & !1);
        let gp = g.decode_point(base)?;
        g.gx = gp.x;
        g.gy = gp.y;
        Some(g)
    }

    /// `EC_POINT_point2oct` in `form` (2 compressed, 6 hybrid, else
    /// uncompressed).
    pub fn encode_point_form(&self, pt: &Point, form: u8) -> Vec<u8> {
        match form {
            2 => self.encode_point(pt, true),
            6 => {
                let mut v = self.encode_point(pt, false);
                if let Some(b) = v.first_mut() {
                    *b = 6 | u8::from(bn::is_odd(&pt.y));
                }
                v
            }
            _ => self.encode_point(pt, false),
        }
    }

    /// `EC_GROUP_get_degree`.
    pub fn degree(&self) -> u32 {
        bn::bits(&self.p)
    }

    /// The field size in bytes.
    pub fn field_len(&self) -> usize {
        self.degree().div_ceil(8) as usize
    }

    /// `EC_GROUP_order_bits`.
    pub fn order_bits(&self) -> u32 {
        bn::bits(&self.order)
    }

    fn fe(&self, v: &Bn) -> BoxedMontyForm {
        let prec = self.fp.modulus().as_ref().bits_precision();
        let r = bn::rem(v, &self.p).unwrap_or_else(|| bn::from_u64(0));
        BoxedMontyForm::new(r.resize_unchecked(prec), &self.fp)
    }

    fn fe_zero(&self) -> BoxedMontyForm {
        self.fe(&bn::from_u64(0))
    }

    fn fe_one(&self) -> BoxedMontyForm {
        self.fe(&bn::from_u64(1))
    }

    fn is_zero(v: &BoxedMontyForm) -> bool {
        bn::is_zero(&v.retrieve())
    }

    /// Whether `(x, y)` satisfies y² = x³ + ax + b.
    pub fn is_on_curve(&self, pt: &Point) -> bool {
        if bn::cmp(&pt.x, &self.p) != Ordering::Less || bn::cmp(&pt.y, &self.p) != Ordering::Less {
            return false;
        }
        let x = self.fe(&pt.x);
        let y = self.fe(&pt.y);
        let rhs = x
            .square()
            .mul(&x)
            .add(&self.fe(&self.a).mul(&x))
            .add(&self.fe(&self.b));
        y.square().retrieve() == rhs.retrieve()
    }

    fn to_jac(&self, pt: &Point) -> Jac {
        Jac {
            x: self.fe(&pt.x),
            y: self.fe(&pt.y),
            z: self.fe_one(),
        }
    }

    fn infinity(&self) -> Jac {
        Jac {
            x: self.fe_one(),
            y: self.fe_one(),
            z: self.fe_zero(),
        }
    }

    fn to_affine(j: &Jac) -> Option<Point> {
        if Self::is_zero(&j.z) {
            return None;
        }
        let zi = j.z.invert().into_option()?;
        let zi2 = zi.square();
        let zi3 = zi2.mul(&zi);
        Some(Point {
            x: j.x.mul(&zi2).retrieve(),
            y: j.y.mul(&zi3).retrieve(),
        })
    }

    /// Doubling (dbl-2007-bl, any a).
    fn dbl(&self, p: &Jac) -> Jac {
        if Self::is_zero(&p.z) || Self::is_zero(&p.y) {
            return self.infinity();
        }
        let a = self.fe(&self.a);
        let xx = p.x.square();
        let yy = p.y.square();
        let yyyy = yy.square();
        let zz = p.z.square();
        let s = p.x.add(&yy).square().sub(&xx).sub(&yyyy).double();
        let m = xx.double().add(&xx).add(&a.mul(&zz.square()));
        let t = m.square().sub(&s.double());
        let x3 = t.clone();
        let y3 = m.mul(&s.sub(&t)).sub(&yyyy.double().double().double());
        let z3 = p.y.add(&p.z).square().sub(&yy).sub(&zz);
        Jac {
            x: x3,
            y: y3,
            z: z3,
        }
    }

    /// Addition (add-2007-bl).
    fn add(&self, p: &Jac, q: &Jac) -> Jac {
        if Self::is_zero(&p.z) {
            return q.clone();
        }
        if Self::is_zero(&q.z) {
            return p.clone();
        }
        let z1z1 = p.z.square();
        let z2z2 = q.z.square();
        let u1 = p.x.mul(&z2z2);
        let u2 = q.x.mul(&z1z1);
        let s1 = p.y.mul(&q.z).mul(&z2z2);
        let s2 = q.y.mul(&p.z).mul(&z1z1);
        let h = u2.sub(&u1);
        let r = s2.sub(&s1).double();
        if Self::is_zero(&h) {
            if Self::is_zero(&r) {
                return self.dbl(p);
            }
            return self.infinity();
        }
        let i = h.double().square();
        let j = h.mul(&i);
        let v = u1.mul(&i);
        let x3 = r.square().sub(&j).sub(&v.double());
        let y3 = r.mul(&v.sub(&x3)).sub(&s1.mul(&j).double());
        let z3 = p.z.add(&q.z).square().sub(&z1z1).sub(&z2z2).mul(&h);
        Jac {
            x: x3,
            y: y3,
            z: z3,
        }
    }

    /// `k·P` by a Montgomery ladder over `max(bits(order), bits(k))` bits.
    fn mul_jac(&self, k: &Bn, p: &Jac) -> Jac {
        let n = self.order_bits().max(bn::bits(k));
        let mut r0 = self.infinity();
        let mut r1 = p.clone();
        for i in (0..n).rev() {
            if bn::bit(k, i) {
                r0 = self.add(&r0, &r1);
                r1 = self.dbl(&r1);
            } else {
                r1 = self.add(&r0, &r1);
                r0 = self.dbl(&r0);
            }
        }
        r0
    }

    /// `EC_POINT_mul(group, r, k, NULL, NULL)`: `k·G`.
    pub fn mul_generator(&self, k: &Bn) -> Option<Point> {
        let g = self.to_jac(&Point {
            x: self.gx.clone(),
            y: self.gy.clone(),
        });
        Self::to_affine(&self.mul_jac(k, &g))
    }

    /// `k·P`.
    pub fn mul_point(&self, k: &Bn, p: &Point) -> Option<Point> {
        Self::to_affine(&self.mul_jac(k, &self.to_jac(p)))
    }

    /// `u1·G + u2·Q`.
    fn mul_add(&self, u1: &Bn, u2: &Bn, q: &Point) -> Option<Point> {
        let g = self.to_jac(&Point {
            x: self.gx.clone(),
            y: self.gy.clone(),
        });
        let a = self.mul_jac(u1, &g);
        let b = self.mul_jac(u2, &self.to_jac(q));
        Self::to_affine(&self.add(&a, &b))
    }

    /// A square root mod p (Tonelli–Shanks; p ≡ 3 mod 4 takes one power).
    fn sqrt(&self, v: &Bn) -> Option<Bn> {
        let p = &self.p;
        let one = bn::from_u64(1);
        if bn::is_zero(v) {
            return Some(bn::from_u64(0));
        }
        let pm1 = bn::sub(p, &one)?;
        // Euler's criterion.
        let legendre = bn::mod_exp(v, &bn::shr(&pm1, 1), p)?;
        if !bn::is_one(&legendre) {
            return None;
        }
        if bn::bit(p, 1) {
            let e = bn::shr(&bn::add(p, &one), 2);
            return bn::mod_exp(v, &e, p);
        }
        let mut q = pm1.clone();
        let mut s = 0u32;
        while !bn::is_odd(&q) {
            q = bn::shr(&q, 1);
            s += 1;
        }
        let mut z = bn::from_u64(2);
        while bn::is_one(&bn::mod_exp(&z, &bn::shr(&pm1, 1), p)?) {
            z = bn::add(&z, &one);
        }
        let mut m = s;
        let mut c = bn::mod_exp(&z, &q, p)?;
        let mut t = bn::mod_exp(v, &q, p)?;
        let mut r = bn::mod_exp(v, &bn::shr(&bn::add(&q, &one), 1), p)?;
        while !bn::is_one(&t) {
            let mut i = 0u32;
            let mut tt = t.clone();
            while !bn::is_one(&tt) {
                tt = bn::mod_mul(&tt, &tt, p)?;
                i += 1;
                if i == m {
                    return None;
                }
            }
            let mut b = c.clone();
            for _ in 0..m - i - 1 {
                b = bn::mod_mul(&b, &b, p)?;
            }
            m = i;
            c = bn::mod_mul(&b, &b, p)?;
            t = bn::mod_mul(&t, &c, p)?;
            r = bn::mod_mul(&r, &b, p)?;
        }
        Some(r)
    }

    /// `EC_POINT_oct2point`: uncompressed, compressed or hybrid; the point
    /// at infinity (a single 0) is refused here, as no key may be it.
    pub fn decode_point(&self, buf: &[u8]) -> Option<Point> {
        let Some((&form, rest)) = buf.split_first() else {
            ec_err(reason::INVALID_ENCODING);
            return None;
        };
        let y_bit = form & 1;
        let form = form & !1;
        let fl = self.field_len();
        if form != 0x02 && form != 0x04 && form != 0x06 {
            ec_err(reason::INVALID_ENCODING);
            return None;
        }
        if form == 0x00 || (form == 0x04 && y_bit != 0) {
            ec_err(reason::INVALID_ENCODING);
            return None;
        }
        let want = if form == 0x02 { fl } else { 2 * fl };
        if rest.len() != want {
            ec_err(reason::INVALID_ENCODING);
            return None;
        }
        let x = bn::from_be(&rest[..fl]);
        if bn::cmp(&x, &self.p) != Ordering::Less {
            ec_err(reason::INVALID_ENCODING);
            return None;
        }
        let pt = if form == 0x02 {
            // y² = x³ + ax + b
            let rhs = bn::mod_add(
                &bn::mod_add(
                    &bn::mod_mul(&bn::mod_mul(&x, &x, &self.p)?, &x, &self.p)?,
                    &bn::mod_mul(&self.a, &x, &self.p)?,
                    &self.p,
                )?,
                &self.b,
                &self.p,
            )?;
            let Some(mut y) = self.sqrt(&rhs) else {
                ec_err(reason::INVALID_COMPRESSED_POINT);
                return None;
            };
            if u8::from(bn::is_odd(&y)) != y_bit {
                if bn::is_zero(&y) {
                    ec_err(reason::INVALID_COMPRESSED_POINT);
                    return None;
                }
                y = bn::sub(&self.p, &y)?;
            }
            Point { x, y }
        } else {
            let y = bn::from_be(&rest[fl..]);
            if bn::cmp(&y, &self.p) != Ordering::Less {
                ec_err(reason::INVALID_ENCODING);
                return None;
            }
            if form == 0x06 && u8::from(bn::is_odd(&y)) != y_bit {
                ec_err(reason::INVALID_ENCODING);
                return None;
            }
            Point { x, y }
        };
        if !self.is_on_curve(&pt) {
            ec_err(reason::POINT_IS_NOT_ON_CURVE);
            return None;
        }
        Some(pt)
    }

    /// `EC_POINT_point2oct`, uncompressed or compressed.
    pub fn encode_point(&self, pt: &Point, compressed: bool) -> Vec<u8> {
        let fl = self.field_len();
        let x = bn::to_be_padded(&pt.x, fl).unwrap_or_default();
        if compressed {
            let mut v = vec![if bn::is_odd(&pt.y) { 3 } else { 2 }];
            v.extend_from_slice(&x);
            v
        } else {
            let mut v = vec![4];
            v.extend_from_slice(&x);
            v.extend_from_slice(&bn::to_be_padded(&pt.y, fl).unwrap_or_default());
            v
        }
    }

    /// `ossl_ec_curve_nid_from_params`: the named curve with these
    /// parameters, or 0.
    pub fn check_named_curve(&self) -> i32 {
        for c in CURVES {
            if c.3.is_empty() {
                continue;
            }
            let Some(g) = Self::from_explicit(c.3) else {
                continue;
            };
            let same = |a: &Bn, b: &Bn| bn::cmp(a, b) == Ordering::Equal;
            let cof_ok = match (&self.cofactor, &g.cofactor) {
                (Some(a), Some(b)) => same(a, b),
                _ => true,
            };
            let seed_ok = match (&self.seed, &g.seed) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            };
            if same(&self.p, &g.p)
                && same(&self.a, &g.a)
                && same(&self.b, &g.b)
                && same(&self.gx, &g.gx)
                && same(&self.gy, &g.gy)
                && same(&self.order, &g.order)
                && cof_ok
                && seed_ok
            {
                return c.1;
            }
        }
        0
    }

    /// `i2d_ECPKParameters`: the curve OID, or explicit parameters.
    pub fn encode_params(&self, w: &mut Writer) {
        if self.nid != 0 {
            if let Some(oid) = oid_bytes(self.nid).filter(|o| !o.is_empty()) {
                w.oid(oid);
                return;
            }
        }
        let fl = self.field_len();
        w.seq(|w| {
            w.small_uint(1);
            w.seq(|w| {
                w.oid(&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x01, 0x01])
                    .uint(&self.p);
            });
            w.seq(|w| {
                w.octets(&bn::to_be_padded(&self.a, fl).unwrap_or_default())
                    .octets(&bn::to_be_padded(&self.b, fl).unwrap_or_default());
                if let Some(seed) = &self.seed {
                    w.bits(seed);
                }
            });
            let g = Point {
                x: self.gx.clone(),
                y: self.gy.clone(),
            };
            w.octets(&self.encode_point_form(&g, self.form))
                .uint(&self.order);
            if let Some(c) = &self.cofactor {
                w.uint(c);
            }
        });
    }
}

/// An `EC_KEY`.
#[derive(Debug, Clone)]
pub struct EcKey {
    pub group: Rc<Group>,
    pub pub_key: Option<Point>,
    pub priv_key: Option<Bn>,
    /// `EC_KEY_get_conv_form`: the form the public key is encoded in
    /// (4, or that of the encoding it was read from).
    pub conv_form: u8,
}

impl EcKey {
    /// `EC_KEY_generate_key`: d uniform in [1, n-1], Q = d·G.
    pub fn generate(group: Rc<Group>) -> Option<EcKey> {
        let d = bn::rand_range_nonzero(&group.order)?;
        let q = group.mul_generator(&d)?;
        Some(EcKey {
            group,
            pub_key: Some(q),
            priv_key: Some(d),
            conv_form: 4,
        })
    }

    /// `ECDSA_size`.
    pub fn sig_size(&self) -> usize {
        let ol = bn::bytes(&self.group.order);
        let int_len = ol + 1 + if ol + 1 >= 128 { 2 } else { 1 } + 1;
        let content = 2 * int_len;
        content
            + 1
            + if content >= 256 {
                3
            } else if content >= 128 {
                2
            } else {
                1
            }
    }

    fn digest_int(&self, digest: &[u8]) -> Bn {
        let i = self.group.order_bits() as usize;
        let take = digest.len().min(i.div_ceil(8));
        let mut m = bn::from_be(&digest[..take]);
        if 8 * take > i {
            m = bn::shr(&m, u32::try_from(8 - (i & 7)).unwrap_or(8));
        }
        m
    }

    /// `ECDSA_do_sign` + `i2d_ECDSA_SIG`.
    pub fn sign(&self, digest: &[u8]) -> Option<Vec<u8>> {
        let Some(d) = &self.priv_key else {
            ec_err(reason::MISSING_PRIVATE_KEY);
            return None;
        };
        let n = &self.group.order;
        let m = self.digest_int(digest);
        loop {
            let k = bn::rand_range_nonzero(n)?;
            let pt = self.group.mul_generator(&k)?;
            let r = bn::rem(&pt.x, n)?;
            if bn::is_zero(&r) {
                continue;
            }
            let kinv = bn::mod_inv(&k, n)?;
            let s = bn::mod_mul(&kinv, &bn::mod_add(&m, &bn::mod_mul(d, &r, n)?, n)?, n)?;
            if bn::is_zero(&s) {
                continue;
            }
            return Some(super::ffc::encode_sig(&r, &s));
        }
    }

    /// `ECDSA_verify`: 1, 0, or -1 for an undecodable signature.
    pub fn verify(&self, digest: &[u8], sig: &[u8]) -> i32 {
        let Some(q) = &self.pub_key else {
            return -1;
        };
        let Some((r, s)) = super::ffc::decode_sig(sig) else {
            return -1;
        };
        let n = &self.group.order;
        let zero = bn::from_u64(0);
        if bn::cmp(&r, &zero) != Ordering::Greater
            || bn::cmp(&r, n) != Ordering::Less
            || bn::cmp(&s, &zero) != Ordering::Greater
            || bn::cmp(&s, n) != Ordering::Less
        {
            ec_err(reason::BAD_SIGNATURE);
            return 0;
        }
        let m = self.digest_int(digest);
        let ok = (|| {
            let w = bn::mod_inv(&s, n)?;
            let u1 = bn::mod_mul(&m, &w, n)?;
            let u2 = bn::mod_mul(&r, &w, n)?;
            let x = self.group.mul_add(&u1, &u2, q)?;
            Some(bn::cmp(&bn::rem(&x.x, n)?, &r) == Ordering::Equal)
        })();
        // A mismatch is 0 with no error; a sum at infinity fails
        // EC_POINT_get_affine_coordinates.
        match ok {
            Some(true) => 1,
            Some(false) => 0,
            None => {
                ec_err(reason::POINT_AT_INFINITY);
                ec_err(super::err::R_EC_LIB);
                0
            }
        }
    }

    /// `ossl_ecdh_simple_compute_key`: x(d·Q), field-length bytes.
    pub fn derive(&self, peer: &Point) -> Option<Vec<u8>> {
        let Some(d) = &self.priv_key else {
            ec_err(reason::MISSING_PRIVATE_KEY);
            return None;
        };
        let Some(pt) = self.group.mul_point(d, peer) else {
            ec_err(reason::POINT_AT_INFINITY);
            return None;
        };
        bn::to_be_padded(&pt.x, self.group.field_len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_names_are_openssl_get_curve_names() {
        // `openssl_get_curve_names()` of PHP 8.5 over OpenSSL 3.0.13.
        let c: Vec<&str> = include_str!("testdata/curve_names.txt").lines().collect();
        assert_eq!(curve_names(), c);
    }

    #[test]
    fn named_curves_parse_and_sign() {
        for name in ["prime256v1", "secp384r1", "secp224r1", "secp256k1", "SM2"] {
            let nid = curve_nid(name.as_bytes());
            let g = Group::by_nid(nid).unwrap();
            assert_ne!(g.check_named_curve(), 0, "{name}");
            let k = EcKey::generate(g.clone()).unwrap();
            let q = k.pub_key.clone().unwrap();
            assert!(g.is_on_curve(&q));
            let enc = g.encode_point(&q, true);
            assert_eq!(g.decode_point(&enc).unwrap(), q);
            let d = [5u8; 32];
            let s = k.sign(&d).unwrap();
            assert_eq!(k.verify(&d, &s), 1, "{name}");
        }
    }
}
