// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Database rows fetched as objects: a column's name stays the bytes the
//! database gave, and the row is written in the scope C writes it in.
//!
//! Expected output: PHP 8.5 (`/usr/bin/php8.5`). The mysqli part needs the
//! test server (`MYSQL_TEST_HOST` and its companions) and is skipped
//! without them.

use std::path::Path;
use std::process::Command;

fn check(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/row_objects");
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
#[ignore = "the SQLite engine keeps SQL text as UTF-8, so a byte that is not UTF-8 comes back as U+FFFD; TODO.md §F row 5"]
fn pdo_rows() {
    check("pdo");
}

#[test]
fn mysqli_rows() {
    if std::env::var_os("MYSQL_TEST_HOST").is_none() {
        eprintln!("skipped: MYSQL_TEST_HOST is not set");
        return;
    }
    check("mysqli");
}
