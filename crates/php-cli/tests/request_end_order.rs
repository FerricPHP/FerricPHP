// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What runs at the end of a request, in which order (`php_request_shutdown()`):
//! the headers go out, and their callback runs, before the streams still
//! open are closed. And when the object of a user wrapper goes. Expected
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

/// Every object of the wrapper says when it is made and when it goes.
const WRAPPER: &str = r#"<?php
class W {
    public $context;
    static $made = 0;
    public $number;
    function __construct() { $this->number = ++self::$made; echo "new$this->number "; }
    function __destruct() { echo "gone$this->number "; AT_END; }
    function url_stat($path, $flags) { echo 'stat '; RESULT; }
    function stream_open($path, $mode, $options, &$opened) { echo 'open '; RESULT; }
    function dir_opendir($path, $options) { echo 'opendir '; RESULT; }
    function unlink($path) { echo 'unlink '; RESULT; }
    function rename($from, $to) { echo 'rename '; RESULT; }
}
stream_wrapper_register('test', 'W');
set_include_path('test://one:test://two');
function t($what, $f) {
    W::$made = 0;
    echo "$what: ";
    try { $f(); } catch (Throwable $e) {
        for (; $e; $e = $e->getPrevious()) echo 'caught ', $e->getMessage(), ' ';
    }
    unset($e);
    echo "after\n";
}
t('include', function () { @include 'x.php'; });
t('include of a URL', function () { @include 'test://a'; });
t('fopen', function () { @fopen('x.php', 'r', true); });
t('resolve', function () { stream_resolve_include_path('x.php'); });
t('is_file', function () { is_file('test://a'); is_file('test://b'); });
t('unlink', function () { unlink('test://a'); });
t('rename', function () { rename('test://a', 'test://b'); });
t('opendir', function () { @opendir('test://a'); });
"#;

fn wrapper(result: &str, at_end: &str) -> String {
    run(&WRAPPER.replace("RESULT", result).replace("AT_END", at_end))
}

#[test]
fn a_wrapper_object_goes_with_its_operation() {
    assert_eq!(
        wrapper("return false", ""),
        "include: new1 stat gone1 new2 stat gone2 after\n\
         include of a URL: new1 open gone1 after\n\
         fopen: new1 stat gone1 new2 stat gone2 after\n\
         resolve: new1 stat gone1 new2 stat gone2 after\n\
         is_file: new1 stat gone1 new2 stat gone2 after\n\
         unlink: new1 unlink gone1 after\n\
         rename: new1 rename gone1 after\n\
         opendir: new1 opendir gone1 after\n"
    );
}

#[test]
fn a_wrapper_object_goes_with_an_operation_that_throws() {
    let throws = "throw new Exception('it')";
    assert_eq!(
        wrapper(throws, ""),
        "include: new1 stat gone1 caught it after\n\
         include of a URL: new1 open gone1 caught it after\n\
         fopen: new1 stat gone1 caught it after\n\
         resolve: new1 stat gone1 caught it after\n\
         is_file: new1 stat gone1 caught it after\n\
         unlink: new1 unlink gone1 caught it after\n\
         rename: new1 rename gone1 caught it after\n\
         opendir: new1 opendir gone1 caught it after\n"
    );
    // What the destructor throws comes first, the other is its previous.
    assert_eq!(
        wrapper(throws, "throw new Exception('late')"),
        "include: new1 stat gone1 caught late caught it after\n\
         include of a URL: new1 open gone1 caught late caught it after\n\
         fopen: new1 stat gone1 caught late caught it after\n\
         resolve: new1 stat gone1 caught late caught it after\n\
         is_file: new1 stat gone1 caught late caught it after\n\
         unlink: new1 unlink gone1 caught late caught it after\n\
         rename: new1 rename gone1 caught late caught it after\n\
         opendir: new1 opendir gone1 caught late caught it after\n"
    );
}

/// A header callback ending in `end`, a shutdown function that says whether
/// the headers are out, then `script`; without what PHP reports.
fn callback_ends(end: &str, script: &str) -> String {
    run(&format!(
        "<?php ini_set('display_errors', '0'); \
         function note($what) {{ file_put_contents('php://stderr', \"[$what]\"); }} \
         register_shutdown_function(function () {{ note(headers_sent() ? 'sent' : 'not sent'); echo 'late'; }}); \
         header_register_callback(function () {{ note('headers'); {end}; }}); {script}"
    ))
}

/// A fatal error in the header callback ends what sent the headers: its
/// output is lost, no header is out, and what runs later can still write.
#[test]
fn a_fatal_error_of_the_header_callback_drops_the_output_that_sent_them() {
    let fatal = "trigger_error('fatal', E_USER_ERROR)";
    for script in [
        "echo 'body'; note('goes on');",
        "print 'body'; note('goes on');",
        "ob_start(); echo 'body'; ob_end_flush(); note('goes on');",
        "var_dump(1); note('goes on');",
        "?>body<?php note('goes on');",
    ] {
        assert_eq!(
            callback_ends(fatal, script),
            "[headers][not sent]late",
            "{script}"
        );
    }
    // A memory limit unwinds the code instead: what sent the headers is
    // written, then the script ends.
    assert_eq!(
        callback_ends(
            "ini_set('memory_limit', '8M'); $a = []; while (true) $a[] = str_repeat('x', 100000)",
            "echo 'body'; note('goes on');"
        ),
        "[headers]body[sent]late"
    );
    // The callback's own output did send them.
    assert_eq!(
        callback_ends(&format!("echo 'own '; {fatal}"), "echo 'body';"),
        "[headers]own [sent]late"
    );
    // Buffers that are flushed when the request ends, all of them.
    assert_eq!(
        callback_ends(fatal, "ob_start(); echo 'one'; ob_start(); echo 'two';"),
        "[not sent][headers]"
    );
}

/// An exception is thrown where the output was made, which is out by then;
/// where no code runs any more it is a fatal error.
#[test]
fn an_exception_of_the_header_callback_is_thrown_where_the_output_was_made() {
    let throws = "throw new Exception('it')";
    assert_eq!(
        callback_ends(
            throws,
            "try { echo 'body'; note('goes on'); } catch (Exception $e) { note('caught'); }"
        ),
        "[headers]body[caught][sent]late"
    );
    assert_eq!(
        callback_ends(throws, "ob_start(); echo 'one'; ob_start(); echo 'two';"),
        "[not sent][headers]"
    );
    assert_eq!(
        callback_ends(
            throws,
            "set_exception_handler(function () { note('handler'); }); ob_start(); echo 'one';"
        ),
        "[not sent][headers][handler]onelate"
    );
}
