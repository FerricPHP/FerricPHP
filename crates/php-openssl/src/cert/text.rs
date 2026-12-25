// Derived from OpenSSL 3.0.13 crypto/x509/t_x509.c, crypto/x509/t_req.c,
// crypto/x509/x_name.c,
// crypto/x509/v3_prn.c, crypto/asn1/a_time.c, crypto/asn1/a_object.c,
// crypto/asn1/a_int.c, crypto/asn1/f_int.c, crypto/asn1/t_pkey.c,
// crypto/asn1_dsa.c, crypto/o_time.c, crypto/rsa/rsa_ameth.c,
// crypto/rsa/rsa_schemes.c, crypto/dsa/dsa_ameth.c, crypto/evp/p_lib.c,
// crypto/evp/ec_support.c, crypto/bio/bf_prefix.c and
// providers/implementations/encode_decode/encode_key2text.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `X509_print(bio, x)` (`X509_print_ex` with `XN_FLAG_COMPAT` and
//! `X509_FLAG_COMPAT`) and `X509_REQ_print`: the text
//! `openssl_x509_export($x, $out, false)` and `openssl_csr_export` put
//! before the PEM. [`x509_print`] gives `None` for what it does not
//! reproduce yet (DH and explicit-curve keys, keys it cannot decode, the
//! extension printers not ported, values whose decoding would leave errors
//! queued); the caller then prints with libcrypto.

use std::fmt::Write as _;

use super::req::{self, Req};
use super::{ext, nid2sn, obj2nid, obj2txt, verify, vt, Cert, Extension, Name, Time};
use crate::pk::asn1::Reader;
use crate::pk::bn::{self, Bn};
use crate::pk::dh_named;
use crate::pk::ecx::EcxKind;
use crate::pk::rsa::RsaKind;
use crate::pk::{err, Key, Pkey};

const NID_RSA_ENCRYPTION: i32 = 6;
const NID_RSA: i32 = 19;
const NID_DSA_WITH_SHA: i32 = 66;
const NID_DSA_2: i32 = 67;
const NID_DSA_WITH_SHA1_2: i32 = 70;
const NID_DSA_WITH_SHA1: i32 = 113;
const NID_DSA: i32 = 116;
const NID_MGF1: i32 = 911;
const NID_RSASSA_PSS: i32 = 912;
const NID_SHA1: i32 = 64;

/// `"%*s"`: `n` spaces.
fn pad(out: &mut Vec<u8>, n: usize) {
    out.extend(std::iter::repeat_n(b' ', n));
}

/// `BIO_indent(bp, n, 128)`.
fn bio_indent(out: &mut Vec<u8>, n: usize) {
    pad(out, n.min(128));
}

/// `i2a_ASN1_OBJECT`; `None` for an encoding it would print as
/// `<INVALID>` with a dump.
pub(super) fn i2a_object(der: &[u8]) -> Option<String> {
    let s = obj2txt(der, false, usize::MAX);
    (!s.is_empty()).then_some(s)
}

/// `c2i_ibuf`: the sign and magnitude `c2i_ASN1_INTEGER` keeps (one pad
/// octet dropped); `None` where it raises an error.
pub(super) fn c2i_ibuf(p: &[u8]) -> Option<(bool, Vec<u8>)> {
    let (&first, rest) = p.split_first()?;
    let neg = first & 0x80 != 0;
    if rest.is_empty() {
        return Some((
            neg,
            vec![if neg {
                (first ^ 0xff).wrapping_add(1)
            } else {
                first
            }],
        ));
    }
    let pad = first == 0 || (first == 0xff && rest.iter().any(|&b| b != 0));
    if pad && neg == (rest[0] & 0x80 != 0) {
        return None;
    }
    let body = if pad { rest } else { p };
    if !neg {
        return Some((false, body.to_vec()));
    }
    // twos_complement(dst, src, len, 0xff).
    let mut mag = vec![0u8; body.len()];
    let mut carry = 1u32;
    for (d, &s) in mag.iter_mut().zip(body).rev() {
        carry += u32::from(s ^ 0xff);
        *d = carry.to_le_bytes()[0];
        carry >>= 8;
    }
    Some((true, mag))
}

/// `ASN1_INTEGER_get`: `-1` for a value that does not fit in a `long`.
fn integer_get(neg: bool, mag: &[u8]) -> i64 {
    if mag.len() > 8 {
        return -1;
    }
    let r = mag.iter().fold(0u64, |a, &b| (a << 8) | u64::from(b));
    match (neg, i64::try_from(r)) {
        (false, Ok(v)) => v,
        (true, Ok(v)) => -v,
        (true, Err(_)) if r == 1 << 63 => i64::MIN,
        _ => -1,
    }
}

/// `i2a_ASN1_INTEGER`.
pub(super) fn i2a_integer(out: &mut Vec<u8>, neg: bool, mag: &[u8]) {
    if neg {
        out.push(b'-');
    }
    if mag.is_empty() {
        out.extend_from_slice(b"00");
    }
    for (i, b) in mag.iter().enumerate() {
        if i != 0 && i % 35 == 0 {
            out.extend_from_slice(b"\\\n");
        }
        out.extend_from_slice(format!("{b:02X}").as_bytes());
    }
}

/// `X509_signature_dump`.
fn signature_dump(out: &mut Vec<u8>, sig: &[u8], indent: usize) {
    let n = sig.len();
    for (i, b) in sig.iter().enumerate() {
        if i % 18 == 0 {
            if i > 0 {
                out.push(b'\n');
            }
            bio_indent(out, indent);
        }
        out.extend_from_slice(format!("{b:02x}{}", if i + 1 == n { "" } else { ":" }).as_bytes());
    }
    out.push(b'\n');
}

/// A BIT STRING's data as `c2i_ASN1_BIT_STRING` keeps it: the unused bits
/// of the last octet cleared; `None` where it raises an error.
fn bit_string_data(contents: &[u8]) -> Option<Vec<u8>> {
    let (&unused, data) = contents.split_first()?;
    if unused > 7 {
        return None;
    }
    let mut v = data.to_vec();
    if let Some(last) = v.last_mut() {
        *last &= 0xff << unused;
    }
    Some(v)
}

/// The decoded `RSASSA-PSS-params` of a signature algorithm.
struct PssPrint {
    hash: Option<Vec<u8>>,
    /// The mask generation OID and its hash's OID.
    mask: Option<(Vec<u8>, Vec<u8>)>,
    salt: Option<(bool, Vec<u8>)>,
    trailer: Option<(bool, Vec<u8>)>,
}

