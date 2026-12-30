// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Partial applications (`f(1, ?)`): the literals opcache's optimizer
//! compiles into the closure (`zend_dfa_optimize_calls`, `const_args`), which
//! `ReflectionFunction::getStaticVariables()` then doesn't list, and the
//! application of a builtin object's method. Expected output from php-src master
//! (`partial_const_args/*.out`).

use std::path::PathBuf;
use std::process::Command;

fn matches_php(name: &str, expected: &str, opcache: &str) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/partial_const_args");
    let expected = std::fs::read(dir.join(expected)).expect("read the expected output");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.file_update_protection=0"])
        .args(["-d", &format!("opcache.enable_cli={opcache}")])
        .arg(dir.join(format!("{name}.php")))
        .output()
        .expect("spawn php");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&expected),
        "{name}, opcache.enable_cli={opcache}"
    );
}

#[test]
fn a_method_of_a_builtin_object_is_applied_partially() {
    for opcache in ["0", "1"] {
        matches_php("internal_method", "internal_method.out", opcache);
    }
}

#[test]
fn literals_are_compiled_in_where_opcache_knows_the_callee() {
    for name in ["callees", "file_scope", "ns"] {
        for opcache in ["0", "1"] {
            matches_php(name, &format!("{name}.{opcache}.out"), opcache);
        }
    }
}
