// Derived from OpenSSL 3.0.13 crypto/x509/v3_prn.c, v3_utl.c, v3_san.c,
// v3_bcons.c, v3_bitst.c, v3_extku.c, v3_skid.c, v3_akid.c, v3_crld.c,
// v3_info.c, v3_ia5.c, v3_int.c, v3_cpols.c, v3_pcons.c, v3_pmaps.c,
// v3_tlsf.c, v3_pku.c, v3_ncons.c, v3_enum.c, v3_sxnet.c, v3_pci.c,
// v3_pcia.c, v3_utf8.c, v3_ist.c, v3_addr.c, v3_asid.c, v3_admis.c,
// crypto/ocsp/v3_ocsp.c, ocsp_asn.c,
// crypto/ct/ct_x509v3.c, ct_oct.c, ct_sct.c, ct_prn.c,
// crypto/bio/bio_dump.c and crypto/asn1/a_print.c, f_string.c.
//   Copyright 1999-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Certificate extensions: the decoders `X509_get_ext_d2i` uses for them
//! and the printers behind `X509V3_EXT_print(out, ext, 0, 0)`, plus PHP's
//! own subjectAltName printer (`openssl_x509v3_subjectAltName`).

use super::{buf2hexstr, i2t, obj2nid, Int, Name, Time};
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
pub const NID_DELTA_CRL: i32 = 140;
const NID_PRIVATE_KEY_USAGE_PERIOD: i32 = 84;
pub const NID_CRL_REASON: i32 = 141;
const NID_INVALIDITY_DATE: i32 = 142;
const NID_HOLD_INSTRUCTION_CODE: i32 = 430;
const NID_POLICY_CONSTRAINTS: i32 = 401;
const NID_NAME_CONSTRAINTS: i32 = 666;
const NID_POLICY_MAPPINGS: i32 = 747;
const NID_INHIBIT_ANY_POLICY: i32 = 748;
pub const NID_ISSUING_DISTRIBUTION_POINT: i32 = 770;
pub const NID_CERTIFICATE_ISSUER: i32 = 771;
const NID_FRESHEST_CRL: i32 = 857;
const NID_CT_PRECERT_SCTS: i32 = 951;
const NID_CT_PRECERT_POISON: i32 = 952;
const NID_CT_CERT_SCTS: i32 = 954;
const NID_TLSFEATURE: i32 = 1020;
const NID_SXNET: i32 = 143;
const NID_OCSP_NONCE: i32 = 366;
const NID_OCSP_CRLID: i32 = 367;
const NID_OCSP_ACCEPTABLE_RESPONSES: i32 = 368;
const NID_OCSP_NOCHECK: i32 = 369;
const NID_OCSP_ARCHIVE_CUTOFF: i32 = 370;
const NID_OCSP_SERVICE_LOCATOR: i32 = 371;
const NID_PROXY_CERT_INFO: i32 = 663;
const NID_SUBJECT_SIGN_TOOL: i32 = 1007;
const NID_ISSUER_SIGN_TOOL: i32 = 1008;
const NID_SBGP_IP_ADDR_BLOCK: i32 = 290;
const NID_SBGP_AUTONOMOUS_SYS_NUM: i32 = 291;
const NID_X509_EXT_ADMISSION: i32 = 1093;
const NID_SHA256_WITH_RSA: i32 = 668;
const NID_ECDSA_WITH_SHA256: i32 = 794;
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

/// An `ASN1_OBJECT`'s contents: `None` where `c2i_ASN1_OBJECT` fails.
fn object<'a>(r: &mut Reader<'a>) -> Option<&'a [u8]> {
    r.oid().ok().filter(|o| super::object_ok(o))
}