/// `d2i_X509_ALGOR` of a whole encoding: its OID; `None` where the decoder
/// would fail.
fn algor_oid(der: &[u8]) -> Option<Vec<u8>> {
    let mut top = Reader::new(der);
    let mut s = top.sequence().ok()?;
    let oid = s.oid().ok()?.to_vec();
    if !s.is_empty() {
        s.any().ok()?;
    }
    (s.is_empty() && top.is_empty()).then_some(oid)
}

/// `ossl_rsa_pss_decode`: `Ok(None)` where it gives NULL quietly,
/// `Err(())` where its decoding would raise errors.
fn pss_decode(params: Option<&[u8]>) -> Result<Option<PssPrint>, ()> {
    let Some(p) = params else { return Ok(None) };
    let mut top = Reader::new(p);
    let seq = top.any().map_err(|_| ())?;
    if seq.tag != 0x30 {
        return Ok(None);
    }
    let mut s = Reader::new(seq.value);
    let mut fields: [Option<&[u8]>; 4] = [None; 4];
    for (n, f) in (0u8..).zip(fields.iter_mut()) {
        if s.peek_tag() == Some(0xa0 | n) {
            let t = s.any().map_err(|_| ())?;
            let mut inner = Reader::new(t.value);
            let one = inner.any().map_err(|_| ())?;
            if !inner.is_empty() {
                return Err(());
            }
            *f = Some(one.raw);
        }
    }
    if !s.is_empty() {
        return Err(());
    }
    let hash = fields[0].map(algor_oid).map(|o| o.ok_or(())).transpose()?;
    let int = |d: &[u8]| -> Result<(bool, Vec<u8>), ()> {
        let t = Reader::new(d).expect(0x02).map_err(|_| ())?;
        c2i_ibuf(t.value).ok_or(())
    };
    let salt = fields[2].map(int).transpose()?;
    let trailer = fields[3].map(int).transpose()?;
    let mask = match fields[1] {
        None => None,
        Some(m) => {
            let mut top = Reader::new(m);
            let mut a = top.sequence().map_err(|_| ())?;
            let oid = a.oid().map_err(|_| ())?.to_vec();
            let param = if a.is_empty() {
                None
            } else {
                Some(a.any().map_err(|_| ())?)
            };
            if !a.is_empty() || !top.is_empty() {
                return Err(());
            }
            // ossl_x509_algor_mgf1_decode: NULL for another algorithm or
            // parameters that are not a SEQUENCE.
            if obj2nid(&oid) != NID_MGF1 {
                return Ok(None);
            }
            let Some(param) = param.filter(|t| t.tag == 0x30) else {
                return Ok(None);
            };
            Some((oid, algor_oid(param.raw).ok_or(())?))
        }
    };
    Ok(Some(PssPrint {
        hash,
        mask,
        salt,
        trailer,
    }))
}

/// `rsa_pss_param_print(bp, 0, pss, indent)`.
fn rsa_pss_param_print(out: &mut Vec<u8>, pss: Option<&PssPrint>, indent: usize) -> Option<()> {
    bio_indent(out, indent);
    let Some(pss) = pss else {
        out.extend_from_slice(b"(INVALID PSS PARAMETERS)\n");
        return Some(());
    };
    out.push(b'\n');
    bio_indent(out, indent);
    out.extend_from_slice(b"Hash Algorithm: ");
    match &pss.hash {
        Some(h) => out.extend_from_slice(i2a_object(h)?.as_bytes()),
        None => out.extend_from_slice(b"sha1 (default)"),
    }
    out.push(b'\n');
    bio_indent(out, indent);
    out.extend_from_slice(b"Mask Algorithm: ");
    match &pss.mask {
        Some((m, h)) => {
            out.extend_from_slice(i2a_object(m)?.as_bytes());
            out.extend_from_slice(b" with ");
            out.extend_from_slice(i2a_object(h)?.as_bytes());
        }
        None => out.extend_from_slice(b"mgf1 with sha1 (default)"),
    }
    out.push(b'\n');
    bio_indent(out, indent);
    out.extend_from_slice(b" Salt Length: 0x");
    match &pss.salt {
        Some((neg, mag)) => i2a_integer(out, *neg, mag),
        None => out.extend_from_slice(b"14 (default)"),
    }
    out.push(b'\n');
    bio_indent(out, indent);
    out.extend_from_slice(b"Trailer Field: 0x");
    match &pss.trailer {
        Some((neg, mag)) => i2a_integer(out, *neg, mag),
        None => out.extend_from_slice(b"01 (default)"),
    }
    out.push(b'\n');
    Some(())
}

/// `ASN1_bn_print`.
fn asn1_bn_print(out: &mut Vec<u8>, label: &str, n: &Bn, indent: usize) {
    bio_indent(out, indent);
    if bn::is_zero(n) {
        out.extend_from_slice(format!("{label} 0\n").as_bytes());
        return;
    }
    let mag = bn::to_be(n);
    if mag.len() <= 8 {
        let v = mag.iter().fold(0u64, |a, &b| (a << 8) | u64::from(b));
        out.extend_from_slice(format!("{label} {v} (0x{v:x})\n").as_bytes());
        return;
    }
    out.extend_from_slice(label.as_bytes());
    out.push(b'\n');
    let mut buf = Vec::with_capacity(mag.len() + 1);
    if mag[0] & 0x80 != 0 {
        buf.push(0);
    }
    buf.extend_from_slice(&mag);
    // ASN1_buf_print.
    let len = buf.len();
    for (i, b) in buf.iter().enumerate() {
        if i % 15 == 0 {
            if i > 0 {
                out.push(b'\n');
            }
            bio_indent(out, indent + 4);
        }
        out.extend_from_slice(format!("{b:02x}{}", if i + 1 == len { "" } else { ":" }).as_bytes());
    }
    out.push(b'\n');
}

/// `ossl_decode_der_length`.
fn der_length<'a>(p: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (&b, rest) = p.split_first()?;
    let (len, rest) = match b {
        0..=0x7f => (usize::from(b), rest),
        0x81 => {
            let (&l, rest) = rest.split_first()?;
            (usize::from(l), rest)
        }
        0x82 => {
            let (l, rest) = rest.split_first_chunk::<2>()?;
            (usize::from(u16::from_be_bytes(*l)), rest)
        }
        _ => return None,
    };
    if rest.len() < len {
        return None;
    }
    let (body, rest) = rest.split_at(len);
    *p = rest;
    Some(body)
}

