// Derived from OpenSSL 3.0.13 crypto/x509/v3_prn.c, v3_utl.c, v3_san.c,
// v3_bcons.c, v3_bitst.c, v3_extku.c, v3_skid.c, v3_akid.c, v3_crld.c,
// v3_info.c, v3_ia5.c, v3_int.c, v3_cpols.c and crypto/asn1/a_print.c.
//   Copyright 1999-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Certificate extensions: the decoders `X509_get_ext_d2i` uses for them
//! and the printers behind `X509V3_EXT_print(out, ext, 0, 0)`, plus PHP's
//! own subjectAltName printer (`openssl_x509v3_subjectAltName`).

use super::{buf2hexstr, i2t, obj2nid, Int, Name};
use crate::pk::asn1::{tag, Reader, Tlv};

pub const NID_NETSCAPE_CERT_TYPE: i32 = 71;
pub const NID_NETSCAPE_COMMENT: i32 = 78;
pub const NID_SUBJECT_KEY_IDENTIFIER: i32 = 82;
pub const NID_KEY_USAGE: i32 = 83;
pub const NID_SUBJECT_ALT_NAME: i32 = 85;
pub const NID_ISSUER_ALT_NAME: i32 = 86;
pub const NID_BASIC_CONSTRAINTS: i32 = 87;
pub const NID_CRL_NUMBER: i32 = 88;
pub const NID_CERTIFICATE_POLICIES: i32 = 89;
const NID_ID_QT_CPS: i32 = 164;
const NID_ID_QT_UNOTICE: i32 = 165;
pub const NID_AUTHORITY_KEY_IDENTIFIER: i32 = 90;
pub const NID_CRL_DISTRIBUTION_POINTS: i32 = 103;
pub const NID_EXT_KEY_USAGE: i32 = 126;
pub const NID_INFO_ACCESS: i32 = 177;
pub const NID_SINFO_ACCESS: i32 = 398;
const NID_DELTA_CRL: i32 = 140;
const NID_SMTP_UTF8_MAILBOX: i32 = 1208;
const NID_XMPP_ADDR: i32 = 1209;
const NID_SRV_NAME: i32 = 1210;
const NID_MS_UPN: i32 = 649;
const NID_NAI_REALM: i32 = 1211;

/// One `GENERAL_NAME`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenName {
    /// `otherName`: the type OID and the value's universal type and
    /// contents (`None` for a value that is not a string).
    Other(Vec<u8>, Option<(u8, Vec<u8>)>),
    X400,
    EdiParty,
    Email(Vec<u8>),
    Dns(Vec<u8>),
    Uri(Vec<u8>),
    Dir(Name),
    Ip(Vec<u8>),
    Rid(Vec<u8>),
}

fn general_name(t: &Tlv<'_>) -> Option<GenName> {
    Some(match t.tag {
        0xa0 => {
            let mut r = Reader::new(t.value);
            let oid = r.oid().ok()?.to_vec();
            let mut v = r.context(0).ok()??;
            let val = v.any().ok()?;
            let s = (val.tag & 0xe0 == 0).then(|| (val.tag, val.value.to_vec()));
            GenName::Other(oid, s)
        }
        0x81 => GenName::Email(t.value.to_vec()),
        0x82 => GenName::Dns(t.value.to_vec()),
        0xa3 => GenName::X400,
        0xa4 => GenName::Dir(Name::decode(&Reader::new(t.value).any().ok()?)?),
        0xa5 => GenName::EdiParty,
        0x86 => GenName::Uri(t.value.to_vec()),
        0x87 => GenName::Ip(t.value.to_vec()),
        0x88 => GenName::Rid(t.value.to_vec()),
        _ => return None,
    })
}

/// `GENERAL_NAMES` from a `SEQUENCE OF GeneralName`'s contents.
fn general_names_in(data: &[u8]) -> Option<Vec<GenName>> {
    let mut r = Reader::new(data);
    let mut out = Vec::new();
    while !r.is_empty() {
        out.push(general_name(&r.any().ok()?)?);
    }
    Some(out)
}

