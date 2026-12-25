// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A file's code has the class scope of the code that includes it, and
//! what its sites may see is that scope's, in every run: a protected or
//! private property, method, static property or constant read from a
//! method of the class, of a subclass, of another class, from a function,
//! a bound closure and the main script, the scopes taking turns, and a run
//! of the file from one scope while a run from another is under way. (C
//! gives every run of a file's code an empty run-time cache; a cache kept
//! from one run to the next answered for the first run's scope.)
//! Expected: `/usr/bin/php8.5 -n`, with and without opcache.

use std::path::Path;
use std::process::Command;

fn run(jit: &str, opcache: bool) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/include_scope_cache");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_php"));
    cmd.args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"]);
    if opcache {
        cmd.args([
            "-d",
            "opcache.enable_cli=1",
            "-d",
            "opcache.file_update_protection=0",
        ]);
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
fn an_included_file_s_sites_answer_for_the_scope_of_each_run() {
    let expected = include_str!("include_scope_cache/main.out");
    for jit in ["1", "0"] {
        for opcache in [false, true] {
            assert_eq!(
                run(jit, opcache),
                expected,
                "BUZZS_JIT={jit}, opcache.enable_cli={opcache}"
            );
        }
    }
}
