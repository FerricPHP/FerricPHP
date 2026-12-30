// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What runs at the end of a request, in which order (`php_request_shutdown()`):
//! the headers go out, and their callback runs, before the streams still
//! open are closed. Expected
//! output: PHP 8.5.4 and php-src master (8.7.0-dev), which agree.

use std::io::Write;
use std::process::{Command, Stdio};

/// The output of `script`, its standard error in place.
fn run(script: &str) -> String {
    let mut child = Command::new("sh")
        .args(["-c", "exec \"$0\" -n -d memory_limit=1G 2>&1"])
        .arg(std::env::var("PHP_ORACLE").unwrap_or(env!("CARGO_BIN_EXE_php").into()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run php");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(script.as_bytes()).expect("send the script");
    drop(stdin);
    let out = child.wait_with_output().expect("wait for php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Two streams, a constant and a header callback; `note()` says also
/// whether the headers are out. (On standard error: standard output may
/// be flushed later.)
const STREAMS: &str = r#"<?php
class W {
    public $context;
    public $name;
    function stream_open($path, $mode, $options, &$opened) { $this->name = substr($path, -1); return true; }
    function stream_write($data) { return strlen($data); }
    function stream_flush() { note("flush $this->name"); return true; }
    function stream_close() { note("close $this->name " . A_CONSTANT); AT_CLOSE; }
}
class D {
    function __construct(public $name) {}
    function __destruct() { note("gone $this->name"); }
}
function note($what) { file_put_contents('php://stderr', $what . (headers_sent() ? ', ' : ' (before the headers), ')); }
const A_CONSTANT = 'c';
stream_wrapper_register('late', 'W');
$a = fopen('late://1', 'w'); fwrite($a, 'x'); $b = fopen('late://2', 'w');
register_shutdown_function(function () { note('shutdown'); });
"#;

fn at_end(at_close: &str, rest: &str) -> String {
    run(&format!("{}{rest}", STREAMS.replace("AT_CLOSE", at_close)))
}

#[test]
fn the_header_callback_runs_before_the_streams_are_closed() {
    assert_eq!(
        at_end(
            "return",
            "header_register_callback(function () { note('headers'); fwrite($GLOBALS['b'], 'y'); });"
        ),
        "shutdown (before the headers), headers (before the headers), \
         flush 2, close 2 c, flush 1, close 1 c, "
    );
    // One that closes a stream and opens another.
    assert_eq!(
        at_end(
            "return",
            "header_register_callback(function () { note('headers'); fclose($GLOBALS['a']); \
             $GLOBALS['c'] = fopen('late://3', 'w'); });"
        ),
        "shutdown (before the headers), headers (before the headers), \
         flush 1 (before the headers), close 1 c (before the headers), close 3 c, close 2 c, "
    );
    // Without a callback the headers are out all the same.
    assert_eq!(
        at_end("return", ""),
        "shutdown (before the headers), close 2 c, flush 1, close 1 c, "
    );
}

#[test]
fn objects_go_with_the_callback_that_made_them() {
    assert_eq!(
        at_end(
            "$local = new D('local of close')",
            "header_register_callback(function () { note('headers'); $local = new D('local of the callback'); \
             $GLOBALS['kept'] = new D('kept'); });"
        ),
        "shutdown (before the headers), headers (before the headers), \
         gone local of the callback (before the headers), \
         close 2 c, gone local of close, flush 1, close 1 c, gone local of close, "
    );
}

#[test]
fn the_output_layer_is_shut_down_when_the_streams_are_closed() {
    let out = at_end(
        "$done = ob_start(); note($done ? 'buffer' : 'no buffer')",
        "",
    );
    assert!(
        out.contains("Notice: ob_start(): Failed to create buffer in "),
        "{out}"
    );
    assert!(out.contains("no buffer, flush 1, close 1 c, "), "{out}");
    // Too late for a header.
    let out = at_end("header('X-Late: 1')", "");
    assert!(
        out.contains("Warning: Cannot modify header information - headers already sent"),
        "{out}"
    );
}
