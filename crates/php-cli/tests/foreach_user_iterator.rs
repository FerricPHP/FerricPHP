// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `foreach` over an object of a user class that implements `Iterator`.
//! The loop calls `next()`, `valid()`, `current()` and `key()` by the op
//! array it found at the first call of each; the script has what that
//! must not change: the order of the calls with and without a key, keys
//! and values of every type, what `valid()` may return, each method
//! throwing at its first and at a later call (with the trace an exception
//! shows), `current()` by reference, parameters with defaults and
//! variadics, deprecated methods, methods inherited, overridden, from a
//! trait or over those of an internal class, the iterator changed or let
//! go during the loop, aggregates, loops by reference, destructors,
//! methods that loop themselves, loops in generators and fibers, and
//! loops long enough for the JIT.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/foreach_user_iterator");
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
fn user_iterator_loops_answer_as_c_does() {
    let expected = include_str!("foreach_user_iterator/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
