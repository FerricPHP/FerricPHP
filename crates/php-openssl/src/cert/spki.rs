// Derived from OpenSSL 3.0.13 crypto/x509/x509spki.c, crypto/x509/x_all.c,
// crypto/x509/x_pubkey.c, crypto/asn1/tasn_dec.c, crypto/asn1/asn1_lib.c,
// crypto/asn1/a_bitstr.c, crypto/asn1/a_object.c, crypto/asn1/a_int.c,
// crypto/asn1/a_sign.c, crypto/evp/encode.c, providers/common/der/der_rsa_key.c,
// providers/common/der/der_dsa_key.c, providers/common/der/der_ec_key.c,
// providers/common/der/der_ecx_key.c, providers/common/der/der_rsa_gen.c.in,
// providers/common/der/der_dsa_gen.c.in, providers/common/der/der_ec_gen.c.in
// and providers/implementations/signature/rsa_sig.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Netscape SPKI (`SignedPublicKeyAndChallenge`): `NETSCAPE_SPKI_b64_decode`
//! with `d2i_NETSCAPE_SPKI`'s template decoding (BER forms and the ASN.1
//! error chains it leaves), `NETSCAPE_SPKI_sign` with the provider's
//! signature `AlgorithmIdentifier`, `NETSCAPE_SPKI_verify` and
//! `NETSCAPE_SPKI_b64_encode`.

use super::verify;
use crate::evp::digest::{Md, MdAlg};
use crate::pk::err::{self, lib};
use crate::pk::{asn1, ecx::EcxKind, oid, pem, rsa, Key, Pkey};

/// `ASN1_R_*` reasons the decoder raises.
mod reason {
    pub const BAD_OBJECT_HEADER: u32 = 102;
    pub const BOOLEAN_IS_WRONG_LENGTH: u32 = 106;
    pub const FIELD_MISSING: u32 = 121;
    pub const HEADER_TOO_LONG: u32 = 123;
    pub const MISSING_EOC: u32 = 137;
    pub const NULL_IS_WRONG_LENGTH: u32 = 144;
    pub const SEQUENCE_LENGTH_MISMATCH: u32 = 148;
    pub const SEQUENCE_NOT_CONSTRUCTED: u32 = 149;
    pub const STRING_TOO_SHORT: u32 = 152;
    pub const TOO_LONG: u32 = 155;
    pub const TYPE_NOT_CONSTRUCTED: u32 = 156;
    pub const UNEXPECTED_EOC: u32 = 159;
    pub const WRONG_TAG: u32 = 168;
    pub const TYPE_NOT_PRIMITIVE: u32 = 195;
    pub const NESTED_ASN1_STRING: u32 = 197;
    pub const BMPSTRING_IS_WRONG_LENGTH: u32 = 214;
    pub const UNIVERSALSTRING_IS_WRONG_LENGTH: u32 = 215;
    pub const INVALID_OBJECT_ENCODING: u32 = 216;
    pub const INVALID_BIT_STRING_BITS_LEFT: u32 = 220;
    pub const ILLEGAL_PADDING: u32 = 221;
    pub const ILLEGAL_ZERO_CONTENT: u32 = 222;
    pub const TOO_SMALL: u32 = 224;
}

/// `X509_R_BASE64_DECODE_ERROR`.
const X509_R_BASE64_DECODE_ERROR: u32 = 118;
/// `EVP_R_DECODE_ERROR`.
const EVP_R_DECODE_ERROR: u32 = 114;
/// `ASN1_MAX_STRING_NEST`.
const MAX_STRING_NEST: u32 = 5;

/// Universal tag numbers.
mod ut {
    pub const BOOLEAN: u32 = 1;
    pub const INTEGER: u32 = 2;
    pub const BIT_STRING: u32 = 3;
    pub const NULL: u32 = 5;
    pub const OBJECT: u32 = 6;
    pub const ENUMERATED: u32 = 10;
    pub const SEQUENCE: u32 = 16;
    pub const SET: u32 = 17;
    pub const IA5STRING: u32 = 22;
    pub const UNIVERSALSTRING: u32 = 28;
    pub const BMPSTRING: u32 = 30;
}

fn raise(reason: u32) {
    err::raise(lib::ASN1, reason);
}

/// An `AlgorithmIdentifier`: the OID's contents and the parameter's
/// encoding, if there is one.
pub type Alg = (Vec<u8>, Option<Vec<u8>>);

/// A decoded `NETSCAPE_SPKI`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spki {
    /// `spkac->pubkey->algor`.
    pub_alg: Alg,
    /// `spkac->pubkey->public_key`: its unused bits and its bytes, the
    /// unused bits cleared.
    pub_unused: u8,
    pub_bits: Vec<u8>,
    /// `spkac->challenge`.
    challenge: Vec<u8>,
    /// `sig_algor`.
    sig_alg: Alg,
    /// `signature`.
    sig_unused: u8,
    signature: Vec<u8>,
}

