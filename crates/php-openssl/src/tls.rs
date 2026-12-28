// Derived from php-src ext/openssl/xp_ssl.c. Similarity metric to original: 7%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Daniel Lowrey <rdlowrey@php.net>
//            Chris Wright <daverandom@php.net>
//            Jakub Zelenka <bukka@php.net>
// Derived in part from OpenSSL 3.0.13 ssl/ssl_rsa.c and ssl/ssl_cert.c: the
// reading of a certificate chain and a private key file
// (`use_certificate_chain_file`, `SSL_CTX_use_PrivateKey_file`,
// `ssl_set_pkey`), the security level's judgement of certificates and DH
// parameters (`ssl_security_cert`, `ssl_security_default_callback`,
// `ssl_get_security_level_bits`) and the certificate slots
// (`ssl_cert_lookup_by_pkey`).
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
//   Copyright (c) 2002, Oracle and/or its affiliates. All rights reserved
// Rust port and the rest: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0 AND BSD-3-Clause
//! Helpers of the `ssl://` / `tls://` stream transport (`xp_ssl.c`) that
//! its callers share: PHP's wildcard name match, its check of a peer's
//! names, and how `php_openssl_load_stream_cafile` cuts a cafile read
//! through a stream into certificates. The connections themselves are
//! [`crate::rtls`]'s.

/// `php_openssl_matches_wildcard_name`.
pub fn matches_wildcard_name(subject: &str, cert: &str) -> bool {
    if subject.eq_ignore_ascii_case(cert) {
        return true;
    }
    let Some(w) = cert.find('*') else {
        return false;
    };
    if cert[..w].contains('.') {
        return false;
    }
    let prefix = &cert[..w];
    if !prefix.is_empty()
        && !subject
            .get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
    {
        return false;
    }
    let suffix = &cert[w + 1..];
    if suffix.len() + prefix.len() <= subject.len() {
        let tail = &subject[subject.len() - suffix.len()..];
        let middle = &subject[prefix.len()..subject.len() - suffix.len()];
        return tail.eq_ignore_ascii_case(suffix) && !middle.contains('.');
    }
    false
}

/// `EXPAND_IPV6_ADDRESS`: eight upper-case hex groups.
#[must_use]
pub fn expand_ipv6(b: &[u8; 16]) -> String {
    let w: Vec<String> = b
        .chunks(2)
        .map(|c| format!("{:X}", u16::from(c[0]) << 8 | u16::from(c[1])))
        .collect();
    w.join(":")
}

/// A peer certificate as `php_openssl_apply_peer_verification_policy`
/// reads its names: the subjectAltName list (`X509_get_ext_d2i`, empty
/// when the extension is missing, repeated or unreadable) and the data of
/// its subject's first CN.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeerNames {
    pub sans: Vec<crate::cert::ext::GenName>,
    pub cn: Option<Vec<u8>>,
}

/// The names of the certificate `der` (a peer's, as received).
#[must_use]
pub fn peer_names(der: &[u8]) -> Option<PeerNames> {
    use crate::cert::{decode_canonical, ext, Cert};
    let cert = decode_canonical(der).or_else(|| Cert::decode(der))?;
    let sans = match cert.ext_by_nid(ext::NID_SUBJECT_ALT_NAME) {
        Ok(Some(e)) => ext::general_names(&e.value).unwrap_or_default(),
        _ => Vec::new(),
    };
    // NID_commonName: 2.5.4.3.
    let cn = cert
        .subject
        .entries
        .iter()
        .find(|e| e.oid == [0x55, 0x04, 0x03])
        .map(|e| e.value.clone());
    Some(PeerNames { sans, cn })
}

/// `php_openssl_matches_san_list`: `(matched, has_service_id)`.
#[must_use]
pub fn matches_san_list(peer: &PeerNames, name: &str) -> (bool, bool) {
    use crate::cert::ext::GenName;
    // The SRV-ID otherName type, 1.3.6.1.5.5.7.8.7.
    const SRV_NAME: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08, 0x07];
    let name_v6 = name
        .parse::<std::net::Ipv6Addr>()
        .ok()
        .map(|a| expand_ipv6(&a.octets()));
    let mut has_service_id = false;
    for san in &peer.sans {
        match san {
            GenName::Dns(d) => {
                has_service_id = true;
                // ASN1_STRING_to_UTF8 of the IA5String, refused unless it
                // is as long as its data: no NUL, nothing past ASCII.
                if d.iter().any(|&c| c == 0 || c >= 0x80) {
                    continue;
                }
                let d = d.strip_suffix(b".").unwrap_or(d);
                if matches_wildcard_name(name, &String::from_utf8_lossy(d)) {
                    return (true, true);
                }
            }
            GenName::Ip(ip) => {
                if let [a, b, c, d] = ip[..] {
                    if name.eq_ignore_ascii_case(&format!("{a}.{b}.{c}.{d}")) {
                        return (true, has_service_id);
                    }
                } else if let (Some(want), Ok(got)) = (&name_v6, <[u8; 16]>::try_from(&ip[..])) {
                    if want.eq_ignore_ascii_case(&expand_ipv6(&got)) {
                        return (true, has_service_id);
                    }
                }
            }
            GenName::Uri(_) => has_service_id = true,
            GenName::Other(oid, _) if oid == SRV_NAME => has_service_id = true,
            _ => {}
        }
    }
    (false, has_service_id)
}

/// `php_openssl_matches_common_name` without its warnings: `Ok(())` for a
/// match, else why not ([`CnMismatch`]; the text it carries is what C's
/// `%.*s` prints: the data up to its first NUL).
pub fn matches_common_name(peer: &PeerNames, name: &str) -> Result<(), CnMismatch> {
    let Some(raw) = &peer.cn else {
        return Err(CnMismatch::Missing);
    };
    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    let shown = php_runtime::message::text(&raw[..end]).into_owned();
    if end != raw.len() {
        Err(CnMismatch::Malformed(shown))
    } else if matches_wildcard_name(name, &shown) {
        Ok(())
    } else {
        Err(CnMismatch::Different(shown))
    }
}

/// Why [`matches_common_name`] failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CnMismatch {
    /// No CN: C's "Unable to locate peer certificate CN".
    Missing,
    /// A NUL in the CN: C's "is malformed" warning.
    Malformed(String),
    /// Another name: C's "did not match expected CN" warning.
    Different(String),
}

