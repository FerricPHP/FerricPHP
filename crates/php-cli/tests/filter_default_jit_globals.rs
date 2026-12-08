// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `filter.default` filters a JIT `$_SERVER` / `$_ENV` as the SAPI
//! registers its variables, so it creates neither: `$GLOBALS` holds the
//! auto-globals the script names, as without the filter. Expected: php8.5
//! (`-n`; ext/filter is not in the master oracle's build). The CLI passes
//! only its script names through the input filter: the environment it
//! imports stays raw, and out of `INPUT_SERVER`.

use std::process::Command;

fn globals(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args([
            "-n",
            "-d",
            "error_reporting=24575",
            "-d",
            "filter.default=special_chars",
            "-r",
        ])
        .arg(code)
        .output()
        .expect("run the CLI");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn filter_default_creates_no_jit_auto_global() {
    assert_eq!(
        globals("echo json_encode(array_keys($GLOBALS));"),
        r#"["argv","argc","_GET","_POST","_COOKIE","_FILES","_SERVER"]"#
    );
    assert_eq!(
        globals("echo json_encode(array_keys($GLOBALS)), isset($_ENV) ? 'e' : '';"),
        r#"["argv","argc","_GET","_POST","_COOKIE","_FILES","_SERVER","_ENV"]e"#
    );
}

#[test]
fn the_cli_leaves_the_environment_unfiltered() {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .env("FOO", "<x>")
        .args([
            "-n",
            "-d",
            "variables_order=EGPCS",
            "-d",
            "error_reporting=24575",
            "-d",
            "filter.default=special_chars",
            "-r",
        ])
        .arg(
            "echo $_SERVER['FOO'], '|', var_export(filter_input(INPUT_SERVER, 'FOO'), true), '|', \
             $_ENV['FOO'], '|', filter_input(INPUT_ENV, 'FOO');",
        )
        .output()
        .expect("run the CLI");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "<x>|NULL|<x>|<x>");
}
