// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Builtin functions that take a short way for common arguments:
//! `min()`/`max()` of three or more values compared where they are (no
//! copy; references take the general way), and the frameless loose
//! `in_array()` over arrays holding nulls, booleans, arrays and floats,
//! `compact()` of set variables named by strings, and `round()` with an
//! int precision.
//! Loops repeat the calls so the JIT's rounds run them too.
//! Expected output: PHP 8.5.

use std::io::Write;
use std::process::{Command, Stdio};

/// Runs `source` (read from standard input) with no php.ini, every error
/// shown and none logged.
fn run(source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args([
            "-n",
            "-d",
            "memory_limit=1G",
            "-d",
            "log_errors=0",
            "-d",
            "display_errors=1",
            "-d",
            "error_reporting=-1",
        ])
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
fn min_max_match_php() {
    assert_eq!(
        run(r#####"<?php
$x = 7; $r = &$x; $s = 'abc';
var_dump(max(1, 5, 3), min(1, 5, 3), max(1.5, 2, -1), min('10', 9, '9.5'), max($r, 3, 4), min($r, 8, 9), max('abc', 'abd', 'ab'), max([1, 2], [1, 3], 5), min(null, 0, false), max(true, 2, 1));
var_dump(max([4, 9, 2]), min([4, 9, 2]), max(['a' => 1, 'b' => 3]), max(NAN, 1, 2), max(1, NAN, 2), min(INF, -INF, 0));
function refs(&$a, &$b) { return [max($a, $b, 0), min($a, $b, 100)]; } $p = 3; $q = 50; var_dump(refs($p, $q));
$arr = [3, 1]; var_dump(max(...$arr, ...[7, 2]), min(...[5, 6, 4]));
try { max([]); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { max(5); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { max(); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
var_dump(max(new stdClass, 1, 2) instanceof stdClass, max('1e3', '999', 5));
$t = 0; for ($i = 0; $i < 3000; $i++) { $t += max($i % 7, 3, $i % 5) + min($i, 2, 9); } var_dump($t);
"#####),
        r#####"int(5)
int(1)
int(2)
int(9)
int(7)
int(7)
string(3) "abd"
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(3)
}
NULL
bool(true)
int(9)
int(2)
int(3)
float(NAN)
int(2)
float(-INF)
array(2) {
  [0]=>
  int(50)
  [1]=>
  int(3)
}
int(7)
int(4)
max(): Argument #1 ($value) must contain at least one element
max(): Argument #1 ($value) must be of type array, int given
max() expects at least 1 argument, 0 given

Notice: Object of class stdClass could not be converted to int in Standard input code on line 10

Notice: Object of class stdClass could not be converted to int in Standard input code on line 10
bool(false)
string(3) "1e3"
int(17908)
"#####
    );
}

#[test]
fn loose_in_array_matches_php() {
    assert_eq!(
        run(r#####"<?php
$needles = ['', '0', '1', 'a', 'abc', '1.0', ' 1', '1 ', '1e0', 'null', 'false', 0, 1, -1, 2, PHP_INT_MAX, 9007199254740993];
$hays = [[], [null], [false], [true], [[]], [[1]], [0.0], [1.0], [-1.0], [0.5], [9007199254740992.0], [NAN], [INF], [null, false, [], 1.5], ['x', [1], null], [1, 'a', [2], true]];
foreach ($needles as $n) { $row = ''; foreach ($hays as $h) { $row .= in_array($n, $h) ? '1' : '0'; } echo var_export($n, true), ' ', $row, "\n"; }
$t = 0; for ($i = 0; $i < 3000; $i++) { foreach ($needles as $n) { $t += in_array($n, [null, [], false, 1.0]) ? 1 : 0; } } var_dump($t);
"#####),
        r#####"'' 0110000000000110
'0' 0010001000000100
'1' 0001000100000001
'a' 0001000000000001
'abc' 0001000000000001
'1.0' 0001000100000001
' 1' 0001000100000001
'1 ' 0001000100000001
'1e0' 0001000100000001
'null' 0001000000000001
'false' 0001000000000001
0 0110001000000110
1 0001000100000001
-1 0001000010000001
2 0001000000000001
9223372036854775807 0001000000000001
9007199254740993 0001000000100001
int(27000)
"#####
    );
}

#[test]
fn compact_matches_php() {
    assert_eq!(
        run(r#####"<?php
function f($x) {
    $a = 1; $b = "two"; $c = [3]; $r = &$a; $n = null;
    var_dump(compact('a', 'b', 'c', 'n'));
    var_dump(compact('a', 'a', 'r'));
    var_dump(compact('a', 'missing', 'b'));
    var_dump(compact(['a', ['b']], 'x'));
    var_dump(compact('this'));
    $r = 5;
    $arr = compact('a'); $a = 9; var_dump($arr);
    try { compact(); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
    ${'1'} = 'one'; var_dump(compact('1'));
}
f(42);
class K { public $p = 1; function m() { $q = 2; var_dump(compact('q', 'this')); } }
(new K)->m();
$g = 'glob'; var_dump(compact('g'));
function g() { $t = 0; for ($i = 0; $i < 3000; $i++) { $p = $i; $q = 'q'; $t += count(compact('p', 'q')); $u = compact('p'); $t += $u['p'] === $i ? 1 : 0; } var_dump($t); }
g();
"#####),
        r#####"array(4) {
  ["a"]=>
  int(1)
  ["b"]=>
  string(3) "two"
  ["c"]=>
  array(1) {
    [0]=>
    int(3)
  }
  ["n"]=>
  NULL
}
array(2) {
  ["a"]=>
  int(1)
  ["r"]=>
  int(1)
}

Warning: compact(): Undefined variable $missing in Standard input code on line 6
array(2) {
  ["a"]=>
  int(1)
  ["b"]=>
  string(3) "two"
}
array(3) {
  ["a"]=>
  int(1)
  ["b"]=>
  string(3) "two"
  ["x"]=>
  int(42)
}
array(0) {
}
array(1) {
  ["a"]=>
  int(5)
}
compact() expects at least 1 argument, 0 given
array(1) {
  ["1"]=>
  string(3) "one"
}
array(2) {
  ["q"]=>
  int(2)
  ["this"]=>
  object(K)#1 (1) {
    ["p"]=>
    int(1)
  }
}
array(1) {
  ["g"]=>
  string(4) "glob"
}
int(9000)
"#####
    );
}

#[test]
fn round_with_places_matches_php() {
    assert_eq!(
        run(r#####"<?php
function f() {
    $vals = [3.14159, -2.5, 2.5, 1.955, 5.045, 5.055, 0.285, -0.0, 1e15+0.5, 1e300, -1e-300, INF, -INF, NAN, 0, 7, -15, 1234567, PHP_INT_MAX, PHP_INT_MIN];
    $places = [0, 1, 2, 3, -1, -2, -3, 15, 16, 400, -400, PHP_INT_MAX, PHP_INT_MIN];
    foreach ($vals as $v) {
        $row = [];
        foreach ($places as $p) { $row[] = round($v, $p); }
        echo json_encode($row, JSON_PRESERVE_ZERO_FRACTION|JSON_PARTIAL_OUTPUT_ON_ERROR), "\n";
        var_dump(round($v, 2));
    }
    var_dump(round("3.14159", 2), round(2.5, "1"), round(true, 1), round(1.5, 1.0));
    try { round(1.5, "x"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { round([], 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { round(1.5, null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
f();
function h() { $t = 0.0; for ($i = 0; $i < 3000; $i++) { $t += round($i / 7, 2) + round($i, -1) + round(-$i * 0.005, 1); } var_dump($t); }
h();
"#####),
        r#####"[3.0,3.1,3.14,3.142,0.0,0.0,0.0,3.14159,3.14159,3.14159,0.0,3.14159,0.0]
float(3.14)
[-3.0,-2.5,-2.5,-2.5,-0.0,-0.0,-0.0,-2.5,-2.5,-2.5,0.0,-2.5,0.0]
float(-2.5)
[3.0,2.5,2.5,2.5,0.0,0.0,0.0,2.5,2.5,2.5,0.0,2.5,0.0]
float(2.5)
[2.0,2.0,1.96,1.955,0.0,0.0,0.0,1.955,1.955,1.955,0.0,1.955,0.0]
float(1.96)
[5.0,5.0,5.05,5.045,10.0,0.0,0.0,5.045000000000001,5.045,5.045,0.0,5.045,0.0]
float(5.05)
[5.0,5.1,5.06,5.055,10.0,0.0,0.0,5.055000000000001,5.055,5.055,0.0,5.055,0.0]
float(5.06)
[0.0,0.3,0.29,0.285,0.0,0.0,0.0,0.285,0.285,0.285,0.0,0.285,0.0]
float(0.29)
[-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0]
float(-0)
[1000000000000001.0,1000000000000000.5,1000000000000000.5,1000000000000000.5,1000000000000000.0,1000000000000000.0,1000000000000000.0,1000000000000000.5,1000000000000000.5,1000000000000000.5,0.0,1000000000000000.5,0.0]
float(1000000000000000.5)
[1.0e+300,1.0e+300,1.0e+300,1.0e+300,1.0e+300,1.0e+300,1.0e+300,1.0e+300,1.0e+300,1.0e+300,0.0,1.0e+300,0.0]
float(1.0E+300)
[-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-0.0,-1.0e-300,0.0,-1.0e-300,0.0]
float(-0)
[0,0,0,0,0,0,0,0,0,0,0,0,0]
float(INF)
[0,0,0,0,0,0,0,0,0,0,0,0,0]
float(-INF)
[0,0,0,0,0,0,0,0,0,0,0,0,0]
float(NAN)
[0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0]
float(0)
[7.0,7.0,7.0,7.0,10.0,0.0,0.0,7.0,7.0,7.0,0.0,7.0,0.0]
float(7)
[-15.0,-15.0,-15.0,-15.0,-20.0,-0.0,-0.0,-15.0,-15.0,-15.0,0.0,-15.0,0.0]
float(-15)
[1234567.0,1234567.0,1234567.0,1234567.0,1234570.0,1234600.0,1235000.0,1234567.0,1234567.0,1234567.0,0.0,1234567.0,0.0]
float(1234567)
[9.223372036854776e+18,9.223372036854776e+18,9.223372036854776e+18,9.223372036854776e+18,9.223372036854776e+18,9.223372036854776e+18,9.223372036854776e+18,9.223372036854776e+18,9.223372036854776e+18,9.223372036854776e+18,0.0,9.223372036854776e+18,0.0]
float(9.223372036854776E+18)
[-9.223372036854776e+18,-9.223372036854776e+18,-9.223372036854776e+18,-9.223372036854776e+18,-9.223372036854776e+18,-9.223372036854776e+18,-9.223372036854776e+18,-9.223372036854776e+18,-9.223372036854776e+18,-9.223372036854776e+18,0.0,-9.223372036854776e+18,0.0]
float(-9.223372036854776E+18)
float(3.14)
float(2.5)
float(1)
float(1.5)
round(): Argument #2 ($precision) must be of type int, string given
round(): Argument #1 ($num) must be of type int|float, array given

Deprecated: round(): Passing null to parameter #2 ($precision) of type int is deprecated in Standard input code on line 14
float(5120142.859999997)
"#####
    );
}
