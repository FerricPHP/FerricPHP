// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A reflection object's native state lives in the object's own block
//! (classes with `cflags::NATIVE_STATE`), not in the side table of
//! object state: every kind of reflection object, subclasses with their
//! own properties (more of them than a block with the room holds, too),
//! objects made without their constructor or constructed late, dumps,
//! casts, dynamic properties, `clone` and `serialize`, and what the state
//! keeps alive, give what they gave. The collector sees what that state
//! holds.
//! Expected: `/usr/bin/php8.5 -n` with the same options.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reflection_state");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

fn same(script: &str, expected: &str) {
    for jit in ["1", "0"] {
        let shown = run(script, jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "{script}, BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "{script}, BUZZS_JIT={jit}");
    }
}

/// Reflection objects of every class, read, dumped, cast, extended and
/// released.
#[test]
fn reflection_objects_with_their_state_in_the_block() {
    same("main.php", include_str!("reflection_state/main.out"));
}

/// The collector sees what a reflection object holds
/// (`reflection_get_gc`): a cycle through a `ReflectionObject`, a reflected
/// closure or its parameter, a `ReflectionGenerator` or a
/// `ReflectionFiber` is collected, its destructors run and its weak
/// references cleared; what a freed reflection object held becomes a
/// possible root.
#[test]
fn cycles_through_a_reflection_object_are_collected() {
    same("cycles.php", include_str!("reflection_state/cycles.out"));
}

/// `new ReflectionMethod($closure, '__invoke')` keeps the closure, as
/// php-src master does (PHP 8.5.12 does not): the cycle through it is
/// there until the collector runs. Expected: by master's
/// `ReflectionMethod::__construct`.
#[test]
fn the_invoke_method_of_a_closure_keeps_the_closure() {
    same(
        "invoke_cycle.php",
        include_str!("reflection_state/invoke_cycle.out"),
    );
}
