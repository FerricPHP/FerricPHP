// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `session_regenerate_id()` when a value of `$_SESSION` throws or calls
//! `exit()` while it is written: which session is active afterwards, and what
//! is in the new one when the request has ended. `main.out` holds what PHP
//! 8.5.4 and php-src master print for each case (the invalid key: master).

use std::fmt::Write;
use std::path::Path;
use std::process::Command;

/// The arguments of `main.php` after the directory.
const CASES: [&str; 7] = [
    "php sleep throw files none",
    "php_serialize serialize exit files none",
    "php_binary closure throw files none",
    "php sleep throw user none",
    "php serialize exit user none",
    "php sleep throw user handler",
    "php key none files none",
];

#[test]
fn a_session_is_kept_when_one_of_its_values_throws_in_session_regenerate_id() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/session_regenerate_throw");
    let dir = std::env::temp_dir().join(format!("session_regenerate_throw_{}", std::process::id()));
    let mut got = String::new();
    for case in CASES {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).expect("a directory for the sessions");
        let old = match case.split(' ').next() {
            Some("php_serialize") => "a:1:{s:1:\"a\";i:1;}",
            Some("php_binary") => "\u{1}ai:1;",
            _ => "a|i:1;",
        };
        std::fs::write(dir.join("sess_oldsession"), old).expect("write the old session");
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "display_errors=1", "-d", "log_errors=0"])
            .args(["-d", "output_buffering=65536"])
            .arg(here.join("main.php"))
            .arg(&dir)
            .args(case.split(' '))
            .output()
            .expect("run the CLI");
        let text = String::from_utf8_lossy(&out.stdout)
            .replace(&here.display().to_string(), "")
            .replace(&dir.display().to_string(), "DIR");
        writeln!(got, "== {case}\n{text}").expect("a String");
        for file in std::fs::read_dir(&dir).expect("the sessions") {
            let path = file.expect("a session").path();
            let data = std::fs::read_to_string(&path).expect("read a session");
            if path.ends_with("sess_oldsession") {
                // (C puts the part of the new data before the throw here.)
                assert_eq!(data, old, "the old session after {case}");
            } else {
                writeln!(got, "new session: {data}").expect("a String");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    let expected = std::fs::read_to_string(here.join("main.out")).expect("C's output");
    assert_eq!(got, expected);
}
