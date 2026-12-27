// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `Closure::call` runs a plain closure on a copy kept between calls
//! (`Vm::closure_call_kept`): what a call may tell of it is what C's fake
//! closure, made anew each time, shows. Expected: `/usr/bin/php8.5 -n`
//! with the same options.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/closure_call_kept");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

fn check(script: &str, expected: &str) {
    for jit in ["1", "0"] {
        let shown = run(script, jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "{script}, BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "{script}, BUZZS_JIT={jit}");
    }
}

/// The same class again, another class, a call inside a call, exceptions,
/// backtraces, `static::`, bound variables by value and by reference,
/// argument errors, destructors, bindings that warn, cycles through a
/// called closure, clones and rebindings, fibers suspended inside a call,
/// and the closures the general way takes.
#[test]
fn calls_on_a_kept_copy_are_as_c_s() {
    check("main.php", include_str!("closure_call_kept/main.out"));
}

/// `Closure::getCurrent()` inside a call hands the copy out: it is then
/// not kept, and stays bound to the object of its call. (C 8.5.12 crashes
/// here, its fake closure being no object: the expected text is what the
/// closure made for each call gave before copies were kept.)
#[test]
fn a_copy_handed_out_is_not_kept() {
    check(
        "current.php",
        "bool(false)\nbool(false)\nbool(true)\nbool(true)\nbool(false)\nbool(true)\n\
         bool(true)\nbool(true)\nbool(false)\nend\n",
    );
}