/// An element's header as `asn1_check_tlen` reads it. For the indefinite
/// form `len` is everything after the header.
#[derive(Debug, Clone, Copy)]
struct Hdr {
    tag: u32,
    class: u8,
    cons: bool,
    inf: bool,
    hl: usize,
    len: usize,
}

/// `ASN1_get_object` and `asn1_get_length`; `None` once the error is
/// raised.
fn get_object(d: &[u8]) -> Option<Hdr> {
    let header_too_long = || {
        raise(reason::HEADER_TOO_LONG);
        None
    };
    let Some(&b0) = d.first() else {
        raise(reason::TOO_SMALL);
        return None;
    };
    // `max` counts the bytes from `p` on.
    let mut max = d.len() - 1;
    let mut p = 1;
    if max == 0 {
        return header_too_long();
    }
    let tag = if b0 & 0x1f == 0x1f {
        let mut l: u64 = 0;
        while d[p] & 0x80 != 0 {
            l = (l << 7) | u64::from(d[p] & 0x7f);
            p += 1;
            max -= 1;
            if max == 0 || l > u64::from(i32::MAX.unsigned_abs() >> 7) {
                return header_too_long();
            }
        }
        l = (l << 7) | u64::from(d[p] & 0x7f);
        p += 1;
        max -= 1;
        if max == 0 {
            return header_too_long();
        }
        u32::try_from(l).unwrap_or(u32::MAX)
    } else {
        u32::from(b0 & 0x1f)
    };
    let c = d[p];
    p += 1;
    max -= 1;
    let (inf, len) = if c == 0x80 {
        (true, 0)
    } else if c & 0x80 != 0 {
        let mut i = usize::from(c & 0x7f);
        if max < i + 1 {
            return header_too_long();
        }
        while i > 0 && d[p] == 0 {
            p += 1;
            i -= 1;
        }
        if i > 8 {
            return header_too_long();
        }
        let mut r: u64 = 0;
        for &b in &d[p..p + i] {
            r = (r << 8) | u64::from(b);
        }
        p += i;
        if r > i64::MAX.unsigned_abs() {
            return header_too_long();
        }
        (false, r)
    } else {
        (false, u64::from(c))
    };
    let cons = b0 & 0x20 != 0;
    if inf && !cons {
        return header_too_long();
    }
    let avail = d.len() - p;
    if len > avail as u64 {
        raise(reason::TOO_LONG);
        return None;
    }
    Some(Hdr {
        tag,
        class: b0 & 0xc0,
        cons,
        inf,
        hl: p,
        len: if inf {
            avail
        } else {
            usize::try_from(len).ok()?
        },
    })
}

/// `asn1_check_tlen`: the header, which must have universal tag `exp`
/// when one is given.
fn check_tlen(d: &[u8], exp: Option<u32>) -> Option<Hdr> {
    let Some(h) = get_object(d) else {
        raise(reason::BAD_OBJECT_HEADER);
        return None;
    };
    if let Some(t) = exp {
        if h.tag != t || h.class != 0 {
            raise(reason::WRONG_TAG);
            return None;
        }
    }
    Some(h)
}

/// `asn1_check_eoc`.
fn is_eoc(d: &[u8]) -> bool {
    d.len() >= 2 && d[0] == 0 && d[1] == 0
}

/// `asn1_template_noexp_d2i`: a field's failure adds a nested error.
fn template<T>(r: Option<T>) -> Option<T> {
    if r.is_none() {
        raise(err::R_NESTED_ASN1_ERROR);
    }
    r
}

/// `asn1_item_embed_d2i` for a SEQUENCE of `n` fields, the first
/// `required` of them mandatory: `field(i, rest)` decodes field `i` and
/// returns the bytes it used. Returns the bytes the SEQUENCE used.
fn sequence(
    d: &[u8],
    n: usize,
    required: usize,
    mut field: impl FnMut(usize, &[u8]) -> Option<usize>,
) -> Option<usize> {
    if d.is_empty() {
        raise(reason::TOO_SMALL);
        return None;
    }
    let Some(h) = check_tlen(d, Some(ut::SEQUENCE)) else {
        raise(err::R_NESTED_ASN1_ERROR);
        return None;
    };
    if !h.cons {
        raise(reason::SEQUENCE_NOT_CONSTRUCTED);
        return None;
    }
    let mut p = h.hl;
    let mut len = h.len;
    let mut seq_eoc = h.inf;
    let mut i = 0;
    while i < n && len > 0 {
        if is_eoc(&d[p..p + len]) {
            if !seq_eoc {
                raise(reason::UNEXPECTED_EOC);
                return None;
            }
            p += 2;
            len -= 2;
            seq_eoc = false;
            break;
        }
        let used = field(i, &d[p..p + len])?;
        p += used;
        len -= used;
        i += 1;
    }
    if seq_eoc {
        if !is_eoc(&d[p..p + len]) {
            raise(reason::MISSING_EOC);
            return None;
        }
        p += 2;
    }
    if !h.inf && len != 0 {
        raise(reason::SEQUENCE_LENGTH_MISMATCH);
        return None;
    }
    if i < required {
        raise(reason::FIELD_MISSING);
        return None;
    }
    Some(p)
}

