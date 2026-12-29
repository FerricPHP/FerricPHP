// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What an array or a reference held is a possible root when its last handle
//! goes, also when native code drops it (`zend_array_destroy`,
//! `zend_reference_destroy`). `cases.out` is PHP 8.5's output.

use std::path::Path;
use std::process::Command;

fn prints(name: &str, options: &[&str]) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gc_last_handles");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .args(options)
        .arg(here.join(format!("{name}.php")))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join(format!("{name}.out"))).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
    assert!(out.status.success(), "{:?}", out.status);
}

#[test]
fn what_a_last_handle_held_is_a_possible_root() {
    prints("cases", &[]);
}

/// Arrays, references and objects that extensions and the engine hold when
/// the script is over, two requests in a row.
#[test]
fn what_native_code_keeps_past_the_script() {
    prints("kept", &["--repeat", "2"]);
}
