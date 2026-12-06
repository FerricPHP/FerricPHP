// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `openssl_csr_new` with extra attributes (own process: the config's
//! `string_mask` is global OpenSSL state).

use super::common;
use common::*;
use php_openssl::csr::CsrNewReturn;
use php_openssl::{CsrArg, KeyArg, OpenSsl, PhpArray, PhpValue};

fn arr(items: &[(&str, &str)]) -> PhpArray {
    let mut a = PhpArray::new();
    for (k, v) in items {
        a.set(*k, PhpValue::str(v));
    }
    a
}

fn uk_dn() -> PhpArray {
    arr(&[
        ("countryName", "UK"),
        ("stateOrProvinceName", "England"),
        ("localityName", "London"),
        ("commonName", "test.php.net"),
        ("emailAddress", "test.php@php.net"),
    ])
}

/// Runs the calling test again in a child process, alone, and asserts that
/// it passed there; `true` in that child (go on with the test). The
/// config's `string_mask` is process-wide OpenSSL state, which other tests'
/// configs set while they run beside this one in a shared test binary.
fn in_own_process(name: &str) -> bool {
    const CHILD: &str = "PHP_OPENSSL_OWN_PROCESS";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let prefix = module_path!().split_once("::").map_or("", |(_, rest)| rest);
    let full = if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}::{name}")
    };
    let out = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([full.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("spawn child");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
    false
}

#[test]
fn csr_with_attributes_matches_master() {
    if !in_own_process("csr_with_attributes_matches_master") {
        return;
    }
    let mut o = OpenSsl::new();
    let mut args = arr(&[
        ("digest_alg", "sha256"),
        ("config", &fixture("openssl_csr_attribs.cnf")),
    ]);
    args.set("private_key_bits", PhpValue::Int(2048));
    args.set("private_key_type", PhpValue::Int(1));
    args.set("encrypt_key", PhpValue::Bool(true));
    let key = fixture_url("private_rsa_2048.key");
    let attrs = arr(&[
        ("emailAddress", "info@example.com"),
        ("aansluitNummer", "11112222"),
        ("postalCode", "N11"),
    ]);
    let r = o
        .csr_new(
            &uk_dn(),
            Some(&KeyArg::Str(&key)),
            Some(&args),
            Some(&attrs),
        )
        .unwrap();
    assert!(r.generated_key.is_none());
    let CsrNewReturn::Csr(csr) = r.ret else {
        panic!("no csr")
    };
    let subj = o
        .csr_get_subject(CsrArg::Object(&csr), true)
        .unwrap()
        .unwrap();
    assert_eq!(
        String::from_utf8(var_export(&PhpValue::Array(subj))).unwrap(),
        "array (\n  'C' => 'UK',\n  'ST' => 'England',\n  'L' => 'London',\n  'CN' => 'test.php.net',\n  'emailAddress' => 'test.php@php.net',\n)"
    );
    let pem = o.csr_export(CsrArg::Object(&csr), true).unwrap().unwrap();
    let want = std::fs::read(format!(
        "{}/tests/expected/csr_with_attribs.pem",
        concat!(env!("CARGO_MANIFEST_DIR"), "/../php-openssl")
    ))
    .unwrap();
    assert_eq!(
        String::from_utf8(pem).unwrap(),
        String::from_utf8(want).unwrap()
    );
    assert!(warnings(&mut o).is_empty());

    let r = o
        .csr_new(
            &uk_dn(),
            Some(&KeyArg::Str(&key)),
            Some(&args),
            Some(&arr(&[("wrong", "x")])),
        )
        .unwrap();
    assert!(matches!(r.ret, CsrNewReturn::Csr(_)));
    assert_eq!(
        warnings(&mut o),
        ["attributes: wrong is not a recognized attribute name"]
    );
}
