// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ReflectionParameter::getType()` and the getters of the type objects
//! read their state in place, and a plain declaration (builtin types, or
//! one class) becomes a type object without the conversion to php-src's
//! form and back: every kind of declaration gives what it gave.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reflection_types");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

/// Parameters, return types and properties of user classes (nullable,
/// union, intersection and DNF types, `iterable`, `self`, `static`, a
/// class name outside ASCII), of functions, closures and internal
/// functions and methods; the class declaring a parameter's function;
/// objects without state.
#[test]
fn types_of_every_kind_of_declaration() {
    let expected = include_str!("reflection_types/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
