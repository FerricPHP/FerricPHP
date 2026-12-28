// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `DOMDocument::schemaValidate()` with types that are derived from others: by
//! extension and restriction, with complex and with simple content, in several
//! steps, across schema documents, and named by `xsi:type`. The `.out` file is
//! PHP 8.5's output.

use std::path::Path;
use std::process::Command;

#[test]
fn a_derived_type_is_checked_with_what_it_inherits() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/xsd_derived_types");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("cases.php"))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join("cases.out")).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{out:?}");
    assert!(out.status.success(), "{out:?}");
}
