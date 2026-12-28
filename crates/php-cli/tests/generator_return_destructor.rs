// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a destructor throws as a generator returns is thrown where the
//! generator was resumed, not in its frame, which is freed by then.
//! `cases.out` is PHP 8.5's output.

use std::fmt::Write;
use std::path::Path;
use std::process::Command;

#[test]
fn a_destructor_at_a_generators_return_throws_in_the_resumer() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/generator_return_destructor");
    let mut all = String::new();
    for make in ["ends", "returns", "two", "returnsOne", "throws", "atOnce"] {
        for how in ["foreach", "next", "send", "from", "deep", "uncaught"] {
            let out = Command::new(env!("CARGO_BIN_EXE_php"))
                .args(["-n", "-d", "display_errors=0", "-d", "log_errors=0"])
                .arg(here.join("cases.php"))
                .args([make, how])
                .output()
                .expect("run the CLI");
            let code = out.status.code();
            let text = String::from_utf8_lossy(&out.stdout);
            writeln!(all, "== {make} {how}\n{text}exit {code:?}").expect("a string");
        }
    }
    let expected = std::fs::read_to_string(here.join("cases.out")).expect("C's output");
    assert_eq!(all, expected);
}
