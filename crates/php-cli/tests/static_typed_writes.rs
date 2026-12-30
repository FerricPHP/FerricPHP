// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `Cls::$typed = $value` stores a value the type takes as it is straight
//! into the property (`static_takes` in `zend_execute.rs`), any other the
//! way of `zend_assign_to_typed_prop` (`Zend/zend_execute.c`). Expected:
//! php-src master and `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::{Command, Stdio};

/// The output of `script`, with the JIT on and off and through opcache.
fn check(script: &str, expected: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/static_typed_writes");
    for (jit, opcache) in [("1", "0"), ("0", "0"), ("0", "1")] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
            .args(["-d", &format!("opcache.enable_cli={opcache}")])
            .arg(dir.join(script))
            .env("BUZZS_JIT", jit)
            .stdin(Stdio::null())
            .output()
            .expect("run php");
        let shown =
            String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "");
        let how = format!("{script}, BUZZS_JIT={jit}, opcache {opcache}");
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "{how}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "{how}");
    }
}

/// Values of all types to properties of thirteen, in weak and strict mode;
/// inheritance, uninitialized properties, references to the property and as
/// the value, destructors of the old value that write the property or throw.
#[test]
fn typed_static_writes_are_as_c_s() {
    check("main.php", include_str!("static_typed_writes/main.out"));
    check("strict.php", include_str!("static_typed_writes/strict.out"));
}
