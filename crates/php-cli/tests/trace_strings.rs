// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `Exception::getTraceAsString()` and the trace of `__toString()`
//! (`zend_trace_to_string`): every kind of argument, named arguments, a
//! method of an anonymous class and an unbound closure, and traces set by hand through
//! reflection: missing and wrongly typed elements with their warnings,
//! frames that are no arrays (a string key's index is its hash), elements
//! and frames that are references (not dereferenced; arguments are),
//! elements in another order, `zend.exception_string_param_max_len`.
//! Expected: `/usr/bin/php8.5 -n -d display_errors=1`.

use std::path::Path;
use std::process::Command;

#[test]
fn traces_are_written_as_php_writes_them() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/trace_strings");
    let expected = include_str!("trace_strings/main.out");
    for jit in ["1", "0"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "display_errors=1"])
            .arg(dir.join("main.php"))
            .env("BUZZS_JIT", jit)
            .output()
            .expect("run php");
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        let text = text.replace(&format!("{}/", dir.display()), "");
        assert_eq!(text, expected, "BUZZS_JIT={jit}");
    }
}
