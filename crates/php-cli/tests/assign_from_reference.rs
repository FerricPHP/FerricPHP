// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a reference refers to assigned to elements, variables and
//! properties, and values assigned to elements that are references, by the
//! short ways of `ZEND_ASSIGN`, `ZEND_ASSIGN_DIM` and `ZEND_ASSIGN_OBJ`: the
//! container itself, copies that share its table, typed references, the
//! order of destructors. Expected: `/usr/bin/php8.5 -n` with the same
//! options.

use std::path::Path;
use std::process::Command;

#[test]
fn values_of_references_are_assigned_as_in_c() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/assign_from_reference");
    for jit in ["1", "0"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
            .arg("main.php")
            .env("BUZZS_JIT", jit)
            .current_dir(&dir)
            .output()
            .expect("run php");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            include_str!("assign_from_reference/main.out"),
            "BUZZS_JIT={jit}"
        );
    }
}