/// `php_openssl_matches_san_list`, then `php_openssl_matches_common_name`
/// as `php_openssl_apply_peer_verification_policy` runs them: whether the
/// certificate `der` is `name`'s.
#[must_use]
pub fn peer_name_matches(der: &[u8], name: &str) -> bool {
    let Some(peer) = peer_names(der) else {
        return false;
    };
    match matches_san_list(&peer, name) {
        (true, _) => true,
        (false, true) => false,
        (false, false) => matches_common_name(&peer, name).is_ok(),
    }
}

/// `SSL_R_*` reasons of the security level's judgements.
pub mod reason {
    /// `SSL_R_NO_CERTIFICATE_ASSIGNED`.
    pub const NO_CERTIFICATE_ASSIGNED: u32 = 177;
    /// `SSL_R_UNKNOWN_CERTIFICATE_TYPE`.
    pub const UNKNOWN_CERTIFICATE_TYPE: u32 = 247;
    /// `SSL_R_X509_LIB`.
    pub const X509_LIB: u32 = 268;
    /// `SSL_R_DH_KEY_TOO_SMALL`.
    pub const DH_KEY_TOO_SMALL: u32 = 394;
    /// `SSL_R_CA_KEY_TOO_SMALL`.
    pub const CA_KEY_TOO_SMALL: u32 = 397;
    /// `SSL_R_CA_MD_TOO_WEAK`.
    pub const CA_MD_TOO_WEAK: u32 = 398;
    /// `SSL_R_EE_KEY_TOO_SMALL`.
    pub const EE_KEY_TOO_SMALL: u32 = 399;
}

/// `ssl_get_security_level_bits`: the security level `level` as
/// `SSL_CTX_set_security_level` takes it (an `int`, then held to 0 to 5),
/// and the bits its `minbits_table` requires.
fn level_minbits(level: i64) -> (usize, i32) {
    const MINBITS: [i32; 6] = [0, 80, 112, 128, 192, 256];
    #[allow(clippy::cast_possible_truncation)]
    let level = usize::try_from((level as i32).clamp(0, 5)).unwrap_or(0);
    (level, MINBITS[level])
}

/// `ssl_security_default_callback` for `SSL_SECOP_TMP_DH`: whether DH
/// parameters of `bits` security bits pass security level `level` (level
/// 0 still refuses fewer than 80 bits).
#[must_use]
pub fn tmp_dh_allowed(level: i64, bits: i32) -> bool {
    bits >= level_minbits(level).1.max(80)
}

/// What a `dh_param` file gave, read as `php_openssl_set_server_dh_param`
/// reads it; errors are left on the queue when it gives nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DhParams {
    /// Opening the file failed.
    Unopenable,
    /// `PEM_read_bio_Parameters` found no parameters.
    Unreadable,
    /// The parameters' `EVP_PKEY_get_security_bits`, which
    /// `SSL_CTX_set0_tmp_dh_pkey` judges.
    Bits(i32),
}

/// Pure-Rust `PEM_read_bio_Parameters` + `EVP_PKEY_get_security_bits` for
/// DH parameter files (`DH PARAMETERS` / `X9.42 DH PARAMETERS`).
#[must_use]
pub fn read_dh_params_file(path: &[u8]) -> DhParams {
    use crate::pk::{asn1, bn, err, pem};
    let Some(data) = err::read_filename(path) else {
        return DhParams::Unopenable;
    };
    let mut lines = pem::Lines::new(&data);
    while let Some(block) = pem::read_block(&mut lines) {
        let is_dhx = block.name == "X9.42 DH PARAMETERS";
        if block.name != "DH PARAMETERS" && !is_dhx {
            continue;
        }
        let parsed = (|| -> Option<(u32, Option<u32>)> {
            let mut s = asn1::Reader::new(&block.data).sequence().ok()?;
            let p = s.uint().ok()?;
            let _g = s.uint().ok()?;
            let n = if is_dhx {
                let q = s.uint().ok()?;
                Some(bn::bits(&q))
            } else if s.peek_tag() == Some(asn1::tag::INTEGER) {
                let len = u32::try_from(s.small_int().ok()?).ok()?;
                (len > 0).then_some(len)
            } else {
                None
            };
            Some((bn::bits(&p), n))
        })();
        if let Some((l, n)) = parsed {
            return DhParams::Bits(crate::cert::vfy::bn_security_bits(l, n));
        }
    }
    DhParams::Unreadable
}

