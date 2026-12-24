// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A closure's bound variables (`use`, and what an arrow function takes
//! from its scope): bound in the order they are declared when the closure
//! is made, and read into each call's variables at their position among
//! them. With what moves a variable from its position or reads it another
//! way: an arrow function's variable that is not defined, an undefined
//! variable in `use` (warned about, an error handler run meanwhile),
//! references, a closure that calls itself, `static` variables beside
//! bound ones, clones, `Closure::bind`, `bindTo`, `call`, `fromCallable`,
//! generators, bound objects with destructors, reflection; and several
//! thousand objects and closures whose roots the collector's buffer takes.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(jit: &str, opcache: bool) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/closure_binds");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_php"));
    cmd.args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"]);
    if opcache {
        cmd.args(["-d", "opcache.enable_cli=1"]);
    }
    let out = cmd
        .arg(dir.join("main.php"))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

#[test]
fn a_closures_bound_variables_answer_as_in_php() {
    let expected = include_str!("closure_binds/main.out");
    for jit in ["1", "0"] {
        for opcache in [false, true] {
            let shown = run(jit, opcache);
            for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
                assert_eq!(a, b, "BUZZS_JIT={jit}, opcache {opcache}, line {}", n + 1);
            }
            assert_eq!(shown, expected, "BUZZS_JIT={jit}, opcache {opcache}");
        }
    }
}