fn general_name(t: &Tlv<'_>) -> Option<GenName> {
    Some(match t.tag {
        0xa0 => {
            let mut r = Reader::new(t.value);
            let oid = object(&mut r)?.to_vec();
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
        0x88 if super::object_ok(t.value) => GenName::Rid(t.value.to_vec()),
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
        Some(Int::decode(s.any().ok()?.value)?)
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
        out.push(object(&mut s)?.to_vec());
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
        let v = s.any().ok()?.value;
        Int::decode(v)?;
        a.serial = Some(v.to_vec());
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
            dp.name = Some(dist_point_name(p.any().ok()?.value)?);
        }
        if p.peek_tag() == Some(0x81) {
            dp.reasons = Some(implicit_bits(p.any().ok()?.value)?);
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

/// A `DIST_POINT_NAME` from the contents of its `[0]` EXPLICIT tag.
fn dist_point_name(explicit: &[u8]) -> Option<DpName> {
    let mut n = Reader::new(explicit);
    let t = n.any().ok()?;
    if !n.is_empty() {
        return None;
    }
    Some(match t.tag {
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
    })
}

/// An IMPLICIT-tagged BIT STRING's bits, from its contents.
fn implicit_bits(value: &[u8]) -> Option<Vec<u8>> {
    let mut der = vec![tag::BIT_STRING];
    push_len(&mut der, value.len());
    der.extend_from_slice(value);
    bit_string(&der)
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

/// `print_distpoint`.
fn print_distpoint(out: &mut Vec<u8>, name: &DpName, indent: usize) -> Option<()> {
    match name {
        DpName::Full(g) => {
            pad(out, indent);
            out.extend_from_slice(b"Full Name:\n");
            print_gens(out, g, indent)?;
        }
        DpName::Relative(n) => {
            pad(out, indent);
            out.extend_from_slice(b"Relative Name:\n");
            pad(out, indent + 2);
            out.extend(super::print::name_oneline_ex(n));
            out.push(b'\n');
        }
    }
    Some(())
}

/// `print_reasons`.
fn print_reasons(out: &mut Vec<u8>, rname: &str, bits: &[u8], indent: usize) {
    pad(out, indent);
    out.extend_from_slice(rname.as_bytes());
    out.extend_from_slice(b":\n");
    pad(out, indent + 2);
    let names: Vec<&str> = REASON_FLAGS
        .iter()
        .filter(|(b, _)| get_bit(bits, *b))
        .map(|(_, n)| *n)
        .collect();
    if names.is_empty() {
        out.extend_from_slice(b"<EMPTY>\n");
    } else {
        out.extend_from_slice(names.join(", ").as_bytes());
        out.push(b'\n');
    }
}

/// `i2r_crldp`.
fn print_crldp(points: &[DistPoint], indent: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        if let Some(n) = &p.name {
            print_distpoint(&mut out, n, indent)?;
        }
        if let Some(r) = &p.reasons {
            print_reasons(&mut out, "Reasons", r, indent);
        }
        if let Some(g) = &p.crl_issuer {
            pad(&mut out, indent);
            out.extend_from_slice(b"CRL Issuer:\n");
            print_gens(&mut out, g, indent)?;
        }
    }
    Some(out)
}

/// `X509V3_EXT_val_prn` of the list an `i2v` method returns, for the
/// methods that return no list at all when it would be empty: a failure
/// that raises nothing. `None` is a value that does not decode.
fn list_prn(list: Option<Vec<Conf>>, ml: bool, indent: usize) -> Printed {
    match list {
        None => Printed::Unprintable,
        Some(l) if l.is_empty() => Printed::Failed(Vec::new()),
        Some(l) => Printed::Text(val_prn(&l, ml, indent)),
    }
}

/// `crl_reasons`, the names `i2s_ASN1_ENUMERATED_TABLE` prints.
fn crl_reason(e: &Int) -> Option<Vec<u8>> {
    // ASN1_ENUMERATED_get: 0xffffffff for more octets than a long has, -1
    // (and an error raised) for a value past an int64_t.
    let v = if e.mag.len() > 8 {
        0xffff_ffff
    } else {
        e.int64()?
    };
    let name = match v {
        0 => "Unspecified",
        1 => "Key Compromise",
        2 => "CA Compromise",
        3 => "Affiliation Changed",
        4 => "Superseded",
        5 => "Cessation Of Operation",
        6 => "Certificate Hold",
        8 => "Remove From CRL",
        9 => "Privilege Withdrawn",
        10 => "AA Compromise",
        _ => return Some(e.i2s().into_bytes()),
    };
    Some(name.as_bytes().to_vec())
}

/// `i2r_PKEY_USAGE_PERIOD`: its `[0]` and `[1]` IMPLICIT `GeneralizedTime`s.
fn pkey_usage_period(der: &[u8], indent: usize) -> Option<Vec<u8>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut times = [None, None];
    for (slot, t) in times.iter_mut().zip([0x80u8, 0x81]) {
        if s.peek_tag() == Some(t) {
            *slot = Some(Time {
                kind: super::vt::GENERALIZEDTIME,
                data: s.any().ok()?.value.to_vec(),
            });
        }
    }
    if !s.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    pad(&mut out, indent);
    if let Some(t) = &times[0] {
        out.extend_from_slice(b"Not Before: ");
        super::text::time_print(&mut out, t);
        if times[1].is_some() {
            out.extend_from_slice(b", ");
        }
    }
    if let Some(t) = &times[1] {
        out.extend_from_slice(b"Not After: ");
        super::text::time_print(&mut out, t);
    }
    Some(out)
}

/// `i2v_POLICY_CONSTRAINTS`: its `[0]` and `[1]` IMPLICIT INTEGERs.
fn policy_constraints(der: &[u8]) -> Option<Vec<Conf>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut c = Vec::new();
    for (t, name) in [
        (0x80, "Require Explicit Policy"),
        (0x81, "Inhibit Policy Mapping"),
    ] {
        if s.peek_tag() == Some(t) {
            let i = Int::decode(s.any().ok()?.value)?;
            add(&mut c, Some(name), Some(i.i2s().as_bytes()));
        }
    }
    s.is_empty().then_some(c)
}

/// `i2v_POLICY_MAPPINGS`.
fn policy_mappings(der: &[u8]) -> Option<Vec<Conf>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut c = Vec::new();
    while !s.is_empty() {
        let mut m = s.sequence().ok()?;
        let issuer = object(&mut m)?;
        let subject = object(&mut m)?;
        if !m.is_empty() {
            return None;
        }
        add(
            &mut c,
            Some(&i2t(issuer, 80)),
            Some(i2t(subject, 80).as_bytes()),
        );
    }
    Some(c)
}

/// `i2v_TLS_FEATURE`.
fn tls_feature(der: &[u8]) -> Option<Vec<Conf>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut c = Vec::new();
    while !s.is_empty() {
        let i = Int::decode(s.expect(tag::INTEGER).ok()?.value)?;
        // ASN1_INTEGER_get raises an error for a value past an int64_t.
        let name: Option<&[u8]> = match i.int64()? {
            5 => Some(b"status_request"),
            17 => Some(b"status_request_v2"),
            _ => None,
        };
        match name {
            Some(n) => add(&mut c, None, Some(n)),
            None => add(&mut c, None, Some(i.i2s().as_bytes())),
        }
    }
    Some(c)
}

/// `i2r_NAME_CONSTRAINTS`.
/// `NAME_CONSTRAINTS`: the permitted and excluded subtrees' base names.
pub fn name_constraints_decode(der: &[u8]) -> Option<[Option<Vec<GenName>>; 2]> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut trees: [Option<Vec<GenName>>; 2] = [None, None];
    for (slot, t) in trees.iter_mut().zip([0xa0u8, 0xa1]) {
        if s.peek_tag() != Some(t) {
            continue;
        }
        let mut r = Reader::new(s.any().ok()?.value);
        let mut list = Vec::new();
        while !r.is_empty() {
            // A GENERAL_SUBTREE: the base name, then `minimum` and
            // `maximum`, which are decoded but not printed.
            let mut st = r.sequence().ok()?;
            list.push(general_name(&st.any().ok()?)?);
            for t in [0x80, 0x81] {
                if st.peek_tag() == Some(t) {
                    Int::decode(st.any().ok()?.value)?;
                }
            }
            if !st.is_empty() {
                return None;
            }
        }
        *slot = Some(list);
    }
    s.is_empty().then_some(trees)
}

fn name_constraints(der: &[u8], indent: usize) -> Option<Vec<u8>> {
    let trees = name_constraints_decode(der)?;
    let mut out = Vec::new();
    for (k, name) in ["Permitted", "Excluded"].into_iter().enumerate() {
        if k == 1 && trees[0].is_some() && trees[1].is_some() {
            out.push(b'\n');
        }
        let Some(list) = &trees[k] else {
            continue;
        };
        if !list.is_empty() {
            pad(&mut out, indent);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b":\n");
        }
        for (i, g) in list.iter().enumerate() {
            if i > 0 {
                out.push(b'\n');
            }
            pad(&mut out, indent + 2);
            if let GenName::Ip(ip) = g {
                // print_nc_ipadd: the address, then the mask.
                let n = match ip.len() {
                    16.. => 16,
                    4.. => 4,
                    n => n,
                };
                out.extend_from_slice(
                    format!("IP:{}/{}", ipaddr(&ip[..n]), ipaddr(&ip[n..])).as_bytes(),
                );
            } else {
                gen_print(&mut out, g)?;
            }
        }
    }
    Some(out)
}

