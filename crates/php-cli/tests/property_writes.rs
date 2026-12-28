// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Assignments to a property (`ZEND_ASSIGN_OBJ`, `ZEND_ASSIGN_OBJ_OP`): every
//! kind of container, by value and by reference, and of value, the result
//! used or not, with coercions, errors, `__set` and destructors. Expected:
//! `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn a_property_is_written_as_in_c() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/property_writes");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg("main.php")
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout);
    let expected = include_str!("property_writes/main.out");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}