/// `ossl_decode_der_integer`: a non-negative minimal INTEGER.
fn der_integer(p: &mut &[u8]) -> Option<Bn> {
    let (&t, rest) = p.split_first()?;
    if t != 0x02 {
        return None;
    }
    let mut rest = rest;
    let c = der_length(&mut rest)?;
    *p = rest;
    let (&first, tail) = c.split_first()?;
    if first & 0x80 != 0 {
        return None;
    }
    if first == 0 && tail.first().is_some_and(|&b| b & 0x80 == 0) {
        return None;
    }
    Some(bn::from_be(c))
}

/// `d2i_DSA_SIG` (`ossl_decode_der_dsa_sig`; data after it is ignored).
fn decode_dsa_sig(sig: &[u8]) -> Option<(Bn, Bn)> {
    let (&t, mut rest) = sig.split_first()?;
    if t != 0x30 {
        return None;
    }
    let mut c = der_length(&mut rest)?;
    let r = der_integer(&mut c)?;
    let s = der_integer(&mut c)?;
    c.is_empty().then_some((r, s))
}

/// `X509_signature_print`; `None` where libcrypto's printing is needed.
fn signature_print(
    out: &mut Vec<u8>,
    alg: &(Vec<u8>, Option<Vec<u8>>),
    sig: Option<&[u8]>,
) -> Option<()> {
    let indent = 8;
    out.extend_from_slice(b"    Signature Algorithm: ");
    out.extend_from_slice(i2a_object(&alg.0)?.as_bytes());
    if sig.is_some() {
        out.extend_from_slice(b"\n    Signature Value:");
    }
    let nid = obj2nid(&alg.0);
    let pkey = if nid == 0 {
        None
    } else {
        verify::find_sigid_algs(nid).map(|(_, p)| p)
    };
    match pkey {
        // rsa_sig_print.
        Some(NID_RSA_ENCRYPTION | NID_RSA | NID_RSASSA_PSS) => {
            if nid == NID_RSASSA_PSS {
                let pss = pss_decode(alg.1.as_deref()).ok()?;
                rsa_pss_param_print(out, pss.as_ref(), indent)?;
            } else {
                out.push(b'\n');
            }
            if let Some(s) = sig {
                signature_dump(out, s, indent);
            }
        }
        // dsa_sig_print.
        Some(NID_DSA | NID_DSA_2 | NID_DSA_WITH_SHA | NID_DSA_WITH_SHA1 | NID_DSA_WITH_SHA1_2) => {
            out.push(b'\n');
            if let Some(s) = sig {
                match decode_dsa_sig(s) {
                    Some((r, s)) => {
                        asn1_bn_print(out, "r:   ", &r, indent);
                        asn1_bn_print(out, "s:   ", &s, indent);
                    }
                    None => signature_dump(out, s, indent),
                }
            }
        }
        _ => {
            out.push(b'\n');
            if let Some(s) = sig {
                signature_dump(out, s, indent);
            }
        }
    }
    Some(())
}

/// `X509_NAME_print(bp, name, 0)`: the one-line form with `/` before
/// each upper-case short name turned into `, `.
fn name_print(out: &mut Vec<u8>, n: &Name) -> Option<()> {
    let line = n.oneline()?;
    let b = line.split(|&c| c == 0).next().unwrap_or_default();
    let Some(s) = b.get(1..) else { return Some(()) };
    let up = |k: usize| s.get(k).is_some_and(u8::is_ascii_uppercase);
    let eq = |k: usize| s.get(k) == Some(&b'=');
    let mut c = 0;
    for i in 0..=s.len() {
        let end = i == s.len();
        if end || (s[i] == b'/' && up(i + 1) && (eq(i + 2) || (up(i + 2) && eq(i + 3)))) {
            out.extend_from_slice(&s[c..i]);
            c = i + 1;
            if !end {
                out.extend_from_slice(b", ");
            }
        }
    }
    Some(())
}

/// A broken-down UTC time.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Tm {
    year: i32,
    mon: i32,
    mday: i32,
    hour: i32,
    min: i32,
    sec: i32,
}