/// `i2r_idp` of an `ISSUING_DIST_POINT`.
fn issuing_dist_point(der: &[u8], indent: usize) -> Option<Vec<u8>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let dp = match s.peek_tag() {
        Some(0xa0) => Some(dist_point_name(s.any().ok()?.value)?),
        _ => None,
    };
    // An IMPLICIT ASN1_FBOOLEAN: one octet, set when not zero.
    let flag = |s: &mut Reader<'_>, t: u8| -> Option<bool> {
        if s.peek_tag() != Some(t) {
            return Some(false);
        }
        match s.any().ok()?.value {
            [b] => Some(*b != 0),
            _ => None,
        }
    };
    let user = flag(&mut s, 0x81)?;
    let ca = flag(&mut s, 0x82)?;
    let reasons = match s.peek_tag() {
        Some(0x83) => Some(implicit_bits(s.any().ok()?.value)?),
        _ => None,
    };
    let indirect = flag(&mut s, 0x84)?;
    let attr = flag(&mut s, 0x85)?;
    if !s.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let line = |out: &mut Vec<u8>, text: &[u8]| {
        pad(out, indent);
        out.extend_from_slice(text);
    };
    if let Some(n) = &dp {
        print_distpoint(&mut out, n, indent)?;
    }
    if user {
        line(&mut out, b"Only User Certificates\n");
    }
    if ca {
        line(&mut out, b"Only CA Certificates\n");
    }
    if indirect {
        line(&mut out, b"Indirect CRL\n");
    }
    if let Some(r) = &reasons {
        print_reasons(&mut out, "Only Some Reasons", r, indent);
    }
    if attr {
        line(&mut out, b"Only Attribute Certificates\n");
    }
    if dp.is_none() && !user && !ca && !indirect && reasons.is_none() && !attr {
        line(&mut out, b"<EMPTY>\n");
    }
    Some(out)
}

/// `i2a_ASN1_STRING(bp, a, type)`: uppercase hex, a backslash-newline
/// every 35 octets, "0" when empty.
fn i2a_string(out: &mut Vec<u8>, d: &[u8]) {
    if d.is_empty() {
        out.push(b'0');
    }
    for (i, b) in d.iter().enumerate() {
        if i != 0 && i % 35 == 0 {
            out.extend_from_slice(b"\\\n");
        }
        out.extend_from_slice(format!("{b:02X}").as_bytes());
    }
}

/// An optional `[n]` EXPLICIT element of tag `t`: `Err` where it does not
/// decode.
fn explicit<'a>(r: &mut Reader<'a>, n: u8, t: u8) -> Result<Option<Tlv<'a>>, ()> {
    if r.peek_tag() != Some(0xa0 | n) {
        return Ok(None);
    }
    let mut inner = Reader::new(r.any().map_err(|_| ())?.value);
    let v = inner.expect(t).map_err(|_| ())?;
    if inner.is_empty() {
        Ok(Some(v))
    } else {
        Err(())
    }
}

/// `i2r_ocsp_crlid` of an `OCSP_CRLID`.
fn ocsp_crlid(der: &[u8], indent: usize) -> Printed {
    let decoded = (|| {
        let mut s = Reader::new(der).sequence().ok()?;
        let url = explicit(&mut s, 0, 0x16).ok()?;
        let num = match explicit(&mut s, 1, tag::INTEGER).ok()? {
            Some(t) => Some(super::text::c2i_ibuf(t.value)?),
            None => None,
        };
        let time = explicit(&mut s, 2, 0x18).ok()?;
        s.is_empty().then_some((url, num, time))
    })();
    let Some((url, num, time)) = decoded else {
        return Printed::Unprintable;
    };
    let mut out = Vec::new();
    if let Some(u) = url {
        pad(&mut out, indent);
        out.extend_from_slice(b"crlUrl: ");
        asn1_string_print(&mut out, u.value);
        out.push(b'\n');
    }
    if let Some((neg, mag)) = num {
        pad(&mut out, indent);
        out.extend_from_slice(b"crlNum: ");
        super::text::i2a_integer(&mut out, neg, &mag);
        out.push(b'\n');
    }
    if let Some(t) = time {
        pad(&mut out, indent);
        out.extend_from_slice(b"crlTime: ");
        let t = Time {
            kind: super::vt::GENERALIZEDTIME,
            data: t.value.to_vec(),
        };
        super::text::time_print(&mut out, &t);
        // A time that does not print fails the printer, raising nothing.
        if !super::text::time_ok(&t) {
            return Printed::Failed(out);
        }
        out.push(b'\n');
    }
    Printed::Text(out)
}

/// `i2r_ocsp_serviceloc` of an `OCSP_SERVICELOC`.
fn service_locator(der: &[u8], indent: usize) -> Printed {
    let decoded = (|| {
        let mut s = Reader::new(der).sequence().ok()?;
        let issuer = Name::decode(&s.expect(tag::SEQUENCE).ok()?)?;
        let locator = if s.peek_tag() == Some(tag::SEQUENCE) {
            access_descriptions(s.any().ok()?.raw)?
        } else {
            Vec::new()
        };
        s.is_empty().then_some((issuer, locator))
    })();
    let Some((issuer, locator)) = decoded else {
        return Printed::Unprintable;
    };
    let mut out = Vec::new();
    pad(&mut out, indent);
    out.extend_from_slice(b"Issuer: ");
    // X509_NAME_print_ex printing nothing fails the printer.
    let name = super::print::name_oneline_ex(&issuer);
    if name.is_empty() {
        return Printed::Failed(out);
    }
    out.extend(name);
    for (method, loc) in &locator {
        out.push(b'\n');
        pad(&mut out, 2 * indent);
        let Some(m) = super::text::i2a_object(method) else {
            return Printed::Unprintable;
        };
        out.extend_from_slice(m.as_bytes());
        out.extend_from_slice(b" - ");
        if gen_print(&mut out, loc).is_none() {
            return Printed::Unprintable;
        }
    }
    Printed::Text(out)
}

/// `sxnet_i2r` of a Thawte `SXNET`.
fn sxnet(der: &[u8], indent: usize) -> Option<Vec<u8>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let version = Int::decode(s.expect(tag::INTEGER).ok()?.value)?;
    let mut ids = s.sequence().ok()?;
    let mut list = Vec::new();
    while !ids.is_empty() {
        let mut id = ids.sequence().ok()?;
        let zone = Int::decode(id.expect(tag::INTEGER).ok()?.value)?;
        let user = id.octets().ok()?;
        if !id.is_empty() {
            return None;
        }
        list.push((zone, user));
    }
    if !s.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    pad(&mut out, indent);
    // ASN1_INTEGER_get_int64 failing raises an error.
    match version.int64()? {
        i64::MAX => out.extend_from_slice(b"Version: <unsupported>"),
        v => out.extend_from_slice(format!("Version: {} (0x{v:X})", v + 1).as_bytes()),
    }
    for (zone, user) in list {
        out.push(b'\n');
        pad(&mut out, indent);
        out.extend_from_slice(format!("Zone: {}, User: ", zone.i2s()).as_bytes());
        asn1_string_print(&mut out, user);
    }
    Some(out)
}

