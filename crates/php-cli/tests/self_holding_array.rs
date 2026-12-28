// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! An array assigned into itself through a reference to it, and a string
//! into one of its own offsets (`WOp::AssignDeref`). The walk once asked
//! `PhpRef::try_borrow` whether the source was its container, which only a
//! debug build answers: a release build never freed such an array, a debug
//! build took the string for an array. This runs the build under test: run it
//! with `--release` too when the walk changes.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn an_array_that_holds_itself_is_freed() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/self_holding_array");
    for jit in ["1", "0"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
            .arg("main.php")
            .env("BUZZS_JIT", jit)
            .current_dir(&dir)
            .output()
            .expect("run php");
        let shown = String::from_utf8_lossy(&out.stdout);
        let shown = shown.replace(&format!("{}/", dir.display()), "");
        assert_eq!(
            shown,
            include_str!("self_holding_array/main.out"),
            "BUZZS_JIT={jit}"
        );
    }
}