fn leap_year(y: i32) -> i32 {
    i32::from(y % 400 == 0 || (y % 100 != 0 && y % 4 == 0))
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day number from [`days_from_civil`].
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `OPENSSL_gmtime_adj(tm, 0, offset)`: fails outside the years
/// 1900-9999 (and before the Julian day 0).
fn gmtime_adj(tm: &mut Tm, offset: i64) -> Option<()> {
    let days = days_from_civil(
        i64::from(tm.year) + 1900,
        i64::from(tm.mon) + 1,
        i64::from(tm.mday),
    );
    let secs = i64::from(tm.hour) * 3600 + i64::from(tm.min) * 60 + i64::from(tm.sec) + offset;
    let days = days + secs.div_euclid(86_400);
    let secs = secs.rem_euclid(86_400);
    // Julian day 0 is 24 November 4714 BC (proleptic Gregorian).
    if days < -2_440_588 {
        return None;
    }
    let (y, m, d) = civil_from_days(days);
    if !(1900..=9999).contains(&y) {
        return None;
    }
    let int = |v: i64| i32::try_from(v).ok();
    tm.year = int(y - 1900)?;
    tm.mon = int(m - 1)?;
    tm.mday = int(d)?;
    tm.hour = int(secs / 3600)?;
    tm.min = int(secs / 60 % 60)?;
    tm.sec = int(secs % 60)?;
    Some(())
}

/// Whether `ASN1_TIME_print` can print `t` (it prints "Bad time value" and
/// returns 0 otherwise, raising nothing).
pub(super) fn time_ok(t: &Time) -> bool {
    time_to_tm(t).is_some()
}

/// The `YYYYMMDDHHMMSSZ` of `ASN1_GENERALIZEDTIME_adj(s, 0, 0, secs)`:
/// `None` outside the years `OPENSSL_gmtime_adj` allows.
pub(super) fn generalized_from_epoch(secs: i64) -> Option<String> {
    let mut tm = Tm {
        year: 70,
        mon: 0,
        mday: 1,
        ..Tm::default()
    };
    gmtime_adj(&mut tm, secs)?;
    Some(format!(
        "{:04}{:02}{:02}{:02}{:02}{:02}Z",
        tm.year + 1900,
        tm.mon + 1,
        tm.mday,
        tm.hour,
        tm.min,
        tm.sec
    ))
}

/// The seconds since 1970 of `t` read as [`time_to_tm`] reads it: what
/// `ASN1_TIME_diff` and `ASN1_TIME_compare` order times by.
pub(super) fn time_to_epoch(t: &Time) -> Option<i64> {
    let tm = time_to_tm(t)?;
    let days = days_from_civil(
        i64::from(tm.year) + 1900,
        i64::from(tm.mon) + 1,
        i64::from(tm.mday),
    );
    Some(days * 86_400 + i64::from(tm.hour) * 3600 + i64::from(tm.min) * 60 + i64::from(tm.sec))
}

/// `ossl_asn1_time_to_tm` for a time without `ASN1_STRING_FLAG_X509_TIME`.
fn time_to_tm(t: &Time) -> Option<Tm> {
    const MIN: [i32; 9] = [0, 0, 1, 1, 0, 0, 0, 0, 0];
    const MAX: [i32; 9] = [99, 99, 12, 31, 23, 59, 59, 12, 59];
    const MDAYS: [i32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let utc = t.kind == vt::UTCTIME;
    let (min_l, end, btz) = match t.kind {
        vt::UTCTIME => (11, 6, 5),
        vt::GENERALIZEDTIME => (13, 7, 6),
        _ => return None,
    };
    let a = &t.data;
    let l = a.len();
    if l < min_l {
        return None;
    }
    let digit = |o: usize| {
        a.get(o)
            .filter(|c| c.is_ascii_digit())
            .map(|&c| i32::from(c - b'0'))
    };
    let mut tm = Tm::default();
    let mut o = 0;
    for i in 0..end {
        if i == btz && matches!(a[o], b'Z' | b'+' | b'-') {
            break;
        }
        let mut n = digit(o)?;
        o += 1;
        if o == l {
            return None;
        }
        n = n * 10 + digit(o)?;
        o += 1;
        if o == l {
            return None;
        }
        let i2 = if utc { i + 1 } else { i };
        if n < MIN[i2] || n > MAX[i2] {
            return None;
        }
        match i2 {
            0 => tm.year = n * 100 - 1900,
            1 if utc => tm.year = if n < 50 { n + 100 } else { n },
            1 => tm.year += n,
            2 => tm.mon = n - 1,
            3 => {
                let md = if tm.mon == 1 {
                    MDAYS[1] + leap_year(tm.year + 1900)
                } else {
                    MDAYS[usize::try_from(tm.mon).ok()?]
                };
                if n > md {
                    return None;
                }
                tm.mday = n;
            }
            4 => tm.hour = n,
            5 => tm.min = n,
            _ => tm.sec = n,
        }
    }
    if !utc && a[o] == b'.' {
        o += 1;
        if o == l {
            return None;
        }
        let start = o;
        while o < l && a[o].is_ascii_digit() {
            o += 1;
        }
        if start == o || o == l {
            return None;
        }
    }
    match a[o] {
        b'Z' => o += 1,
        s @ (b'+' | b'-') => {
            let sign = if s == b'-' { 1 } else { -1 };
            o += 1;
            if o + 4 != l {
                return None;
            }
            let mut offset = 0i64;
            for i in end..end + 2 {
                let n = digit(o)? * 10 + digit(o + 1)?;
                let i2 = if utc { i + 1 } else { i };
                if n < MIN[i2] || n > MAX[i2] {
                    return None;
                }
                offset += i64::from(n) * if i == end { 3600 } else { 60 };
                o += 2;
            }
            if offset != 0 {
                gmtime_adj(&mut tm, offset * sign)?;
            }
        }
        _ => return None,
    }
    (o == l).then_some(tm)
}

/// `ossl_asn1_time_print_ex(bp, tm, ASN1_DTFLGS_RFC822)`.
pub(super) fn time_print(out: &mut Vec<u8>, t: &Time) {
    const MON: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let Some(tm) = time_to_tm(t) else {
        out.extend_from_slice(b"Bad time value");
        return;
    };
    let v = &t.data;
    let gmt = if v.last() == Some(&b'Z') { " GMT" } else { "" };
    let mut frac: &[u8] = b"";
    if t.kind == vt::GENERALIZEDTIME && v.len() > 15 && v[14] == b'.' {
        let n = 1 + v[15..].iter().take_while(|c| c.is_ascii_digit()).count();
        frac = &v[14..14 + n];
    }
    let mon = usize::try_from(tm.mon)
        .ok()
        .and_then(|m| MON.get(m))
        .unwrap_or(&"");
    out.extend_from_slice(
        format!(
            "{mon} {:2} {:02}:{:02}:{:02}",
            tm.mday, tm.hour, tm.min, tm.sec
        )
        .as_bytes(),
    );
    out.extend_from_slice(frac);
    out.extend_from_slice(format!(" {}{gmt}", tm.year + 1900).as_bytes());
}

/// `print_labeled_bignum` of `encode_key2text.c`.
fn labeled_bignum(out: &mut String, label: &str, n: &Bn) {
    if bn::is_zero(n) {
        let _ = writeln!(out, "{label} 0");
        return;
    }
    let mag = bn::to_be(n);
    if mag.len() <= 8 {
        let v = mag.iter().fold(0u64, |a, &b| (a << 8) | u64::from(b));
        let _ = writeln!(out, "{label} {v} (0x{v:x})");
        return;
    }
    let _ = writeln!(out, "{label}");
    out.push_str("    ");
    let mut bytes = 0usize;
    let mut sep = false;
    if mag[0] & 0x80 != 0 {
        out.push_str("00");
        bytes = 1;
        sep = true;
    }
    for b in &mag {
        if bytes % 15 == 0 && bytes > 0 {
            out.push_str(":\n    ");
            sep = false;
        }
        let _ = write!(out, "{}{b:02x}", if sep { ":" } else { "" });
        bytes += 1;
        sep = true;
    }
    out.push('\n');
}

/// `print_labeled_buf` of `encode_key2text.c`.
fn labeled_buf(out: &mut String, label: &str, buf: &[u8]) {
    let _ = writeln!(out, "{label}");
    let n = buf.len();
    for (i, b) in buf.iter().enumerate() {
        if i % 15 == 0 {
            if i > 0 {
                out.push('\n');
            }
            out.push_str("    ");
        }
        let _ = write!(out, "{b:02x}{}", if i + 1 == n { "" } else { ":" });
    }
    out.push('\n');
}

/// `ossl_rsa_oaeppss_nid2name`, `%s` of NULL as glibc prints it.
fn oaeppss_name(nid: i32) -> &'static str {
    match nid {
        NID_SHA1 => "SHA1",
        675 => "SHA2-224",
        672 => "SHA2-256",
        673 => "SHA2-384",
        674 => "SHA2-512",
        1094 => "SHA2-512/224",
        1095 => "SHA2-512/256",
        _ => "(null)",
    }
}

/// `EC_curve_nid2nist` for the prime curves.
fn nist_name(nid: i32) -> Option<&'static str> {
    Some(match nid {
        409 => "P-192",
        713 => "P-224",
        415 => "P-256",
        715 => "P-384",
        716 => "P-521",
        _ => return None,
    })
}

