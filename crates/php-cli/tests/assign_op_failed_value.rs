// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A compound assignment whose value is an undefined variable, when the
//! error handler turns the warning into an exception: php-src goes on with
//! null, stores the result and then throws (`ZEND_ASSIGN_OP` with
//! `zval_undefined_cv()`), dropping the place's own diagnostics and operand
//! type errors, and chaining the exception onto a `DivisionByZeroError`.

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

/// Compiled variables and array elements. Expected output: PHP 8.5.
#[test]
fn variables() {
    assert_eq!(
        run(r#"<?php
set_error_handler(function ($no, $msg) { echo "H: $msg\n"; throw new Exception($msg); });
function t($name, $f) { try { $f(); } catch (Throwable $e) { echo "$name caught: ", $e->getMessage(), "\n"; } }
t('concat', function () { try { $g .= $g; } finally { var_dump($g ?? 'unset'); } });
t('plus', function () { try { $g += $g; } finally { var_dump($g ?? 'unset'); } });
t('concat2', function () { try { $g .= $h; } finally { var_dump($g ?? 'unset'); } });
t('concat3', function () { $h = 'x'; try { $g .= $h; } finally { var_dump($g ?? 'unset'); } });
t('arr', function () { $a = []; try { $a['k'] .= $a['k']; } finally { var_dump($a); } });
t('prop', function () { $o = new stdClass; try { $o->p .= $o->p; } finally { var_dump($o); } });
"#),
        r#"H: Undefined variable $g
string(0) ""
concat caught: Undefined variable $g
H: Undefined variable $g
int(0)
plus caught: Undefined variable $g
H: Undefined variable $h
string(0) ""
concat2 caught: Undefined variable $h
H: Undefined variable $g
string(1) "x"
concat3 caught: Undefined variable $g
H: Undefined array key "k"
array(0) {
}
arr caught: Undefined array key "k"
H: Undefined property: stdClass::$p
object(stdClass)#2 (0) {
}
prop caught: Undefined property: stdClass::$p
"#
    );
}

/// Properties, static and typed properties, results, division, loops.
/// Expected output: PHP 8.5.
#[test]
fn other_places() {
    assert_eq!(
        run(r#"<?php
set_error_handler(function ($no, $msg) { echo "H: $msg\n"; throw new Exception($msg); });
function t($name, $f) { try { $f(); } catch (Throwable $e) { echo "$name caught: ", $e->getMessage(), $e->getPrevious() ? " prev " . $e->getPrevious()->getMessage() : "", "\n"; } }
class S { static $s; static int $i = 1; public int $ti = 1; }
t('prop', function () { $o = new stdClass; try { $o->p .= $g; } finally { var_dump($o); } });
t('prop2', function () { $o = new stdClass; $o->p = 'a'; try { $r = ($o->p .= $g); } finally { var_dump($o, $r ?? 'nr'); } });
t('static', function () { try { S::$s .= $g; } finally { var_dump(S::$s); } });
t('typed', function () { try { S::$i += $g; } finally { var_dump(S::$i); } });
t('typedprop', function () { $o = new S; try { $o->ti -= $g; } finally { var_dump($o->ti); } });
t('result', function () { $x = 'a'; try { $r = ($x .= $g); } finally { var_dump($x, $r ?? 'nr'); } });
t('div', function () { $x = 5; try { $x /= $g; } finally { var_dump($x); } });
t('arrplus', function () { $x = [1]; try { $x += $g; } finally { var_dump($x); } });
t('loop', function () { $x = 0; try { for ($i = 0; $i < 3; $i += $g) { echo "i=$i\n"; } } finally { var_dump($i); } });
"#),
        r#"H: Undefined variable $g
object(stdClass)#3 (1) {
  ["p"]=>
  string(0) ""
}
prop caught: Undefined variable $g
H: Undefined variable $g
object(stdClass)#2 (1) {
  ["p"]=>
  string(1) "a"
}
string(2) "nr"
prop2 caught: Undefined variable $g
H: Undefined variable $g
string(0) ""
static caught: Undefined variable $g
H: Undefined variable $g
int(1)
typed caught: Undefined variable $g
H: Undefined variable $g
int(1)
typedprop caught: Undefined variable $g
H: Undefined variable $g
string(1) "a"
string(2) "nr"
result caught: Undefined variable $g
H: Undefined variable $g
int(5)
div caught: Division by zero prev Undefined variable $g
H: Undefined variable $g
array(1) {
  [0]=>
  int(1)
}
arrplus caught: Undefined variable $g
i=0
H: Undefined variable $g
int(0)
loop caught: Undefined variable $g
"#
    );
}
