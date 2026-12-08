// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Builtin parameters skipped by named arguments, and builtins that count
//! their arguments themselves: a skipped parameter gets its arginfo
//! default and counts as passed (`zend_handle_undef_args()`), one without
//! a known default cannot be skipped, and Reflection shows the arginfo
//! (required parameters, defaults, types) as php-src's stubs declare it.

use std::io::Write;
use std::process::{Command, Stdio};

/// Runs `source` (from standard input) with no php.ini.
fn run(source: &str) -> String {
    run_with(&[], source)
}

/// [`run`] with more command-line options.
fn run_with(options: &[&str], source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .args(options)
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

/// Reflection of `ReflectionMethod::invoke()`, `DatePeriod`, the CSV
/// functions, `session_set_save_handler()` and `Dom\\TokenList`; an
/// abstract method is refused before the argument count is checked.
/// Expected output: PHP 8.5.
#[test]
fn reflected_arginfo() {
    assert_eq!(
        run(r#"<?php
foreach ([['ReflectionMethod','invoke'],['ReflectionMethod','invokeArgs'],['DatePeriod','__construct'],['SplFileObject','fputcsv'],['Dom\TokenList','add']] as [$c,$m]) {
    $r = new ReflectionMethod($c, $m);
    echo "$c::$m ", $r->getNumberOfRequiredParameters(), "\n";
    foreach ($r->getParameters() as $p) echo "  ", $p, "\n";
}
foreach (['fgetcsv','session_set_save_handler'] as $f) {
    $r = new ReflectionFunction($f);
    echo "$f ", $r->getNumberOfRequiredParameters(), "\n";
    foreach ($r->getParameters() as $p) { echo "  ", $p, $p->isDefaultValueAvailable() ? " " . var_export($p->getDefaultValue(), true) : "", "\n"; }
}
abstract class A { abstract function f(); }
try { (new ReflectionMethod('A', 'f'))->invoke(); } catch (ReflectionException $e) { echo $e->getMessage(), "\n"; }
try { new DatePeriod(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#),
        r#"ReflectionMethod::invoke 1
  Parameter #0 [ <required> ?object $object ]
  Parameter #1 [ <optional> mixed ...$args ]
ReflectionMethod::invokeArgs 2
  Parameter #0 [ <required> ?object $object ]
  Parameter #1 [ <required> array $args ]
DatePeriod::__construct 1
  Parameter #0 [ <required> $start ]
  Parameter #1 [ <optional> $interval = <default> ]
  Parameter #2 [ <optional> $end = <default> ]
  Parameter #3 [ <optional> $options = <default> ]
SplFileObject::fputcsv 1
  Parameter #0 [ <required> array $fields ]
  Parameter #1 [ <optional> string $separator = "," ]
  Parameter #2 [ <optional> string $enclosure = "\"" ]
  Parameter #3 [ <optional> string $escape = "\\" ]
  Parameter #4 [ <optional> string $eol = "\n" ]
Dom\TokenList::add 0
  Parameter #0 [ <optional> string ...$tokens ]
fgetcsv 1
  Parameter #0 [ <required> $stream ]
  Parameter #1 [ <optional> ?int $length = null ] NULL
  Parameter #2 [ <optional> string $separator = "," ] ','
  Parameter #3 [ <optional> string $enclosure = "\"" ] '"'
  Parameter #4 [ <optional> string $escape = "\\" ] '\\'
session_set_save_handler 1
  Parameter #0 [ <required> $open ]
  Parameter #1 [ <optional> $close = <default> ]
  Parameter #2 [ <optional> callable $read = <default> ]
  Parameter #3 [ <optional> callable $write = <default> ]
  Parameter #4 [ <optional> callable $destroy = <default> ]
  Parameter #5 [ <optional> callable $gc = <default> ]
  Parameter #6 [ <optional> ?callable $create_sid = null ] NULL
  Parameter #7 [ <optional> ?callable $validate_sid = null ] NULL
  Parameter #8 [ <optional> ?callable $update_timestamp = null ] NULL
Trying to invoke abstract method A::f()
DatePeriod::__construct() accepts (DateTimeInterface, DateInterval, int [, int]), or (DateTimeInterface, DateInterval, DateTime [, int]), or (string [, int]) as arguments
"#
    );
}

/// Named arguments that skip parameters. Expected output: PHP 8.5.
#[test]
fn skipped_parameters() {
    assert_eq!(
        run(r#"<?php
function t($f) { try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
set_error_handler(function ($no, $msg) { echo "E: $msg\n"; return true; });
$f = fopen('php://memory', 'w+');
t(fn() => fputcsv($f, ['a b'], eol: "\r\n"));
t(fn() => fputcsv($f, ['c']));
rewind($f);
t(fn() => fgetcsv($f, enclosure: "'"));
t(fn() => mt_rand(max: 5));
t(fn() => strtok(token: "a"));
t(fn() => new DatePeriod(interval: new DateInterval('P1D')));
t(fn() => str_pad("a", 4, pad_type: STR_PAD_LEFT));
t(fn() => count(value: [1], mode: 0));
"#),
        r#"int(7)
E: fputcsv(): the $escape parameter must be provided as its default value will change
int(2)
E: fgetcsv(): the $escape parameter must be provided as its default value will change
array(1) {
  [0]=>
  string(5) ""a b""
}
ArgumentCountError: mt_rand(): Argument #1 ($min) must be passed explicitly, because the default value is not known
ArgumentCountError: strtok(): Argument #1 ($string) not passed
ArgumentCountError: DatePeriod::__construct(): Argument #1 ($start) not passed
string(4) "   a"
int(1)
"#
    );
}