/// `d2i_GENERAL_NAMES` of an extension value.
pub fn general_names(der: &[u8]) -> Option<Vec<GenName>> {
    let t = Reader::new(der).expect(tag::SEQUENCE).ok()?;
    general_names_in(t.value)
}

/// A `CONF_VALUE`: name and value, either may be absent.
type Conf = (Option<String>, Option<Vec<u8>>);

fn add(out: &mut Vec<Conf>, name: Option<&str>, value: Option<&[u8]>) {
    out.push((name.map(str::to_owned), value.map(<[u8]>::to_vec)));
}

/// `x509v3_add_len_value`: no NUL before the last byte, and the value is
/// cut at a NUL (`OPENSSL_strndup`).
fn add_len(out: &mut Vec<Conf>, name: &str, value: &[u8]) -> Option<()> {
    if value.len() > 1 && value[..value.len() - 1].contains(&0) {
        return None;
    }
    let v = value.split(|&b| b == 0).next().unwrap_or_default();
    add(out, Some(name), Some(v));
    Some(())
}

/// `ossl_ipaddr_to_asc`.
fn ipaddr(p: &[u8]) -> String {
    match p.len() {
        4 => format!("{}.{}.{}.{}", p[0], p[1], p[2], p[3]),
        16 => p
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| format!("{:X}", u16::from_be_bytes(*c)))
            .collect::<Vec<_>>()
            .join(":"),
        n => format!("<invalid length={n}>"),
    }
}

/// `i2v_GENERAL_NAME`.
fn gen_conf(g: &GenName, out: &mut Vec<Conf>) -> Option<()> {
    match g {
        GenName::Other(oid, v) => {
            let fixed = match obj2nid(oid) {
                NID_SMTP_UTF8_MAILBOX => {
                    Some(("othername: SmtpUTF8Mailbox:", super::vt::UTF8STRING))
                }
                NID_XMPP_ADDR => Some(("othername: XmppAddr:", super::vt::UTF8STRING)),
                NID_SRV_NAME => Some(("othername: SRVName:", super::vt::IA5STRING)),
                NID_MS_UPN => Some(("othername: UPN:", super::vt::UTF8STRING)),
                NID_NAI_REALM => Some(("othername: NAIRealm:", super::vt::UTF8STRING)),
                _ => None,
            };
            if let Some((name, kind)) = fixed {
                match v {
                    Some((k, d)) if *k == kind => add_len(out, name, d)?,
                    _ => return None,
                }
            } else {
                let t = super::obj2txt(oid, false, 256);
                let name = if t.is_empty() {
                    "othername:".to_owned()
                } else {
                    format!("othername: {t}:")
                };
                if let Some((k, d)) = v {
                    if (*k == super::vt::IA5STRING || *k == super::vt::UTF8STRING)
                        && add_len(out, &name, d).is_some()
                    {
                        return Some(());
                    }
                }
                add(out, Some(&name), Some(b"<unsupported>"));
            }
        }
        GenName::X400 => add(out, Some("X400Name"), Some(b"<unsupported>")),
        GenName::EdiParty => add(out, Some("EdiPartyName"), Some(b"<unsupported>")),
        GenName::Email(d) => add_len(out, "email", d)?,
        GenName::Dns(d) => add_len(out, "DNS", d)?,
        GenName::Uri(d) => add_len(out, "URI", d)?,
        GenName::Dir(n) => {
            let line = n.oneline_buf(Some(256))?;
            add(out, Some("DirName"), Some(&line));
        }
        GenName::Ip(d) => add(out, Some("IP Address"), Some(ipaddr(d).as_bytes())),
        GenName::Rid(oid) => add(out, Some("Registered ID"), Some(i2t(oid, 256).as_bytes())),
    }
    Some(())
}

/// `i2v_GENERAL_NAMES`.
fn gens_conf(gens: &[GenName], out: &mut Vec<Conf>) -> Option<()> {
    for g in gens {
        gen_conf(g, out)?;
    }
    Some(())
}

/// `ASN1_STRING_print`: bytes outside printable ASCII (C's `char` is
/// signed, so every byte from 0x80) become `.`, newlines kept.
pub fn asn1_string_print(out: &mut Vec<u8>, d: &[u8]) {
    out.extend(d.iter().map(|&b| {
        if b > b'~' || (b < b' ' && b != b'\n' && b != b'\r') {
            b'.'
        } else {
            b
        }
    }));
}

