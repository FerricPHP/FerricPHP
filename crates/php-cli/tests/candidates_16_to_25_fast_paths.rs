// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Scripts over the fast paths of Candidates 16, 23, 24 and 25
//! (`zero_copy_with_tests_perf_todo.md`), each against what PHP 8.5 prints
//! (`/usr/bin/php8.5 -n -d memory_limit=1G`):
//! - `arrays`: `array_merge()` and its kin in the argument the call owns,
//!   filters, key case, counts, unique and sorts: contents, the internal
//!   pointer, the next index and (through `array_rand()`) the layout;
//! - `replace_recursive`, `release_order`: when they release what they
//!   replace, through destructors and the object ids given out next;
//! - `zlib`, `bz2`: compressed bytes, truncated and damaged input, limits;
//! - `sqlite`: rows of PDO and SQLite3 in every plain mode;
//! - `streams`: lines, records, CSV and `realpath()` after the tree changes.

use std::path::Path;
use std::process::Command;

fn check(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/candidates_16_to_25");
    let expected = std::fs::read(dir.join(format!("{name}.out"))).expect("the expected output");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .current_dir(&dir)
        .args(["-n", "-d", "memory_limit=1G", "-d", "log_errors=0"])
        .args(["-d", "display_errors=1", "-d", "error_reporting=-1"])
        .args(["-d", "html_errors=0"])
        .arg(format!("{name}.php"))
        .output()
        .expect("run the script");
    let (got, expected) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&expected).replace("%DIR%", &dir.to_string_lossy()),
    );
    let at = got
        .lines()
        .zip(expected.lines())
        .position(|(g, e)| g != e)
        .unwrap_or(got.lines().count().min(expected.lines().count()));
    assert!(
        got == expected,
        "{name}, output line {}:\n got {:?}\nwant {:?}\n{}",
        at + 1,
        got.lines().nth(at),
        expected.lines().nth(at),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn arrays() {
    check("arrays");
}

#[test]
fn replace_recursive() {
    check("replace_recursive");
}

#[test]
fn release_order() {
    check("release_order");
}

#[test]
fn zlib() {
    check("zlib");
}

#[test]
fn bz2() {
    check("bz2");
}

#[test]
fn sqlite() {
    check("sqlite");
}

#[test]
fn streams() {
    check("streams");
}
