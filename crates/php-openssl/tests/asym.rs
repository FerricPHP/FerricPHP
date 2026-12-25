// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! RSA primitives, signatures and envelopes (oracle: `/usr/bin/php8.5`).

use super::common;
use common::*;
use php_openssl::asym::DigestAlgo;
use php_openssl::{KeyArg, OpenSsl, Throw};

#[test]
fn sign_verify_matches_php() {
    let mut o = OpenSsl::new();
    let priv_url = fixture_url("private_rsa_1024.key");
    let pub_url = fixture_url("public.key");
    let (sk, pk) = (KeyArg::Str(&priv_url), KeyArg::Str(&pub_url));
    let s = o
        .sign(b"data", &sk, DigestAlgo::default(), 0, -2)
        .unwrap()
        .unwrap();
    assert_eq!(
        php_openssl::util::bin2hex(&s[..16]),
        b"4f93d2aac77d9a7cac9d78d795c9e9c1"
    );
    let s = o
        .sign(b"data", &sk, DigestAlgo::Name(b"sha256"), 0, -2)
        .unwrap()
        .unwrap();
    assert_eq!(
        php_openssl::util::bin2hex(&s[..16]),
        b"1e89f2a27963261217b15573b9255348"
    );
    assert_eq!(
        o.verify(b"data", &s, &pk, DigestAlgo::Id(7), 0, -2)
            .unwrap(),
        Some(1)
    );
    assert_eq!(
        o.verify(b"datx", &s, &pk, DigestAlgo::Name(b"sha256"), 0, -2)
            .unwrap(),
        Some(0)
    );
    assert_eq!(
        o.sign(b"data", &sk, DigestAlgo::Name(b"nope"), 0, -2)
            .unwrap(),
        None
    );
    assert_eq!(warnings(&mut o), ["Unknown digest algorithm"]);
    assert_eq!(
        o.verify(b"data", b"xx", &pk, DigestAlgo::Name(b"sha256"), 0, -2)
            .unwrap(),
        Some(0)
    );
    assert_eq!(
        errors(&mut o),
        [
            "error:02000077:rsa routines::wrong signature length",
            "error:1C880004:Provider routines::RSA lib"
        ]
    );
    // PSS round trip, and padding rules.
    let s = o
        .sign(b"data", &sk, DigestAlgo::Id(7), 6, -1)
        .unwrap()
        .unwrap();
    assert_eq!(
        o.verify(b"data", &s, &pk, DigestAlgo::Id(7), 6, -1)
            .unwrap(),
        Some(1)
    );
    assert_eq!(
        o.sign(b"data", &sk, DigestAlgo::Id(7), 99, -2).unwrap(),
        None
    );
    assert_eq!(warnings(&mut o), ["Unknown padding type"]);
    let ec = fixture_url("private_ec.key");
    assert_eq!(
        o.sign(b"data", &KeyArg::Str(&ec), DigestAlgo::Id(7), 6, -2)
            .unwrap(),
        None
    );
    assert_eq!(
        warnings(&mut o),
        ["Padding parameter is only supported for RSA keys"]
    );
    assert!(matches!(
        o.sign(b"data", &sk, DigestAlgo::Id(7), 0, 1 << 40),
        Err(Throw::ArgumentValueError { arg: 6, .. })
    ));
}

#[test]
fn ed25519_default_digest() {
    let mut o = OpenSsl::new();
    let mut opts = php_openssl::PhpArray::new();
    opts.set("private_key_type", php_openssl::PhpValue::Int(5));
    let k = o.pkey_new(Some(&opts)).unwrap().unwrap();
    let s = o
        .sign(b"msg", &KeyArg::Key(&k), DigestAlgo::Id(0), 0, -2)
        .unwrap()
        .unwrap();
    assert_eq!(s.len(), 64);
    let details = o.pkey_get_details(&k).unwrap();
    let pem = details.get_str("key").unwrap().as_str().unwrap().to_vec();
    assert_eq!(
        o.verify(b"msg", &s, &KeyArg::Str(&pem), DigestAlgo::Id(0), 0, -2)
            .unwrap(),
        Some(1)
    );
}