/// `asn1_find_end`: the length of indefinite-length contents through their
/// end-of-contents octets.
fn find_end(d: &[u8]) -> Option<usize> {
    let mut expected_eoc: u32 = 1;
    let mut p = 0;
    while p < d.len() {
        if is_eoc(&d[p..]) {
            p += 2;
            expected_eoc -= 1;
            if expected_eoc == 0 {
                break;
            }
            continue;
        }
        let Some(h) = check_tlen(&d[p..], None) else {
            raise(err::R_NESTED_ASN1_ERROR);
            return None;
        };
        p += h.hl;
        if h.inf {
            expected_eoc += 1;
        } else {
            p += h.len;
        }
    }
    if expected_eoc != 0 {
        raise(reason::MISSING_EOC);
        return None;
    }
    Some(p)
}

/// `asn1_collect`: the contents of a constructed string's primitive
/// parts, appended to `buf`. Returns the bytes used.
fn collect(d: &[u8], mut inf: bool, depth: u32, buf: &mut Vec<u8>) -> Option<usize> {
    let mut p = 0;
    while p < d.len() {
        if is_eoc(&d[p..]) {
            if !inf {
                raise(reason::UNEXPECTED_EOC);
                return None;
            }
            p += 2;
            inf = false;
            break;
        }
        let Some(h) = check_tlen(&d[p..], None) else {
            raise(err::R_NESTED_ASN1_ERROR);
            return None;
        };
        p += h.hl;
        if h.cons {
            if depth >= MAX_STRING_NEST {
                raise(reason::NESTED_ASN1_STRING);
                return None;
            }
            p += collect(&d[p..p + h.len], h.inf, depth + 1, buf)?;
        } else {
            buf.extend_from_slice(&d[p..p + h.len]);
            p += h.len;
        }
    }
    if inf {
        raise(reason::MISSING_EOC);
        return None;
    }
    Some(p)
}

/// `c2i_ibuf`'s checks of an INTEGER's contents.
fn integer_ok(c: &[u8]) -> bool {
    let Some(&first) = c.first() else {
        raise(reason::ILLEGAL_ZERO_CONTENT);
        return false;
    };
    if c.len() == 1 {
        return true;
    }
    let neg = first & 0x80;
    let pad = match first {
        0 => true,
        0xff => c[1..].iter().any(|&b| b != 0),
        _ => false,
    };
    if pad && neg == c[1] & 0x80 {
        raise(reason::ILLEGAL_PADDING);
        return false;
    }
    true
}

/// `asn1_ex_c2i`: the contents of a primitive of universal type `utype`,
/// as `i2c` writes them back (a BIT STRING's unused bits cleared).
fn c2i(utype: u32, mut c: Vec<u8>) -> Option<Vec<u8>> {
    let fail = |r: u32| {
        raise(r);
        None
    };
    match utype {
        ut::OBJECT if !super::object_ok(&c) => fail(reason::INVALID_OBJECT_ENCODING),
        ut::NULL if !c.is_empty() => fail(reason::NULL_IS_WRONG_LENGTH),
        ut::BOOLEAN if c.len() != 1 => fail(reason::BOOLEAN_IS_WRONG_LENGTH),
        ut::BIT_STRING => {
            let Some(&unused) = c.first() else {
                return fail(reason::STRING_TOO_SHORT);
            };
            if unused > 7 {
                return fail(reason::INVALID_BIT_STRING_BITS_LEFT);
            }
            if let Some(last) = c.get_mut(1..).and_then(<[u8]>::last_mut) {
                *last &= 0xff << unused;
            }
            Some(c)
        }
        ut::INTEGER | ut::ENUMERATED if !integer_ok(&c) => None,
        ut::BMPSTRING if c.len() & 1 != 0 => fail(reason::BMPSTRING_IS_WRONG_LENGTH),
        ut::UNIVERSALSTRING if c.len() & 3 != 0 => fail(reason::UNIVERSALSTRING_IS_WRONG_LENGTH),
        _ => Some(c),
    }
}

/// What `asn1_d2i_ex_primitive` decoded.
enum Value {
    /// A primitive's tag and contents.
    Prim(u32, Vec<u8>),
    /// A SEQUENCE, SET or non-universal element inside an ANY, kept as
    /// encoded.
    Raw(Vec<u8>),
}