/// `ec_param_explicit_to_text` of a prime-field group, the generator in
/// the group's form.
fn ec_explicit_text(t: &mut String, g: &crate::pk::ec::Group) -> Option<()> {
    let gen = crate::pk::ec::Point {
        x: g.gx.clone(),
        y: g.gy.clone(),
    };
    let label = match g.form {
        2 => "Generator (compressed):",
        4 => "Generator (uncompressed):",
        6 => "Generator (hybrid):",
        _ => return None,
    };
    // EC_GROUP_get0_cofactor: ec_guess_cofactor's when the parameters
    // leave it out.
    let cofactor = g.cofactor.as_ref()?;
    t.push_str("Field Type: prime-field\n");
    labeled_bignum(t, "Prime:", &g.p);
    labeled_bignum(t, "A:   ", &g.a);
    labeled_bignum(t, "B:   ", &g.b);
    labeled_buf(t, label, &g.encode_point_form(&gen, g.form));
    labeled_bignum(t, "Order: ", &g.order);
    labeled_bignum(t, "Cofactor: ", cofactor);
    if let Some(seed) = &g.seed {
        labeled_buf(t, "Seed:", seed);
    }
    Some(())
}

/// The public key's text as `EVP_PKEY_print_public(bp, pkey, 16, NULL)`
/// writes it through the providers' text encoders (`rsa_to_text`,
/// `dsa_to_text`, `ec_to_text`, `ecx_to_text` with the public key and all
/// parameters selected); `point` is the EC public key's encoding.
fn key_text(pkey: &Pkey, point: &[u8]) -> Option<String> {
    let mut t = String::new();
    match pkey.key() {
        Key::Rsa(r) => {
            let _ = writeln!(t, "Public-Key: ({} bit)", bn::bits(&r.n));
            labeled_bignum(&mut t, "Modulus:", &r.n);
            labeled_bignum(&mut t, "Exponent:", &r.e);
            match r.kind {
                RsaKind::Rsa => {}
                RsaKind::Pss(None) => t.push_str("No PSS parameter restrictions\n"),
                RsaKind::Pss(Some(p)) => {
                    t.push_str("PSS parameter restrictions:\n");
                    let def = |b: bool| if b { " (default)" } else { "" };
                    let _ = writeln!(
                        t,
                        "  Hash Algorithm: {}{}",
                        oaeppss_name(p.md_nid),
                        def(p.md_nid == NID_SHA1)
                    );
                    let _ = writeln!(
                        t,
                        "  Mask Algorithm: MGF1 with {}{}",
                        oaeppss_name(p.mgf1_nid),
                        def(p.mgf1_nid == NID_SHA1)
                    );
                    let _ = writeln!(t, "  Minimum Salt Length: {}{}", p.salt, def(p.salt == 20));
                    let _ = writeln!(
                        t,
                        "  Trailer Field: 0x{:x}{}",
                        p.trailer,
                        def(p.trailer == 1)
                    );
                }
            }
        }
        Key::Dsa(k) => {
            let pub_key = k.pub_key.as_ref()?;
            let _ = writeln!(t, "Public-Key: ({} bit)", bn::bits(&k.params.p));
            labeled_bignum(&mut t, "pub: ", pub_key);
            // ffc_params_to_text: a decoded DSA key has no named group,
            // j, seed or counters.
            labeled_bignum(&mut t, "P:   ", &k.params.p);
            if let Some(q) = &k.params.q {
                labeled_bignum(&mut t, "Q:   ", q);
            }
            labeled_bignum(&mut t, "G:   ", &k.params.g);
        }
        Key::Ec {
            key,
            explicit: false,
        } if key.group.nid != 0 && key.pub_key.is_some() => {
            let _ = writeln!(t, "Public-Key: ({} bit)", bn::bits(&key.group.order));
            labeled_buf(&mut t, "pub:", point);
            let _ = writeln!(t, "ASN1 OID: {}", nid2sn(key.group.nid)?);
            if let Some(n) = nist_name(key.group.nid) {
                let _ = writeln!(t, "NIST CURVE: {n}");
            }
        }
        Key::Ec {
            key,
            explicit: true,
        } if key.pub_key.is_some() => {
            let _ = writeln!(t, "Public-Key: ({} bit)", bn::bits(&key.group.order));
            labeled_buf(&mut t, "pub:", point);
            ec_explicit_text(&mut t, &key.group)?;
        }
        Key::Dh { key: k, dhx } => {
            let pub_key = k.pub_key.as_ref()?;
            // ffc_params_to_text: the group `ossl_dh_cache_named_group`
            // named on decoding (through `DH_set0_pqg` for an X9.42 key),
            // else p and g (PKCS#3 parameters have no q, j, seed or
            // counters; an X9.42 key's are left to libcrypto).
            let group = dh_named::by_numbers(&k.params.p, k.params.q.as_ref(), &k.params.g);
            if group.is_none() && *dhx {
                return None;
            }
            let _ = writeln!(t, "DH Public-Key: ({} bit)", bn::bits(&k.params.p));
            labeled_bignum(&mut t, "public-key:", pub_key);
            if let Some(grp) = group {
                let _ = writeln!(t, "GROUP: {}", grp.name);
            } else {
                labeled_bignum(&mut t, "P:   ", &k.params.p);
                labeled_bignum(&mut t, "G:   ", &k.params.g);
            }
            if k.params.length > 0 {
                let _ = writeln!(t, "recommended-private-length: {} bits", k.params.length);
            }
        }
        Key::Ecx(k) => {
            let label = match k.kind {
                EcxKind::X25519 => "X25519",
                EcxKind::X448 => "X448",
                EcxKind::Ed25519 => "ED25519",
                EcxKind::Ed448 => "ED448",
            };
            let _ = writeln!(t, "{label} Public-Key:");
            labeled_buf(&mut t, "pub:", &k.pub_key);
        }
        // An EC key without a public point, or of a curve with no NID.
        Key::Ec { .. } => return None,
    }
    Some(t)
}

