// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `unserialize()` of objects of every kind, and of texts that end in an
//! error: what is read, the numbers `r:` and `R:` count, the order of
//! autoloaders, warnings, `__wakeup()`, `__unserialize()` and destructors, and
//! what a `memory_limit` does.
//! Expected: php-src master (20945cceae) with `-n` and the same options; 8.5.4
//! frees what a failed `__unserialize()` was to get earlier, and still asks
//! loaders after a handler has thrown.

use std::path::Path;
use std::process::Command;

fn run(script: &str, limit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/serialize_shapes");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .args(["-d", &format!("memory_limit={limit}")])
        .args(script.split(' '))
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

#[test]
fn objects_and_broken_texts() {
    same_as_c("main.php", include_str!("serialize_shapes/main.out"));
}

/// What the parser that builds values in place leaves to the one with a
/// `var_hash`, which reads such a text from the start: nothing shows that
/// there were two.
#[test]
fn texts_read_twice() {
    same_as_c("again.php", include_str!("serialize_shapes/again.out"));
}

fn same_as_c(script: &str, expected: &str) {
    let shown = run(script, "1G");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}

/// Names that are none, and handlers that throw while a text is read.
#[test]
fn what_goes_on_inside() {
    same_as_c("inside.php", include_str!("serialize_shapes/inside.out"));
}

/// Which enum cases a constant expression, `constant()` and `unserialize()`
/// make.
#[test]
fn enum_cases_made_one_by_one() {
    same_as_c("enums.php", include_str!("serialize_shapes/enums.out"));
}

/// See `random.php`; `random.php N N+20 show` shows the texts of a line that
/// differs.
#[test]
fn random_texts() {
    let expected = include_str!("serialize_shapes/random.out");
    assert_eq!(run("random.php 0 1000", "1G"), expected);
}

/// What a failed `unserialize()` freed, and in which order, for texts cut off
/// at every byte: `cut.php show` prints each.
#[test]
fn texts_cut_off() {
    same_as_c("cut.php", include_str!("serialize_shapes/cut.out"));
}

#[test]
fn a_value_over_the_limit() {
    let expected = include_str!("serialize_shapes/limit.out");
    assert_eq!(run("limit.php", "24M"), expected);
}