/// `PROXY_CERT_INFO_EXTENSION`: its `pcPathLengthConstraint`, if any.
pub fn proxy_path_len(der: &[u8]) -> Option<Option<Int>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let path = if s.peek_tag() == Some(tag::INTEGER) {
        Some(Int::decode(s.any().ok()?.value)?)
    } else {
        None
    };
    let mut policy = s.sequence().ok()?;
    object(&mut policy)?;
    if policy.peek_tag() == Some(tag::OCTET_STRING) {
        policy.octets().ok()?;
    }
    (policy.is_empty() && s.is_empty()).then_some(path)
}

/// `i2r_pci` of a `PROXY_CERT_INFO_EXTENSION`.
fn proxy_cert_info(der: &[u8], indent: usize) -> Option<Vec<u8>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let path = if s.peek_tag() == Some(tag::INTEGER) {
        Some(super::text::c2i_ibuf(s.any().ok()?.value)?)
    } else {
        None
    };
    let mut policy = s.sequence().ok()?;
    let lang = object(&mut policy)?;
    let text = if policy.peek_tag() == Some(tag::OCTET_STRING) {
        Some(policy.octets().ok()?)
    } else {
        None
    };
    if !policy.is_empty() || !s.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    pad(&mut out, indent);
    out.extend_from_slice(b"Path Length Constraint: ");
    match path {
        Some((neg, mag)) => super::text::i2a_integer(&mut out, neg, &mag),
        None => out.extend_from_slice(b"infinite"),
    }
    out.push(b'\n');
    pad(&mut out, indent);
    out.extend_from_slice(b"Policy Language: ");
    out.extend_from_slice(super::text::i2a_object(lang)?.as_bytes());
    if let Some(t) = text {
        out.push(b'\n');
        pad(&mut out, indent);
        out.extend_from_slice(b"Policy Text: ");
        out.extend_from_slice(upto_nul(t));
    }
    Some(out)
}

/// `i2r_issuer_sign_tool`: its four `UTF8String`s, each one required.
fn issuer_sign_tool(der: &[u8], indent: usize) -> Option<Vec<u8>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut out = Vec::new();
    for (i, label) in [
        "signTool    : ",
        "cATool      : ",
        "signToolCert: ",
        "cAToolCert  : ",
    ]
    .into_iter()
    .enumerate()
    {
        let v = s.expect(0x0c).ok()?.value;
        if i > 0 {
            out.push(b'\n');
        }
        pad(&mut out, indent);
        out.extend_from_slice(label.as_bytes());
        out.extend_from_slice(v);
    }
    s.is_empty().then_some(out)
}

/// A `DIRECTORYSTRING` (`TeletexString`, `PrintableString`,
/// `UniversalString`, `UTF8String` or `BMPString`): its contents.
fn directory_string<'a>(r: &mut Reader<'a>) -> Option<&'a [u8]> {
    let t = r.any().ok()?;
    let ok = match t.tag {
        0x14 | 0x13 | 0x0c => true,
        0x1e => t.value.len() % 2 == 0,
        0x1c => t.value.len() % 4 == 0,
        _ => false,
    };
    ok.then_some(t.value)
}

/// A `NAMING_AUTHORITY`: id, URL and text, each optional.
type NamingAuthority = (Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>);

fn naming_authority(r: &mut Reader<'_>) -> Option<NamingAuthority> {
    let mut s = r.sequence().ok()?;
    let id = if s.peek_tag() == Some(tag::OID) {
        Some(object(&mut s)?.to_vec())
    } else {
        None
    };
    let url = if s.peek_tag() == Some(0x16) {
        Some(s.any().ok()?.value.to_vec())
    } else {
        None
    };
    let text = if s.is_empty() {
        None
    } else {
        Some(directory_string(&mut s)?.to_vec())
    };
    s.is_empty().then_some((id, url, text))
}

/// A `PROFESSION_INFO`.
#[derive(Debug, Clone, Default)]
struct ProfessionInfo {
    naming: Option<NamingAuthority>,
    items: Vec<Vec<u8>>,
    oids: Option<Vec<Vec<u8>>>,
    registration: Option<Vec<u8>>,
}

/// An `ADMISSIONS` entry: its authority, naming authority and
/// profession infos.
type Admissions = (
    Option<GenName>,
    Option<NamingAuthority>,
    Vec<ProfessionInfo>,
);

/// The contents of an optional `[n]` EXPLICIT tag.
fn explicit_reader<'a>(r: &mut Reader<'a>, n: u8) -> Result<Option<Reader<'a>>, ()> {
    if r.peek_tag() != Some(0xa0 | n) {
        return Ok(None);
    }
    Ok(Some(Reader::new(r.any().map_err(|_| ())?.value)))
}

fn profession_info(r: &mut Reader<'_>) -> Option<ProfessionInfo> {
    let mut s = r.sequence().ok()?;
    let mut p = ProfessionInfo::default();
    if let Some(mut e) = explicit_reader(&mut s, 0).ok()? {
        p.naming = Some(naming_authority(&mut e)?);
        if !e.is_empty() {
            return None;
        }
    }
    let mut items = s.sequence().ok()?;
    while !items.is_empty() {
        p.items.push(directory_string(&mut items)?.to_vec());
    }
    if s.peek_tag() == Some(tag::SEQUENCE) {
        let mut oids = s.sequence().ok()?;
        let mut v = Vec::new();
        while !oids.is_empty() {
            v.push(object(&mut oids)?.to_vec());
        }
        p.oids = Some(v);
    }
    if s.peek_tag() == Some(0x13) {
        p.registration = Some(s.any().ok()?.value.to_vec());
    }
    if s.peek_tag() == Some(tag::OCTET_STRING) {
        s.any().ok()?;
    }
    s.is_empty().then_some(p)
}

/// `ADMISSION_SYNTAX`: its authority and its admissions.
fn admission_syntax(der: &[u8]) -> Option<(Option<GenName>, Vec<Admissions>)> {
    let mut s = Reader::new(der).sequence().ok()?;
    let authority = if s.peek_tag() == Some(tag::SEQUENCE) {
        None
    } else {
        Some(general_name(&s.any().ok()?)?)
    };
    let mut contents = s.sequence().ok()?;
    let mut list = Vec::new();
    while !contents.is_empty() {
        let mut a = contents.sequence().ok()?;
        let auth = match explicit_reader(&mut a, 0).ok()? {
            Some(mut e) => {
                let g = general_name(&e.any().ok()?)?;
                if !e.is_empty() {
                    return None;
                }
                Some(g)
            }
            None => None,
        };
        let naming = match explicit_reader(&mut a, 1).ok()? {
            Some(mut e) => {
                let n = naming_authority(&mut e)?;
                if !e.is_empty() {
                    return None;
                }
                Some(n)
            }
            None => None,
        };
        let mut infos = a.sequence().ok()?;
        let mut v = Vec::new();
        while !infos.is_empty() {
            v.push(profession_info(&mut infos)?);
        }
        if !a.is_empty() {
            return None;
        }
        list.push((auth, naming, v));
    }
    s.is_empty().then_some((authority, list))
}

