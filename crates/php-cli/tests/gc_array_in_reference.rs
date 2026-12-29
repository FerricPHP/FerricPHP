// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The elements of an array that goes with the last reference to it are
//! possible roots, as those of any array. `cases.out` is PHP 8.5's output.

use std::path::Path;
use std::process::Command;

#[test]
fn elements_of_an_array_in_a_reference_are_possible_roots() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gc_array_in_reference");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("cases.php"))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join("cases.out")).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}