/// `GENERAL_NAME_print`.
pub fn gen_print(out: &mut Vec<u8>, g: &GenName) -> Option<()> {
    match g {
        GenName::Other(oid, v) => {
            let nid = obj2nid(oid);
            let want = if nid == NID_SRV_NAME {
                super::vt::IA5STRING
            } else {
                super::vt::UTF8STRING
            };
            let label = match nid {
                NID_SMTP_UTF8_MAILBOX => Some("SmtpUTF8Mailbox"),
                NID_XMPP_ADDR => Some("XmppAddr"),
                NID_SRV_NAME => Some("SRVName"),
                NID_MS_UPN => Some("UPN"),
                NID_NAI_REALM => Some("NAIRealm"),
                _ => None,
            };
            match (v, label) {
                (Some((k, d)), Some(l)) if *k == want => {
                    out.extend_from_slice(format!("othername:{l}:").as_bytes());
                    // `%.*s` stops at a NUL.
                    out.extend(d.iter().take_while(|&&b| b != 0));
                }
                _ => out.extend_from_slice(b"othername:<unsupported>"),
            }
        }
        GenName::X400 => out.extend_from_slice(b"X400Name:<unsupported>"),
        GenName::EdiParty => out.extend_from_slice(b"EdiPartyName:<unsupported>"),
        GenName::Email(d) => {
            out.extend_from_slice(b"email:");
            asn1_string_print(out, d);
        }
        GenName::Dns(d) => {
            out.extend_from_slice(b"DNS:");
            asn1_string_print(out, d);
        }
        GenName::Uri(d) => {
            out.extend_from_slice(b"URI:");
            asn1_string_print(out, d);
        }
        GenName::Dir(n) => {
            out.extend_from_slice(b"DirName:");
            out.extend(super::print::name_oneline_ex(n));
        }
        GenName::Ip(d) => {
            out.extend_from_slice(b"IP Address:");
            out.extend_from_slice(ipaddr(d).as_bytes());
        }
        GenName::Rid(oid) => {
            out.extend_from_slice(b"Registered ID:");
            out.extend_from_slice(i2t(oid, 80).as_bytes());
        }
    }
    Some(())
}

/// `openssl_x509v3_subjectAltName`: `None` when the names do not decode.
pub fn php_subject_alt_name(der: &[u8]) -> Option<Vec<u8>> {
    let names = general_names(der)?;
    let mut out = Vec::new();
    for (i, g) in names.iter().enumerate() {
        match g {
            GenName::Email(d) => {
                out.extend_from_slice(b"email:");
                out.extend_from_slice(d);
            }
            GenName::Dns(d) => {
                out.extend_from_slice(b"DNS:");
                out.extend_from_slice(d);
            }
            GenName::Uri(d) => {
                out.extend_from_slice(b"URI:");
                out.extend_from_slice(d);
            }
            _ => {
                gen_print(&mut out, g)?;
            }
        }
        if i + 1 < names.len() {
            out.extend_from_slice(b", ");
        }
    }
    Some(out)
}

/// `"%*s"`: `n` spaces.
fn pad(out: &mut Vec<u8>, n: usize) {
    out.extend(std::iter::repeat_n(b' ', n));
}

/// `X509V3_EXT_val_prn(out, val, indent, ml)`.
fn val_prn(list: &[Conf], ml: bool, indent: usize) -> Vec<u8> {
    let mut out = Vec::new();
    if !ml || list.is_empty() {
        pad(&mut out, indent);
        if list.is_empty() {
            out.extend_from_slice(b"<EMPTY>\n");
        }
    }
    for (i, (name, value)) in list.iter().enumerate() {
        if ml {
            if i > 0 {
                out.push(b'\n');
            }
            pad(&mut out, indent);
        } else if i > 0 {
            out.extend_from_slice(b", ");
        }
        // BIO_puts/"%s" stop at a NUL.
        let cut = |v: &[u8]| {
            v.iter()
                .take_while(|&&b| b != 0)
                .copied()
                .collect::<Vec<u8>>()
        };
        match (name, value) {
            (None, Some(v)) => out.extend(cut(v)),
            (Some(n), None) => out.extend_from_slice(n.as_bytes()),
            (Some(n), Some(v)) => {
                out.extend_from_slice(n.as_bytes());
                out.push(b':');
                out.extend(cut(v));
            }
            (None, None) => {}
        }
    }
    out
}

