// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Methods the engine calls itself (destructors, `__toString`, magic
//! methods, `Iterator`, `ArrayAccess`, `Countable`, `JsonSerializable`):
//! the object's last handle dropped inside, exceptions and their chains,
//! traces, scope, `exit`.
//! Expected: `/usr/bin/php8.5` with the same options.

use std::path::Path;
use std::process::Command;

#[test]
fn methods_the_engine_calls_run_as_in_c() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/native_method_calls");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join("calls.php"))
        .current_dir(&dir)
        .output()
        .expect("run php");
    let shown = String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "");
    let expected = include_str!("native_method_calls/expected.out");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a, b, "line {}", n + 1);
    }
    assert_eq!(shown, expected);
}
