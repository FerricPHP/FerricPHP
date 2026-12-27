// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `===` and `!==` with `null`, `false` and `true` (`ZEND_TYPE_CHECK`, as
//! `zend_compile_binary_op` makes them): every type, both sides, results
//! released, undefined variables, and what the optimizer concludes.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn a_comparison_with_null_false_or_true_is_what_c_makes_it() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/type_comparisons");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg("main.php")
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "");
    let expected = include_str!("type_comparisons/main.out");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}