/// A BIT STRING's bits as `c2i_ASN1_BIT_STRING` leaves them.
pub fn bit_string(der: &[u8]) -> Option<Vec<u8>> {
    let t = Reader::new(der).expect(tag::BIT_STRING).ok()?;
    let (&unused, rest) = t.value.split_first()?;
    if unused > 7 {
        return None;
    }
    let mut v = rest.to_vec();
    if let Some(last) = v.last_mut() {
        *last &= 0xff << unused;
    }
    Some(v)
}

/// `ASN1_BIT_STRING_get_bit`.
pub fn get_bit(bits: &[u8], n: usize) -> bool {
    bits.get(n / 8).is_some_and(|&b| b & (0x80 >> (n & 7)) != 0)
}

const KEY_USAGE: &[(usize, &str)] = &[
    (0, "Digital Signature"),
    (1, "Non Repudiation"),
    (2, "Key Encipherment"),
    (3, "Data Encipherment"),
    (4, "Key Agreement"),
    (5, "Certificate Sign"),
    (6, "CRL Sign"),
    (7, "Encipher Only"),
    (8, "Decipher Only"),
];

const NS_CERT_TYPE: &[(usize, &str)] = &[
    (0, "SSL Client"),
    (1, "SSL Server"),
    (2, "S/MIME"),
    (3, "Object Signing"),
    (4, "Unused"),
    (5, "SSL CA"),
    (6, "S/MIME CA"),
    (7, "Object Signing CA"),
];

const REASON_FLAGS: &[(usize, &str)] = &[
    (0, "Unused"),
    (1, "Key Compromise"),
    (2, "CA Compromise"),
    (3, "Affiliation Changed"),
    (4, "Superseded"),
    (5, "Cessation Of Operation"),
    (6, "Certificate Hold"),
    (7, "Privilege Withdrawn"),
    (8, "AA Compromise"),
];

/// `BASIC_CONSTRAINTS`: `cA` and the path length.
pub fn basic_constraints(der: &[u8]) -> Option<(bool, Option<Int>)> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut ca = false;
    if s.peek_tag() == Some(tag::BOOLEAN) {
        let b = s.any().ok()?;
        if b.value.len() != 1 {
            return None;
        }
        ca = b.value[0] != 0;
    }
    let pathlen = if s.peek_tag() == Some(tag::INTEGER) {
        Some(Int::from_content(s.any().ok()?.value))
    } else {
        None
    };
    s.is_empty().then_some((ca, pathlen))
}

/// `EXTENDED_KEY_USAGE`: the purposes' OIDs.
pub fn ext_key_usage(der: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut out = Vec::new();
    while !s.is_empty() {
        out.push(s.oid().ok()?.to_vec());
    }
    Some(out)
}

/// `AUTHORITY_KEYID`: key id, issuer names, serial (its contents).
#[derive(Debug, Clone, Default)]
pub struct AuthorityKeyId {
    pub keyid: Option<Vec<u8>>,
    pub issuer: Option<Vec<GenName>>,
    pub serial: Option<Vec<u8>>,
}

pub fn authority_key_id(der: &[u8]) -> Option<AuthorityKeyId> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut a = AuthorityKeyId::default();
    if s.peek_tag() == Some(0x80) {
        a.keyid = Some(s.any().ok()?.value.to_vec());
    }
    if s.peek_tag() == Some(0xa1) {
        a.issuer = Some(general_names_in(s.any().ok()?.value)?);
    }
    if s.peek_tag() == Some(0x82) {
        a.serial = Some(s.any().ok()?.value.to_vec());
    }
    s.is_empty().then_some(a)
}

/// `ASN1_OCTET_STRING` of a SKID.
pub fn octet_string(der: &[u8]) -> Option<Vec<u8>> {
    Reader::new(der).octets().ok().map(<[u8]>::to_vec)
}

