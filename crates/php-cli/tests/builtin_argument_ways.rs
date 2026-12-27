// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Builtin calls whose arguments took the old protocol and now go the usual
//! way: `array_map()` of two arrays (references, holes, arrays of different
//! lengths, a throw), integers and booleans at string parameters (and what
//! a TypeError's trace shows of them; with `strict_types` they are errors),
//! parameters skipped by named arguments, and what comes after a builtin
//! method's call (destructors, throws, failed constructors); `array_merge()`
//! with an empty array, URL encoding, `str_repeat()`, and `preg_replace()`
//! references parsed at the first match.
//! Expected output: PHP 8.5.

use std::io::Write;
use std::process::{Command, Stdio};

/// Runs `source` (from standard input) with no php.ini, arguments in traces.
fn run(source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .args(["-d", "zend.exception_ignore_args=0"])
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

#[test]
fn builtin_argument_ways_match_php() {
    assert_eq!(
        run(include_str!("builtin_argument_ways.php")),
        include_str!("builtin_argument_ways.out")
    );
}

/// The caller's `strict_types` keeps the error; a callback's caller is the
/// engine, which is never strict.
#[test]
fn strict_callers_convert_nothing() {
    assert_eq!(
        run(r"<?php
declare(strict_types=1);
for ($i = 0; $i < 2; $i++) {
    foreach ([fn() => htmlspecialchars(12), fn() => hex2bin(41), fn() => strpos('a1', 1), fn() => bin2hex(true)] as $f)
        try { var_dump($f()); } catch (TypeError $e) { echo $e->getMessage(), PHP_EOL; }
    echo implode(',', array_map('hex2bin', [41, 42])), PHP_EOL;
}
"),
        "htmlspecialchars(): Argument #1 ($string) must be of type string, int given
hex2bin(): Argument #1 ($string) must be of type string, int given
strpos(): Argument #2 ($needle) must be of type string, int given
bin2hex(): Argument #1 ($string) must be of type string, true given
A,B
"
        .repeat(2)
    );
}
