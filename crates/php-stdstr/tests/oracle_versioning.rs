// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Oracle tests for `version_compare()`.
use super::common;
use common::{case, check, lit, pure, regenerate, Case};
use php_stdstr::versioning::{version_compare, version_compare_op};

const VERSIONS: &[&[u8]] = &[
    b"",
    b"1",
    b"2",
    b"10",
    b"1.0",
    b"1.0.0",
    b"1.0.1",
    b"1.1",
    b"1..2",
    b"1.0-dev",
    b"1.0a1",
    b"1.0alpha2",
    b"1.0b1",
    b"1.0beta",
    b"1.0RC1",
    b"1.0rc2",
    b"1.0pl1",
    b"1.0p",
    b"1.0#1",
    b"#1",
    b"1.0foo",
    b"-1",
    b"a",
    b"dev",
    b"1.0_dev+x",
    b"5.3.0-dev",
    b"5.3.0",
    b"99999999999999999999.1",
    b"1.0 rc 1",
];

/// A version with a NUL byte. php-src master takes a NUL for a component
/// separator and compares what follows it (GH-25241); 8.5 stops at it, so
/// the recorded fixture does not hold for these.
const NUL_VERSION: &[u8] = b"1.0\x00z";

/// `version_compare(VERSIONS[i], NUL_VERSION)` as master's
/// `ext/standard/versioning.c` computes it (the file's functions compiled
/// on their own). The reverse comparison is the opposite for every entry.
const NUL_EXPECTED: [i32; 29] = [
    -1, -1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, 0, -1, -1, -1, 1, 1, 1, 1, 1,
];

/// More of the same source: NUL at either end, repeated, next to the other
/// separators, in `#`-prefixed versions (kept verbatim but for the NUL),
/// and the versions that canonicalise to nothing.
const NUL_CASES: &[(&[u8], &[u8], i32)] = &[
    (b".", b".", 0),
    (b".", b"\x00", 0),
    (b"\x00", b".", 0),
    (b".", b"dev", -1),
    (b"dev", b".", 1),
    (b"\x00", b"", 1),
    (b"", b"\x00", -1),
    (b"\x00", b"\x00\x00", 0),
    (b"1.0\x00", b"1.0", 0),
    (b"1.0", b"1.0\x00", 0),
    (b"1.0\x00\x00", b"1.0", 0),
    (b"1\x000", b"1.0", 0),
    (b"\x001", b"1", -1),
    (b"1.0\x00z", b"1.0.z", 0),
    (b"1.0\x00\x00z", b"1.0.z", 0),
    (b"1.0\x00dev", b"1.0-dev", 0),
    (b"1.0\x00pl1", b"1.0pl1", 0),
    (b"1.0\x00#1", b"1.0#1", -1),
    (b"#1\x002", b"#1", 1),
    (b"#1\x002", b"#1.\x002", 0),
    (b"#1\x00", b"#1", 0),
    (b"#\x00", b"#", 0),
    (b"#\x001", b"#1", 1),
    (b"#1\x00.2", b"#1\x002", 0),
    (b"a\x00b", b"a", -1),
    (b"dev\x00", b"dev", 0),
    (b"\x00dev", b"dev", -1),
    (b"rc\x001", b"RC1", 0),
    (b"1_\x00_2", b"1.2.", 0),
    (b"00.\x0000", b"0", 1),
    (b"\x00-", b"-", -1),
    (b"1.2.\x00", b"1.2.", 0),
];

const OPS: &[&[u8]] = &[
    b"<", b"lt", b"<=", b"le", b">", b"gt", b">=", b"ge", b"==", b"=", b"eq", b"!=", b"<>", b"ne",
    b"", b"l", b"??", b"LT",
];

fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    for a in VERSIONS {
        for b in VERSIONS {
            v.push(pure(
                &format!("version_compare({}, {})", lit(a), lit(b)),
                version_compare(a, b),
            ));
        }
    }
    // php-src master takes a NUL byte as a separator; 8.5 stops at it.
    for (a, b, r) in [
        (&b"1.0\x00z"[..], &b"1.0\x00z"[..], 0),
        (b"1.0", b"1.0\x00z", 1),
        (b"1.0\x00z", b"1.0", -1),
    ] {
        v.push(Case {
            expected: Some(format!("=> {r}")),
            ..pure(
                &format!("version_compare({}, {})", lit(a), lit(b)),
                version_compare(a, b),
            )
        });
    }
    // php-src master (unlike 8.3) drops a trailing `.` after
    // canonicalisation (version_compare.phpt: "1.2. = 1.2.").
    for (a, b, r) in [
        (&b"1.2."[..], &b"1.2."[..], 0),
        (b"1.2..", b"1.2..", 0),
        (b"1.2.", b"1.2", 0),
        (b"1.0", b"1.0-", 0),
        (b".", b"", 1),
        (b"..", b"1", -1),
    ] {
        v.push(
            pure(
                &format!("version_compare({}, {})", lit(a), lit(b)),
                version_compare(a, b),
            )
            .expect(&format!("=> {r}")),
        );
    }
    assert_eq!(VERSIONS.len(), NUL_EXPECTED.len());
    for (a, r) in VERSIONS.iter().zip(NUL_EXPECTED) {
        v.push(
            pure(
                &format!("version_compare({}, {})", lit(a), lit(NUL_VERSION)),
                version_compare(a, NUL_VERSION),
            )
            .expect(&format!("=> {r}")),
        );
        v.push(
            pure(
                &format!("version_compare({}, {})", lit(NUL_VERSION), lit(a)),
                version_compare(NUL_VERSION, a),
            )
            .expect(&format!("=> {}", -r)),
        );
    }
    for &(a, b, r) in NUL_CASES {
        v.push(
            pure(
                &format!("version_compare({}, {})", lit(a), lit(b)),
                version_compare(a, b),
            )
            .expect(&format!("=> {r}")),
        );
    }
    for op in OPS {
        for (a, b) in [
            (&b"1.0"[..], &b"1.0.1"[..]),
            (b"1.0", b"1.0"),
            (b"1.0pl1", b"1.0"),
        ] {
            v.push(case(
                &format!("version_compare({}, {}, {})", lit(a), lit(b), lit(op)),
                |_| version_compare_op(a, b, op),
            ));
        }
    }
    v
}

#[test]
fn oracle() {
    check("versioning", &cases());
}

#[test]
#[ignore = "runs /usr/bin/php8.5 to rebuild the fixture"]
fn regenerate_fixture() {
    regenerate("versioning", &cases());
}