/// A `DIST_POINT`.
#[derive(Debug, Clone, Default)]
pub struct DistPoint {
    /// `fullName` (0) or `nameRelativeToCRLIssuer` (1, the RDN's raw SET).
    pub name: Option<DpName>,
    pub reasons: Option<Vec<u8>>,
    pub crl_issuer: Option<Vec<GenName>>,
}

#[derive(Debug, Clone)]
pub enum DpName {
    Full(Vec<GenName>),
    Relative(Name),
}

pub fn crl_dist_points(der: &[u8]) -> Option<Vec<DistPoint>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut out = Vec::new();
    while !s.is_empty() {
        let mut p = s.sequence().ok()?;
        let mut dp = DistPoint::default();
        if p.peek_tag() == Some(0xa0) {
            let mut n = Reader::new(p.any().ok()?.value);
            let t = n.any().ok()?;
            dp.name = Some(match t.tag {
                0xa0 => DpName::Full(general_names_in(t.value)?),
                0xa1 => {
                    // The RDN's entries, as a one-RDN name.
                    let mut set = vec![tag::SET];
                    set.extend_from_slice(&t.raw[1..]);
                    let mut seq = vec![tag::SEQUENCE];
                    let mut len = Vec::new();
                    push_len(&mut len, set.len());
                    seq.extend(len);
                    seq.extend(set);
                    DpName::Relative(Name::decode(&Reader::new(&seq).any().ok()?)?)
                }
                _ => return None,
            });
        }
        if p.peek_tag() == Some(0x81) {
            let t = p.any().ok()?;
            let mut der = vec![tag::BIT_STRING];
            push_len(&mut der, t.value.len());
            der.extend_from_slice(t.value);
            dp.reasons = Some(bit_string(&der)?);
        }
        if p.peek_tag() == Some(0xa2) {
            dp.crl_issuer = Some(general_names_in(p.any().ok()?.value)?);
        }
        if !p.is_empty() {
            return None;
        }
        out.push(dp);
    }
    Some(out)
}

fn push_len(out: &mut Vec<u8>, n: usize) {
    if n < 0x80 {
        out.push(u8::try_from(n).unwrap_or(0));
    } else {
        let be = n.to_be_bytes();
        let z = be.iter().take_while(|&&b| b == 0).count();
        out.push(0x80 | u8::try_from(be.len() - z).unwrap_or(0));
        out.extend_from_slice(&be[z..]);
    }
}

/// `print_gens`.
fn print_gens(out: &mut Vec<u8>, gens: &[GenName], indent: usize) -> Option<()> {
    for (i, g) in gens.iter().enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        out.extend(std::iter::repeat_n(b' ', indent + 2));
        gen_print(out, g)?;
    }
    Some(())
}

/// `i2r_crldp`.
fn print_crldp(points: &[DistPoint], indent: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        match &p.name {
            Some(DpName::Full(g)) => {
                pad(&mut out, indent);
                out.extend_from_slice(b"Full Name:\n");
                print_gens(&mut out, g, indent)?;
            }
            Some(DpName::Relative(n)) => {
                pad(&mut out, indent);
                out.extend_from_slice(b"Relative Name:\n");
                pad(&mut out, indent + 2);
                out.extend(super::print::name_oneline_ex(n));
                out.push(b'\n');
            }
            None => {}
        }
        if let Some(r) = &p.reasons {
            pad(&mut out, indent);
            out.extend_from_slice(b"Reasons:\n");
            pad(&mut out, indent + 2);
            let names: Vec<&str> = REASON_FLAGS
                .iter()
                .filter(|(b, _)| get_bit(r, *b))
                .map(|(_, n)| *n)
                .collect();
            if names.is_empty() {
                out.extend_from_slice(b"<EMPTY>\n");
            } else {
                out.extend_from_slice(names.join(", ").as_bytes());
                out.push(b'\n');
            }
        }
        if let Some(g) = &p.crl_issuer {
            pad(&mut out, indent);
            out.extend_from_slice(b"CRL Issuer:\n");
            print_gens(&mut out, g, indent)?;
        }
    }
    Some(out)
}

