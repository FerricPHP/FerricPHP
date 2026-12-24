// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Calls whose method is not known where they are written, in the shapes
//! a framework builds of them: a method name in a variable (`$o->$name()`,
//! answered from the method cache the object's class and the calling scope
//! share), arguments unpacked from a list (`...$args`, copied to the
//! call's frame when no parameter takes a reference), and a missing static
//! method that `__callStatic` answers (a trampoline frame, as `__call`'s).
//! With what each must still do the long way: names of other types,
//! visibility from each scope, named and by-reference arguments, holes and
//! references in the list, iterators, internal functions, a throw while
//! the arguments are evaluated, first-class callables, backtraces, and a
//! facade and a forwarding `__call` on top of each other.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(jit: &str, opcache: bool) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/call_shapes");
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
fn calls_by_name_by_list_and_by_call_static_answer_as_in_php() {
    let expected = include_str!("call_shapes/main.out");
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

fn run_out_of_memory(file: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/call_shapes");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .args(["-d", "memory_limit=4M", "-d", "fatal_error_backtraces=1"])
        .args(["-d", "zend.exception_ignore_args=0"])
        .arg(dir.join(file))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

/// `memory_limit` passed while the arguments of a call that `__call` or
/// `__callStatic` answers are evaluated: the fatal error's trace names the
/// call as written (`C->test(1, 2, ...)`), since `ZEND_DO_FCALL` checks
/// for it before the trampoline hands over to the magic method.
#[test]
fn a_memory_limit_passed_by_the_arguments_names_the_call_as_written() {
    let cases = [
        ("oom_call.php", include_str!("call_shapes/oom_call.out")),
        ("oom_static.php", include_str!("call_shapes/oom_static.out")),
    ];
    for (file, expected) in cases {
        for jit in ["1", "0"] {
            assert_eq!(
                run_out_of_memory(file, jit),
                expected,
                "{file}, BUZZS_JIT={jit}"
            );
        }
    }
}
