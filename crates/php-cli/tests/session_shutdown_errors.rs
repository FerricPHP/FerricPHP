// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A fatal error, `exit()` or an exception at each place of the session's
//! request shutdown: in a save handler it ends the handler, where the
//! session's data is released it ends the process with status 1
//! (GHSA-g3vh-838c-65v7). `main.out` is what PHP 8.5.13 prints.

use std::fmt::Write;
use std::path::Path;
use std::process::Command;

#[test]
fn only_a_save_handlers_fatal_error_is_caught() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/session_shutdown_errors");
    let save = std::env::temp_dir().join(format!("session_shutdown_errors_{}", std::process::id()));
    std::fs::create_dir_all(&save).expect("the session directory");
    let mut got = String::new();
    for handler in ["files", "none", "write", "close"] {
        for stream in ["none", "ok", "fatal", "exit", "throw"] {
            let out = Command::new(env!("CARGO_BIN_EXE_php"))
                .args(["-n", "-d", "display_errors=1", "-d", "log_errors=0", "-d"])
                .arg(format!("session.save_path={}", save.display()))
                .arg(dir.join("main.php"))
                .args([handler, stream])
                .output()
                .expect("run the CLI");
            let text =
                String::from_utf8_lossy(&out.stdout).replace(&*dir.to_string_lossy(), "%DIR%");
            let status = out.status.code().expect("an exit status");
            writeln!(got, "== {handler} {stream}\n{text}\nexit status {status}").expect("a String");
        }
    }
    let _ = std::fs::remove_dir_all(&save);
    let expected = std::fs::read_to_string(dir.join("main.out")).expect("C's output");
    for (g, e) in got.lines().zip(expected.lines()) {
        assert_eq!(g, e);
    }
    assert_eq!(got, expected);
}
