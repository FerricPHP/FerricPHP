// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The first instance of a class evaluates its default values
//! (`Vm::class_defaults`): a literal of the declared type is taken as it is,
//! an integer for a `float` is still converted, code still runs in the
//! declaring class and its result is checked. Expected:
//! `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn literal_defaults_are_c_s() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/class_literal_defaults");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .args(["-d", "error_reporting=-1", "-d", "html_errors=0"])
        .args(["-d", "log_errors=0"])
        .arg(dir.join("main.php"))
        .output()
        .expect("run php");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        include_str!("class_literal_defaults/main.out"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