/// `asn1_d2i_ex_primitive` of universal type `want`, or of an ANY when
/// `want` is `None`. Returns the bytes used.
fn primitive(d: &[u8], want: Option<u32>) -> Option<(usize, Value)> {
    if d.is_empty() {
        raise(reason::TOO_SMALL);
        return None;
    }
    let (utype, other) = if let Some(t) = want {
        (t, false)
    } else {
        let Some(h) = check_tlen(d, None) else {
            raise(err::R_NESTED_ASN1_ERROR);
            return None;
        };
        (h.tag, h.class != 0)
    };
    let Some(h) = check_tlen(d, (!other).then_some(utype)) else {
        raise(err::R_NESTED_ASN1_ERROR);
        return None;
    };
    if want.is_none() && (other || utype == ut::SEQUENCE || utype == ut::SET) {
        if !other && !h.cons {
            raise(reason::TYPE_NOT_CONSTRUCTED);
            return None;
        }
        let end = h.hl + if h.inf { find_end(&d[h.hl..])? } else { h.len };
        return Some((end, Value::Raw(d[..end].to_vec())));
    }
    let (used, contents) = if h.cons {
        if matches!(
            utype,
            ut::NULL | ut::BOOLEAN | ut::OBJECT | ut::INTEGER | ut::ENUMERATED
        ) {
            raise(reason::TYPE_NOT_PRIMITIVE);
            return None;
        }
        let mut buf = Vec::new();
        let n = collect(&d[h.hl..h.hl + h.len], h.inf, 0, &mut buf)?;
        (h.hl + n, buf)
    } else {
        (h.hl + h.len, d[h.hl..h.hl + h.len].to_vec())
    };
    Some((used, Value::Prim(utype, c2i(utype, contents)?)))
}

/// A primitive field of universal type `t`: the bytes used and its
/// contents.
fn prim(d: &[u8], t: u32) -> Option<(usize, Vec<u8>)> {
    match primitive(d, Some(t))? {
        (n, Value::Prim(_, c)) => Some((n, c)),
        (n, Value::Raw(r)) => Some((n, r)),
    }
}

/// An ANY field: the bytes used and its `i2d` encoding.
pub(super) fn any(d: &[u8]) -> Option<(usize, Vec<u8>)> {
    match primitive(d, None)? {
        (n, Value::Prim(t, c)) => Some((n, tlv(t, &c))),
        (n, Value::Raw(r)) => Some((n, r)),
    }
}

/// `ASN1_put_object` of a universal primitive, then its contents.
fn tlv(tag: u32, contents: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(contents.len() + 8);
    if tag < 31 {
        out.push(u8::try_from(tag).unwrap_or(0));
    } else {
        out.push(0x1f);
        let mut groups = Vec::new();
        let mut t = tag;
        loop {
            groups.push(u8::try_from(t & 0x7f).unwrap_or(0));
            t >>= 7;
            if t == 0 {
                break;
            }
        }
        for (i, g) in groups.iter().enumerate().rev() {
            out.push(if i == 0 { *g } else { g | 0x80 });
        }
    }
    let mut w = asn1::Writer::new();
    w.tlv(0, contents);
    out.extend_from_slice(&w.finish()[1..]);
    out
}

/// `X509_ALGOR`: `SEQUENCE { algorithm OBJECT, parameter ANY OPTIONAL }`.
fn d2i_algor(d: &[u8]) -> Option<(usize, Alg)> {
    let mut oid = Vec::new();
    let mut param = None;
    let n = sequence(d, 2, 1, |i, rest| {
        if i == 0 {
            let (n, v) = template(prim(rest, ut::OBJECT))?;
            oid = v;
            Some(n)
        } else {
            let (n, v) = template(any(rest))?;
            param = Some(v);
            Some(n)
        }
    })?;
    Some((n, (oid, param)))
}

/// `X509_PUBKEY_INTERNAL`: `SEQUENCE { algor, public_key BIT STRING }`.
fn d2i_pubkey(d: &[u8]) -> Option<(usize, Alg, Vec<u8>)> {
    let mut alg = None;
    let mut bits = Vec::new();
    let n = sequence(d, 2, 2, |i, rest| {
        if i == 0 {
            let (n, a) = template(d2i_algor(rest))?;
            alg = Some(a);
            Some(n)
        } else {
            let (n, b) = template(prim(rest, ut::BIT_STRING))?;
            bits = b;
            Some(n)
        }
    })?;
    Some((n, alg?, bits))
}

/// The bytes a `NETSCAPE_SPKAC` used, its public key's algorithm and bits,
/// and its challenge.
type SpkacFields = (usize, (Alg, Vec<u8>), Vec<u8>);

/// `NETSCAPE_SPKAC`: `SEQUENCE { pubkey X509_PUBKEY, challenge IA5STRING }`.
fn d2i_spkac(d: &[u8]) -> Option<SpkacFields> {
    let mut key = None;
    let mut challenge = Vec::new();
    let n = sequence(d, 2, 2, |i, rest| {
        if i == 0 {
            let (n, alg, bits) = template(d2i_pubkey(rest))?;
            key = Some((alg, bits));
            Some(n)
        } else {
            let (n, c) = template(prim(rest, ut::IA5STRING))?;
            challenge = c;
            Some(n)
        }
    })?;
    Some((n, key?, challenge))
}

/// The DER of an `AlgorithmIdentifier`.
fn algor_der(a: &Alg) -> Vec<u8> {
    let mut w = asn1::Writer::new();
    w.seq(|s| {
        s.oid(&a.0);
        if let Some(p) = &a.1 {
            s.raw(p);
        }
    });
    w.finish()
}

