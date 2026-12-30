// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Properties of objects whose class extends a native one (`SplFileInfo`,
//! `DateTime`, `ArrayObject`, ...): declared, typed, readonly, dynamic and
//! hooked ones, with and without magic methods, from inside and outside of
//! the class. The expected output is C's (php-src master).

use std::path::Path;
use std::process::Command;

/// What `script` prints with `args`, without the path of the directory.
fn check(script: &str, args: &[&str], expected: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/native_subclass_props");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .current_dir(&dir)
        .args(["-n", script])
        .args(args)
        .output()
        .expect("the php binary runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stdout = stdout.replace(&format!("{}/", dir.display()), "");
    for (ours, theirs) in stdout.lines().zip(expected.lines()) {
        assert_eq!(ours, theirs);
    }
    assert_eq!(stdout.lines().count(), expected.lines().count());
    assert!(out.status.success(), "{:?}", out.status);
}

/// Random operations: `props.php FROM TO` for more of them.
#[test]
fn random_operations() {
    check(
        "props.php",
        &["0", "180"],
        include_str!("native_subclass_props/props.out"),
    );
}

/// Cases one by one.
#[test]
fn differences() {
    check(
        "differences.php",
        &[],
        include_str!("native_subclass_props/differences.out"),
    );
}
