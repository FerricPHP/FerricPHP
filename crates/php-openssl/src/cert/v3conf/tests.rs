// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Extension sections applied here and by libcrypto, compared: results,
//! extensions, subjects and error queues.

use super::*;
use crate::ffi::{self, ExtTarget};

fn drain() -> Vec<u64> {
    std::iter::from_fn(|| Some(crate::pk::err::get_error()).filter(|&e| e != 0)).collect()
}

/// Section `[s]` holds each case's lines; the other sections are shared.
const CASES: &[&str] = &[
    "basicConstraints = CA:TRUE",
    "basicConstraints = critical,CA:true,pathlen:3",
    "basicConstraints = critical,   CA:true",
    "basicConstraints = CA:false",
    "basicConstraints = CA:true,CA:no",
    "basicConstraints = CA:maybe",
    "basicConstraints = pathlen:-5",
    "basicConstraints = pathlen:-0",
    "basicConstraints = pathlen:-128",
    "basicConstraints = pathlen:-129",
    "basicConstraints = pathlen:200",
    "basicConstraints = pathlen:0x1F",
    "basicConstraints = pathlen:--5",
    "basicConstraints = pathlen:-0x-5",
    "basicConstraints = pathlen:123456789012345678901234567890",
    "basicConstraints = pathlen:12a",
    "basicConstraints = pathlen:",
    "basicConstraints = pathlen",
    "basicConstraints = CA",
    "basicConstraints = foo:1",
    "basicConstraints = \"\"",
    "basicConstraints = CA:TRUE,",
    "basicConstraints = ,CA:TRUE",
    "basicConstraints = CA : TRUE , pathlen : 1",
    "basicConstraints = CA:TRUE\\rjunk",
    "basicConstraints = pathlen:1\\n,CA:TRUE",
    "basicConstraints = @bc_sect",
    "basicConstraints = @nosuch",
    "basicConstraints = @empty",
    "keyUsage = digitalSignature, keyEncipherment",
    "keyUsage = critical, Digital Signature, cRLSign, decipherOnly",
    "keyUsage = encipherOnly",
    "keyUsage = keyCertSign, keyCertSign",
    "keyUsage = bogus",
    "nsCertType = client, email, objCA",
    "nsCertType = server",
    "nsCertType = SSL Server:x",
    "extendedKeyUsage = serverAuth, clientAuth, 1.2.3.4",
    "extendedKeyUsage = critical,codeSigning",
    "extendedKeyUsage = TLS Web Client Authentication",
    "extendedKeyUsage = nope",
    "extendedKeyUsage = 1.2.",
    "extendedKeyUsage = 1.2.3.",
    "extendedKeyUsage = 3.1",
    "extendedKeyUsage = 1.40",
    "extendedKeyUsage = 1x2",
    "extendedKeyUsage = 2.999999999999999999999999.5",
    "extendedKeyUsage = x:serverAuth",
    "subjectKeyIdentifier = hash",
    "subjectKeyIdentifier = none",
    "subjectKeyIdentifier = 01:02:ab",
    "subjectKeyIdentifier = 0102AB",
    "subjectKeyIdentifier = 012",
    "subjectKeyIdentifier = 0g",
    "subjectKeyIdentifier = 1",
    "subjectKeyIdentifier = :::",
    "authorityKeyIdentifier = keyid,issuer",
    "authorityKeyIdentifier = keyid:always",
    "authorityKeyIdentifier = issuer:always",
    "authorityKeyIdentifier = issuer",
    "authorityKeyIdentifier = keyid",
    "authorityKeyIdentifier = none",
    "authorityKeyIdentifier = serial",
    "subjectKeyIdentifier = hash\nauthorityKeyIdentifier = keyid:always,issuer:always",
    "subjectKeyIdentifier = hash\nauthorityKeyIdentifier = keyid,issuer",
    "subjectKeyIdentifier = none\nauthorityKeyIdentifier = keyid:always",
    "subjectKeyIdentifier = 0102\nauthorityKeyIdentifier = keyid,issuer",
    "subjectKeyIdentifier = DER:0102\nauthorityKeyIdentifier = keyid:always",
    "nsComment = \"Hello world\"",
    "nsComment = caf\u{e9}",
    "nsBaseUrl = http://x/",
    "nsSslServerName = critical,x",
    "subjectAltName = DNS:example.com, DNS.1:a.b, email:x@y, URI:http://z/",
    "subjectAltName = IP:127.0.0.1, IP:::1, IP:fe80::1:2, IP:1:2:3:4:5:6:7:8, IP:::ffff:1.2.3.4",
    "subjectAltName = IP:::, IP:1::, IP:::2, IP:1:2:3:4:5:6:7::",
    "subjectAltName = IP:1.2.3",
    "subjectAltName = IP:256.1.1.1",
    "subjectAltName = IP:1.2.3.4x",
    "subjectAltName = IP:1:2",
    "subjectAltName = IP:1::2::3",
    "subjectAltName = IP:1:2:3:4:5:6:7:8:9",
    "subjectAltName = IP:12345::",
    "subjectAltName = IP:::1.2.3.4:5",
    "subjectAltName = IP: 1. 2.3.4",
    "subjectAltName = IP:4294967297.0.0.1",
    "subjectAltName = IP:+1.-0.2.3",
    "subjectAltName = RID:1.2.3.4, RID:commonName",
    "subjectAltName = RID:bogus",
    "subjectAltName = dirName:dir_sect",
    "subjectAltName = dirName:nosuch",
    "subjectAltName = dirName:bad_dir",
    "subjectAltName = dirName:empty",
    "subjectAltName = otherName:nosemicolon",
    "subjectAltName = otherName:1.2.3;UTF8:x",
    "subjectAltName = email:copy",
    "subjectAltName = email:move, DNS:x",
    "subjectAltName = email.2:copy, email:move",
    "subjectAltName = foo:bar",
    "subjectAltName = DNS",
    "subjectAltName = @alt_sect",
    "issuerAltName = issuer:copy, DNS:x",
    "issuerAltName = email:copy",
    "subjectAltName = DNS:a, IP:1.2.3.4\nissuerAltName = issuer:copy",
    "1.2.3.4 = DER:0102",
    "1.2.3.4 = critical,DER:01:02",
    "1.2.3.4 = DER:  0102",
    "basicConstraints = DER:3000",
    "bogusName = DER:0102",
    "1.2.3.4 = DER:0",
    "1.2.3.4 = DER:zz",
    "1.2.3.4 = DER:010",
    "1.2.3.4 = DER:",
    "1.2.3.4 = ASN1:UTF8:x",
    "noCheck = ignored",
    "inhibitAnyPolicy = 3",
    "inhibitAnyPolicy = x",
    "subjectSignTool = tool",
    "ct_precert_poison = x",
    "privateKeyUsagePeriod = x",
    "nonsense = 1",
    "commonName = x",
    "certificatePolicies = 1.2.3",
    "crlDistributionPoints = URI:http://x/",
    "basicConstraints = CA:TRUE\nkeyUsage = cRLSign\nbasicConstraints = CA:FALSE",
    "basicConstraints = CA:TRUE\nkeyUsage = bogus",
    "",
];