impl Spki {
    /// `d2i_NETSCAPE_SPKI`.
    pub fn d2i(d: &[u8]) -> Option<Spki> {
        let mut spkac = None;
        let mut sig_alg = None;
        let mut sig = Vec::new();
        sequence(d, 3, 3, |i, rest| match i {
            0 => {
                let (n, key, challenge) = template(d2i_spkac(rest))?;
                spkac = Some((key, challenge));
                Some(n)
            }
            1 => {
                let (n, a) = template(d2i_algor(rest))?;
                sig_alg = Some(a);
                Some(n)
            }
            _ => {
                let (n, b) = template(prim(rest, ut::BIT_STRING))?;
                sig = b;
                Some(n)
            }
        })?;
        let (((pub_alg, pub_bits), challenge), sig_alg) = (spkac?, sig_alg?);
        let (&pub_unused, pub_bits) = pub_bits.split_first()?;
        let (&sig_unused, signature) = sig.split_first()?;
        Some(Spki {
            pub_alg,
            pub_unused,
            pub_bits: pub_bits.to_vec(),
            challenge,
            sig_alg,
            sig_unused,
            signature: signature.to_vec(),
        })
    }

    /// `NETSCAPE_SPKI_b64_decode` of the first `len` bytes of a C string
    /// whose contents are `s`: any byte past them is its terminating NUL.
    pub fn b64_decode(s: &[u8], len: usize) -> Option<Spki> {
        let mut der = Vec::with_capacity(len / 4 * 3);
        if len > s.len() || pem::decode_block(s, &mut der).is_none() {
            err::raise(lib::X509, X509_R_BASE64_DECODE_ERROR);
            return None;
        }
        Spki::d2i(&der)
    }

    /// `spkac->pubkey` as `i2d_X509_PUBKEY` writes it, or with the public
    /// key's bits whole (as the key decoders read them) when `whole`.
    fn pubkey_der(&self, whole: bool) -> Vec<u8> {
        let mut bits = Vec::with_capacity(self.pub_bits.len() + 1);
        bits.push(if whole { 0 } else { self.pub_unused });
        bits.extend_from_slice(&self.pub_bits);
        let mut w = asn1::Writer::new();
        w.seq(|s| {
            s.raw(&algor_der(&self.pub_alg))
                .tlv(asn1::tag::BIT_STRING, &bits);
        });
        w.finish()
    }

    /// `spkac` as `ASN1_item_i2d` writes it: the signed data.
    pub fn spkac_der(&self) -> Vec<u8> {
        spkac_der(&self.pubkey_der(false), &self.challenge)
    }

    /// `spkac->challenge`.
    pub fn challenge(&self) -> &[u8] {
        &self.challenge
    }

    /// `X509_PUBKEY_get`: the key, or `EVP_R_DECODE_ERROR`.
    pub fn public_key(&self) -> Option<Pkey> {
        let mark = err::set_mark();
        let key = Pkey::from_spki(&self.pubkey_der(true));
        err::pop_to_mark(mark);
        if key.is_none() {
            err::raise(lib::EVP, EVP_R_DECODE_ERROR);
        }
        key
    }

    /// `NETSCAPE_SPKI_verify`: 1, 0 or -1; `None` for an SM2 key, which
    /// is not ported.
    pub fn verify(&self, k: &Pkey) -> Option<i32> {
        verify::item_verify(
            &self.sig_alg,
            self.sig_unused,
            &self.signature,
            &self.spkac_der(),
            k,
        )
    }
}

/// A `NETSCAPE_SPKAC`'s DER from its public key's and its challenge.
fn spkac_der(pubkey: &[u8], challenge: &[u8]) -> Vec<u8> {
    let mut w = asn1::Writer::new();
    w.seq(|s| {
        s.raw(pubkey).tlv(0x16, challenge);
    });
    w.finish()
}

/// `RSA_PSS_PARAMS_30`'s digest NIDs (the RFC 8017 `OAEP-PSSDigestAlgorithms`).
fn pss_digest_nid(a: MdAlg) -> Option<i32> {
    Some(match a {
        MdAlg::Sha1 => 64,
        MdAlg::Sha224 => 675,
        MdAlg::Sha256 => 672,
        MdAlg::Sha384 => 673,
        MdAlg::Sha512 => 674,
        MdAlg::Sha512_224 => 1094,
        MdAlg::Sha512_256 => 1095,
        _ => return None,
    })
}

/// The OID arcs of a signature algorithm, as `OBJ_txt2obj` reads them.
fn arcs(s: &str) -> Vec<u8> {
    asn1::oid_from_dotted(s).unwrap_or_default()
}