/// Pure-Rust `SSL_CTX_set_cipher_list` check (up to the first NUL): whether
/// an OpenSSL TLS 1.0–1.2 cipher list string selects at least one cipher.
/// Leaves `SSL_R_NO_CIPHER_MATCH` on the error queue when it returns `false`.
#[must_use]
pub fn cipher_list_selects(list: &[u8]) -> bool {
    /// `SSL_R_NO_CIPHER_MATCH`.
    const SSL_R_NO_CIPHER_MATCH: u32 = 185;
    // Bitmask tags for representative TLS 1.0–1.2 OpenSSL cipher suites.
    const K_ECDHE: u32 = 1 << 0;
    const K_DHE: u32 = 1 << 1;
    const K_RSA: u32 = 1 << 2;
    const K_PSK: u32 = 1 << 3;
    const A_RSA: u32 = 1 << 4;
    const A_ECDSA: u32 = 1 << 5;
    const A_DSS: u32 = 1 << 6;
    const A_PSK: u32 = 1 << 7;
    const A_NULL: u32 = 1 << 8;
    const E_AES128: u32 = 1 << 9;
    const E_AES256: u32 = 1 << 10;
    const E_GCM: u32 = 1 << 11;
    const E_CHACHA: u32 = 1 << 12;
    const E_CBC: u32 = 1 << 13;
    const M_SHA1: u32 = 1 << 14;
    const M_SHA256: u32 = 1 << 15;
    const M_SHA384: u32 = 1 << 16;
    const M_AEAD: u32 = 1 << 17;
    const S_HIGH: u32 = 1 << 18;
    const S_DEFAULT: u32 = 1 << 19;
    const V_TLS12: u32 = 1 << 20;
    const V_SSL3: u32 = 1 << 21;

    struct Suite {
        name: &'static str,
        tags: u32,
    }
    const SUITES: &[Suite] = &[
        Suite { name: "ECDHE-RSA-AES128-GCM-SHA256", tags: K_ECDHE | A_RSA | E_AES128 | E_GCM | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-ECDSA-AES128-GCM-SHA256", tags: K_ECDHE | A_ECDSA | E_AES128 | E_GCM | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-RSA-AES256-GCM-SHA384", tags: K_ECDHE | A_RSA | E_AES256 | E_GCM | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-ECDSA-AES256-GCM-SHA384", tags: K_ECDHE | A_ECDSA | E_AES256 | E_GCM | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-RSA-CHACHA20-POLY1305", tags: K_ECDHE | A_RSA | E_CHACHA | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-ECDSA-CHACHA20-POLY1305", tags: K_ECDHE | A_ECDSA | E_CHACHA | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "DHE-RSA-AES128-GCM-SHA256", tags: K_DHE | A_RSA | E_AES128 | E_GCM | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "DHE-RSA-AES256-GCM-SHA384", tags: K_DHE | A_RSA | E_AES256 | E_GCM | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "DHE-DSS-AES128-GCM-SHA256", tags: K_DHE | A_DSS | E_AES128 | E_GCM | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-RSA-AES128-SHA256", tags: K_ECDHE | A_RSA | E_AES128 | E_CBC | M_SHA256 | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-ECDSA-AES128-SHA256", tags: K_ECDHE | A_ECDSA | E_AES128 | E_CBC | M_SHA256 | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-RSA-AES256-SHA384", tags: K_ECDHE | A_RSA | E_AES256 | E_CBC | M_SHA384 | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-ECDSA-AES256-SHA384", tags: K_ECDHE | A_ECDSA | E_AES256 | E_CBC | M_SHA384 | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "ECDHE-RSA-AES128-SHA", tags: K_ECDHE | A_RSA | E_AES128 | E_CBC | M_SHA1 | S_HIGH | S_DEFAULT | V_SSL3 },
        Suite { name: "ECDHE-ECDSA-AES128-SHA", tags: K_ECDHE | A_ECDSA | E_AES128 | E_CBC | M_SHA1 | S_HIGH | S_DEFAULT | V_SSL3 },
        Suite { name: "ECDHE-RSA-AES256-SHA", tags: K_ECDHE | A_RSA | E_AES256 | E_CBC | M_SHA1 | S_HIGH | S_DEFAULT | V_SSL3 },
        Suite { name: "ECDHE-ECDSA-AES256-SHA", tags: K_ECDHE | A_ECDSA | E_AES256 | E_CBC | M_SHA1 | S_HIGH | S_DEFAULT | V_SSL3 },
        Suite { name: "DHE-RSA-AES128-SHA256", tags: K_DHE | A_RSA | E_AES128 | E_CBC | M_SHA256 | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "DHE-RSA-AES256-SHA256", tags: K_DHE | A_RSA | E_AES256 | E_CBC | M_SHA256 | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "DHE-RSA-AES128-SHA", tags: K_DHE | A_RSA | E_AES128 | E_CBC | M_SHA1 | S_HIGH | S_DEFAULT | V_SSL3 },
        Suite { name: "DHE-RSA-AES256-SHA", tags: K_DHE | A_RSA | E_AES256 | E_CBC | M_SHA1 | S_HIGH | S_DEFAULT | V_SSL3 },
        Suite { name: "AES128-GCM-SHA256", tags: K_RSA | A_RSA | E_AES128 | E_GCM | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "AES256-GCM-SHA384", tags: K_RSA | A_RSA | E_AES256 | E_GCM | M_AEAD | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "AES128-SHA256", tags: K_RSA | A_RSA | E_AES128 | E_CBC | M_SHA256 | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "AES256-SHA256", tags: K_RSA | A_RSA | E_AES256 | E_CBC | M_SHA256 | S_HIGH | S_DEFAULT | V_TLS12 },
        Suite { name: "AES128-SHA", tags: K_RSA | A_RSA | E_AES128 | E_CBC | M_SHA1 | S_HIGH | S_DEFAULT | V_SSL3 },
        Suite { name: "AES256-SHA", tags: K_RSA | A_RSA | E_AES256 | E_CBC | M_SHA1 | S_HIGH | S_DEFAULT | V_SSL3 },
        Suite { name: "PSK-AES128-GCM-SHA256", tags: K_PSK | A_PSK | E_AES128 | E_GCM | M_AEAD | S_HIGH | V_TLS12 },
        Suite { name: "PSK-AES256-GCM-SHA384", tags: K_PSK | A_PSK | E_AES256 | E_GCM | M_AEAD | S_HIGH | V_TLS12 },
        Suite { name: "PSK-CHACHA20-POLY1305", tags: K_PSK | A_PSK | E_CHACHA | M_AEAD | S_HIGH | V_TLS12 },
        Suite { name: "PSK-AES128-CBC-SHA", tags: K_PSK | A_PSK | E_AES128 | E_CBC | M_SHA1 | S_HIGH | V_SSL3 },
        Suite { name: "PSK-AES256-CBC-SHA", tags: K_PSK | A_PSK | E_AES256 | E_CBC | M_SHA1 | S_HIGH | V_SSL3 },
        Suite { name: "ECDHE-PSK-AES128-CBC-SHA", tags: K_ECDHE | K_PSK | A_PSK | E_AES128 | E_CBC | M_SHA1 | S_HIGH | V_SSL3 },
        Suite { name: "ADH-AES128-GCM-SHA256", tags: K_DHE | A_NULL | E_AES128 | E_GCM | M_AEAD | S_HIGH | V_TLS12 },
        Suite { name: "AECDH-AES128-SHA", tags: K_ECDHE | A_NULL | E_AES128 | E_CBC | M_SHA1 | S_HIGH | V_SSL3 },
    ];

    fn atom_matches(atom: &str, s: &Suite) -> bool {
        if atom == s.name {
            return true;
        }
        let t = s.tags;
        match atom {
            "ALL" | "COMPLEMENTOFALL" => true,
            "DEFAULT" | "SYSTEM" | "PROFILE=SYSTEM" => t & S_DEFAULT != 0,
            "COMPLEMENTOFDEFAULT" => t & S_DEFAULT == 0,
            "HIGH" => t & S_HIGH != 0,
            "MEDIUM" => false,
            "LOW" | "EXPORT" | "EXP" | "SSLv2" | "eNULL" | "NULL" | "DES" | "3DES" | "RC4"
            | "MD5" | "IDEA" | "SEED" | "CAMELLIA" | "ARIA" | "SRP" => false,
            "aNULL" => t & A_NULL != 0,
            "ADH" => (t & K_DHE != 0) && (t & A_NULL != 0),
            "AECDH" => (t & K_ECDHE != 0) && (t & A_NULL != 0),
            "kRSA" | "RSA" => t & K_RSA != 0,
            "kDHE" | "kEDH" | "DHE" | "EDH" => t & K_DHE != 0,
            "kECDHE" | "kEECDH" | "ECDHE" | "EECDH" => t & K_ECDHE != 0,
            "kPSK" | "PSK" | "aPSK" => t & K_PSK != 0,
            "aRSA" => t & A_RSA != 0,
            "aECDSA" | "ECDSA" => t & A_ECDSA != 0,
            "aDSS" | "DSS" => t & A_DSS != 0,
            "AES" => t & (E_AES128 | E_AES256) != 0,
            "AES128" => t & E_AES128 != 0,
            "AES256" => t & E_AES256 != 0,
            "AESGCM" => t & E_GCM != 0,
            "CHACHA20" => t & E_CHACHA != 0,
            "SHA1" | "SHA" => t & M_SHA1 != 0,
            "SHA256" => t & M_SHA256 != 0,
            "SHA384" => t & M_SHA384 != 0,
            "AEAD" => t & M_AEAD != 0,
            "TLSv1.2" => t & V_TLS12 != 0,
            "TLSv1" | "SSLv3" => t & V_SSL3 != 0,
            _ => false,
        }
    }

    let end = list.iter().position(|&b| b == 0).unwrap_or(list.len());
    let Ok(s) = std::str::from_utf8(&list[..end]) else {
        crate::pk::err::raise(crate::pk::err::lib::SSL, SSL_R_NO_CIPHER_MATCH);
        return false;
    };
    let mut active = vec![false; SUITES.len()];
    let mut banned = vec![false; SUITES.len()];
    for tok in s.split(|c: char| matches!(c, ':' | ';' | ',' | ' ')) {
        if tok.is_empty() || tok.starts_with('@') {
            continue;
        }
        let (op, expr) = match tok.as_bytes()[0] {
            b'!' => (b'!', &tok[1..]),
            b'-' => (b'-', &tok[1..]),
            b'+' => (b'+', &tok[1..]),
            _ => (b' ', tok),
        };
        if expr.is_empty() {
            continue;
        }
        for (i, suite) in SUITES.iter().enumerate() {
            if banned[i] {
                continue;
            }
            let matched = expr.split('+').all(|atom| atom_matches(atom, suite));
            if !matched {
                continue;
            }
            match op {
                b'!' => {
                    banned[i] = true;
                    active[i] = false;
                }
                b'-' => active[i] = false,
                b'+' => {}
                _ => active[i] = true,
            }
        }
    }
    if active.iter().any(|&a| a) {
        true
    } else {
        crate::pk::err::raise(crate::pk::err::lib::SSL, SSL_R_NO_CIPHER_MATCH);
        false
    }
}

/// Pure-Rust `ssl_security_cert` inputs: `(key_secbits, sig_secbits)` where
/// `sig_secbits` is `None` for self-signed certificates (`EXFLAG_SS`).
fn cert_security_bits(der: &[u8]) -> Option<(i32, Option<i32>)> {
    use crate::cert::{decode_canonical, purpose::Cache, verify::get0_pubkey, vfy, Cert};
    let c = decode_canonical(der).or_else(|| Cert::decode(der))?;
    let mark = crate::pk::err::set_mark();
    let key = get0_pubkey(&c)
        .and_then(|k| vfy::security_bits(&k).ok())
        .unwrap_or(-1);
    let self_signed = Cache::default().flags(&c).self_signed();
    let sig = (!self_signed).then(|| vfy::sig_security_bits(&c).unwrap_or(-1));
    crate::pk::err::pop_to_mark(mark);
    Some((key, sig))
}

/// `ssl_security_cert` of a local certificate (DER) at security level
/// `level`, as `SSL_CTX_use_certificate` runs it for the leaf and
/// `SSL_CTX_add0_chain_cert` for the rest of a chain: the key's security
/// bits, then the signature's unless the certificate is self-signed,
/// against the level's minimum; level 0 takes anything.
///
/// # Errors
///
/// The `SSL_R_*` reason of a refusal.
pub fn cert_security(der: &[u8], is_leaf: bool, level: i64) -> Result<(), u32> {
    let (level, min) = level_minbits(level);
    if level == 0 {
        return Ok(());
    }
    let Some((key, sig)) = cert_security_bits(der) else {
        return Ok(());
    };
    if key < min {
        return Err(if is_leaf {
            reason::EE_KEY_TOO_SMALL
        } else {
            reason::CA_KEY_TOO_SMALL
        });
    }
    if sig.is_some_and(|s| s < min) {
        return Err(reason::CA_MD_TOO_WEAK);
    }
    Ok(())
}

/// Decodes one X.509 certificate block from `lines` (`PEM_read_bio_X509_AUX`
/// when `aux` is true, else `PEM_read_bio_X509`).
fn read_pem_cert_der(lines: &mut crate::pk::pem::Lines<'_>, aux: bool) -> Option<Vec<u8>> {
    use crate::pk::pem;
    loop {
        let block = pem::read_block(lines)?;
        let ok = block.name == "CERTIFICATE"
            || block.name == "X509 CERTIFICATE"
            || (aux && block.name == "TRUSTED CERTIFICATE");
        if !ok {
            continue;
        }
        let cert = crate::cert::Cert::decode(&block.data)?;
        return Some(cert.der);
    }
}

/// `use_certificate_chain_file` of libssl (`ssl/ssl_rsa.c`), which
/// `SSL_CTX_use_certificate_chain_file(ctx, path)` runs, with the checks
/// of `SSL_CTX_use_certificate` and `SSL_CTX_add0_chain_cert` left to
/// `judge(der, is_leaf)`, whose refusal is raised in `ERR_LIB_SSL`.
pub fn use_certificate_chain_file(
    path: &[u8],
    mut judge: impl FnMut(&[u8], bool) -> Result<(), u32>,
) -> Option<Vec<Vec<u8>>> {
    use crate::pk::{err, pem};
    /// `ERR_LIB_SSL`.
    const LIB_SSL: u32 = 20;
    // ERR_LIB_PEM, PEM_R_NO_START_LINE.
    const NO_START_LINE: (u64, u32) = (9, 108);
    err::clear();
    let Some(data) = err::read_filename(path) else {
        err::raise(LIB_SSL, err::R_SYS_LIB);
        return None;
    };
    let mut lines = pem::Lines::new(&data);
    let Some(der) = read_pem_cert_der(&mut lines, true) else {
        err::raise(LIB_SSL, err::R_PEM_LIB);
        return None;
    };
    if let Err(reason) = judge(&der, true) {
        err::raise(LIB_SSL, reason);
        return None;
    }
    // "Key/certificate mismatch doesn't imply ret==0".
    if err::first_since(0).is_some() {
        return None;
    }
    let mut chain = vec![der];
    while let Some(ca_der) = read_pem_cert_der(&mut lines, false) {
        if let Err(reason) = judge(&ca_der, false) {
            err::raise(LIB_SSL, reason);
            return None;
        }
        chain.push(ca_der);
    }
    let last = err::peek_last();
    if ((last >> 23) & 0xFF, err::reason_of(last)) != NO_START_LINE {
        return None;
    }
    err::clear();
    Some(chain)
}

/// `ssl_cert_lookup_by_pkey`: the certificate slot (`SSL_PKEY_*`) libssl
/// keeps a key of type `id` (`EVP_PKEY_get_id`) in, `None` for a type it
/// has no certificates of (DH, X25519, X448).
#[must_use]
pub fn cert_slot(id: i32) -> Option<usize> {
    use crate::pk::id;
    match id {
        id::RSA => Some(0),
        id::RSA_PSS => Some(1),
        id::DSA => Some(2),
        id::EC => Some(3),
        id::ED25519 => Some(7),
        id::ED448 => Some(8),
        _ => None,
    }
}

fn cert_pubkey(der: &[u8]) -> Option<crate::pk::Pkey> {
    use crate::cert::{decode_canonical, verify::get0_pubkey, Cert};
    let mark = crate::pk::err::set_mark();
    let k = decode_canonical(der)
        .or_else(|| Cert::decode(der))
        .and_then(|c| get0_pubkey(&c));
    crate::pk::err::pop_to_mark(mark);
    k
}

/// `SSL_CTX_use_certificate` of a local leaf certificate (DER) at
/// security level `level`: [`cert_security`], then `ssl_set_cert`'s
/// checks of its key.
///
/// # Errors
///
/// The `SSL_R_*` reason of a refusal.
pub fn use_certificate(der: &[u8], level: i64) -> Result<(), u32> {
    cert_security(der, true, level)?;
    match cert_pubkey(der).map(|k| k.id()) {
        None => Err(reason::X509_LIB),
        Some(id) if cert_slot(id).is_none() => Err(reason::UNKNOWN_CERTIFICATE_TYPE),
        Some(_) => Ok(()),
    }
}

/// What `SSL_CTX_use_PrivateKey_file(ctx, path, SSL_FILETYPE_PEM)`, then
/// `SSL_CTX_check_private_key(ctx)`, make of a key file once
/// `SSL_CTX_use_certificate_chain_file` has set a leaf.
#[derive(Debug, Clone)]
pub enum PrivateKeyUse {
    /// `SSL_CTX_use_PrivateKey_file` failed, with its errors queued.
    Refused,
    /// The key was set, in another slot than the leaf's, so
    /// `SSL_CTX_check_private_key` failed (`SSL_R_NO_CERTIFICATE_ASSIGNED`
    /// queued).
    Unmatched(crate::pk::Pkey),
    /// The key was set, and is the leaf's.
    Matched(crate::pk::Pkey),
}

/// [`PrivateKeyUse`] of the PEM key file `path`, read with `pass`, for the
/// leaf certificate `leaf` (DER).
#[must_use]
pub fn use_private_key_file(path: &[u8], pass: Option<&[u8]>, leaf: &[u8]) -> PrivateKeyUse {
    use crate::pk::{err, Pkey};
    /// `X509_R_KEY_VALUES_MISMATCH`.
    const KEY_VALUES_MISMATCH: u32 = 116;
    let Some(pem) = err::read_filename(path) else {
        err::raise(err::lib::SSL, err::R_SYS_LIB);
        return PrivateKeyUse::Refused;
    };
    let Some(key) = Pkey::read_private(&pem, pass) else {
        err::raise(err::lib::SSL, err::R_PEM_LIB);
        return PrivateKeyUse::Refused;
    };
    let Some(slot) = cert_slot(key.id()) else {
        err::raise(err::lib::SSL, reason::UNKNOWN_CERTIFICATE_TYPE);
        return PrivateKeyUse::Refused;
    };
    let leaf_pk = cert_pubkey(leaf);
    if leaf_pk.as_ref().and_then(|k| cert_slot(k.id())) != Some(slot) {
        err::raise(err::lib::SSL, reason::NO_CERTIFICATE_ASSIGNED);
        return PrivateKeyUse::Unmatched(key);
    }
    let leaf_spki = leaf_pk.and_then(|k| k.spki_der());
    if leaf_spki.is_none() || leaf_spki != key.spki_der() {
        err::raise(err::lib::X509, KEY_VALUES_MISMATCH);
        return PrivateKeyUse::Refused;
    }
    PrivateKeyUse::Matched(key)
}

/// `X509_verify_cert_error_string(n)`.
#[must_use]
pub fn verify_error_string(n: i64) -> &'static str {
    crate::errstr::verify_cert_error_string(n)
}