#[test]
fn rsa_primitives() {
    let mut o = OpenSsl::new();
    let priv_url = fixture_url("private_rsa_1024.key");
    let pub_url = fixture_url("public.key");
    let (sk, pk) = (KeyArg::Str(&priv_url), KeyArg::Str(&pub_url));
    let c = o.private_encrypt(b"hello", &sk, 1).unwrap().unwrap();
    assert_eq!(
        php_openssl::util::bin2hex(&c[..16]),
        b"0e6af1fed2e04ff3cd420dec3311ad03"
    );
    assert_eq!(o.public_decrypt(&c, &pk, 1).unwrap().unwrap(), b"hello");
    assert_eq!(o.private_encrypt(&[b'x'; 200], &sk, 1).unwrap(), None);
    let errs = errors(&mut o);
    // OpenSSL 3.5 queues a third error, as php8.5 linked against it shows.
    let three = [
        "error:0200006E:rsa routines::data too large for key size",
        "error:1C880004:Provider routines::RSA lib",
        "error:030000EA:digital envelope routines::provider signature failure",
    ];
    assert!(errs == three[..2] || errs == three, "{errs:?}");
    assert_eq!(
        o.public_encrypt(b"x", &KeyArg::Str(b"nope"), 1, None)
            .unwrap(),
        None
    );
    assert_eq!(
        warnings(&mut o),
        ["key parameter is not a valid public key"]
    );
    for (pad, md) in [(4, None), (4, Some(&b"sha256"[..])), (1, None)] {
        let c = o.public_encrypt(b"hello", &pk, pad, md).unwrap().unwrap();
        assert_eq!(
            o.private_decrypt(&c, &sk, pad, md).unwrap().unwrap(),
            b"hello"
        );
    }
    assert_eq!(
        o.public_encrypt(b"hello", &pk, 4, Some(b"nope")).unwrap(),
        None
    );
    assert_eq!(warnings(&mut o), ["Unknown digest algorithm: nope"]);
}

#[test]
fn seal_open() {
    let mut o = OpenSsl::new();
    let priv_url = fixture_url("private_rsa_1024.key");
    let pub_url = fixture_url("public.key");
    let pk = KeyArg::Str(&pub_url);
    assert_eq!(
        o.seal(b"data", std::slice::from_ref(&pk), b"aes-128-cbc", false)
            .unwrap_err(),
        Throw::ArgumentValueError {
            arg: 6,
            message: "cannot be null for the chosen cipher algorithm".into()
        }
    );
    assert_eq!(
        o.seal(b"data", &[], b"aes-128-cbc", true).unwrap_err(),
        Throw::ArgumentMustNotBeEmpty { arg: 4 }
    );
    let s = o
        .seal(b"data", &[pk.clone(), pk.clone()], b"aes-128-cbc", true)
        .unwrap()
        .unwrap();
    assert_eq!(s.length, 16);
    let out = s.outputs.unwrap();
    assert_eq!(out.encrypted_keys.len(), 2);
    assert_eq!(out.encrypted_keys[0].len(), 128);
    let iv = out.iv.unwrap();
    assert_eq!(iv.len(), 16);
    let sk = KeyArg::Str(&priv_url);
    let plain = o
        .open(
            &out.sealed_data,
            &out.encrypted_keys[1],
            &sk,
            b"aes-128-cbc",
            Some(&iv),
        )
        .unwrap();
    assert_eq!(plain.as_deref(), Some(&b"data"[..]));
    assert_eq!(
        o.open(
            &out.sealed_data,
            &out.encrypted_keys[0],
            &sk,
            b"aes-128-cbc",
            Some(b"short")
        )
        .unwrap(),
        None
    );
    assert_eq!(warnings(&mut o), ["IV length is invalid"]);
    assert!(o
        .open(
            &out.sealed_data,
            &out.encrypted_keys[0],
            &sk,
            b"aes-128-cbc",
            None
        )
        .is_err());
    // ECB needs no IV.
    let s = o
        .seal(b"data", std::slice::from_ref(&pk), b"aes-128-ecb", false)
        .unwrap()
        .unwrap();
    let out = s.outputs.unwrap();
    assert!(out.iv.is_none());
    assert_eq!(
        o.open(
            &out.sealed_data,
            &out.encrypted_keys[0],
            &sk,
            b"aes-128-ecb",
            None
        )
        .unwrap()
        .unwrap(),
        b"data"
    );
    assert_eq!(
        o.seal(b"data", &[KeyArg::Str(b"x")], b"aes-128-ecb", false)
            .unwrap(),
        None
    );
    assert_eq!(
        warnings(&mut o),
        ["Not a public key (1th member of pubkeys)"]
    );
    // EVP_CIPHER_CTX_rand_key: triple-DES keys have odd parity, as
    // /usr/bin/php8.5's do; NULL, with no key, fails with no error.
    let s = o
        .seal(b"data", std::slice::from_ref(&pk), b"des-ede3-cbc", true)
        .unwrap()
        .unwrap();
    let out = s.outputs.unwrap();
    assert_eq!(out.iv.as_ref().map(Vec::len), Some(8));
    let key = o
        .private_decrypt(&out.encrypted_keys[0], &sk, 1, None)
        .unwrap()
        .unwrap();
    assert_eq!(key.len(), 24);
    assert!(key.iter().all(|b| b.count_ones() % 2 == 1), "{key:?}");
    while o.error_string().is_some() {}
    assert_eq!(
        o.seal(b"data", std::slice::from_ref(&pk), b"null", false)
            .unwrap(),
        None
    );
    assert_eq!(o.error_string(), None);
    assert!(warnings(&mut o).is_empty());
}

