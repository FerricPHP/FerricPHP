// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Shapes that have a short path of their own beside the general one, and
//! the neighbours that must not take it.
//!
//! `generators.php`: `foreach` over a generator that delegates to another
//! (`Vm::gen_step_delegated`), one and two levels deep: the inner one
//! returning, throwing into the outer one, seen in a backtrace, resumed
//! while it runs, its yielded objects released in order.
//!
//! `values.php`: array keys of about 32 bytes built at run time, list
//! destructuring, assignments used as values, conditions on strings and
//! arrays, loose `in_array()`, `getAttributes()` without attributes, and a
//! PDO row as a `stdClass`.
//!
//! Expected output: PHP 8.5 (`/usr/bin/php8.5`).

use std::path::Path;
use std::process::Command;

fn check(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/slow_paths");
    let expected = std::fs::read(dir.join(format!("{name}.out"))).expect("the expected output");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "log_errors=0"])
        .args(["-d", "display_errors=1", "-d", "error_reporting=-1"])
        .arg(dir.join(format!("{name}.php")))
        .output()
        .expect("run the script");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&expected),
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn delegating_generators() {
    check("generators");
}

#[test]
fn values_on_short_paths() {
    check("values");
}
