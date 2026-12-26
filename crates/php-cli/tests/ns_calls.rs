// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Functions found by name when a call site first runs
//! (`ZEND_INIT_FCALL_BY_NAME`, `ZEND_INIT_NS_FCALL_BY_NAME`: the
//! namespace's function, else the global one, a site keeping what it found
//! first), functions declared when their op runs (`ZEND_DECLARE_FUNCTION`,
//! under the lower-case name the compiler made) and `function_exists()`
//! asked in any case, with and without the leading backslash.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ns_calls");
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

/// Namespaced and global functions, internal and user ones, called in
/// any case, by name, before and after they are declared.
#[test]
fn a_call_finds_the_namespaces_function_or_the_global_one() {
    same("main.php", include_str!("ns_calls/main.out"));
}

/// A second declaration under a name that differs in case only, of a user
/// function and of an internal one.
#[test]
fn a_function_is_not_declared_twice() {
    same("redeclare.php", include_str!("ns_calls/redeclare.out"));
    same(
        "redeclare_internal.php",
        include_str!("ns_calls/redeclare_internal.out"),
    );
}
