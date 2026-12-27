// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Loops over arrays and copies of them up to their last elements, and
//! callbacks by name, of which a fixed number is kept.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

fn check(name: &str, expected: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/array_ends");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(name)
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout);
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "{name}, line {}", n + 1);
    }
    assert_eq!(shown, expected, "{name}");
}

#[test]
fn elements_near_the_end_are_walked_and_copied_as_in_php() {
    check("main.php", include_str!("array_ends/main.out"));
}

#[test]
fn more_callbacks_by_name_than_are_kept() {
    check("callbacks.php", include_str!("array_ends/callbacks.out"));
}
