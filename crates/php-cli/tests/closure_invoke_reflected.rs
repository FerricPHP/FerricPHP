// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `Closure::__invoke` reflected from a closure: every way to it shows the
//! parameters the closure shows (those of `mixed ...$arguments` for one of
//! an undefined method that `__call()` or `__callStatic()` answers), and
//! `invoke()`, `invokeArgs()` and `getClosure()` call the closure they are
//! given, with its `$this`, its scope and its variables.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/closure_invoke_reflected");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

/// Closures of `__call()`, `__callStatic()`, a bound one, one with bound
/// variables, of a private method, a builtin, variadic, by reference;
/// another closure than the reflected one; a backtrace; the class's own.
#[test]
fn a_reflected_invoke_is_the_closures() {
    let expected = include_str!("closure_invoke_reflected/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}

/// `__call()`'s own parameters, `$name` and `$arguments`, take no named
/// argument of the call it stands for.
#[test]
fn a_magic_call_takes_any_named_argument() {
    let expected = include_str!("closure_invoke_reflected/named.out");
    for jit in ["1", "0"] {
        assert_eq!(run("named.php", jit), expected, "BUZZS_JIT={jit}");
    }
}

/// `Closure::__invoke` belongs to no extension, and has no parameters where
/// no closure is asked.
#[test]
fn a_reflected_invoke_has_no_module() {
    let expected = include_str!("closure_invoke_reflected/module.out");
    assert_eq!(run("module.php", "1"), expected);
}

/// `Closure::fromCallable()` of a `__call()` target shows no parameters,
/// `$object->undefined(...)` one.
#[test]
fn a_closure_from_a_callable_shows_no_arguments() {
    let expected = include_str!("closure_invoke_reflected/from_callable.out");
    assert_eq!(run("from_callable.php", "1"), expected);
}
