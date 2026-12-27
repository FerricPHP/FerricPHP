// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The first output of a CLI request sends the headers (`sapi_send_headers()`,
//! `main/SAPI.c`): the default Content-type, "text/html; charset=UTF-8", stays
//! in `SG(sapi_headers).mimetype` until the request ends, 25 bytes in a
//! 32-byte block, and `memory_get_usage()` sees it. A `Content-Type` header
//! keeps its own type instead, and the first output then keeps nothing more.
//! Expected: `/usr/bin/php8.5 -n`.

use std::process::Command;

fn run(ini: &[&str], code: &str) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_php"));
    cmd.arg("-n");
    for d in ini {
        cmd.args(["-d", d]);
    }
    let out = cmd.args(["-r", code]).output().expect("run the CLI");
    assert!(out.status.success(), "{:?}", out.status);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

const FIRST_AND_SECOND_OUTPUT: &str = r#"
$u = memory_get_usage(); echo "x"; $v = memory_get_usage();
$w = memory_get_usage(); echo "y"; $z = memory_get_usage();
echo "\n", $v - $u, " ", $z - $w;
"#;

#[test]
fn the_first_output_keeps_the_default_content_type() {
    assert_eq!(run(&[], FIRST_AND_SECOND_OUTPUT), "xy\n32 0");
}

#[test]
fn its_size_follows_default_charset_and_default_mimetype() {
    // "text/html": 10 bytes, a 16-byte block.
    assert_eq!(
        run(&["default_charset="], FIRST_AND_SECOND_OUTPUT),
        "xy\n16 0"
    );
    // No type: `get_default_content_type()`'s string is freed again.
    assert_eq!(
        run(&["default_mimetype="], FIRST_AND_SECOND_OUTPUT),
        "xy\n0 0"
    );
    // Not `text/`: no charset ("application/json", 17 bytes, 24).
    assert_eq!(
        run(
            &["default_mimetype=application/json"],
            FIRST_AND_SECOND_OUTPUT
        ),
        "xy\n24 0"
    );
}

#[test]
fn a_content_type_header_keeps_its_type_instead() {
    let code = r#"
$u = memory_get_usage(); header("Content-Type: text/plain"); $v = memory_get_usage();
$w = memory_get_usage(); echo "x"; $z = memory_get_usage();
echo "\n", $v - $u, " ", $z - $w;
"#;
    assert_eq!(run(&[], code), "x\n32 0");
}