/// `ossl_DER_w_algorithmIdentifier_MDWithRSAEncryption`'s OIDs.
fn rsa_sig_oid(a: MdAlg) -> Option<Vec<u8>> {
    Some(arcs(match a {
        MdAlg::Md5 => "1.2.840.113549.1.1.4",
        MdAlg::Sha1 => "1.2.840.113549.1.1.5",
        MdAlg::Sha224 => "1.2.840.113549.1.1.14",
        MdAlg::Sha256 => "1.2.840.113549.1.1.11",
        MdAlg::Sha384 => "1.2.840.113549.1.1.12",
        MdAlg::Sha512 => "1.2.840.113549.1.1.13",
        MdAlg::Sha512_224 => "1.2.840.113549.1.1.15",
        MdAlg::Sha512_256 => "1.2.840.113549.1.1.16",
        MdAlg::Ripemd160 => "1.3.36.3.3.1.2",
        MdAlg::Sha3_224 => "2.16.840.1.101.3.4.3.13",
        MdAlg::Sha3_256 => "2.16.840.1.101.3.4.3.14",
        MdAlg::Sha3_384 => "2.16.840.1.101.3.4.3.15",
        MdAlg::Sha3_512 => "2.16.840.1.101.3.4.3.16",
        _ => return None,
    }))
}

/// `ossl_DER_w_algorithmIdentifier_DSA_with_MD`'s OIDs.
fn dsa_sig_oid(a: MdAlg) -> Option<Vec<u8>> {
    Some(arcs(match a {
        MdAlg::Sha1 => "1.2.840.10040.4.3",
        MdAlg::Sha224 => "2.16.840.1.101.3.4.3.1",
        MdAlg::Sha256 => "2.16.840.1.101.3.4.3.2",
        MdAlg::Sha384 => "2.16.840.1.101.3.4.3.3",
        MdAlg::Sha512 => "2.16.840.1.101.3.4.3.4",
        MdAlg::Sha3_224 => "2.16.840.1.101.3.4.3.5",
        MdAlg::Sha3_256 => "2.16.840.1.101.3.4.3.6",
        MdAlg::Sha3_384 => "2.16.840.1.101.3.4.3.7",
        MdAlg::Sha3_512 => "2.16.840.1.101.3.4.3.8",
        _ => return None,
    }))
}

/// `ossl_DER_w_algorithmIdentifier_ECDSA_with_MD`'s OIDs.
fn ecdsa_sig_oid(a: MdAlg) -> Option<Vec<u8>> {
    Some(arcs(match a {
        MdAlg::Sha1 => "1.2.840.10045.4.1",
        MdAlg::Sha224 => "1.2.840.10045.4.3.1",
        MdAlg::Sha256 => "1.2.840.10045.4.3.2",
        MdAlg::Sha384 => "1.2.840.10045.4.3.3",
        MdAlg::Sha512 => "1.2.840.10045.4.3.4",
        MdAlg::Sha3_224 => "2.16.840.1.101.3.4.3.9",
        MdAlg::Sha3_256 => "2.16.840.1.101.3.4.3.10",
        MdAlg::Sha3_384 => "2.16.840.1.101.3.4.3.11",
        MdAlg::Sha3_512 => "2.16.840.1.101.3.4.3.12",
        _ => return None,
    }))
}

/// The signature's `OSSL_SIGNATURE_PARAM_ALGORITHM_ID`: the provider's
/// `AlgorithmIdentifier` for the key and digest, or `None` (DSA and ECDSA
/// have none for a digest without an OID, and say nothing).
fn signature_aid(pkey: &Pkey, md: Option<MdAlg>) -> Option<Vec<u8>> {
    let mut w = asn1::Writer::new();
    match (pkey.key(), md) {
        (Key::Rsa(k), Some(a)) => {
            // rsa_generate_signature_aid: RSA_PKCS1_PSS_PADDING, then
            // RSA_PKCS1_PADDING.
            if let Some((mgf1, salt)) = crate::asym::pss_key_mode(k, a) {
                let salt = if salt < 0 {
                    // rsa_pss_compute_saltlen: the maximum.
                    let mut s = i64::try_from(k.size()).ok()? - i64::try_from(a.size()).ok()? - 2;
                    if k.bits() & 7 == 1 {
                        s -= 1;
                    }
                    s
                } else {
                    i64::from(salt)
                };
                let params = match (pss_digest_nid(a), pss_digest_nid(mgf1), i32::try_from(salt)) {
                    (Some(md_nid), Some(mgf1_nid), Ok(salt)) if salt >= 0 => {
                        rsa::pss_params_encode(&rsa::PssParams30 {
                            md_nid,
                            mgf1_nid,
                            salt,
                            trailer: 1,
                        })
                    }
                    _ => None,
                };
                let Some(params) = params else {
                    err::raise(lib::PROV, err::R_INTERNAL_ERROR);
                    return None;
                };
                w.seq(|s| {
                    s.oid(oid::RSA_PSS).raw(&params);
                });
            } else {
                let Some(o) = rsa_sig_oid(a) else {
                    err::raise(lib::PROV, err::R_UNSUPPORTED);
                    return None;
                };
                w.seq(|s| {
                    s.oid(&o).null();
                });
            }
        }
        (Key::Dsa(_), Some(a)) => {
            let o = dsa_sig_oid(a)?;
            w.seq(|s| {
                s.oid(&o);
            });
        }
        (Key::Ec { .. }, Some(a)) => {
            let o = ecdsa_sig_oid(a)?;
            w.seq(|s| {
                s.oid(&o);
            });
        }
        (Key::Ecx(k), None) => {
            let o = arcs(match k.kind {
                EcxKind::Ed25519 => "1.3.101.112",
                EcxKind::Ed448 => "1.3.101.113",
                _ => return None,
            });
            w.seq(|s| {
                s.oid(&o);
            });
        }
        _ => return None,
    }
    Some(w.finish())
}

