// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a `DateInterval` gives as its properties (`serialize()`,
//! `__serialize()`, `var_dump()`, `var_export()`, `(array)`,
//! `json_encode()`, `foreach`, `get_object_vars()`), from each way of
//! making one, for a subclass, with added properties, after its fields
//! were written, and with a serialized interval's class swapped for a
//! subclass's (how a library casts one to its own class). Among them a
//! table that got `days` before the other fields: its entries are in
//! another order than the interval's own, and each value still goes
//! under its own key.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(jit: &str, opcache: bool) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/date_interval_props");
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
fn a_date_intervals_properties_are_those_of_php() {
    let expected = String::from_utf8_lossy(include_bytes!("date_interval_props/main.out"));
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
