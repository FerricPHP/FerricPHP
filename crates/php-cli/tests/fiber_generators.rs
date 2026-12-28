// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Fibers that suspend inside a generator another one delegates to
//! (`yield from`, three deep), ended in every order while the main script and
//! other fibers run such generators too; one that is destroyed, one thrown
//! into, one inside another, and the traces from within. Expected:
//! `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

#[test]
fn fibers_waiting_in_delegated_generators_end_in_any_order() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fiber_generators");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "main.php"])
        .current_dir(&dir)
        .output()
        .expect("run php");
    let expected = include_str!("fiber_generators/main.out");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{out:?}");
    assert!(out.status.success(), "{out:?}");
}
