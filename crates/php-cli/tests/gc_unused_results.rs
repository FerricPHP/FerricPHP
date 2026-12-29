// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The unused result of an internal function or method that others still hold
//! is a possible root (`i_zval_ptr_dtor` in `ZEND_DO_ICALL`, `ZEND_DO_FCALL`).
//! `cases.out` is PHP 8.5's output.

use std::path::Path;
use std::process::Command;

#[test]
fn an_unused_result_is_a_possible_root() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gc_unused_results");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join("cases.php"))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join("cases.out")).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}