/// `"%s%s%s%s"` of `OBJ_nid2ln(OBJ_obj2nid(obj))` and the dotted form
/// `OBJ_obj2txt(objbuf, 128, obj, 1)` writes: "name (1.2.3)".
fn ln_and_oid(oid: &[u8]) -> String {
    let dotted = super::obj2txt(oid, true, 128);
    match super::nid2ln(obj2nid(oid)) {
        Some(ln) => format!("{ln} ({dotted})"),
        None => dotted,
    }
}

/// `i2r_NAMING_AUTHORITY`: `None` (a failure) when it has no field.
fn print_naming_authority(out: &mut Vec<u8>, n: &NamingAuthority, ind: usize) -> Option<()> {
    let (id, url, text) = n;
    if id.is_none() && url.is_none() && text.is_none() {
        return None;
    }
    pad(out, ind);
    out.extend_from_slice(b"namingAuthority: ");
    if let Some(id) = id {
        pad(out, ind);
        out.extend_from_slice(b"  admissionAuthorityId: ");
        out.extend_from_slice(ln_and_oid(id).as_bytes());
        out.push(b'\n');
    }
    if let Some(t) = text {
        pad(out, ind);
        out.extend_from_slice(b"  namingAuthorityText: ");
        asn1_string_print(out, t);
        out.push(b'\n');
    }
    if let Some(u) = url {
        pad(out, ind);
        out.extend_from_slice(b"  namingAuthorityUrl: ");
        asn1_string_print(out, u);
        out.push(b'\n');
    }
    Some(())
}

/// `i2r_ADMISSION_SYNTAX`: a failure, raising nothing, at a naming
/// authority with no field.
fn print_admission(a: &(Option<GenName>, Vec<Admissions>), ind: usize) -> Printed {
    let mut out = Vec::new();
    let (authority, list) = a;
    if let Some(g) = authority {
        pad(&mut out, ind);
        out.extend_from_slice(b"admissionAuthority:\n");
        pad(&mut out, ind);
        out.extend_from_slice(b"  ");
        if gen_print(&mut out, g).is_none() {
            return Printed::Unprintable;
        }
        out.push(b'\n');
    }
    for (i, (auth, naming, infos)) in list.iter().enumerate() {
        pad(&mut out, ind);
        out.extend_from_slice(format!("Entry {}:\n", i + 1).as_bytes());
        if let Some(g) = auth {
            pad(&mut out, ind);
            out.extend_from_slice(b"  admissionAuthority:\n");
            pad(&mut out, ind);
            out.extend_from_slice(b"    ");
            if gen_print(&mut out, g).is_none() {
                return Printed::Unprintable;
            }
            out.push(b'\n');
        }
        if let Some(n) = naming {
            if print_naming_authority(&mut out, n, ind).is_none() {
                return Printed::Failed(out);
            }
        }
        for (j, p) in infos.iter().enumerate() {
            pad(&mut out, ind);
            out.extend_from_slice(format!("  Profession Info Entry {}:\n", j + 1).as_bytes());
            if let Some(r) = &p.registration {
                pad(&mut out, ind);
                out.extend_from_slice(b"    registrationNumber: ");
                asn1_string_print(&mut out, r);
                out.push(b'\n');
            }
            if let Some(n) = &p.naming {
                if print_naming_authority(&mut out, n, ind + 2).is_none() {
                    return Printed::Failed(out);
                }
            }
            pad(&mut out, ind);
            out.extend_from_slice(b"    Info Entries:\n");
            for item in &p.items {
                pad(&mut out, ind);
                out.extend_from_slice(b"      ");
                asn1_string_print(&mut out, item);
                out.push(b'\n');
            }
            if let Some(oids) = &p.oids {
                pad(&mut out, ind);
                out.extend_from_slice(b"    Profession OIDs:\n");
                for o in oids {
                    pad(&mut out, ind);
                    out.extend_from_slice(b"      ");
                    out.extend_from_slice(ln_and_oid(o).as_bytes());
                    out.push(b'\n');
                }
            }
        }
    }
    Printed::Text(out)
}

/// An `ASIdentifierChoice`: `inherit`, or ids and (min, max) ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsChoice {
    Inherit,
    List(Vec<(Int, Option<Int>)>),
}

/// An `ASIdentifierChoice` from its encoding.
fn as_choice(r: &mut Reader<'_>) -> Option<AsChoice> {
    if r.peek_tag() == Some(tag::NULL) {
        return r
            .any()
            .ok()
            .filter(|t| t.value.is_empty())
            .map(|_| AsChoice::Inherit);
    }
    let mut l = r.sequence().ok()?;
    let mut list = Vec::new();
    while !l.is_empty() {
        if l.peek_tag() == Some(tag::INTEGER) {
            list.push((Int::decode(l.any().ok()?.value)?, None));
        } else {
            let mut range = l.sequence().ok()?;
            let min = Int::decode(range.expect(tag::INTEGER).ok()?.value)?;
            let max = Int::decode(range.expect(tag::INTEGER).ok()?.value)?;
            if !range.is_empty() {
                return None;
            }
            list.push((min, Some(max)));
        }
    }
    Some(AsChoice::List(list))
}

/// `ASIdentifiers`: its `[0]` and `[1]` EXPLICIT choices.
pub fn as_identifiers(der: &[u8]) -> Option<[Option<AsChoice>; 2]> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut out = [None, None];
    for (slot, t) in out.iter_mut().zip([0xa0u8, 0xa1]) {
        if s.peek_tag() == Some(t) {
            let mut inner = Reader::new(s.any().ok()?.value);
            *slot = Some(as_choice(&mut inner)?);
            if !inner.is_empty() {
                return None;
            }
        }
    }
    s.is_empty().then_some(out)
}

/// `i2r_ASIdentifierChoice`.
fn print_as_choice(out: &mut Vec<u8>, choice: Option<&AsChoice>, indent: usize, msg: &str) {
    let Some(choice) = choice else {
        return;
    };
    pad(out, indent);
    out.extend_from_slice(msg.as_bytes());
    out.extend_from_slice(b":\n");
    match choice {
        AsChoice::Inherit => {
            pad(out, indent + 2);
            out.extend_from_slice(b"inherit\n");
        }
        AsChoice::List(list) => {
            for (min, max) in list {
                pad(out, indent + 2);
                out.extend_from_slice(min.i2s().as_bytes());
                if let Some(max) = max {
                    out.push(b'-');
                    out.extend_from_slice(max.i2s().as_bytes());
                }
                out.push(b'\n');
            }
        }
    }
}

/// A BIT STRING as `c2i_ASN1_BIT_STRING` keeps it: the octets, the last
/// one's unused bits cleared, and the unused-bit count (`flags & 7`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bits {
    data: Vec<u8>,
    unused: u8,
}

