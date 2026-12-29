// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A session save handler that ends with a fatal error, `exit`, an exception
//! or a wrong type, in the script and at the end of the request: what of the
//! session module still runs, and with which status. `main.out` holds what
//! PHP 8.5.4 and php-src master print for each case.

use std::fmt::Write;
use std::path::Path;
use std::process::Command;

const CASES: [&str; 22] = [
    "end-write-type",
    "end-write-exit",
    "end-write-throw",
    "end-write-fatal",
    "end-close-type",
    "end-open-fatal",
    "end-read-fatal",
    "end-create_sid-fatal",
    "registered-write-throw",
    "registered-write-fatal",
    "registered-close-fatal",
    "close-write-fatal",
    "destroy-destroy-fatal",
    "destroy-close-fatal",
    "decode-destroy-fatal",
    "regenerate-destroy-fatal",
    "function-destroy-throw",
    "function-destroy-fatal",
    "order",
    "numeric-php-a|i:1;",
    "numeric-php_binary-",
    "numeric-php_binary-a",
];

#[test]
fn a_failing_save_handler_ends_what_it_ends_in_php() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/session_handler_errors");
    let mut got = String::new();
    for case in CASES {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args([
                "-n",
                "-d",
                "display_errors=1",
                "-d",
                "log_errors=0",
                "-d",
                "session.save_path=",
            ])
            .arg(here.join("main.php"))
            .arg(case)
            .output()
            .expect("run the CLI");
        let text = String::from_utf8_lossy(&out.stdout).replace(&here.display().to_string(), "");
        let status = out.status.code();
        writeln!(got, "== {case}\n{text}\nexit status {status:?}").expect("a String");
    }
    let expected = std::fs::read_to_string(here.join("main.out")).expect("C's output");
    assert_eq!(got, expected);
}