/// What `X509V3_EXT_print(out, ext, 0, 0)` gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Printed {
    /// The text printed (`X509V3_EXT_print` returned 1).
    Text(Vec<u8>),
    /// It returned 0: no method, a value that does not decode, or a
    /// printer that failed.
    Unprintable,
    /// An extension libcrypto has a printer for that is not ported yet.
    NotPorted,
}

fn bits_conf(bits: &[u8], table: &[(usize, &str)]) -> Vec<Conf> {
    let mut out = Vec::new();
    for &(b, name) in table {
        if get_bit(bits, b) {
            add(&mut out, Some(name), None);
        }
    }
    out
}

/// `X509V3_EXT_print(out, ext, 0, 0)` for extension `nid` with value `der`.
pub fn print(nid: i32, der: &[u8]) -> Printed {
    print_at(nid, der, 0)
}

/// `X509V3_EXT_print(out, ext, 0, indent)`.
pub fn print_at(nid: i32, der: &[u8], indent: usize) -> Printed {
    let text = |v: Option<Vec<u8>>| v.map_or(Printed::Unprintable, Printed::Text);
    // An `i2s` method: `"%*s%s"`.
    let i2s = |v: Option<Vec<u8>>| {
        text(v.map(|v| {
            let mut out = Vec::with_capacity(indent + v.len());
            pad(&mut out, indent);
            out.extend(v);
            out
        }))
    };
    match nid {
        NID_NETSCAPE_CERT_TYPE | NID_KEY_USAGE => {
            let table = if nid == NID_KEY_USAGE {
                KEY_USAGE
            } else {
                NS_CERT_TYPE
            };
            text(bit_string(der).map(|b| val_prn(&bits_conf(&b, table), false, indent)))
        }
        // The IA5String extensions (`EXT_IA5STRING`): the text up to a NUL,
        // nothing printed (and a failure) when it is empty.
        72..=NID_NETSCAPE_COMMENT => i2s(Reader::new(der)
            .expect(0x16)
            .ok()
            .filter(|t| !t.value.is_empty())
            .map(|t| t.value.iter().take_while(|&&b| b != 0).copied().collect())),
        NID_SUBJECT_KEY_IDENTIFIER => i2s(octet_string(der).map(|o| buf2hexstr(&o).into_bytes())),
        NID_SUBJECT_ALT_NAME | NID_ISSUER_ALT_NAME => text(general_names(der).and_then(|g| {
            let mut c = Vec::new();
            gens_conf(&g, &mut c)?;
            Some(val_prn(&c, false, indent))
        })),
        NID_BASIC_CONSTRAINTS => text(basic_constraints(der).map(|(ca, pathlen)| {
            let mut c = Vec::new();
            add(
                &mut c,
                Some("CA"),
                Some(if ca { b"TRUE" } else { b"FALSE" }),
            );
            if let Some(p) = pathlen {
                add(&mut c, Some("pathlen"), Some(p.i2s().as_bytes()));
            }
            val_prn(&c, false, indent)
        })),
        NID_CRL_NUMBER | NID_DELTA_CRL => i2s(Reader::new(der)
            .expect(tag::INTEGER)
            .ok()
            .map(|t| Int::from_content(t.value).i2s().into_bytes())),
        NID_AUTHORITY_KEY_IDENTIFIER => text(authority_key_id(der).and_then(|a| {
            let mut c = Vec::new();
            if let Some(k) = &a.keyid {
                let name = (a.issuer.is_some() || a.serial.is_some()).then_some("keyid");
                add(&mut c, name, Some(buf2hexstr(k).as_bytes()));
            }
            if let Some(g) = &a.issuer {
                gens_conf(g, &mut c)?;
            }
            if let Some(s) = &a.serial {
                // i2s_ASN1_OCTET_STRING of the ASN1_INTEGER: its magnitude.
                // (c2i_ibuf keeps a one-octet value as one octet, zero too).
                let mag = match s.as_slice() {
                    [b] if b & 0x80 != 0 => vec![(b ^ 0xff).wrapping_add(1)],
                    [b] => vec![*b],
                    _ => Int::from_content(s).mag,
                };
                add(&mut c, Some("serial"), Some(buf2hexstr(&mag).as_bytes()));
            }
            Some(val_prn(&c, true, indent))
        })),
        NID_CERTIFICATE_POLICIES => text(cert_policies(der).and_then(|p| print_cpols(&p, indent))),
        NID_CRL_DISTRIBUTION_POINTS => {
            text(crl_dist_points(der).and_then(|p| print_crldp(&p, indent)))
        }
        NID_EXT_KEY_USAGE => text(ext_key_usage(der).map(|oids| {
            let mut c = Vec::new();
            for o in &oids {
                add(&mut c, None, Some(i2t(o, 80).as_bytes()));
            }
            val_prn(&c, false, indent)
        })),
        NID_INFO_ACCESS | NID_SINFO_ACCESS => text(access_descriptions(der).and_then(|list| {
            let mut c = Vec::new();
            for (method, loc) in &list {
                gen_conf(loc, &mut c)?;
                if let Some(last) = c.last_mut() {
                    let n = last.0.take().unwrap_or_default();
                    last.0 = Some(format!("{} - {n}", i2t(method, 80)));
                }
            }
            Some(val_prn(&c, true, indent))
        })),
        _ if has_method(nid) => Printed::NotPorted,
        _ => Printed::Unprintable,
    }
}

