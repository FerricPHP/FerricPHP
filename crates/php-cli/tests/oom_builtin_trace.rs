// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The stack trace of a `memory_limit` fatal error a builtin runs into:
//! raised while the builtin's frame is current (master's
//! `ZEND_VM_FCALL_INTERRUPT_CHECK(call)` -> `zend_handle_delayed_oom`), it
//! lists that builtin with its arguments and stops there
//! (`skip_frame`'s `ZEND_HAS_OOM()`). Expected traces: php-src master
//! (cb90f9a2377) and PHP 8.5, which agree.

use std::io::Write;
use std::process::{Command, Stdio};

/// The `Stack trace:` part of what `source` prints under a 16M limit,
/// with the script's path written `FILE/`.
fn trace(name: &str, source: &str) -> String {
    let dir = std::env::temp_dir().join(format!("oom_trace_{}_{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join(format!("{name}.php"));
    std::fs::File::create(&path)
        .and_then(|mut f| f.write_all(source.as_bytes()))
        .expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=16M", "-d", "display_errors=1"])
        .arg(&path)
        .stdin(Stdio::null())
        .output()
        .expect("run the script");
    let _ = std::fs::remove_dir_all(&dir);
    let text =
        String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "FILE/");
    let at = text.find("Stack trace:").unwrap_or(0);
    text[at..].trim_end().to_string()
}

/// `str_repeat()` checking its result size against the limit.
#[test]
fn str_repeat() {
    assert_eq!(
        trace(
            "b",
            r#"<?php
function f($n) { return str_repeat('a', 40000000); }
function g($n) { return f($n + 1); }
g(1);
"#
        ),
        r#"Stack trace:
#0 FILE/b.php(2): str_repeat('a', 40000000)
#1 {main}"#
    );
}

/// `array_fill()` reserving its table.
#[test]
fn array_fill() {
    assert_eq!(
        trace(
            "c",
            r#"<?php
function f($n) { return array_fill(0, 2000000, 1); }
function g($n) { return f($n + 1); }
g(1);
"#
        ),
        r#"Stack trace:
#0 FILE/c.php(2): array_fill(0, 2000000, 1)
#1 {main}"#
    );
}
