// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `gc_status()["roots"]` after `implode()`: `php_implode()` holds its own
//! reference on an array of two or more elements and drops it with
//! `GC_TRY_DTOR_NO_REF`, which buffers the array when it outlives the call
//! (also after a piece's conversion threw); a temporary freed with the call
//! leaves no root. Expected counts: php-src master (cb90f9a2377), no
//! opcache.

use std::io::Write;
use std::process::{Command, Stdio};

fn roots_after(code: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(format!("<?php {code} echo gc_status()[\"roots\"];").as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn implode_roots() {
    for (code, roots) in [
        (r#"implode(",", [1, 2]);"#, "1"),
        (r#"$x = [1, $argc]; implode(",", $x);"#, "1"),
        (r#"$s = implode(",", [1, $argc]);"#, "0"),
        (r#"implode([1, 2]);"#, "1"),
        (r#"implode(",", ["a"]);"#, "0"),
        (r#"$r = implode(",", [1, 2]); unset($r);"#, "1"),
        (
            r#"function f() { $x = ["a", "b"]; return implode(",", $x); } f();"#,
            "1",
        ),
        (
            r#"$x = ["a", new stdClass]; try { implode(",", $x); } catch (Error $e) {}"#,
            "1",
        ),
    ] {
        assert_eq!(roots_after(code), roots, "{code}");
    }
}