/// A `POLICYQUALINFO`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Qualifier {
    Cps(Vec<u8>),
    /// A `USERNOTICE`: the organization and notice numbers of its
    /// `NOTICEREF`, and its explicit text.
    Notice(Option<(Vec<u8>, Vec<Int>)>, Option<Vec<u8>>),
    Other(Vec<u8>),
}

/// A `POLICYINFO`: the policy OID and its qualifiers, if present.
pub type PolicyInfo = (Vec<u8>, Option<Vec<Qualifier>>);

/// A `DISPLAYTEXT` (`IA5String`, `VisibleString`, `BMPString` or
/// `UTF8String`).
fn display_text(t: &Tlv<'_>) -> Option<Vec<u8>> {
    matches!(t.tag, 0x16 | 0x1a | 0x1e | 0x0c).then(|| t.value.to_vec())
}

/// INTEGER contents `c2i_ASN1_INTEGER` accepts (`c2i_ibuf`).
fn integer_ok(c: &[u8]) -> bool {
    let Some((&first, rest)) = c.split_first() else {
        return false;
    };
    let Some(&second) = rest.first() else {
        return true;
    };
    let neg = first & 0x80 != 0;
    let pad = first == 0 || (first == 0xff && rest.iter().any(|&b| b != 0));
    !(pad && neg == (second & 0x80 != 0))
}

/// One `USERNOTICE`.
fn user_notice(qi: &mut Reader<'_>) -> Option<Qualifier> {
    let mut n = qi.sequence().ok()?;
    let mut org = None;
    if n.peek_tag() == Some(tag::SEQUENCE) {
        let mut r = n.sequence().ok()?;
        let o = display_text(&r.any().ok()?)?;
        let mut nos = r.sequence().ok()?;
        let mut list = Vec::new();
        while !nos.is_empty() {
            let c = nos.expect(tag::INTEGER).ok()?.value;
            if !integer_ok(c) {
                return None;
            }
            list.push(Int::from_content(c));
        }
        if !r.is_empty() {
            return None;
        }
        org = Some((o, list));
    }
    let text = if n.is_empty() {
        None
    } else {
        Some(display_text(&n.any().ok()?)?)
    };
    n.is_empty().then_some(Qualifier::Notice(org, text))
}

/// `d2i_CERTIFICATEPOLICIES`.
pub fn cert_policies(der: &[u8]) -> Option<Vec<PolicyInfo>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut out = Vec::new();
    while !s.is_empty() {
        let mut p = s.sequence().ok()?;
        let oid = p.oid().ok()?.to_vec();
        let quals = if p.is_empty() {
            None
        } else {
            let mut q = p.sequence().ok()?;
            let mut v = Vec::new();
            while !q.is_empty() {
                let mut qi = q.sequence().ok()?;
                let qid = qi.oid().ok()?.to_vec();
                let qual = match obj2nid(&qid) {
                    NID_ID_QT_CPS => Qualifier::Cps(qi.expect(0x16).ok()?.value.to_vec()),
                    NID_ID_QT_UNOTICE => user_notice(&mut qi)?,
                    _ => {
                        qi.any().ok()?;
                        Qualifier::Other(qid)
                    }
                };
                if !qi.is_empty() {
                    return None;
                }
                v.push(qual);
            }
            Some(v)
        };
        if !p.is_empty() {
            return None;
        }
        out.push((oid, quals));
    }
    Some(out)
}

