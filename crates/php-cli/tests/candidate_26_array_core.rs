// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Scripts over Candidate 26 (`zero_copy_with_tests_perf_todo.md`), each
//! against what PHP 8.5 prints (`/usr/bin/php8.5 -n -d memory_limit=1G`),
//! without and with opcache:
//! - `random_writers`: a seeded random program that takes arrays between
//!   holding only scalars and holding counted values, through every kind of
//!   writer; the objects alive show a value freed twice or never;
//! - `separate`: a write to a shared array separates it, also where it
//!   changes nothing in the end (`debug_zval_dump()`);
//! - `pointer`: the internal pointer of a copy;
//! - `iterate`: `foreach` over lists, hashes and holes, with writes to the
//!   array during the loop;
//! - `nested`: chains of dimension reads, found, missing and wrong;
//! - `class_consts`: the class constants opcache's pass 1 folds, and those
//!   it must leave;
//! - `layouts`: which arrays are lists with holes and which are hashes;
//! - `references`: which array functions keep an element that is a reference
//!   nobody else holds, and which take its value;
//! - `files`: `realpath()`, `stat()` and the other functions of a file name.

use std::path::Path;
use std::process::Command;

fn check(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/candidate_26");
    let expected = std::fs::read(dir.join(format!("{name}.out"))).expect("the expected output");
    let expected = String::from_utf8_lossy(&expected).replace("%DIR%", &dir.to_string_lossy());
    for opcache in ["0", "1"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .current_dir(&dir)
            .args(["-n", "-d", "memory_limit=1G", "-d", "log_errors=0"])
            .args(["-d", "display_errors=1", "-d", "error_reporting=-1"])
            .args(["-d", "html_errors=0", "-d"])
            .arg(format!("opcache.enable={opcache}"))
            .arg("-d")
            .arg(format!("opcache.enable_cli={opcache}"))
            // (Or a script written just now is not cached.)
            .args(["-d", "opcache.file_update_protection=0"])
            .arg(format!("{name}.php"))
            .output()
            .expect("run the script");
        let got = String::from_utf8_lossy(&out.stdout);
        let at = got
            .lines()
            .zip(expected.lines())
            .position(|(g, e)| g != e)
            .unwrap_or(got.lines().count().min(expected.lines().count()));
        assert!(
            got == expected,
            "{name} (opcache {opcache}), output line {}:\n got {:?}\nwant {:?}\n{}",
            at + 1,
            got.lines().nth(at),
            expected.lines().nth(at),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success(),
            "{name} (opcache {opcache}): {}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn random_writers() {
    check("random_writers");
}

#[test]
fn separate() {
    check("separate");
}

#[test]
fn pointer() {
    check("pointer");
}

#[test]
fn iterate() {
    check("iterate");
}

#[test]
fn nested() {
    check("nested");
}

#[test]
fn class_consts() {
    check("class_consts");
}

#[test]
fn layouts() {
    check("layouts");
}

#[test]
fn files() {
    check("files");
}

#[test]
fn references() {
    check("references");
}
