// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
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

/// `php_openssl_matches_san_list`, then `php_openssl_matches_common_name`
/// as `php_openssl_apply_peer_verification_policy` runs them: whether
/// `peer` is `name`'s.
#[must_use]
pub fn peer_name_matches(peer: &openssl::x509::X509Ref, name: &str) -> bool {
    let mut has_service_id = false;
    if let Some(sans) = peer.subject_alt_names() {
        for san in &sans {
            if let Some(dns) = san.dnsname() {
                has_service_id = true;
                let dns = dns.strip_suffix('.').unwrap_or(dns);
                if matches_wildcard_name(name, dns) {
                    return true;
                }
            } else if let Some(ip) = san.ipaddress() {
                if ip.len() == 4 && name == format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]) {
                    return true;
                }
                if let (Ok(want), Ok(got)) =
                    (name.parse::<std::net::Ipv6Addr>(), <[u8; 16]>::try_from(ip))
                {
                    if want.octets() == got {
                        return true;
                    }
                }
            } else if san.uri().is_some() {
                has_service_id = true;
            }
        }
    }
    if has_service_id {
        return false;
    }
    let Some(cn) = peer
        .subject_name()
        .entries_by_nid(openssl::nid::Nid::COMMONNAME)
        .next()
    else {
        return false;
    };
    let raw = cn.data().as_slice();
    !raw.contains(&0) && matches_wildcard_name(name, &php_runtime::message::text(raw))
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

    #[test]
    fn peer_names_as_php_matches_them() {
        // The CN, wildcards in its first label only.
        assert!(peer_name_matches(&named("db.example", &[]), "db.example"));
        assert!(peer_name_matches(&named("*.example", &[]), "db.example"));
        assert!(!peer_name_matches(&named("*.example", &[]), "a.db.example"));
        assert!(!peer_name_matches(
            &named("db.example", &[]),
            "other.example"
        ));
        // A DNS subjectAltName rules the CN out.
        let c = named("cn.example", &["san.example", "127.0.0.1"]);
        assert!(peer_name_matches(&c, "san.example"));
        assert!(peer_name_matches(&c, "127.0.0.1"));
        assert!(!peer_name_matches(&c, "cn.example"));
        // Only addresses: the CN still counts.
        let c = named("cn.example", &["::1"]);
        assert!(peer_name_matches(&c, "::1"));
        assert!(peer_name_matches(&c, "cn.example"));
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