/// `%.*s`: the bytes up to a NUL.
fn upto_nul(d: &[u8]) -> &[u8] {
    d.split(|&b| b == 0).next().unwrap_or_default()
}

/// `i2a_ASN1_OBJECT`; `None` where it would dump an invalid encoding.
fn i2a(o: &[u8]) -> Option<String> {
    let t = super::obj2txt(o, false, usize::MAX);
    (!t.is_empty()).then_some(t)
}

/// `print_notice`.
fn print_notice(
    out: &mut Vec<u8>,
    org: Option<&(Vec<u8>, Vec<Int>)>,
    text: Option<&Vec<u8>>,
    indent: usize,
) {
    if let Some((o, nos)) = org {
        pad(out, indent);
        out.extend_from_slice(b"Organization: ");
        out.extend_from_slice(upto_nul(o));
        out.push(b'\n');
        pad(out, indent);
        out.extend_from_slice(if nos.len() > 1 {
            b"Numbers: "
        } else {
            b"Number: "
        });
        let list: Vec<String> = nos.iter().map(Int::i2s).collect();
        out.extend_from_slice(list.join(", ").as_bytes());
        if text.is_some() {
            out.push(b'\n');
        }
    }
    if let Some(t) = text {
        pad(out, indent);
        out.extend_from_slice(b"Explicit Text: ");
        out.extend_from_slice(upto_nul(t));
    }
}

/// `i2r_certpol` with `print_qualifiers`.
fn print_cpols(pols: &[PolicyInfo], indent: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for (i, (oid, quals)) in pols.iter().enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        pad(&mut out, indent);
        out.extend_from_slice(b"Policy: ");
        out.extend_from_slice(i2a(oid)?.as_bytes());
        let Some(quals) = quals else { continue };
        out.push(b'\n');
        let ind = indent + 2;
        for (j, q) in quals.iter().enumerate() {
            if j > 0 {
                out.push(b'\n');
            }
            match q {
                Qualifier::Cps(uri) => {
                    pad(&mut out, ind);
                    out.extend_from_slice(b"CPS: ");
                    out.extend_from_slice(upto_nul(uri));
                }
                Qualifier::Notice(org, text) => {
                    pad(&mut out, ind);
                    out.extend_from_slice(b"User Notice:\n");
                    print_notice(&mut out, org.as_ref(), text.as_ref(), ind + 2);
                }
                Qualifier::Other(qid) => {
                    pad(&mut out, ind + 2);
                    out.extend_from_slice(b"Unknown Qualifier: ");
                    out.extend_from_slice(i2a(qid)?.as_bytes());
                }
            }
        }
    }
    Some(out)
}

/// `AUTHORITY_INFO_ACCESS`: (method OID, location) pairs.
fn access_descriptions(der: &[u8]) -> Option<Vec<(Vec<u8>, GenName)>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut out = Vec::new();
    while !s.is_empty() {
        let mut d = s.sequence().ok()?;
        let m = d.oid().ok()?.to_vec();
        let g = general_name(&d.any().ok()?)?;
        if !d.is_empty() {
            return None;
        }
        out.push((m, g));
    }
    Some(out)
}

/// Whether libcrypto has an `X509V3_EXT_METHOD` for `nid`
/// (`standard_exts.h`).
pub fn has_method(nid: i32) -> bool {
    matches!(
        nid,
        71..=78
            | 82..=90
            | 103
            | 126
            | 140..=142
            | 143
            | 177
            | 290
            | 291
            | 366..=371
            | 398
            | 401
            | 430
            | 663
            | 666
            | 747
            | 748
            | 770
            | 771
            | 857
            | 951
            | 952
            | 954
            | 1020
            | 1007
            | 1091
            | 1093
    )
}