/// The cases left to libcrypto.
const UNSUPPORTED: &[&str] = &[
    // The issuer's key identifier does not decode: libcrypto's decoder
    // errors are not ported.
    "subjectKeyIdentifier = DER:0102\nauthorityKeyIdentifier = keyid:always",
    "subjectAltName = otherName:1.2.3;UTF8:x",
    "1.2.3.4 = ASN1:UTF8:x",
    "certificatePolicies = 1.2.3",
    "crlDistributionPoints = URI:http://x/",
];

const SHARED: &str = "
[bc_sect]
CA = true
pathlen = 2
[empty]
[dir_sect]
C = AU
O.1 = Org
+OU = Unit
1.CN = Name
CN = Second
[bad_dir]
C = AUS
[alt_sect]
DNS.1 = a.example
DNS.2 = b.example
IP = 10.0.0.1
";

fn conf_file(i: usize, case: &str) -> (Vec<u8>, Conf, ffi::Conf) {
    let d = std::env::temp_dir().join(format!("v3conf-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    let path = d.join(format!("{i}.cnf"));
    std::fs::write(&path, format!("[s]\n{case}\n{SHARED}")).unwrap_or_default();
    let p = path.into_os_string().into_encoded_bytes();
    let ours = Conf::load(&p).unwrap_or_else(|| panic!("{case}"));
    let theirs = ffi::Conf::new()
        .filter(|f| f.load(&p))
        .unwrap_or_else(|| panic!("{case}"));
    drain();
    (p, ours, theirs)
}

fn read_pem(data: &[u8]) -> Vec<u8> {
    let mut lines = crate::pk::pem::Lines::new(data);
    crate::pk::pem::read_block(&mut lines)
        .map(|b| b.data)
        .unwrap_or_default()
}

/// A subject with two email addresses, and a key.
fn subject() -> (ffi::X509Name, Vec<u8>) {
    let n = ffi::X509Name::new().unwrap_or_else(|| panic!("name"));
    for (f, v) in [
        (&b"CN"[..], &b"test"[..]),
        (b"emailAddress", b"a@b.c"),
        (b"O", b"Org"),
        (b"emailAddress", b"d@e.f"),
    ] {
        assert!(n.add_by_txt(f, v));
    }
    let ca = super::super::Cert::decode(&read_pem(include_bytes!("../testdata/ec.pem")))
        .unwrap_or_else(|| panic!("ec.pem"));
    (n, ca.spki)
}

fn rust_name(der: &[u8]) -> NameBuilder {
    let t = crate::pk::asn1::Reader::new(der)
        .any()
        .unwrap_or_else(|_| panic!("name"));
    NameBuilder::from_name(&super::super::Name::decode(&t).unwrap_or_else(|| panic!("name")))
}

/// Which context a case runs in.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Test,
    Req,
    SelfCert,
    CaCert,
}

#[test]
fn sections_as_libcrypto() {
    ffi::init();
    let (name, spki) = subject();
    let key = ffi::Pkey::from_der_public(&spki).unwrap_or_else(|| panic!("key"));
    let ca_der = read_pem(include_bytes!("../testdata/ec.pem"));
    let ca = super::super::Cert::decode(&ca_der).unwrap_or_else(|| panic!("ca"));
    let ca_ffi = ffi::X509Cert::from_der(&ca_der).unwrap_or_else(|| panic!("ca"));
    let name_der = name.to_der().unwrap_or_default();
    let mut bad = Vec::new();
    let mut unsupported = Vec::new();
    for (i, case) in CASES.iter().enumerate() {
        let (_, conf, fconf) = conf_file(i, case);
        for kind in [Kind::Test, Kind::Req, Kind::SelfCert, Kind::CaCert] {
            let req = ffi::X509Req::new().unwrap_or_else(|| panic!("req"));
            assert!(req.set_subject(&name) && req.set_pubkey(&key));
            let cert = ffi::X509Cert::new().unwrap_or_else(|| panic!("cert"));
            assert!(cert.set_version(2) && cert.set_serial(0x1234));
            assert!(cert.set_subject(name.as_name_ref()));
            let issuer_der = match kind {
                Kind::CaCert => ca.subject.der.clone(),
                _ => name_der.clone(),
            };
            match kind {
                Kind::CaCert => assert!(cert.set_issuer(ca_ffi.subject())),
                _ => assert!(cert.set_issuer(name.as_name_ref())),
            }
            assert!(cert.set_pubkey(&key));
            drain();

            let mut rname = rust_name(&name_der);
            let mut exts = Vec::new();
            let r = {
                let mut ctx = match kind {
                    Kind::Test => Ctx::test(),
                    Kind::Req => Ctx {
                        test: false,
                        subject: Some(Subject {
                            name: &mut rname,
                            spki: &spki,
                        }),
                        issuer: Issuer::None,
                    },
                    Kind::SelfCert | Kind::CaCert => Ctx {
                        test: false,
                        subject: Some(Subject {
                            name: &mut rname,
                            spki: &spki,
                        }),
                        issuer: match kind {
                            Kind::CaCert => Issuer::Cert(&ca),
                            _ => Issuer::Itself {
                                issuer_name: &issuer_der,
                                serial: &[0x12, 0x34],
                            },
                        },
                    },
                };
                let sk = (!matches!(kind, Kind::Test)).then_some(&mut exts);
                add_nconf_sk(&conf, &mut ctx, b"s", sk)
            };
            let ours_e = drain();
            if r == Err(Fail::Unsupported) {
                if !unsupported.contains(case) {
                    unsupported.push(*case);
                }
                continue;
            }
            let target = match kind {
                Kind::Test => ExtTarget::Test,
                Kind::Req => ExtTarget::Req(&req),
                Kind::SelfCert => ExtTarget::Cert {
                    issuer: None,
                    subject: &cert,
                    req: &req,
                },
                Kind::CaCert => ExtTarget::Cert {
                    issuer: Some(&ca_ffi),
                    subject: &cert,
                    req: &req,
                },
            };
            let ok = fconf.add_extensions(b"s", &target);
            let theirs_e = drain();
            let (ours_x, theirs_x, ours_n, theirs_n) = match kind {
                Kind::Test => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
                Kind::Req => {
                    let ours = if r.is_ok() && !exts.is_empty() {
                        let mut v = tlv(
                            0x06,
                            &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x0E],
                        );
                        v.extend_from_slice(&tlv(0x31, &extensions_der(&exts)));
                        vec![tlv(0x30, &v)]
                    } else {
                        Vec::new()
                    };
                    (
                        ours,
                        req.attributes_der(),
                        rname.to_der(),
                        req.subject().to_der().unwrap_or_default(),
                    )
                }
                Kind::SelfCert | Kind::CaCert => (
                    exts.iter().map(Ext::to_der).collect(),
                    cert.extensions_der(),
                    rname.to_der(),
                    cert.subject().to_der().unwrap_or_default(),
                ),
            };
            // A failed REQ section adds nothing; a failed certificate
            // section keeps what it added before failing.
            let (ours_x, theirs_x) = if r.is_err() && matches!(kind, Kind::Req) {
                (Vec::new(), theirs_x)
            } else {
                (ours_x, theirs_x)
            };
            if (r.is_ok(), &ours_e, &ours_x, &ours_n) != (ok, &theirs_e, &theirs_x, &theirs_n) {
                bad.push(format!(
                    "{case:?} {kind:?}:\n  ours   {:?} {ours_e:x?}\n    {}\n    {}\n  theirs {ok} {theirs_e:x?}\n    {}\n    {}",
                    r,
                    hex(&ours_x),
                    hex(&[ours_n]),
                    hex(&theirs_x),
                    hex(&[theirs_n]),
                ));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} mismatches:\n{}",
        bad.len(),
        bad.join("\n")
    );
    assert_eq!(unsupported, UNSUPPORTED);
}

fn hex(v: &[Vec<u8>]) -> String {
    use std::fmt::Write;
    v.iter()
        .map(|d| {
            d.iter().fold(String::new(), |mut s, b| {
                let _ = write!(s, "{b:02x}");
                s
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn list_and_strip() {
    assert_eq!(strip_spaces(b"  a  "), Some(b"a  ".to_vec()));
    assert_eq!(strip_spaces(b" ab  "), Some(b"ab".to_vec()));
    assert_eq!(strip_spaces(b"   "), None);
    let l = parse_list(b"a:b, c ,d: e f ").unwrap_or_default();
    assert_eq!(
        l,
        vec![
            Cv {
                name: b"a".to_vec(),
                value: Some(b"b".to_vec())
            },
            // strip_spaces keeps a single character's trailing spaces.
            Cv {
                name: b"c ".to_vec(),
                value: None
            },
            Cv {
                name: b"d".to_vec(),
                value: Some(b"e f".to_vec())
            },
        ]
    );
    assert_eq!(int_contents(true, &[0x80]), vec![0x80]);
    assert_eq!(int_contents(true, &[0x80, 0x01]), vec![0xFF, 0x7F, 0xFF]);
    assert_eq!(int_contents(true, &[0x81]), vec![0xFF, 0x7F]);
    assert_eq!(int_contents(false, &[0x81]), vec![0x00, 0x81]);
    assert_eq!(int_contents(false, &[]), vec![0x00]);
}