/// The provider rules for digests, paddings and mismatches, with the
/// error queue `/usr/bin/php8.5` (OpenSSL 3.0.13) leaves.
#[test]
fn provider_rules_match_php() {
    let mut o = OpenSsl::new();
    let rsa = fixture_url("private_rsa_1024.key");
    let rsa_pub = fixture_url("public.key");
    let ec = fixture_url("private_ec.key");
    let ec_pub = fixture_url("public_ec.key");
    let dsa = fixture_url("bug41033.pem");
    let dsa_pub = fixture_url("bug41033pub.pem");
    let (rsa, rsa_pub) = (KeyArg::Str(&rsa), KeyArg::Str(&rsa_pub));
    let (ec, ec_pub) = (KeyArg::Str(&ec), KeyArg::Str(&ec_pub));
    let (dsa, dsa_pub) = (KeyArg::Str(&dsa), KeyArg::Str(&dsa_pub));
    let md = DigestAlgo::Name;
    // DSA and ECDSA take any provided digest; a mismatch is 0, no error.
    for (k, p) in [(&ec, &ec_pub), (&dsa, &dsa_pub)] {
        for name in [&b"md5"[..], b"sm3", b"shake128", b"blake2b512", b"md5-sha1"] {
            let s = o.sign(b"hello", k, md(name), 0, -2).unwrap().unwrap();
            assert_eq!(o.verify(b"hello", &s, p, md(name), 0, -2).unwrap(), Some(1));
            assert_eq!(o.verify(b"hellx", &s, p, md(name), 0, -2).unwrap(), Some(0));
            assert_eq!(errors(&mut o), Vec::<String>::new());
        }
        assert_eq!(o.sign(b"hello", k, md(b"md4"), 0, -2).unwrap(), None);
        assert_eq!(
            errors(&mut o),
            [
                "error:0308010C:digital envelope routines::unsupported",
                "error:1C80007A:Provider routines::invalid digest"
            ]
        );
    }
    // RSA: only digests with an RSA signature NID.
    for name in [&b"sm3"[..], b"blake2b512", b"shake128"] {
        assert_eq!(o.sign(b"hello", &rsa, md(name), 0, -2).unwrap(), None);
        assert_eq!(
            errors(&mut o),
            ["error:1C8000AE:Provider routines::digest not allowed"]
        );
    }
    assert_eq!(
        o.sign(b"hello", &rsa, md(b"whirlpool"), 0, -2).unwrap(),
        None
    );
    assert_eq!(
        errors(&mut o),
        [
            "error:0308010C:digital envelope routines::unsupported",
            "error:1C80007A:Provider routines::invalid digest",
            "error:1C8000AE:Provider routines::digest not allowed"
        ]
    );
    // An out-of-range r: ECDSA raises "bad signature", DSA nothing.
    let bad = b"\x30\x06\x02\x01\x00\x02\x01\x01";
    assert_eq!(
        o.verify(b"hello", bad, &dsa_pub, md(b"sha1"), 0, -2)
            .unwrap(),
        Some(0)
    );
    assert_eq!(errors(&mut o), Vec::<String>::new());
    assert_eq!(
        o.verify(b"hello", bad, &ec_pub, md(b"sha1"), 0, -2)
            .unwrap(),
        Some(0)
    );
    assert_eq!(
        errors(&mut o),
        ["error:0800009C:elliptic curve routines::bad signature"]
    );
    // PSS through openssl_private_encrypt signs a SHA-1-sized input.
    assert_eq!(o.private_encrypt(b"data", &rsa, 6).unwrap(), None);
    assert_eq!(
        errors(&mut o),
        ["error:1C8000A6:Provider routines::invalid digest length"]
    );
    let c = o.private_encrypt(&[b'a'; 20], &rsa, 6).unwrap().unwrap();
    let em = o.public_decrypt(&c, &rsa_pub, 3).unwrap().unwrap();
    assert_eq!((em.len(), em[127]), (128, 0xBC));
    // OAEP failures leave only the OAEP error.
    assert_eq!(o.private_decrypt(b"data", &rsa, 4, None).unwrap(), None);
    assert_eq!(
        errors(&mut o),
        ["error:02000079:rsa routines::oaep decoding error"]
    );
    // A peer of another key type cannot be exported to the key's manager.
    for (p, k) in [(&rsa_pub, &ec), (&ec_pub, &dsa)] {
        assert_eq!(o.pkey_derive(p, k, None).unwrap(), None);
        assert_eq!(
            errors(&mut o),
            ["error:03000096:digital envelope routines::operation not supported for this keytype"]
        );
    }
}
