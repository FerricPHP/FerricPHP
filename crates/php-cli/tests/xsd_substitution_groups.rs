// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `DOMDocument::schemaValidateSource()` with a schema that has substitution
//! groups, as PHPUnit's `phpunit.xsd` does: which elements may stand for
//! another one, what they are checked against and what the errors name. The
//! `.out` file is PHP 8.5's output.

use std::path::Path;
use std::process::Command;

#[test]
fn members_of_a_substitution_group_stand_for_its_head() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/xsd_substitution_groups");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("cases.php"))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join("cases.out")).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{out:?}");
    assert!(out.status.success(), "{out:?}");
}
