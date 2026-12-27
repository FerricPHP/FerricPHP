// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! References in what builtin classes unserialize: their __unserialize()
//! reads its elements without ZVAL_DEREF, so one that something else in the
//! text refers to (R:) is ill-typed.
//! Expected: php-src master (20945cceae) with `-n` and the same options.

use std::path::Path;
use std::process::Command;

fn same_as_c(script: &str, expected: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/unserialize_references");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(script)
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}

#[test]
fn spl_date_and_random() {
    same_as_c(
        "references.php",
        include_str!("unserialize_references/references.out"),
    );
}

#[test]
fn number_classes() {
    same_as_c(
        "numbers.php",
        include_str!("unserialize_references/numbers.out"),
    );
}

/// What is read piece by piece (`x:`, `C:`) is no reference unless the text
/// says so.
#[test]
fn builtin_objects_in_the_older_formats() {
    same_as_c(
        "nested.php",
        include_str!("unserialize_references/nested.out"),
    );
}
