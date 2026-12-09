// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `array_values()` and `iterator_to_array($array, false)` copy a
//! reference only the array holds as its value, and keep one held
//! elsewhere (ref: `zend_array_to_list`): a write to the new list never
//! reaches the old array through a stale reference. With the trace JIT on
//! and off.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(source: &str, jit: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .env("BUZZS_JIT", jit)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(source.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Expected output: PHP 8.5.
#[test]
fn lists_copy_references_held_once_as_values() {
    for jit in ["1", "0"] {
        assert_eq!(run(SOURCE, jit), EXPECTED, "BUZZS_JIT={jit}");
    }
}

const SOURCE: &str = r#"<?php
$t = [1 => [1, 2], 2 => [3, 4]];
array_walk($t, function (&$r) { });
$v = array_values($t); $v[0] = 'X'; echo json_encode($t), "\n";
$t = [1 => [1], 2 => [3]]; foreach ($t as &$r) {} unset($r);
$v = iterator_to_array($t, false); $v[0] = 'X'; echo json_encode($t), "\n";
$t = [1 => [1], 2 => [3]]; $q = &$t[1];
$v = array_values($t); $v[0] = 'X'; echo json_encode($t), "\n";
$t = [1 => [1], 2 => [3]]; $q = &$t[1];
$v = iterator_to_array($t, false); $v[0] = 'Y'; echo json_encode($t), "\n";
"#;

const EXPECTED: &str = "{\"1\":[1,2],\"2\":[3,4]}\n{\"1\":[1],\"2\":[3]}\n{\"1\":\"X\",\"2\":[3]}\n{\"1\":\"Y\",\"2\":[3]}\n";
