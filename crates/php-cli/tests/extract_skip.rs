// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `extract($array, EXTR_SKIP)` (`php_extract_skip()`), which has a way of
//! its own in `php-ext-stdarr`: a variable that is set stays (one set to
//! `null` too), an unset compiled variable and a new name get the value,
//! a copy of what the array holds; `this`, integer keys and names that are
//! no identifiers are passed over; the count is of what was stored. With a
//! prefix, with `EXTR_REFS`, called dynamically or on no array, the general
//! way answers.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/extract_skip");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

/// Functions, methods, closures, generators and the global scope; set,
/// unset and new variables; references and objects in the array.
#[test]
fn extract_skip_keeps_what_is_set_and_adds_the_rest() {
    let expected = include_str!("extract_skip/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