/// The certificate blocks `php_openssl_load_stream_cafile()` hands to
/// `PEM_read_bio_X509()`: each runs from a line that is exactly
/// `-----BEGIN CERTIFICATE-----` (with a `\n` or `\r\n` ending) to the next
/// `-----END CERTIFICATE-----` line (which may lack its line ending at the
/// end of the data), both included. A block left open at the end of the
/// data is dropped, and so is anything between blocks.
#[must_use]
pub fn cafile_pem_blocks(data: &[u8]) -> Vec<&[u8]> {
    const BEGIN: &[u8] = b"-----BEGIN CERTIFICATE-----";
    const END: &[u8] = b"-----END CERTIFICATE-----";
    let mut blocks = Vec::new();
    let mut start = None;
    let mut pos = 0;
    while pos < data.len() {
        // `php_stream_get_line()`: a line keeps its `\n`.
        let end = data[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(data.len(), |i| pos + i + 1);
        let line = &data[pos..end];
        let body = line
            .strip_suffix(b"\r\n")
            .or_else(|| line.strip_suffix(b"\n"));
        match start {
            None if body == Some(BEGIN) => start = Some(pos),
            Some(s) if body.unwrap_or(line) == END => {
                blocks.push(&data[s..end]);
                start = None;
            }
            _ => {}
        }
        pos = end;
    }
    blocks
}

/// `php_openssl_load_stream_cafile()` once the stream has been read: adds
/// every certificate block of `pem` (see [`cafile_pem_blocks`]) that
/// parses to `store`. Returns how many were added; `0` is the caller's cue
/// for the "no valid certs found cafile stream" warning.
#[cfg(feature = "libssl-tls")]
pub fn add_cafile_certs(
    store: &mut openssl::x509::store::X509StoreBuilderRef,
    pem: &[u8],
) -> usize {
    let mut added = 0;
    for block in cafile_pem_blocks(pem) {
        if let Ok(cert) = openssl::x509::X509::from_pem(block) {
            if store.add_cert(cert).is_ok() {
                added += 1;
            }
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tmp_dh_levels() {
        // 1024-bit DH has 80 security bits, 2048-bit 112, 3072-bit 128.
        assert!(tmp_dh_allowed(0, 80));
        assert!(!tmp_dh_allowed(0, 56));
        assert!(!tmp_dh_allowed(-3, 79));
        assert!(tmp_dh_allowed(1, 80));
        assert!(!tmp_dh_allowed(2, 80));
        assert!(tmp_dh_allowed(2, 112));
        assert!(!tmp_dh_allowed(3, 112));
        assert!(tmp_dh_allowed(3, 128));
        assert!(!tmp_dh_allowed(5, 192));
        assert!(!tmp_dh_allowed(9, 192));
        assert!(tmp_dh_allowed(9, 256));
        // The level is an int: 2^32 + 1 is level 1.
        assert!(tmp_dh_allowed((1 << 32) + 1, 80));
    }

    #[test]
    fn cipher_list_selection_matches_libssl() {
        for bad in [&b"bogus"[..], b"!ALL", b"", b"TLS_AES_128_GCM_SHA256"] {
            assert!(!cipher_list_selects(bad), "{bad:?}");
        }
        for good in [
            &b"HIGH:bogus"[..],
            b"AES128-SHA",
            b"DEFAULT",
            b"PSK",
            b"kEECDH+aRSA+AES",
            b"DEFAULT\0bogus",
        ] {
            assert!(cipher_list_selects(good), "{good:?}");
        }
        crate::pk::err::clear();
    }

    /// A certificate for `key`, signed with `md` by `issuer` (self-signed
    /// without one).
    fn rsa_cert(
        cn: &str,
        key: &openssl::pkey::PKey<openssl::pkey::Private>,
        md: openssl::hash::MessageDigest,
        issuer: Option<(
            &openssl::x509::X509,
            &openssl::pkey::PKey<openssl::pkey::Private>,
        )>,
    ) -> Vec<u8> {
        use openssl::x509::{X509Builder, X509NameBuilder};
        let mut name = X509NameBuilder::new().expect("name");
        name.append_entry_by_text("CN", cn).expect("cn");
        let name = name.build();
        let mut b = X509Builder::new().expect("builder");
        b.set_version(2).expect("version");
        b.set_subject_name(&name).expect("subject");
        let (iname, ikey) = match issuer {
            Some((c, k)) => (c.subject_name().to_owned().expect("issuer name"), k),
            None => (
                openssl::x509::X509NameRef::to_owned(&name).expect("name"),
                key,
            ),
        };
        b.set_issuer_name(&iname).expect("issuer");
        b.set_pubkey(key).expect("pubkey");
        b.set_not_before(&openssl::asn1::Asn1Time::days_from_now(0).expect("time"))
            .expect("nb");
        b.set_not_after(&openssl::asn1::Asn1Time::days_from_now(1).expect("time"))
            .expect("na");
        b.sign(ikey, md).expect("sign");
        b.build().to_der().expect("der")
    }

    /// The refusals ext/openssl's `local_cert` meets in C (checked against
    /// `/usr/bin/php8.5` with these kinds of certificates).
    #[test]
    fn local_certificates_are_judged_as_libssl_judges_them() {
        use openssl::hash::MessageDigest;
        let rsa = |bits| {
            openssl::pkey::PKey::from_rsa(openssl::rsa::Rsa::generate(bits).expect("rsa"))
                .expect("pkey")
        };
        let (k1024, k2048) = (rsa(1024), rsa(2048));
        // A self-signed RSA-1024 leaf: 80 bits, enough for level 1 only;
        // its SHA-1 signature is not judged (self-signed).
        let small = rsa_cert("localhost", &k1024, MessageDigest::sha1(), None);
        assert_eq!(cert_security(&small, true, 0), Ok(()));
        assert_eq!(cert_security(&small, true, 1), Ok(()));
        assert_eq!(
            cert_security(&small, true, 2),
            Err(reason::EE_KEY_TOO_SMALL)
        );
        assert_eq!(
            cert_security(&small, true, -7 + (1 << 32) + 9),
            Err(reason::EE_KEY_TOO_SMALL)
        );
        // RSA-2048 (112 bits) leaf signed with SHA-1 (63 bits) by a CA.
        let ca_der = rsa_cert("CA", &k2048, MessageDigest::sha256(), None);
        let ca = openssl::x509::X509::from_der(&ca_der).expect("ca");
        let weak = rsa_cert(
            "localhost",
            &k2048,
            MessageDigest::sha1(),
            Some((&ca, &k2048)),
        );
        assert_eq!(cert_security(&weak, true, 0), Ok(()));
        assert_eq!(cert_security(&weak, true, 1), Err(reason::CA_MD_TOO_WEAK));
        // The key is judged before the signature.
        assert_eq!(cert_security(&weak, true, 3), Err(reason::EE_KEY_TOO_SMALL));
        // A SHA-256 leaf passes level 2; a chain certificate's own key is
        // a CA key.
        let good = rsa_cert(
            "localhost",
            &k2048,
            MessageDigest::sha256(),
            Some((&ca, &k2048)),
        );
        assert_eq!(cert_security(&good, true, 2), Ok(()));
        let small_ca = rsa_cert("CA", &k1024, MessageDigest::sha256(), None);
        assert_eq!(
            cert_security(&small_ca, false, 2),
            Err(reason::CA_KEY_TOO_SMALL)
        );
        assert_eq!(cert_security(&ca_der, false, 2), Ok(()));
    }

    /// `SSL_CTX_use_certificate_chain_file`'s queue, as ext/openssl shows
    /// it after `local_cert` fails (`/usr/bin/php8.5`).
    #[test]
    fn chain_files_are_read_as_libssl_reads_them() {
        use crate::pk::err;
        use openssl::hash::MessageDigest;
        fn queue() -> Vec<u64> {
            std::iter::from_fn(|| Some(err::get_error()).filter(|&c| c != 0)).collect()
        }
        let key = openssl::pkey::PKey::from_rsa(openssl::rsa::Rsa::generate(2048).expect("rsa"))
            .expect("pkey");
        let ca = rsa_cert("CA", &key, MessageDigest::sha256(), None);
        let leaf = rsa_cert(
            "localhost",
            &key,
            MessageDigest::sha256(),
            Some((&openssl::x509::X509::from_der(&ca).expect("ca"), &key)),
        );
        let pem = |der: &[u8]| {
            openssl::x509::X509::from_der(der)
                .expect("x509")
                .to_pem()
                .expect("pem")
        };
        let dir = std::env::temp_dir().join(format!("php-openssl-chain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let ok = |_: &[u8], _: bool| Ok(());

        // Earlier errors are cleared first.
        err::raise(6, 108);
        let missing = path("missing.pem");
        assert_eq!(use_certificate_chain_file(missing.as_bytes(), ok), None);
        assert_eq!(queue(), [0x8000_0002, 0x1008_0002, 0x0A08_0002]);

        let text = path("text.pem");
        std::fs::write(&text, b"<?php echo 1;\n").expect("write");
        assert_eq!(use_certificate_chain_file(text.as_bytes(), ok), None);
        assert_eq!(queue(), [0x0480_006C, 0x0A08_0009]);

        let chain = path("chain.pem");
        std::fs::write(&chain, [pem(&leaf), pem(&ca)].concat()).expect("write");
        let mut seen = Vec::new();
        let got = use_certificate_chain_file(chain.as_bytes(), |der, is_leaf| {
            seen.push((der.to_vec(), is_leaf));
            Ok(())
        });
        assert_eq!(got, Some(vec![leaf.clone(), ca.clone()]));
        assert_eq!(seen, [(leaf.clone(), true), (ca.clone(), false)]);
        assert_eq!(queue(), []);

        // A refusal is raised in ERR_LIB_SSL, and stops the reading.
        let got = use_certificate_chain_file(chain.as_bytes(), |_, is_leaf| {
            if is_leaf {
                Ok(())
            } else {
                Err(reason::CA_KEY_TOO_SMALL)
            }
        });
        assert_eq!(got, None);
        assert_eq!(queue(), [0x0A00_018D]);

        // local_pk: SSL_CTX_use_PrivateKey_file, then
        // SSL_CTX_check_private_key, for the RSA leaf.
        let key_file = |name: &str, pem: Vec<u8>| {
            let p = path(name);
            std::fs::write(&p, pem).expect("write");
            p
        };
        let own = key_file("own.key", key.private_key_to_pem_pkcs8().expect("pem"));
        let other = openssl::pkey::PKey::from_rsa(openssl::rsa::Rsa::generate(2048).expect("rsa"))
            .expect("pkey");
        let other = key_file("other.key", other.private_key_to_pem_pkcs8().expect("pem"));
        let ec = openssl::ec::EcKey::generate(
            &openssl::ec::EcGroup::from_curve_name(openssl::nid::Nid::X9_62_PRIME256V1)
                .expect("group"),
        )
        .expect("ec");
        let ec = key_file("ec.key", ec.private_key_to_pem().expect("pem"));
        let used = |p: &str| use_private_key_file(p.as_bytes(), None, &leaf);
        assert!(matches!(used(&own), PrivateKeyUse::Matched(_)));
        assert_eq!(queue(), []);
        // "Unable to set private key file": the leaf's slot holds another
        // key's certificate.
        assert!(matches!(used(&other), PrivateKeyUse::Refused));
        assert_eq!(queue(), [0x0580_0074]);
        // "Private key does not match certificate!": the key is set in
        // the EC slot, which has no certificate.
        assert!(matches!(used(&ec), PrivateKeyUse::Unmatched(_)));
        assert_eq!(queue(), [0x0A00_00B1]);
        assert!(matches!(used(&missing), PrivateKeyUse::Refused));
        assert_eq!(queue(), [0x8000_0002, 0x1008_0002, 0x0A08_0002]);
        assert!(matches!(used(&text), PrivateKeyUse::Refused));
        assert_eq!(queue(), [0x1E08_010C, 0x0A08_0009]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wildcards() {
        assert!(matches_wildcard_name("www.example.com", "*.example.com"));
        assert!(matches_wildcard_name("WWW.example.com", "www.EXAMPLE.com"));
        assert!(!matches_wildcard_name("a.b.example.com", "*.example.com"));
        assert!(matches_wildcard_name(
            "foo1.example.com",
            "foo*.example.com"
        ));
        assert!(!matches_wildcard_name("www.example.com", "www.*.com"));
        assert!(!matches_wildcard_name("example.com", "*.example.com"));
    }

    fn ca_pem(cn: &str) -> Vec<u8> {
        use openssl::x509::{X509Builder, X509NameBuilder};
        let key = openssl::pkey::PKey::from_ec_key(
            openssl::ec::EcKey::generate(
                &openssl::ec::EcGroup::from_curve_name(openssl::nid::Nid::X9_62_PRIME256V1)
                    .expect("curve"),
            )
            .expect("ec key"),
        )
        .expect("pkey");
        let mut name = X509NameBuilder::new().expect("name");
        name.append_entry_by_text("CN", cn).expect("cn");
        let name = name.build();
        let mut b = X509Builder::new().expect("builder");
        b.set_version(2).expect("version");
        b.set_subject_name(&name).expect("subject");
        b.set_issuer_name(&name).expect("issuer");
        b.set_pubkey(&key).expect("pubkey");
        b.set_not_before(&openssl::asn1::Asn1Time::days_from_now(0).expect("time"))
            .expect("nb");
        b.set_not_after(&openssl::asn1::Asn1Time::days_from_now(1).expect("time"))
            .expect("na");
        b.sign(&key, openssl::hash::MessageDigest::sha256())
            .expect("sign");
        b.build().to_pem().expect("pem")
    }

    fn named(cn: &str, sans: &[&str]) -> openssl::x509::X509 {
        use openssl::x509::extension::SubjectAlternativeName;
        let pem = ca_pem(cn);
        if sans.is_empty() {
            return openssl::x509::X509::from_pem(&pem).expect("cert");
        }
        let key = openssl::pkey::PKey::from_rsa(openssl::rsa::Rsa::generate(2048).expect("rsa"))
            .expect("pkey");
        let mut name = openssl::x509::X509NameBuilder::new().expect("name");
        name.append_entry_by_text("CN", cn).expect("cn");
        let name = name.build();
        let mut b = openssl::x509::X509Builder::new().expect("builder");
        b.set_version(2).expect("version");
        b.set_subject_name(&name).expect("subject");
        b.set_issuer_name(&name).expect("issuer");
        b.set_pubkey(&key).expect("pubkey");
        b.set_not_before(&openssl::asn1::Asn1Time::days_from_now(0).expect("time"))
            .expect("nb");
        b.set_not_after(&openssl::asn1::Asn1Time::days_from_now(1).expect("time"))
            .expect("na");
        let mut san = SubjectAlternativeName::new();
        for s in sans {
            if s.parse::<std::net::IpAddr>().is_ok() {
                san.ip(s);
            } else {
                san.dns(s);
            }
        }
        let ext = san.build(&b.x509v3_context(None, None)).expect("san");
        b.append_extension(ext).expect("ext");
        b.sign(&key, openssl::hash::MessageDigest::sha256())
            .expect("sign");
        b.build()
    }

    fn matches(c: &openssl::x509::X509, name: &str) -> bool {
        peer_name_matches(&c.to_der().expect("der"), name)
    }

    #[test]
    fn peer_names_as_php_matches_them() {
        // The CN, wildcards in its first label only.
        assert!(matches(&named("db.example", &[]), "db.example"));
        assert!(matches(&named("*.example", &[]), "db.example"));
        assert!(!matches(&named("*.example", &[]), "a.db.example"));
        assert!(!matches(&named("db.example", &[]), "other.example"));
        // A DNS subjectAltName rules the CN out.
        let c = named("cn.example", &["san.example", "127.0.0.1"]);
        assert!(matches(&c, "san.example"));
        assert!(matches(&c, "127.0.0.1"));
        assert!(!matches(&c, "cn.example"));
        // Only addresses: the CN still counts.
        let c = named("cn.example", &["::1"]);
        assert!(matches(&c, "::1"));
        assert!(matches(&c, "cn.example"));
        // Either spelling of the address.
        assert!(matches(&c, "0:0:0:0:0:0:0:1"));
        assert!(!peer_name_matches(b"not a certificate", "cn.example"));
    }

    #[test]
    fn ipv6_expands_as_c_prints_it() {
        let mut b = [0u8; 16];
        b[0] = 0xfe;
        b[1] = 0x80;
        b[15] = 0x0a;
        assert_eq!(expand_ipv6(&b), "FE80:0:0:0:0:0:0:A");
    }

    /// The rules of `xp_ssl.c`'s loop over the subjectAltName list.
    #[test]
    fn san_lists_are_checked_as_c_does() {
        use crate::cert::ext::GenName;
        let p = |san: GenName| PeerNames {
            sans: vec![san],
            cn: None,
        };
        let dns = |d: &[u8]| p(GenName::Dns(d.to_vec()));
        // A DNS name with a NUL or a byte past ASCII is passed over, but
        // still counts as a service id; a trailing dot is dropped.
        assert_eq!(
            matches_san_list(&dns(b"a.example\0"), "a.example"),
            (false, true)
        );
        assert_eq!(
            matches_san_list(&dns(b"\xe4.example"), "\u{e4}.example"),
            (false, true)
        );
        assert_eq!(
            matches_san_list(&dns(b"a.example."), "a.example"),
            (true, true)
        );
        assert_eq!(
            matches_san_list(&dns(b"*.example"), "B.EXAMPLE"),
            (true, true)
        );
        // URIs and SRV-IDs only count; other names do not.
        assert_eq!(
            matches_san_list(&p(GenName::Uri(b"x".to_vec())), "x"),
            (false, true)
        );
        let srv = vec![0x2b, 6, 1, 5, 5, 7, 8, 7];
        assert_eq!(
            matches_san_list(&p(GenName::Other(srv, None)), "x"),
            (false, true)
        );
        assert_eq!(
            matches_san_list(&p(GenName::Email(b"x".to_vec())), "x"),
            (false, false)
        );
        // Addresses: dotted IPv4, and IPv6 in either spelling.
        assert_eq!(
            matches_san_list(&p(GenName::Ip(vec![10, 0, 0, 1])), "10.0.0.1"),
            (true, false)
        );
        assert_eq!(
            matches_san_list(&p(GenName::Ip(vec![10, 0, 0, 1])), "10.0.0.2"),
            (false, false)
        );
        let mut v6 = vec![0u8; 16];
        v6[15] = 1;
        assert_eq!(
            matches_san_list(&p(GenName::Ip(v6.clone())), "::1"),
            (true, false)
        );
        assert_eq!(
            matches_san_list(&p(GenName::Ip(v6)), "127.0.0.1"),
            (false, false)
        );
    }

    #[test]
    fn common_names_are_checked_as_c_does() {
        let peer = |cn: &[u8]| PeerNames {
            sans: Vec::new(),
            cn: Some(cn.to_vec()),
        };
        assert_eq!(
            matches_common_name(&peer(b"a.example"), "a.example"),
            Ok(())
        );
        assert_eq!(
            matches_common_name(&peer(b"a.example\0x"), "a.example"),
            Err(CnMismatch::Malformed("a.example".into()))
        );
        assert_eq!(
            matches_common_name(&peer(b"b.example"), "a.example"),
            Err(CnMismatch::Different("b.example".into()))
        );
        assert_eq!(
            matches_common_name(&PeerNames::default(), "a.example"),
            Err(CnMismatch::Missing)
        );
    }

    #[test]
    fn cafile_blocks_follow_the_line_scanner() {
        let a = ca_pem("a");
        let crlf: Vec<u8> = String::from_utf8_lossy(&ca_pem("b"))
            .replace('\n', "\r\n")
            .into_bytes();
        let mut data = b"junk\n -----BEGIN CERTIFICATE-----\n".to_vec();
        data.extend_from_slice(&a);
        data.extend_from_slice(b"between\n");
        data.extend_from_slice(&crlf);
        // The last END line may lack its newline.
        let tail = ca_pem("c");
        data.extend_from_slice(&tail[..tail.len() - 1]);
        let blocks = cafile_pem_blocks(&data);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0], a.as_slice());
        assert_eq!(blocks[1], crlf.as_slice());
        assert_eq!(blocks[2], &tail[..tail.len() - 1]);
        // An unterminated block is dropped.
        assert_eq!(cafile_pem_blocks(&a[..a.len() - 10]), Vec::<&[u8]>::new());
        assert_eq!(cafile_pem_blocks(b""), Vec::<&[u8]>::new());
        assert_eq!(cafile_pem_blocks(b"plain text\n"), Vec::<&[u8]>::new());
    }

    #[cfg(feature = "libssl-tls")]
    #[test]
    fn cafile_certs_are_added_to_the_store() {
        let mut data = ca_pem("one");
        data.extend_from_slice(
            b"-----BEGIN CERTIFICATE-----\nnot base64\n-----END CERTIFICATE-----\n",
        );
        data.extend_from_slice(&ca_pem("two"));
        let mut store = openssl::x509::store::X509StoreBuilder::new().expect("store");
        assert_eq!(add_cafile_certs(&mut store, &data), 2);
        assert_eq!(store.build().all_certificates().len(), 2);
        let mut empty = openssl::x509::store::X509StoreBuilder::new().expect("store");
        assert_eq!(add_cafile_certs(&mut empty, b"no certs here\n"), 0);
    }
}