fn c2i_bits(value: &[u8]) -> Option<Bits> {
    let (&unused, rest) = value.split_first()?;
    if unused > 7 {
        return None;
    }
    let mut data = rest.to_vec();
    if let Some(last) = data.last_mut() {
        *last &= 0xff << unused;
    }
    Some(Bits { data, unused })
}

/// An `IPAddressOrRange`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpAor {
    Prefix(Bits),
    Range(Bits, Bits),
}

/// One `IPAddressFamily`: the family octets, then `None` for `inherit`
/// or the addresses and ranges.
pub type IpFamily = (Vec<u8>, Option<Vec<IpAor>>);

/// `IPAddrBlocks`.
pub fn ip_addr_blocks(der: &[u8]) -> Option<Vec<IpFamily>> {
    let mut s = Reader::new(der).sequence().ok()?;
    let mut out = Vec::new();
    while !s.is_empty() {
        let mut f = s.sequence().ok()?;
        let family = f.octets().ok()?.to_vec();
        let choice = if f.peek_tag() == Some(tag::NULL) {
            if !f.any().ok()?.value.is_empty() {
                return None;
            }
            None
        } else {
            let mut l = f.sequence().ok()?;
            let mut list = Vec::new();
            while !l.is_empty() {
                if l.peek_tag() == Some(tag::BIT_STRING) {
                    list.push(IpAor::Prefix(c2i_bits(l.any().ok()?.value)?));
                } else {
                    let mut r = l.sequence().ok()?;
                    let min = c2i_bits(r.expect(tag::BIT_STRING).ok()?.value)?;
                    let max = c2i_bits(r.expect(tag::BIT_STRING).ok()?.value)?;
                    if !r.is_empty() {
                        return None;
                    }
                    list.push(IpAor::Range(min, max));
                }
            }
            Some(list)
        };
        if !f.is_empty() {
            return None;
        }
        out.push((family, choice));
    }
    Some(out)
}

const IANA_AFI_IPV4: u32 = 1;
const IANA_AFI_IPV6: u32 = 2;

/// `addr_expand`: the address `bs` fills out to `length` octets.
fn addr_expand(bs: &Bits, length: usize, fill: u8) -> Option<Vec<u8>> {
    if bs.data.len() > length {
        return None;
    }
    let mut addr = bs.data.clone();
    if bs.unused != 0 {
        if let Some(last) = addr.last_mut() {
            let mask = 0xff >> (8 - bs.unused);
            if fill == 0 {
                *last &= !mask;
            } else {
                *last |= mask;
            }
        }
    }
    addr.resize(length, fill);
    Some(addr)
}

/// `i2r_address`: `None` for an address too long for its family.
fn i2r_address(out: &mut Vec<u8>, afi: u32, fill: u8, bs: &Bits) -> Option<()> {
    match afi {
        IANA_AFI_IPV4 => {
            let a = addr_expand(bs, 4, fill)?;
            out.extend_from_slice(format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3]).as_bytes());
        }
        IANA_AFI_IPV6 => {
            let a = addr_expand(bs, 16, fill)?;
            let mut n = 16;
            while n > 1 && a[n - 1] == 0 && a[n - 2] == 0 {
                n -= 2;
            }
            let mut i = 0;
            while i < n {
                let v = (u16::from(a[i]) << 8) | u16::from(a[i + 1]);
                out.extend_from_slice(format!("{v:x}{}", if i < 14 { ":" } else { "" }).as_bytes());
                i += 2;
            }
            if i < 16 {
                out.push(b':');
            }
            if i == 0 {
                out.push(b':');
            }
        }
        _ => {
            for (i, b) in bs.data.iter().enumerate() {
                out.extend_from_slice(
                    format!("{}{b:02x}", if i > 0 { ":" } else { "" }).as_bytes(),
                );
            }
            out.extend_from_slice(format!("[{}]", bs.unused).as_bytes());
        }
    }
    Some(())
}

/// `i2r_IPAddrBlocks`: a failure, raising nothing, at an address too long
/// for its family.
fn print_ip_addr_blocks(blocks: &[IpFamily], indent: usize) -> Printed {
    let mut out = Vec::new();
    for (family, choice) in blocks {
        let afi = match family.as_slice() {
            [a, b, ..] => (u32::from(*a) << 8) | u32::from(*b),
            _ => 0,
        };
        pad(&mut out, indent);
        match afi {
            IANA_AFI_IPV4 => out.extend_from_slice(b"IPv4"),
            IANA_AFI_IPV6 => out.extend_from_slice(b"IPv6"),
            _ => out.extend_from_slice(format!("Unknown AFI {afi}").as_bytes()),
        }
        if let Some(&safi) = family.get(2) {
            let name = match safi {
                1 => " (Unicast)".to_owned(),
                2 => " (Multicast)".to_owned(),
                3 => " (Unicast/Multicast)".to_owned(),
                4 => " (MPLS)".to_owned(),
                64 => " (Tunnel)".to_owned(),
                65 => " (VPLS)".to_owned(),
                66 => " (BGP MDT)".to_owned(),
                128 => " (MPLS-labeled VPN)".to_owned(),
                n => format!(" (Unknown SAFI {n})"),
            };
            out.extend_from_slice(name.as_bytes());
        }
        let Some(list) = choice else {
            out.extend_from_slice(b": inherit\n");
            continue;
        };
        out.extend_from_slice(b":\n");
        for aor in list {
            pad(&mut out, indent + 2);
            let ok = match aor {
                IpAor::Prefix(bs) => i2r_address(&mut out, afi, 0x00, bs).map(|()| {
                    let len = bs.data.len() * 8 - usize::from(bs.unused);
                    out.extend_from_slice(format!("/{len}\n").as_bytes());
                }),
                IpAor::Range(min, max) => i2r_address(&mut out, afi, 0x00, min).and_then(|()| {
                    out.push(b'-');
                    i2r_address(&mut out, afi, 0xff, max)?;
                    out.push(b'\n');
                    Some(())
                }),
            };
            if ok.is_none() {
                return Printed::Failed(out);
            }
        }
    }
    Printed::Text(out)
}

/// One `SCT` as `o2i_SCT` decodes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sct<'a> {
    /// A v1 SCT. `o2i_SCT_signature` refuses a signature algorithm with
    /// no NID, so `sig_nid` is ecdsa-with-SHA256 or
    /// sha256WithRSAEncryption.
    V1 {
        log_id: &'a [u8],
        timestamp: u64,
        ext: &'a [u8],
        sig_nid: i32,
        sig: &'a [u8],
    },
    /// Another version: its encoding, kept whole.
    Unknown(&'a [u8]),
}

/// `MAX_SCT_SIZE`, also `MAX_SCT_LIST_SIZE`.
const MAX_SCT_SIZE: usize = 65535;

