// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `preg_match()` with `$matches` and `preg_replace()` of strings on their
//! in-place paths (no call frame): the pattern looked up, the subject
//! matched, the result stored and the last error noted under one borrow
//! of the extension's state. The script has what that must not change:
//! what the variable holds after a call without a match (a new empty
//! array: the next index starts at 0 again) and after one with a match,
//! whatever it held before (nothing, scalars, arrays, an object, with
//! destructors), copies and references of it, an element, a property, a
//! static and a global, the variable walked by a loop meanwhile,
//! `preg_last_error()` after a backtrack limit and invalid UTF-8 and
//! after the next call, replacements with a limit, with references and
//! empty matches, results of very different sizes in turn, and loops
//! long enough for the JIT.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/preg_in_place");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

#[test]
fn in_place_calls_answer_as_c_does() {
    let expected = include_str!("preg_in_place/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