/// `BIO_f_prefix` with an indent: `n` spaces at the start of each line.
fn indent_lines(out: &mut Vec<u8>, text: &str, n: usize) {
    for line in text.split_inclusive('\n') {
        pad(out, n);
        out.extend_from_slice(line.as_bytes());
    }
}

/// The `Subject Public Key Info` lines.
fn pubkey_print(out: &mut Vec<u8>, spki: &[u8]) -> Option<()> {
    let mut s = Reader::new(spki).sequence().ok()?;
    let mut alg = s.sequence().ok()?;
    let oid = alg.oid().ok()?.to_vec();
    let bits = bit_string_data(s.expect(0x03).ok()?.value)?;
    out.extend_from_slice(b"        Subject Public Key Info:\n");
    out.extend_from_slice(b"            Public Key Algorithm: ");
    out.extend_from_slice(i2a_object(&oid)?.as_bytes());
    out.push(b'\n');
    let pkey = Pkey::from_spki(spki)?;
    indent_lines(out, &key_text(&pkey, &bits)?, 16);
    Some(())
}

/// Each extension's name at `indent` and its value at `indent + 4`, as
/// `X509V3_extensions_print` and `X509_REQ_print_ex` print them.
fn ext_list_print(out: &mut Vec<u8>, exts: &[Extension], indent: usize) -> Option<()> {
    for e in exts {
        pad(out, indent);
        out.extend_from_slice(i2a_object(&e.oid)?.as_bytes());
        out.extend_from_slice(if e.critical { b": critical\n" } else { b": \n" });
        let nid = e.nid();
        match ext::print_at(nid, &e.value, indent + 4) {
            ext::Printed::Text(t) => out.extend(t),
            // Nothing raised: what was printed, then the value as a string.
            ext::Printed::Failed(partial) => {
                out.extend(partial);
                pad(out, indent + 4);
                ext::asn1_string_print(out, &e.value);
            }
            _ => return None,
        }
        out.push(b'\n');
    }
    Some(())
}

/// The signature bits as `c2i_ASN1_BIT_STRING` keeps them.
fn masked(sig: &[u8], unused: u8) -> Option<Vec<u8>> {
    let mut sig = sig.to_vec();
    if let Some(last) = sig.last_mut() {
        *last &= 0xffu8.checked_shl(u32::from(unused))?;
    }
    Some(sig)
}

fn print_cert(c: &Cert) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(b"Certificate:\n    Data:\n");
    let l = c.version;
    if (0..=2).contains(&l) {
        out.extend_from_slice(format!("        Version: {} (0x{l:x})\n", l + 1).as_bytes());
    } else {
        out.extend_from_slice(format!("        Version: Unknown ({l})\n").as_bytes());
    }
    out.extend_from_slice(b"        Serial Number:");
    let (neg, mag) = c2i_ibuf(&c.serial_der)?;
    let l = integer_get(neg, &mag);
    if l == -1 {
        out.push(b'\n');
        pad(&mut out, 12);
        if neg {
            out.extend_from_slice(b" (Negative)");
        }
        let n = mag.len();
        for (i, b) in mag.iter().enumerate() {
            out.extend_from_slice(
                format!("{b:02x}{}", if i + 1 == n { '\n' } else { ':' }).as_bytes(),
            );
        }
    } else {
        let (ul, sign) = if neg {
            (l.unsigned_abs(), "-")
        } else {
            (l.unsigned_abs(), "")
        };
        out.extend_from_slice(format!(" {sign}{ul} ({sign}0x{ul:x})\n").as_bytes());
    }
    out.extend_from_slice(b"    ");
    signature_print(&mut out, &c.tbs_sig_alg, None)?;
    out.extend_from_slice(b"        Issuer: ");
    name_print(&mut out, &c.issuer)?;
    out.extend_from_slice(b"\n        Validity\n            Not Before: ");
    time_print(&mut out, &c.not_before);
    out.extend_from_slice(b"\n            Not After : ");
    time_print(&mut out, &c.not_after);
    out.extend_from_slice(b"\n        Subject: ");
    name_print(&mut out, &c.subject)?;
    out.push(b'\n');
    pubkey_print(&mut out, &c.spki)?;
    if let Some(u) = &c.issuer_uid {
        out.extend_from_slice(b"        Issuer Unique ID: ");
        signature_dump(&mut out, &bit_string_data(u)?, 12);
    }
    if let Some(u) = &c.subject_uid {
        out.extend_from_slice(b"        Subject Unique ID: ");
        signature_dump(&mut out, &bit_string_data(u)?, 12);
    }
    // X509V3_extensions_print(bp, "X509v3 extensions", exts, 0, 8).
    if !c.extensions.is_empty() {
        out.extend_from_slice(b"        X509v3 extensions:\n");
        ext_list_print(&mut out, &c.extensions, 12)?;
    }
    signature_print(
        &mut out,
        &c.sig_alg,
        Some(&masked(&c.signature, c.sig_unused)?),
    )?;
    Some(out)
}