/// `n2s`: the big-endian 16-bit value at `at`.
fn n2s(p: &[u8], at: usize) -> Option<usize> {
    Some((usize::from(*p.get(at)?) << 8) | usize::from(*p.get(at + 1)?))
}

/// `o2i_SCT` of one SCT's bytes.
fn o2i_sct(p: &[u8]) -> Option<Sct<'_>> {
    let (&version, _) = p.split_first()?;
    if p.len() > MAX_SCT_SIZE {
        return None;
    }
    if version != 0 {
        return Some(Sct::Unknown(p));
    }
    // Version, log id (32), timestamp (8), extensions' length (2).
    if p.len() < 43 {
        return None;
    }
    let timestamp = u64::from_be_bytes(p.get(33..41)?.try_into().ok()?);
    let rest = &p[43..];
    let ext_len = n2s(p, 41)?;
    let ext = rest.get(..ext_len)?;
    let rest = &rest[ext_len..];
    // o2i_SCT_signature: hash and signature algorithms, then the
    // signature (empty ones refused). Bytes after it are skipped.
    if rest.len() <= 4 {
        return None;
    }
    let sig_nid = match (rest[0], rest[1]) {
        (4, 3) => NID_ECDSA_WITH_SHA256,
        (4, 1) => NID_SHA256_WITH_RSA,
        _ => return None,
    };
    let sig = rest.get(4..4 + n2s(rest, 2)?)?;
    Some(Sct::V1 {
        log_id: &p[1..33],
        timestamp,
        ext,
        sig_nid,
        sig,
    })
}

/// `d2i_SCT_LIST`: the TLS-encoded list an OCTET STRING holds.
pub fn sct_list(der: &[u8]) -> Option<Vec<Sct<'_>>> {
    let oct = Reader::new(der).octets().ok()?;
    if oct.len() < 2 || oct.len() > MAX_SCT_SIZE || n2s(oct, 0)? != oct.len() - 2 {
        return None;
    }
    let mut p = &oct[2..];
    let mut out = Vec::new();
    while !p.is_empty() {
        let n = n2s(p, 0)?;
        let sct = p.get(2..2 + n).filter(|s| !s.is_empty())?;
        out.push(o2i_sct(sct)?);
        p = &p[2 + n..];
    }
    Some(out)
}

/// `BIO_hex_string(out, indent, width, data, len)`.
fn hex_string(out: &mut Vec<u8>, indent: usize, width: usize, d: &[u8]) {
    let Some((last, head)) = d.split_last() else {
        return;
    };
    let mut j = 0;
    for (i, b) in head.iter().enumerate() {
        if i > 0 && j == 0 {
            pad(out, indent);
        }
        out.extend_from_slice(format!("{b:02X}:").as_bytes());
        j = (j + 1) % width;
        if j == 0 {
            out.push(b'\n');
        }
    }
    if !head.is_empty() && j == 0 {
        pad(out, indent);
    }
    out.extend_from_slice(format!("{last:02X}").as_bytes());
}

/// `timestamp_print`: milliseconds since 1970 as a `GeneralizedTime` with
/// three fractional digits.
fn timestamp_print(out: &mut Vec<u8>, ts: u64) {
    // ASN1_GENERALIZEDTIME_adj(gen, 0, (int)(ts / 86400000), ...): the day
    // count wraps to an int. Out of range, nothing is printed (and nothing
    // raised).
    let days = i64::try_from((ts / 86_400_000) & 0xffff_ffff).unwrap_or_default();
    let days = if days >= 1 << 31 {
        days - (1 << 32)
    } else {
        days
    };
    let secs = i64::try_from(ts % 86_400_000 / 1000).unwrap_or_default();
    let Some(gen) = super::text::generalized_from_epoch(days * 86_400 + secs) else {
        return;
    };
    let t = Time {
        kind: super::vt::GENERALIZEDTIME,
        data: format!("{}.{:03}Z", &gen[..14], ts % 1000).into_bytes(),
    };
    super::text::time_print(out, &t);
}

/// `SCT_print(sct, out, indent, NULL)`.
fn sct_print(out: &mut Vec<u8>, sct: &Sct<'_>, indent: usize) {
    let line = |out: &mut Vec<u8>, label: &[u8]| {
        out.push(b'\n');
        pad(out, indent + 4);
        out.extend_from_slice(label);
    };
    pad(out, indent);
    out.extend_from_slice(b"Signed Certificate Timestamp:");
    line(out, b"Version   : ");
    match *sct {
        Sct::Unknown(raw) => {
            out.extend_from_slice(b"unknown\n");
            pad(out, indent + 16);
            hex_string(out, indent + 16, 16, raw);
        }
        Sct::V1 {
            log_id,
            timestamp,
            ext,
            sig_nid,
            sig,
        } => {
            out.extend_from_slice(b"v1 (0x0)");
            line(out, b"Log ID    : ");
            hex_string(out, indent + 16, 16, log_id);
            line(out, b"Timestamp : ");
            timestamp_print(out, timestamp);
            line(out, b"Extensions: ");
            if ext.is_empty() {
                out.extend_from_slice(b"none");
            } else {
                hex_string(out, indent + 16, 16, ext);
            }
            line(out, b"Signature : ");
            out.extend_from_slice(if sig_nid == NID_ECDSA_WITH_SHA256 {
                b"ecdsa-with-SHA256"
            } else {
                b"sha256WithRSAEncryption"
            });
            line(out, b"            ");
            hex_string(out, indent + 16, 16, sig);
        }
    }
}

