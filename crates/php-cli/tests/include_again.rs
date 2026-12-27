// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A file included again in the same request: the functions, methods,
//! property hooks, trait methods and generators it declared at its first
//! include keep what they hold in static variables (the unit kept from the
//! first include is served again, and clearing it for the request is done
//! once), while the file's own code and the closures it makes start with
//! fresh ones every time. Includes from a function, while a function of
//! the file runs, with `include_once`, of a file by itself, and three
//! hundred in a loop.
//! Expected: `/usr/bin/php8.5 -n`. With opcache the one line about a file
//! including itself is left out: there php-src shares the static variables
//! of a file's code between two runs of it that overlap.

use std::path::Path;
use std::process::Command;

fn run(jit: &str, opcache: bool) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/include_again");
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
fn an_included_file_s_functions_keep_their_static_variables() {
    let expected = include_str!("include_again/main.out");
    for jit in ["1", "0"] {
        assert_eq!(run(jit, false), expected, "BUZZS_JIT={jit}");
        let without_nested = |s: &str| {
            s.lines()
                .filter(|l| !l.starts_with("nested:"))
                .map(|l| format!("{l}\n"))
                .collect::<String>()
        };
        assert_eq!(
            without_nested(&run(jit, true)),
            without_nested(expected),
            "BUZZS_JIT={jit}, opcache.enable_cli=1"
        );
    }
}