/// `NETSCAPE_SPKI_set_pubkey`, `NETSCAPE_SPKI_sign` and
/// `NETSCAPE_SPKI_b64_encode` of a new SPKAC whose public key encodes as
/// `pubkey` (its `SubjectPublicKeyInfo`). `None` once the signing errors
/// are raised.
pub fn sign_new(pubkey: &[u8], challenge: &[u8], pkey: &Pkey, md: Md) -> Option<String> {
    let signed = sign_item(pkey, md, |_| spkac_der(pubkey, challenge))?;
    Some(pem::encode_base64(&signed.to_der()))
}

/// What [`sign_item`] makes: the signed encoding, the signature's
/// `AlgorithmIdentifier` and the contents of its BIT STRING.
pub(crate) struct Signed {
    pub tbs: Vec<u8>,
    pub aid: Vec<u8>,
    pub bits: Vec<u8>,
}

impl Signed {
    /// The SEQUENCE of the three, as `X509`, `X509_REQ` and
    /// `NETSCAPE_SPKI` encode them.
    pub fn to_der(&self) -> Vec<u8> {
        let mut w = asn1::Writer::new();
        w.seq(|s| {
            s.raw(&self.tbs)
                .raw(&self.aid)
                .tlv(asn1::tag::BIT_STRING, &self.bits);
        });
        w.finish()
    }
}