/// What `X509V3_EXT_print(out, ext, 0, 0)` gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Printed {
    /// The text printed (`X509V3_EXT_print` returned 1).
    Text(Vec<u8>),
    /// It returned 0 having raised nothing (no method, or a printer that
    /// gives up), after printing these bytes.
    Failed(Vec<u8>),
    /// It returned 0 having raised errors: a value that does not decode.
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
            // `i2v_ASN1_BIT_STRING` returns no list (a failure) when no bit
            // it names is set.
            list_prn(bit_string(der).map(|b| bits_conf(&b, table)), false, indent)
        }
        // The IA5String extensions (`EXT_IA5STRING`): the text up to a NUL,
        // nothing printed (and a failure, raising nothing) when it is empty.
        72..=NID_NETSCAPE_COMMENT => match Reader::new(der).expect(0x16) {
            Ok(t) if t.value.is_empty() => Printed::Failed(Vec::new()),
            t => i2s(t
                .ok()
                .map(|t| t.value.iter().take_while(|&&b| b != 0).copied().collect())),
        },
        NID_SUBJECT_KEY_IDENTIFIER => i2s(octet_string(der).map(|o| buf2hexstr(&o).into_bytes())),
        NID_SUBJECT_ALT_NAME | NID_ISSUER_ALT_NAME | NID_CERTIFICATE_ISSUER => {
            text(general_names(der).and_then(|g| {
                let mut c = Vec::new();
                gens_conf(&g, &mut c)?;
                Some(val_prn(&c, false, indent))
            }))
        }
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
        NID_CRL_NUMBER | NID_DELTA_CRL | NID_INHIBIT_ANY_POLICY => i2s(Reader::new(der)
            .expect(tag::INTEGER)
            .ok()
            .and_then(|t| Int::decode(t.value))
            .map(|i| i.i2s().into_bytes())),
        NID_CRL_REASON => i2s(Reader::new(der)
            .expect(0x0a)
            .ok()
            .and_then(|t| Int::decode(t.value))
            .and_then(|e| crl_reason(&e))),
        // `i2r_ocsp_acutoff` and `i2r_object` fail when `BIO_printf(bp,
        // "%*s", ind, "")` prints nothing, at indent 0.
        NID_INVALIDITY_DATE | NID_OCSP_ARCHIVE_CUTOFF => match Reader::new(der).expect(0x18) {
            Err(_) => Printed::Unprintable,
            Ok(_) if indent == 0 => Printed::Failed(Vec::new()),
            Ok(t) => {
                let t = Time {
                    kind: super::vt::GENERALIZEDTIME,
                    data: t.value.to_vec(),
                };
                let mut out = Vec::new();
                pad(&mut out, indent);
                super::text::time_print(&mut out, &t);
                // `ASN1_GENERALIZEDTIME_print` failing fails the printer,
                // after "Bad time value".
                if super::text::time_ok(&t) {
                    Printed::Text(out)
                } else {
                    Printed::Failed(out)
                }
            }
        },
        NID_HOLD_INSTRUCTION_CODE => match object(&mut Reader::new(der)) {
            Some(_) if indent == 0 => Printed::Failed(Vec::new()),
            o => i2s(o.and_then(super::text::i2a_object).map(String::into_bytes)),
        },
        NID_PRIVATE_KEY_USAGE_PERIOD => text(pkey_usage_period(der, indent)),
        NID_POLICY_CONSTRAINTS => list_prn(policy_constraints(der), false, indent),
        NID_POLICY_MAPPINGS => list_prn(policy_mappings(der), false, indent),
        NID_TLSFEATURE => list_prn(tls_feature(der), false, indent),
        NID_NAME_CONSTRAINTS => text(name_constraints(der, indent)),
        NID_ISSUING_DISTRIBUTION_POINT => text(issuing_dist_point(der, indent)),
        NID_CT_PRECERT_SCTS | NID_CT_CERT_SCTS => text(sct_list(der).map(|list| {
            let mut out = Vec::new();
            for (i, sct) in list.iter().enumerate() {
                if i > 0 {
                    out.push(b'\n');
                }
                sct_print(&mut out, sct, indent);
            }
            out
        })),
        // `i2s_poison` of an `ASN1_NULL`.
        NID_CT_PRECERT_POISON => i2s(Reader::new(der)
            .expect(tag::NULL)
            .ok()
            .filter(|t| t.value.is_empty())
            .map(|_| b"NULL".to_vec())),
        NID_AUTHORITY_KEY_IDENTIFIER => list_prn(
            authority_key_id(der).and_then(|a| {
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
                // `i2v_AUTHORITY_KEYID` returns no list for an empty one.
                Some(c)
            }),
            true,
            indent,
        ),
        NID_CERTIFICATE_POLICIES => text(cert_policies(der).and_then(|p| print_cpols(&p, indent))),
        NID_CRL_DISTRIBUTION_POINTS | NID_FRESHEST_CRL => {
            text(crl_dist_points(der).and_then(|p| print_crldp(&p, indent)))
        }
        // `i2v_EXTENDED_KEY_USAGE` returns no list for an empty one.
        NID_EXT_KEY_USAGE | NID_OCSP_ACCEPTABLE_RESPONSES => list_prn(
            ext_key_usage(der).map(|oids| {
                let mut c = Vec::new();
                for o in &oids {
                    add(&mut c, None, Some(i2t(o, 80).as_bytes()));
                }
                c
            }),
            false,
            indent,
        ),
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
        // `d2i_ocsp_nonce` takes the whole value as the nonce's octets.
        NID_OCSP_NONCE if indent == 0 => Printed::Failed(Vec::new()),
        NID_OCSP_NONCE => {
            let mut out = Vec::new();
            pad(&mut out, indent);
            i2a_string(&mut out, der);
            Printed::Text(out)
        }
        // `i2r_ocsp_nocheck` prints nothing.
        NID_OCSP_NOCHECK => match Reader::new(der).expect(tag::NULL) {
            Ok(t) if t.value.is_empty() => Printed::Text(Vec::new()),
            _ => Printed::Unprintable,
        },
        NID_OCSP_CRLID => ocsp_crlid(der, indent),
        NID_OCSP_SERVICE_LOCATOR => service_locator(der, indent),
        NID_SXNET => text(sxnet(der, indent)),
        NID_PROXY_CERT_INFO => text(proxy_cert_info(der, indent)),
        // `i2s_ASN1_UTF8STRING` raises an error for an empty string.
        NID_SUBJECT_SIGN_TOOL => i2s(Reader::new(der)
            .expect(0x0c)
            .ok()
            .filter(|t| !t.value.is_empty())
            .map(|t| upto_nul(t.value).to_vec())),
        NID_ISSUER_SIGN_TOOL => text(issuer_sign_tool(der, indent)),
        NID_SBGP_IP_ADDR_BLOCK => {
            ip_addr_blocks(der).map_or(Printed::Unprintable, |b| print_ip_addr_blocks(&b, indent))
        }
        NID_X509_EXT_ADMISSION => {
            admission_syntax(der).map_or(Printed::Unprintable, |a| print_admission(&a, indent))
        }
        NID_SBGP_AUTONOMOUS_SYS_NUM => text(as_identifiers(der).map(|a| {
            let mut out = Vec::new();
            print_as_choice(&mut out, a[0].as_ref(), indent, "Autonomous System Numbers");
            print_as_choice(
                &mut out,
                a[1].as_ref(),
                indent,
                "Routing Domain Identifiers",
            );
            out
        })),
        _ if has_method(nid) => Printed::NotPorted,
        // No method: nothing raised.
        _ => Printed::Failed(Vec::new()),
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
            list.push(Int::decode(nos.expect(tag::INTEGER).ok()?.value)?);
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
        let oid = object(&mut p)?.to_vec();
        let quals = if p.is_empty() {
            None
        } else {
            let mut q = p.sequence().ok()?;
            let mut v = Vec::new();
            while !q.is_empty() {
                let mut qi = q.sequence().ok()?;
                let qid = object(&mut qi)?.to_vec();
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
        let m = object(&mut d)?.to_vec();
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
            | 1008
            | 1093
    )
}
