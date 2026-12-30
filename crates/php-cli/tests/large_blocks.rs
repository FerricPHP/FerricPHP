// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Blocks of 3 KB to 2 MB: strings and arrays that grow beside one another,
//! the memory limit they reach, and two processes going on with them.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

fn check(name: &str, expected: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/large_blocks");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .args(["-d", "memory_limit=1G", name])
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout);
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "{name}, line {}", n + 1);
    }
    assert_eq!(shown, expected, "{name}");
}

#[test]
fn what_grows_is_counted_as_in_php() {
    check("grow.php", include_str!("large_blocks/grow.out"));
}

#[test]
fn the_limit_is_reached_and_what_is_freed_serves_again() {
    check("limit.php", include_str!("large_blocks/limit.out"));
}

#[test]
fn each_process_goes_on_with_its_own() {
    check("fork.php", include_str!("large_blocks/fork.out"));
}
