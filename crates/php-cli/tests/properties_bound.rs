// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Properties bound to references (`ZEND_ASSIGN_OBJ_REF`): declared, typed,
//! magic, readonly and hooked ones, with sources of every kind, and the
//! release of what they held.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn a_property_bound_to_a_reference_is_what_c_makes_it() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/properties_bound");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg("main.php")
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout);
    let expected = include_str!("properties_bound/main.out");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}