/// `X509_REQ_print_ex(bp, x, XN_FLAG_COMPAT, X509_FLAG_COMPAT)`.
fn print_req(r: &Req) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(b"Certificate Request:\n    Data:\n");
    let l = r.version;
    if l == 0 {
        out.extend_from_slice(b"        Version: 1 (0x0)\n");
    } else {
        out.extend_from_slice(format!("        Version: Unknown ({l})\n").as_bytes());
    }
    out.extend_from_slice(b"        Subject: ");
    name_print(&mut out, &r.subject)?;
    out.push(b'\n');
    pubkey_print(&mut out, &r.spki)?;
    out.extend_from_slice(b"        Attributes:\n");
    if r.attributes.is_empty() {
        out.extend_from_slice(b"            (none)\n");
    }
    for a in &r.attributes {
        if req::EXT_NIDS.contains(&obj2nid(&a.oid)) {
            continue;
        }
        pad(&mut out, 12);
        let name = i2a_object(&a.oid)?;
        out.extend_from_slice(name.as_bytes());
        // A value-less attribute is X509_R_INVALID_ATTRIBUTES.
        if a.values.is_empty() {
            return None;
        }
        for (ii, (t, data)) in a.values.iter().enumerate() {
            // The padding loop leaves `j` at 0 for the later values.
            pad(
                &mut out,
                if ii == 0 {
                    25usize.saturating_sub(name.len())
                } else {
                    25
                },
            );
            out.push(b':');
            match *t {
                0x12 | 0x13 | 0x14 | 0x0c | 0x16 => {
                    out.extend_from_slice(data);
                    out.push(b'\n');
                }
                _ => out.extend_from_slice(b"unable to print attribute\n"),
            }
        }
    }
    let exts = r.extensions()?;
    out.extend_from_slice(b"            Requested Extensions:\n");
    ext_list_print(&mut out, &exts, 16)?;
    signature_print(
        &mut out,
        &r.sig_alg,
        Some(&masked(&r.signature, r.sig_unused)?),
    )?;
    Some(out)
}

/// `X509_REQ_print(bio, req)`, or `None` where libcrypto has to print
/// it; no error is left queued either way.
pub fn req_print(r: &Req) -> Option<Vec<u8>> {
    let mark = err::set_mark();
    let out = print_req(r);
    err::pop_to_mark(mark);
    out
}

