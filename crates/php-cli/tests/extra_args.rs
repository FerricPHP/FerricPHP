// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Calls with more arguments than parameters, variadic parameters, and
//! arguments whose way of sending is known only at run time (properties and
//! elements given to a method or a namespaced function): by reference or
//! not, past the 64th argument too, released once.
//! Expected: `/usr/bin/php8.5` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn extra_and_by_reference_arguments_go_as_in_c() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/extra_args");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join("calls.php"))
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "");
    let expected = include_str!("extra_args/expected.out");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}
