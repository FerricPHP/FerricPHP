// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A write to an array made from another one never shows in that one through
//! a reference only it held (`zval_add_ref()`): `+`, `array_multisort()` and
//! 68 other ways. `ways.out` is PHP 8.5's output.

use std::path::Path;
use std::process::Command;

#[test]
fn a_write_to_the_result_leaves_the_source_alone() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/array_source_unchanged");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("ways.php"))
        .output()
        .expect("run the CLI");
    let got = String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", here.display()), "");
    let expected = std::fs::read_to_string(here.join("ways.out")).expect("C's output");
    assert_eq!(got, expected);
}
