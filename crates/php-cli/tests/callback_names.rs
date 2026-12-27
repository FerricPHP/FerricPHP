// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A callback given by name is looked up as it is spelled first and
//! lower-cased only when no function has that very name: every spelling
//! finds what it found, in every function that calls back.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/callback_names");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

/// Names in lower case, in capitals, with a namespace, with a leading
/// backslash or two, of builtins, of static methods and `__callStatic`, of
/// nothing; a function declared after its name was looked up; names built
/// while running.
#[test]
fn a_callback_is_found_by_any_spelling() {
    let expected = include_str!("callback_names/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
