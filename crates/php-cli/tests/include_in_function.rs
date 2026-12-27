// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Includes from inside functions, and the other users of a function's
//! symbol table (`$$name`, `extract()`, `compact()`, `get_defined_vars()`,
//! `eval()`): a frame that is left with a table holding nothing but its
//! compiled variables hands it to the next frame of the function, so the
//! script has what must not come along. A class loader's closure including
//! files with and without variables of their own, a file using and
//! unsetting the function's own variable, the function called again from
//! the file it includes, methods, generators, a throw out of the file
//! (caught in the function and passed on), an object the file leaves
//! behind, and four hundred includes in a loop.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(jit: &str, opcache: bool) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/include_in_function");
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
fn a_function_s_table_carries_nothing_into_its_next_call() {
    let expected = include_str!("include_in_function/main.out");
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