/// `X509_print(bio, x)`, or `None` where libcrypto has to print it; no
/// error is left queued either way.
pub fn x509_print(c: &Cert) -> Option<Vec<u8>> {
    let mark = err::set_mark();
    let out = print_cert(c);
    err::pop_to_mark(mark);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tm(kind: u8, s: &str) -> Option<Tm> {
        time_to_tm(&Time {
            kind,
            data: s.as_bytes().to_vec(),
        })
    }

    fn printed(kind: u8, s: &str) -> String {
        let mut out = Vec::new();
        time_print(
            &mut out,
            &Time {
                kind,
                data: s.as_bytes().to_vec(),
            },
        );
        String::from_utf8(out).unwrap_or_default()
    }

    #[test]
    fn times_as_asn1_time_print() {
        // Values from OpenSSL 3.0.13's ASN1_TIME_print.
        assert_eq!(
            printed(vt::UTCTIME, "260101000000Z"),
            "Jan  1 00:00:00 2026 GMT"
        );
        assert_eq!(
            printed(vt::UTCTIME, "500101000000Z"),
            "Jan  1 00:00:00 1950 GMT"
        );
        assert_eq!(
            printed(vt::UTCTIME, "2601010000Z"),
            "Jan  1 00:00:00 2026 GMT"
        );
        assert_eq!(
            printed(vt::UTCTIME, "260101000000+0130"),
            "Dec 31 22:30:00 2025"
        );
        assert_eq!(printed(vt::UTCTIME, "260229000000Z"), "Bad time value");
        assert_eq!(
            printed(vt::GENERALIZEDTIME, "20240229120000.25Z"),
            "Feb 29 12:00:00.25 2024 GMT"
        );
        assert_eq!(
            printed(vt::GENERALIZEDTIME, "20240229120000.Z"),
            "Bad time value"
        );
        assert_eq!(
            printed(vt::GENERALIZEDTIME, "99991231235959-0100"),
            "Bad time value"
        );
        assert_eq!(
            printed(vt::GENERALIZEDTIME, "00010101000000Z"),
            "Jan  1 00:00:00 1 GMT"
        );
        assert_eq!(tm(vt::UTCTIME, "26010100000"), None);
        assert_eq!(
            printed(vt::GENERALIZEDTIME, "190001010000+0001"),
            "Bad time value"
        );
        assert_eq!(
            printed(vt::GENERALIZEDTIME, "2024022912Z"),
            "Bad time value"
        );
    }

    #[test]
    fn integers_as_c2i() {
        assert_eq!(c2i_ibuf(&[0]), Some((false, vec![0])));
        assert_eq!(c2i_ibuf(&[0xff]), Some((true, vec![1])));
        assert_eq!(c2i_ibuf(&[0, 0x80]), Some((false, vec![0x80])));
        assert_eq!(c2i_ibuf(&[0xff, 0x7f]), Some((true, vec![0x81])));
        assert_eq!(c2i_ibuf(&[0xff, 0]), Some((true, vec![1, 0])));
        assert_eq!(c2i_ibuf(&[0, 1]), None);
        assert_eq!(integer_get(true, &[1]), -1);
        assert_eq!(integer_get(true, &[0x80, 0, 0, 0, 0, 0, 0, 0]), i64::MIN);
        assert_eq!(integer_get(false, &[0x80, 0, 0, 0, 0, 0, 0, 0]), -1);
        let mut out = Vec::new();
        i2a_integer(&mut out, false, &[0xde]);
        assert_eq!(out, b"DE");
    }

    #[test]
    fn dsa_signatures_as_ossl_decode_der_dsa_sig() {
        assert!(decode_dsa_sig(&[0x30, 6, 2, 1, 1, 2, 1, 2]).is_some());
        assert!(decode_dsa_sig(&[0x30, 6, 2, 1, 1, 2, 1, 2, 9]).is_some());
        assert!(decode_dsa_sig(&[0x30, 0x81, 6, 2, 1, 1, 2, 1, 2]).is_some());
        assert!(decode_dsa_sig(&[0x30, 6, 2, 1, 0x81, 2, 1, 2]).is_none());
        assert!(decode_dsa_sig(&[0x30, 7, 2, 2, 0, 1, 2, 1, 2]).is_none());
        let mut out = Vec::new();
        asn1_bn_print(&mut out, "r:   ", &bn::from_u64(0), 8);
        asn1_bn_print(&mut out, "s:   ", &bn::from_u64(258), 8);
        assert_eq!(out, b"        r:    0\n        s:    258 (0x102)\n");
    }

    fn pem_blocks(pem: &[u8], name: &str) -> Vec<Vec<u8>> {
        let mut lines = crate::pk::pem::Lines::new(pem);
        let mut out = Vec::new();
        while let Some(b) = crate::pk::pem::read_block(&mut lines) {
            if b.name == name {
                out.push(b.data);
            }
        }
        while err::get_error() != 0 {}
        out
    }

    #[test]
    fn certificates_print_as_x509_print() {
        // The texts are php8.5's openssl_x509_export($x, $out, false).
        let cases: [(&[u8], &str); 6] = [
            (
                include_bytes!("testdata/pol.pem"),
                include_str!("testdata/pol.txt"),
            ),
            (
                include_bytes!("testdata/dsa.pem"),
                include_str!("testdata/dsa.txt"),
            ),
            (
                include_bytes!("testdata/ec.pem"),
                include_str!("testdata/ec.txt"),
            ),
            (
                include_bytes!("testdata/ed448.pem"),
                include_str!("testdata/ed448.txt"),
            ),
            (
                include_bytes!("testdata/pss1.pem"),
                include_str!("testdata/pss1.txt"),
            ),
            (
                include_bytes!("testdata/rsapssr2.pem"),
                include_str!("testdata/rsapssr2.txt"),
            ),
        ];
        for (pem, want) in cases {
            let der = pem_blocks(pem, "CERTIFICATE").remove(0);
            let c = Cert::decode(&der).expect("decodes");
            let got = x509_print(&c).expect("printed here");
            assert_eq!(String::from_utf8_lossy(&got), want);
        }
    }

    fn unhex(h: &str) -> Vec<u8> {
        h.as_bytes()
            .chunks(2)
            .map(|c| u8::from_str_radix(std::str::from_utf8(c).expect("ascii"), 16).expect("hex"))
            .collect()
    }

    // DH public keys as `dh_to_text` prints them in php8.5's
    // openssl_x509_export text: named groups (RFC 7919 and 3526) by name,
    // other groups by p and g, with and without a privateValueLength, an
    // X9.42 key of an RFC 5114 group by name; an X9.42 key of another group
    // is left to libcrypto.
    #[test]
    fn dh_keys_print_as_dh_to_text() {
        let certs = pem_blocks(include_bytes!("testdata/dh.pem"), "CERTIFICATE");
        let blocks: Vec<&str> = include_str!("testdata/dh.txt")
            .split("=== ")
            .skip(1)
            .collect();
        assert_eq!(certs.len(), blocks.len());
        for (der, block) in certs.iter().zip(blocks) {
            let (name, text) = block.split_once('\n').expect("name");
            let c = Cert::decode(der).expect("decodes");
            let got = x509_print(&c);
            if name == "dhx_custom" {
                assert!(got.is_none());
                continue;
            }
            assert_eq!(String::from_utf8_lossy(&got.expect(name)), text, "{name}");
        }
    }

    #[test]
    fn extensions_print_as_x509v3_ext_print() {
        // php8.5's openssl_x509_export text, the number of errors it left
        // queued, and openssl_x509_parse's extension values, of certificates
        // made with each printer ported here: values C prints, values whose
        // printer gives up, and values C does not decode.
        let certs = pem_blocks(include_bytes!("testdata/exts.pem"), "CERTIFICATE");
        let blocks: Vec<&str> = include_str!("testdata/exts.txt")
            .split("=== ")
            .skip(1)
            .collect();
        assert_eq!(certs.len(), blocks.len());
        for (der, block) in certs.iter().zip(blocks) {
            let (name, rest) = block.split_once('\n').expect("name");
            let (text, rest) = rest.split_once("--- export errors ").expect("text");
            let (errors, parse) = rest.split_once("\n--- parse\n").expect("parse");
            let c = Cert::decode(der).expect("decodes");
            // Rust prints what C prints raising nothing, and leaves to
            // libcrypto what raises errors.
            match x509_print(&c) {
                Some(t) => {
                    assert_eq!(errors, "0", "{name}");
                    assert_eq!(String::from_utf8_lossy(&t), text, "{name}");
                }
                None => assert_ne!(errors, "0", "{name}"),
            }
            if parse.trim() == "false" {
                continue;
            }
            let lines: Vec<&str> = parse.lines().collect();
            assert_eq!(lines.len(), c.extensions.len(), "{name}");
            for (e, line) in c.extensions.iter().zip(lines) {
                let (sn, hex) = line.split_once(' ').expect("value");
                let nid = e.nid();
                if nid == ext::NID_SUBJECT_ALT_NAME {
                    continue;
                }
                let got = match ext::print(nid, &e.value) {
                    ext::Printed::Text(t) => t,
                    ext::Printed::Failed(_) => e.value.clone(),
                    // Errors raised: left to libcrypto.
                    ext::Printed::Unprintable => continue,
                    ext::Printed::NotPorted => panic!("{name}: {sn} not ported"),
                };
                assert_eq!(got, unhex(hex), "{name}: {sn}");
            }
        }
    }

    #[test]
    fn requests_print_as_x509_req_print() {
        let der = pem_blocks(
            include_bytes!("testdata/req.csr"),
            "NEW CERTIFICATE REQUEST",
        )
        .remove(0);
        let r = Req::decode(&der).expect("decodes");
        let got = req_print(&r).expect("printed here");
        assert_eq!(
            String::from_utf8_lossy(&got),
            include_str!("testdata/req.txt")
        );
    }

    /// Every certificate among php-src's ext/openssl test files prints
    /// here but one: the NUL inside a name of `cve2013_4073.pem`'s
    /// subjectAltName makes libcrypto's printer raise an error.
    #[test]
    fn php_src_test_certificates_print_here() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../modules/php-src/ext/openssl/tests"
        );
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut libcrypto = Vec::new();
        for e in entries.flatten() {
            let p = e.path();
            let Ok(data) = std::fs::read(&p) else {
                continue;
            };
            for der in pem_blocks(&data, "CERTIFICATE") {
                if Cert::decode(&der).is_some_and(|c| x509_print(&c).is_none()) {
                    libcrypto.push(e.file_name().to_string_lossy().into_owned());
                }
            }
        }
        assert_eq!(libcrypto, ["cve2013_4073.pem"]);
    }

    #[test]
    fn bignums_as_print_labeled_bignum() {
        let mut t = String::new();
        labeled_bignum(&mut t, "Exponent:", &bn::from_u64(65537));
        let big = bn::from_be(&[0x80; 16]);
        labeled_bignum(&mut t, "Modulus:", &big);
        assert_eq!(
            t,
            "Exponent: 65537 (0x10001)\nModulus:\n    00:80:80:80:80:80:80:80:80:80:80:80:80:80:80:\n    80:80\n"
        );
    }
}