/// `ASN1_item_sign_ex(it, …, pkey, md)`: `EVP_DigestSignInit`, then
/// `ASN1_item_sign_ctx`, which sets the signature's `AlgorithmIdentifier`
/// before it encodes the item (`tbs`, given the identifier, which a
/// certificate carries inside). `None` once the errors are raised.
pub(crate) fn sign_item(pkey: &Pkey, md: Md, tbs: impl FnOnce(&[u8]) -> Vec<u8>) -> Option<Signed> {
    let alg = crate::asym::sign_init(Some(md), pkey)?;
    let aid = signature_aid(pkey, alg)?;
    let tbs = tbs(&aid);
    let Some(sig) = crate::asym::digest_sign(alg, pkey, &tbs, None) else {
        err::raise(lib::ASN1, 6 | err::COMMON); // ERR_R_EVP_LIB
        return None;
    };
    let mut bits = Vec::with_capacity(sig.len() + 1);
    bits.push(0);
    bits.extend_from_slice(&sig);
    Some(Signed { tbs, aid, bits })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain() -> Vec<u64> {
        let mut v = Vec::new();
        loop {
            let e = err::get_error();
            if e == 0 {
                return v;
            }
            v.push(e);
        }
    }

    fn decode_err(der: &[u8]) -> Vec<u64> {
        drain();
        assert!(Spki::d2i(der).is_none());
        drain()
    }

    // The error chains d2i_NETSCAPE_SPKI leaves in OpenSSL 3.0.13 (from
    // openssl_spki_verify under /usr/bin/php8.5).
    #[test]
    fn decode_errors_as_libcrypto() {
        const NESTED: u64 = 0x0688_010A;
        assert_eq!(decode_err(b""), vec![0x0680_00E0]);
        assert_eq!(decode_err(b"\x30\x00\x00"), vec![0x0680_0079]);
        assert_eq!(
            decode_err(b"\x69\xb7\x1d"),
            vec![0x0680_007B, 0x0680_0066, NESTED]
        );
        assert_eq!(
            decode_err(b"\x30\x05\x00"),
            vec![0x0680_009B, 0x0680_0066, NESTED]
        );
        assert_eq!(decode_err(b"\x31\x00"), vec![0x0680_00A8, NESTED]);
        assert_eq!(decode_err(b"\x10\x00"), vec![0x0680_0095]);
        assert_eq!(decode_err(b"\x3f\x81\x01\x00"), vec![0x0680_00A8, NESTED]);
        assert_eq!(
            decode_err(b"\x04\x80\x00\x00"),
            vec![0x0680_007B, 0x0680_0066, NESTED]
        );
        assert_eq!(
            decode_err(b"\x30\x81"),
            vec![0x0680_007B, 0x0680_0066, NESTED]
        );
        assert_eq!(
            decode_err(b"\x30\x89\x00\x00\x00\x00\x00\x00\x00\x00\x02\x30\x00"),
            vec![0x0680_0079, NESTED]
        );
        assert_eq!(decode_err(b"\x30\x02\x00\x00"), vec![0x0680_009F]);
        assert_eq!(decode_err(b"\x30\x80\x30\x00"), vec![0x0680_0079, NESTED]);
    }

    #[test]
    fn primitives_and_any() {
        drain();
        // A constructed, indefinite-length IA5String collects its parts.
        let (n, c) = prim(b"\x36\x80\x04\x02ch\x04\x02al\x00\x00", ut::IA5STRING).expect("ia5");
        assert_eq!((n, c.as_slice()), (12, &b"chal"[..]));
        // A BIT STRING's unused bits are cleared.
        assert_eq!(
            prim(b"\x03\x02\x07\xff", ut::BIT_STRING).map(|v| v.1),
            Some(vec![7, 0x80])
        );
        // ANY keeps a SEQUENCE as encoded, finding an indefinite end.
        assert_eq!(any(b"\x30\x80\x05\x00\x00\x00\x01").map(|v| v.0), Some(6));
        assert_eq!(
            any(b"\xa0\x02\x05\x00").map(|v| v.1),
            Some(b"\xa0\x02\x05\x00".to_vec())
        );
        assert_eq!(drain(), Vec::<u64>::new());
        for (der, reason) in [
            (&b"\x05\x01\x00"[..], 0x0680_0090),
            (b"\x02\x02\x00\x01", 0x0680_00DD),
            (b"\x02\x00", 0x0680_00DE),
            (b"\x01\x02\x00\x00", 0x0680_006A),
            (b"\x25\x00", 0x0680_00C3),
            (b"\x10\x00", 0x0680_009C),
            (b"\x06\x00", 0x0680_00D8),
            (b"\x06\x02\x2a\x86", 0x0680_00D8),
            (b"\x06\x03\x2a\x80\x01", 0x0680_00D8),
            (b"\x03\x00", 0x0680_0098),
            (b"\x03\x01\x08", 0x0680_00DC),
        ] {
            assert!(any(der).is_none(), "{der:x?}");
            assert_eq!(drain(), vec![reason], "{der:x?}");
        }
        assert_eq!(tlv(64, b"x"), b"\x1f\x40\x01x".to_vec());
        assert_eq!(tlv(200, b""), b"\x1f\x81\x48\x00".to_vec());
    }

    const ED_KEY: &str = "MC4CAQAwBQYDK2VwBCIEIM8Y3yto4f72EUWc1gfgb+5DL00htd02oThmUXE+nFkl";
    const EC_KEY: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg1b90sFXKXxrLYW1C\
        y0xYPNtgr2kEr9eyZdJOtqc5ysehRANCAATzqewD41HnqHWBFRhWFqCEzQWWX+7n\
        rlXMMn0Ka0S7XGoY4Rn9sRShKXYgszmqqGw77xuCYewjuX0pkaceCVNO";

    fn key(b64: &str) -> Pkey {
        let s: String = b64.split_whitespace().collect();
        Pkey::from_pkcs8(&pem::decode_base64(s.as_bytes()).expect("base64")).expect("key")
    }

    // openssl_spki_new under /usr/bin/php8.5: an ECDSA SPKAC verifies,
    // ECDSA has no AlgorithmIdentifier for MD5 and fails without an error,
    // and EdDSA refuses every digest, MD4 (which has no provider) included,
    // before fetching it.
    #[test]
    fn sign_as_libcrypto() {
        drain();
        let ec = key(EC_KEY);
        let pubkey = ec.spki_der().expect("spki");
        let b64 = sign_new(&pubkey, b"chal", &ec, Md::Provided(MdAlg::Sha256)).expect("signed");
        let spki = Spki::b64_decode(b64.as_bytes(), b64.len()).expect("decodes");
        assert_eq!(spki.challenge(), b"chal");
        assert_eq!(spki.sig_alg, (arcs("1.2.840.10045.4.3.2"), None));
        let k = spki.public_key().expect("key");
        assert_eq!(spki.verify(&k), Some(1));
        assert_eq!(sign_new(&pubkey, b"", &ec, Md::Provided(MdAlg::Md5)), None);
        assert_eq!(drain(), Vec::<u64>::new());
        let ed = key(ED_KEY);
        let pubkey = ed.spki_der().expect("spki");
        let md4 = Md::get_digestbyname("MD4").expect("md4");
        assert_eq!(sign_new(&pubkey, b"", &ed, md4), None);
        assert_eq!(drain(), vec![0x1C80_007A]);
        assert_eq!(sign_new(&pubkey, b"", &ed, Md::Provided(MdAlg::Sha1)), None);
        assert_eq!(drain(), vec![0x1C80_007A]);
    }

    #[test]
    fn base64_as_evp_decodeblock() {
        drain();
        assert!(Spki::b64_decode(b"MAA=", 4).is_none());
        assert_eq!(drain(), vec![0x0680_0079]);
        for (s, len) in [(&b"MAA"[..], 3), (b"MA*=", 4), (b"MAA=", 5), (b"MA A=", 5)] {
            assert!(Spki::b64_decode(s, len).is_none());
            assert_eq!(drain(), vec![0x0580_0076], "{s:?}");
        }
        assert!(Spki::b64_decode(b"    ", 4).is_none());
        assert_eq!(drain(), vec![0x0680_00E0]);
    }
}
