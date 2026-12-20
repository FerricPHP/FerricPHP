// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Builtin functions that take a short way for common arguments:
//! `min()`/`max()` of three or more values compared where they are (no
//! copy; references take the general way), and the frameless loose
//! `in_array()` over arrays holding nulls, booleans, arrays and floats,
//! `compact()` of set variables named by strings, and `round()` with an
//! int precision, `class_exists()` of the name it found last, and
//! `get_class()` read in place, and callbacks with by-reference
//! parameters called like plain ones; `implode()`, `addslashes()`,
//! `nl2br()` and `base64_encode()` written at their size; dumps and
//! `array_push()` of several values.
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

/// The remembered last answer of `class_exists()` follows declarations,
/// aliases and autoloads.
#[test]
fn class_exists_matches_php() {
    assert_eq!(
        run(r#####"<?php
interface I {} trait T {} enum E { case A; } abstract class A {}
class Foo {}
class AVeryLongClassNameThatIsLongerThanThirtyTwoBytes {}
$names = ['Foo', 'foo', '\Foo', '\\\\Foo', 'I', 'T', 'E', 'A', 'Bar', '', 'stdClass', 'STDCLASS', 'AVeryLongClassNameThatIsLongerThanThirtyTwoBytes', 'Closure', 'Traversable'];
for ($r = 0; $r < 3; $r++) {
    foreach ($names as $n) { echo var_export($n, true), ' ', var_export(class_exists($n), true), ' ', var_export(class_exists($n, false), true), "\n"; }
}
function f() {
    $t = 0;
    for ($i = 0; $i < 3000; $i++) {
        $t += class_exists('Foo') ? 1 : 0;
        $t += class_exists('I') ? 1 : 0;
        $t += class_exists('Late', false) ? 100 : 0;
        if ($i == 1500) { eval('class Late {}'); }
        $t += class_exists('Foo', false) ? 1 : 0;
        $t += class_exists('Alias') ? 1000 : 0;
        if ($i == 2000) { class_alias('Foo', 'Alias'); }
    }
    return $t;
}
var_dump(f());
spl_autoload_register(function ($c) { echo "autoload $c\n"; if ($c === 'Auto') { eval('class Auto {}'); } });
for ($i = 0; $i < 3; $i++) { var_dump(class_exists('Auto'), class_exists('Nope'), class_exists('Nope', false)); }
try { class_exists(null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(class_exists(1));
"#####),
        r#####"'Foo' true true
'foo' true true
'\\Foo' true true
'\\\\Foo' false false
'I' false false
'T' false false
'E' true true
'A' true true
'Bar' false false
'' false false
'stdClass' true true
'STDCLASS' true true
'AVeryLongClassNameThatIsLongerThanThirtyTwoBytes' true true
'Closure' true true
'Traversable' false false
'Foo' true true
'foo' true true
'\\Foo' true true
'\\\\Foo' false false
'I' false false
'T' false false
'E' true true
'A' true true
'Bar' false false
'' false false
'stdClass' true true
'STDCLASS' true true
'AVeryLongClassNameThatIsLongerThanThirtyTwoBytes' true true
'Closure' true true
'Traversable' false false
'Foo' true true
'foo' true true
'\\Foo' true true
'\\\\Foo' false false
'I' false false
'T' false false
'E' true true
'A' true true
'Bar' false false
'' false false
'stdClass' true true
'STDCLASS' true true
'AVeryLongClassNameThatIsLongerThanThirtyTwoBytes' true true
'Closure' true true
'Traversable' false false
int(1154900)
autoload Auto
autoload Nope
bool(true)
bool(false)
bool(false)
autoload Nope
bool(true)
bool(false)
bool(false)
autoload Nope
bool(true)
bool(false)
bool(false)

Deprecated: class_exists(): Passing null to parameter #1 ($class) of type string is deprecated in Standard input code on line 25
autoload 1
bool(false)
"#####
    );
}

/// `get_class()` of a temporary runs its destructor before the next op.
#[test]
fn get_class_matches_php() {
    assert_eq!(
        run(r#####"<?php
namespace N { class Foo {} }
namespace {
class D { function __destruct() { echo "destruct\n"; } }
class Bar extends N\Foo { function m() { return get_class($this); } }
function f() {
    $o = new N\Foo; $r = &$o; $b = new Bar;
    var_dump(get_class($o), get_class($r), get_class($b), $b->m(), get_class(new D), get_class(function () {}), get_class(new ArrayObject([])));
    echo get_class(new D), "\n";
    $a = [new Bar]; var_dump(get_class($a[0]));
    foreach ([1, 'x', null, [], 1.5, true] as $v) {
        try { get_class($v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    }
    try { get_class($undef); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    $t = 0; for ($i = 0; $i < 3000; $i++) { $t += strlen(get_class($o)) + strlen(get_class($b)); } var_dump($t);
    $e = enum_exists('E') ? null : 1; var_dump(get_class(new stdClass));
}
f();
}
"#####),
        r#####"destruct
string(5) "N\Foo"
string(5) "N\Foo"
string(3) "Bar"
string(3) "Bar"
string(1) "D"
string(7) "Closure"
string(11) "ArrayObject"
destruct
D
string(3) "Bar"
get_class(): Argument #1 ($object) must be of type object, int given
get_class(): Argument #1 ($object) must be of type object, string given
get_class(): Argument #1 ($object) must be of type object, null given
get_class(): Argument #1 ($object) must be of type object, array given
get_class(): Argument #1 ($object) must be of type object, float given
get_class(): Argument #1 ($object) must be of type object, true given

Warning: Undefined variable $undef in Standard input code on line 14
get_class(): Argument #1 ($object) must be of type object, null given
int(24000)
string(8) "stdClass"
"#####
    );
}

/// Callbacks with by-reference parameters (`array_walk()` closures, named
/// functions, `Closure::fromCallable`) bound to the references passed; a
/// value where a reference is wanted warns as in C.
#[test]
fn by_reference_callbacks_match_php() {
    assert_eq!(
        run(r#####"<?php
class K {
    public $n = 10;
    function run(array $a) { array_walk($a, function (&$v, $k) { $v = $v * $this->n + $k; }); return $a; }
}
function byref_fn(&$v, $k, $p) { $v = "$p$k=$v"; }
function f() {
    $a = [1, 2, 3, 'x' => 4];
    array_walk($a, function (&$v) { $v++; }); var_dump($a);
    array_walk($a, function (&$v, $k, $ud) { $v = [$k, $v, $ud]; }, 'U'); echo json_encode($a), "\n";
    $b = ['a' => 1, 'b' => 2]; array_walk($b, 'byref_fn', '>'); var_dump($b);
    $c = [5, 6]; array_walk($c, Closure::fromCallable('byref_fn'), '#'); var_dump($c);
    var_dump((new K)->run([1, 2, 3]));
    $d = [1, 2]; array_walk($d, static function (int &$v) { $v *= 3; }); var_dump($d);
    $e = [1, 'two']; try { array_walk($e, function (int &$v) { $v *= 3; }); } catch (TypeError $t) { echo $t->getMessage(), "\n"; } var_dump($e);
    $g = [1, 2]; $copy = $g; array_walk($g, function (&$v) { $v = 0; }); var_dump($g, $copy);
    $h = [[1, 2], [3, [4]]]; array_walk_recursive($h, function (&$v, $k) { $v = $v * 100 + $k; }); echo json_encode($h), "\n";
    $i = [1, 2]; array_walk($i, function (&$v, &$k) { $v = $k; }); var_dump($i);
    $j = [3, 1, 2]; usort($j, function (&$x, &$y) { return $x <=> $y; }); var_dump($j);
    var_dump(array_map(function (&$v) { return $v * 2; }, [1, 2]));
    $m = [1, 2, 3]; $r = &$m[1]; array_walk($m, function (&$v) { $v = -$v; }); var_dump($m, $r);
    $keep = []; $n = [1, 2]; array_walk($n, function (&$v) use (&$keep) { $keep[] = &$v; }); $keep[0] = 'changed'; var_dump($n);
    $o = [1, 2, 3]; array_walk($o, function (&$v, $k) use (&$o) { if ($k == 0) { $o[] = 9; } $v += 10; }); var_dump($o);
    $t = 0; $big = range(1, 50);
    for ($it = 0; $it < 200; $it++) { $w = $big; array_walk($w, function (&$v, $k) { $v = $v * 2 + $k; }); $t += $w[49]; }
    var_dump($t);
}
f();
"#####),
        r#####"array(4) {
  [0]=>
  int(2)
  [1]=>
  int(3)
  [2]=>
  int(4)
  ["x"]=>
  int(5)
}
{"0":[0,2,"U"],"1":[1,3,"U"],"2":[2,4,"U"],"x":["x",5,"U"]}
array(2) {
  ["a"]=>
  string(4) ">a=1"
  ["b"]=>
  string(4) ">b=2"
}
array(2) {
  [0]=>
  string(4) "#0=5"
  [1]=>
  string(4) "#1=6"
}
array(3) {
  [0]=>
  int(10)
  [1]=>
  int(21)
  [2]=>
  int(32)
}
array(2) {
  [0]=>
  int(3)
  [1]=>
  int(6)
}
{closure:f():15}(): Argument #1 ($v) must be of type int, string given
array(2) {
  [0]=>
  int(3)
  [1]=>
  string(3) "two"
}
array(2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
[[100,201],[300,[400]]]

Warning: {closure:f():18}(): Argument #2 ($k) must be passed by reference, value given in Standard input code on line 18

Warning: {closure:f():18}(): Argument #2 ($k) must be passed by reference, value given in Standard input code on line 18
array(2) {
  [0]=>
  int(0)
  [1]=>
  int(1)
}

Warning: {closure:f():19}(): Argument #1 ($x) must be passed by reference, value given in Standard input code on line 19

Warning: {closure:f():19}(): Argument #2 ($y) must be passed by reference, value given in Standard input code on line 19

Warning: {closure:f():19}(): Argument #1 ($x) must be passed by reference, value given in Standard input code on line 19

Warning: {closure:f():19}(): Argument #2 ($y) must be passed by reference, value given in Standard input code on line 19

Warning: {closure:f():19}(): Argument #1 ($x) must be passed by reference, value given in Standard input code on line 19

Warning: {closure:f():19}(): Argument #2 ($y) must be passed by reference, value given in Standard input code on line 19
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}

Warning: {closure:f():20}(): Argument #1 ($v) must be passed by reference, value given in Standard input code on line 20

Warning: {closure:f():20}(): Argument #1 ($v) must be passed by reference, value given in Standard input code on line 20
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(4)
}
array(3) {
  [0]=>
  int(-1)
  [1]=>
  &int(-2)
  [2]=>
  int(-3)
}
int(-2)
array(2) {
  [0]=>
  &string(7) "changed"
  [1]=>
  &int(2)
}
array(4) {
  [0]=>
  int(11)
  [1]=>
  int(12)
  [2]=>
  int(13)
  [3]=>
  int(19)
}
int(29800)
"#####
    );
}

/// `implode()` of ints written in place, `addslashes()` and `nl2br()`
/// built at their size, `base64_encode()` six bytes at a time.
#[test]
fn string_builders_match_php() {
    assert_eq!(
        run(r#####"<?php
function f() {
    $ints = [0, 1, -1, 9, 10, 99, 100, -100, 12345, PHP_INT_MAX, PHP_INT_MIN, 7];
    foreach ([',', '', ', ', "\0", 'é', "\xff"] as $g) { $r = implode($g, $ints); var_dump(bin2hex($r), strlen($r), mb_check_encoding($r, 'UTF-8')); }
    var_dump(implode([1, 2, 3]), implode(',', [5]), implode(',', ['k' => 3, 4]), implode(',', [1, 'a', 2.5, true, null]), implode('-', [-5, -50]));
    foreach (["O'Re\"il", "no quotes", "a\\b", "x\0y", "", "'''", str_repeat("ab'", 40)] as $s) { var_dump(addslashes($s)); }
    foreach (["a\nb\nc", "a\r\nb", "\n\r", "\r\r\n\n", "none", "", "end\n", str_repeat("l\r\n", 30)] as $s) { echo json_encode(nl2br($s)), ' ', json_encode(nl2br($s, false)), "\n"; }
    for ($n = 0; $n <= 40; $n++) { $s = substr(str_repeat("\x00\xff\x10abc\x80xyz", 8), $n % 7, $n); echo base64_encode($s), ' ', base64_decode(base64_encode($s)) === $s ? 'ok' : 'BAD', "\n"; }
    $t = 0; for ($i = 0; $i < 3000; $i++) { $t += strlen(implode(',', [$i, -$i, $i * 1000])) + strlen(addslashes("it's $i")) + strlen(nl2br("a\n$i")) + strlen(base64_encode("value $i!")); } var_dump($t);
}
f();
"#####),
        r#####"string(144) "302c312c2d312c392c31302c39392c3130302c2d3130302c31323334352c393232333337323033363835343737353830372c2d393232333337323033363835343737353830382c37"
int(72)
bool(true)
string(122) "30312d3139313039393130302d3130303132333435393232333337323033363835343737353830372d3932323333373230333638353437373538303837"
int(61)
bool(true)
string(166) "302c20312c202d312c20392c2031302c2039392c203130302c202d3130302c2031323334352c20393232333337323033363835343737353830372c202d393232333337323033363835343737353830382c2037"
int(83)
bool(true)
string(144) "300031002d31003900313000393900313030002d3130300031323334350039323233333732303336383534373735383037002d393232333337323033363835343737353830380037"
int(72)
bool(true)
string(166) "30c3a931c3a92d31c3a939c3a93130c3a93939c3a9313030c3a92d313030c3a93132333435c3a939323233333732303336383534373735383037c3a92d39323233333732303336383534373735383038c3a937"
int(83)
bool(true)
string(144) "30ff31ff2d31ff39ff3130ff3939ff313030ff2d313030ff3132333435ff39323233333732303336383534373735383037ff2d39323233333732303336383534373735383038ff37"
int(72)
bool(false)
string(3) "123"
string(1) "5"
string(3) "3,4"
string(10) "1,a,2.5,1,"
string(6) "-5--50"
string(9) "O\'Re\"il"
string(9) "no quotes"
string(4) "a\\b"
string(4) "x\0y"
string(0) ""
string(6) "\'\'\'"
string(160) "ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'ab\'"
"a<br \/>\nb<br \/>\nc" "a<br>\nb<br>\nc"
"a<br \/>\r\nb" "a<br>\r\nb"
"<br \/>\n\r" "<br>\n\r"
"<br \/>\r<br \/>\r\n<br \/>\n" "<br>\r<br>\r\n<br>\n"
"none" "none"
"" ""
"end<br \/>\n" "end<br>\n"
"l<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\nl<br \/>\r\n" "l<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\nl<br>\r\n"
 ok
/w== ok
EGE= ok
YWJj ok
YmOAeA== ok
Y4B4eXo= ok
gHh5egD/ ok
AP8QYWJjgA== ok
/xBhYmOAeHk= ok
EGFiY4B4eXoA ok
YWJjgHh5egD/EA== ok
YmOAeHl6AP8QYWI= ok
Y4B4eXoA/xBhYmOA ok
gHh5egD/EGFiY4B4eQ== ok
AP8QYWJjgHh5egD/EGE= ok
/xBhYmOAeHl6AP8QYWJj ok
EGFiY4B4eXoA/xBhYmOAeA== ok
YWJjgHh5egD/EGFiY4B4eXo= ok
YmOAeHl6AP8QYWJjgHh5egD/ ok
Y4B4eXoA/xBhYmOAeHl6AP8QYQ== ok
gHh5egD/EGFiY4B4eXoA/xBhYmM= ok
AP8QYWJjgHh5egD/EGFiY4B4eXoA ok
/xBhYmOAeHl6AP8QYWJjgHh5egD/EA== ok
EGFiY4B4eXoA/xBhYmOAeHl6AP8QYWI= ok
YWJjgHh5egD/EGFiY4B4eXoA/xBhYmOA ok
YmOAeHl6AP8QYWJjgHh5egD/EGFiY4B4eQ== ok
Y4B4eXoA/xBhYmOAeHl6AP8QYWJjgHh5egA= ok
gHh5egD/EGFiY4B4eXoA/xBhYmOAeHl6AP8Q ok
AP8QYWJjgHh5egD/EGFiY4B4eXoA/xBhYmOAeA== ok
/xBhYmOAeHl6AP8QYWJjgHh5egD/EGFiY4B4eXo= ok
EGFiY4B4eXoA/xBhYmOAeHl6AP8QYWJjgHh5egD/ ok
YWJjgHh5egD/EGFiY4B4eXoA/xBhYmOAeHl6AP8QYQ== ok
YmOAeHl6AP8QYWJjgHh5egD/EGFiY4B4eXoA/xBhYmM= ok
Y4B4eXoA/xBhYmOAeHl6AP8QYWJjgHh5egD/EGFiY4B4 ok
gHh5egD/EGFiY4B4eXoA/xBhYmOAeHl6AP8QYWJjgHh5eg== ok
AP8QYWJjgHh5egD/EGFiY4B4eXoA/xBhYmOAeHl6AP8QYWI= ok
/xBhYmOAeHl6AP8QYWJjgHh5egD/EGFiY4B4eXoA/xBhYmOA ok
EGFiY4B4eXoA/xBhYmOAeHl6AP8QYWJjgHh5egD/EGFiY4B4eQ== ok
YWJjgHh5egD/EGFiY4B4eXoA/xBhYmOAeHl6AP8QYWJjgHh5egA= ok
YmOAeHl6AP8QYWJjgHh5egD/EGFiY4B4eXoA/xBhYmOAeHl6AP8Q ok
Y4B4eXoA/xBhYmOAeHl6AP8QYWJjgHh5egD/EGFiY4B4eXoA/xBhYg== ok
int(162046)
"#####
    );
}

/// `print_r()`/`var_dump()` write numbers without a string per number;
/// `array_push()` of several plain values moves them in.
#[test]
fn dumps_and_array_push_match_php() {
    assert_eq!(
        run(r#####"<?php
class P { public $a = 1; protected $b = [2, 'x' => null]; private $c = 3.5; public $d = PHP_INT_MIN; }
function f() {
    $h = ["k1" => 1, "k2" => "two", "k3" => [1, 2, [-7 => true, 0 => false]], 7 => 7, -3 => null, PHP_INT_MAX => 1.0, '' => ''];
    echo print_r($h, true), print_r(new P, true), print_r(42, true), "|", print_r("s", true), "|", print_r(-0.0, true), "|", print_r(false, true), "|\n";
    print_r($h); echo "\n"; var_dump($h, new P, PHP_INT_MIN, "", 1.5, [], [[]]);
    $big = range(-5, 300); $s = print_r($big, true); var_dump(strlen($s), md5($s));
    ob_start(); var_dump($big); $v = ob_get_clean(); var_dump(strlen($v), md5($v));
    $c = []; var_dump(array_push($c, 1, 2, 3), $c);
    $c = [5 => 'a']; var_dump(array_push($c, 'b', ['n'], null), $c);
    $c = [PHP_INT_MAX - 2 => 0]; var_dump(array_push($c, 1)); try { array_push($c, 2, 3); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } var_dump(count($c));
    $c = [1]; var_dump(array_push($c, $c, $c), $c);
    $c = [1]; $r = 5; var_dump(array_push($c, $r, $r)); $r = 6; var_dump($c);
    $c = [1]; $alias = &$c; array_push($c, 2, 3); var_dump($alias);
    $c = [1]; $copy = $c; array_push($copy, 2, 3); var_dump($c, $copy);
    $c = 'str'; try { array_push($c, 1, 2); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    $t = 0; for ($i = 0; $i < 3000; $i++) { $c = [$i]; $t += array_push($c, $i, 'x', [$i]) + strlen(print_r($c, true)); } var_dump($t);
}
f();
"#####),
        r#####"Array
(
    [k1] => 1
    [k2] => two
    [k3] => Array
        (
            [0] => 1
            [1] => 2
            [2] => Array
                (
                    [-7] => 1
                    [0] => 
                )

        )

    [7] => 7
    [-3] => 
    [9223372036854775807] => 1
    [] => 
)
P Object
(
    [a] => 1
    [b:protected] => Array
        (
            [0] => 2
            [x] => 
        )

    [c:P:private] => 3.5
    [d] => -9223372036854775808
)
42|s|-0||
Array
(
    [k1] => 1
    [k2] => two
    [k3] => Array
        (
            [0] => 1
            [1] => 2
            [2] => Array
                (
                    [-7] => 1
                    [0] => 
                )

        )

    [7] => 7
    [-3] => 
    [9223372036854775807] => 1
    [] => 
)

array(7) {
  ["k1"]=>
  int(1)
  ["k2"]=>
  string(3) "two"
  ["k3"]=>
  array(3) {
    [0]=>
    int(1)
    [1]=>
    int(2)
    [2]=>
    array(2) {
      [-7]=>
      bool(true)
      [0]=>
      bool(false)
    }
  }
  [7]=>
  int(7)
  [-3]=>
  NULL
  [9223372036854775807]=>
  float(1)
  [""]=>
  string(0) ""
}
object(P)#1 (4) {
  ["a"]=>
  int(1)
  ["b":protected]=>
  array(2) {
    [0]=>
    int(2)
    ["x"]=>
    NULL
  }
  ["c":"P":private]=>
  float(3.5)
  ["d"]=>
  int(-9223372036854775808)
}
int(-9223372036854775808)
string(0) ""
float(1.5)
array(0) {
}
array(1) {
  [0]=>
  array(0) {
  }
}
int(4987)
string(32) "8b4ca2614d0438713afff19194ce5515"
int(6216)
string(32) "c39d05aa71ad97f734a4767d848f3f38"
int(3)
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
int(4)
array(4) {
  [5]=>
  string(1) "a"
  [6]=>
  string(1) "b"
  [7]=>
  array(1) {
    [0]=>
    string(1) "n"
  }
  [8]=>
  NULL
}
int(2)
Error: Cannot add element to the array as the next element is already occupied
int(3)
int(3)
array(3) {
  [0]=>
  int(1)
  [1]=>
  array(1) {
    [0]=>
    int(1)
  }
  [2]=>
  array(1) {
    [0]=>
    int(1)
  }
}
int(3)
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(5)
  [2]=>
  int(5)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(1) {
  [0]=>
  int(1)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array_push(): Argument #1 ($array) must be of type array, string given
int(359670)
"#####
    );
}

/// `<=>` of two ints or two floats without the generic comparison (NaN,
/// signed zeros, infinities), the other operand pairs as before.
#[test]
fn spaceship_matches_php() {
    assert_eq!(
        run(r#####"<?php
function f() {
    $vals = [0, 1, -1, PHP_INT_MAX, PHP_INT_MIN, 0.0, -0.0, 1.5, -1.5, NAN, INF, -INF, 1e308, "1", "abc", "", null, true, false, [], [1], 2.0];
    foreach ($vals as $x) { $row = ''; foreach ($vals as $y) { $row .= ($x <=> $y) + 1; } echo $row, "\n"; }
    $a = 5; var_dump($a <=> 3, 3 <=> $a, $a <=> $a, $a + 1 <=> $a * 2, NAN <=> NAN, $a <=> 5.0, 0.1 + 0.2 <=> 0.3);
    $u = [3, 1.5, -2, 10, 7, 1.5, PHP_INT_MIN, 0]; usort($u, fn($p, $q) => $p <=> $q); echo json_encode($u), "\n";
    usort($u, function ($p, $q) { return $q <=> $p; }); echo json_encode($u), "\n";
    try { var_dump($undef <=> 1); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    $t = 0; for ($i = 0; $i < 5000; $i++) { $t += ($i <=> 2500) + ($i * 0.5 <=> 1000.25) * 3; } var_dump($t);
}
f();
"#####),
        r#####"1020211022020002101000
2120222022020102212000
0010200022020002212000
2221222222020202212002
0000100002020002212000
1020211022020002101000
1020211022020002101000
2220222122020202212000
0000200012020002212000
2222222222222222212002
2222222222122202212002
0000000002010002212000
2222222222021202212002
2120222022020102212000
2222222222222212212002
0000000002000001101000
1000011000000001101100
2111122111111112212211
1000011000000001101100
2222222222222222101102
2222222222222222212212
2220222222020202212001
int(1)
int(-1)
int(0)
int(-1)
int(1)
int(0)
int(1)
[-9223372036854775808,-2,0,1.5,1.5,3,7,10]
[10,7,3,1.5,1.5,0,-2,-9223372036854775808]

Warning: Undefined variable $undef in Standard input code on line 8
int(-1)
int(2993)
"#####
    );
}

/// `min()`/`max()` over int, float, string, NAN and mixed sets, the variadic form keeping the first of equal values.
#[test]
fn min_max_ties_match_php() {
    assert_eq!(
        run(r#####"<?php
function f() {
    $sets = [[1, 5, 3], [5, 5], [-1, -1, -2], [PHP_INT_MIN, PHP_INT_MAX, 0], [3, 3.0], [3.0, 3], [2, "10"], ["10", 2], [1, 2.5, 2], [1, NAN], [NAN, 1], [1, null], [0, false], [1, true], [[1], 2], [7, 7, 7, 7, 7, 8, 1, 9, -9]];
    foreach ($sets as $s) { var_dump(max(...$s), min(...$s)); }
    $a = 4; $b = 9; $r = &$a; var_dump(max($a, $b), min($r, $b), max($a, 1), min(2, 3));
    try { max(1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump(max([3, 8, 1]), min([3, 8, 1]));
    $t = 0; for ($i = 0; $i < 4000; $i++) { $t += max($i, 2000, $i % 7) - min($i, 1000) + max(-$i, -5); } var_dump($t);
}
f();
"#####),
        r#####"int(5)
int(1)
int(5)
int(5)
int(-1)
int(-2)
int(9223372036854775807)
int(-9223372036854775808)
int(3)
int(3)
float(3)
float(3)
string(2) "10"
int(2)
string(2) "10"
int(2)
float(2.5)
int(1)
int(1)
int(1)
float(NAN)
float(NAN)
int(1)
NULL
int(0)
int(0)
int(1)
int(1)
array(1) {
  [0]=>
  int(1)
}
int(2)
int(9)
int(-9)
int(9)
int(4)
int(4)
int(2)
max(): Argument #1 ($value) must be of type array, int given
int(8)
int(1)
int(6479515)
"#####
    );
}

/// The two-argument frameless form of `min()`/`max()` (ties give the second value) against every other way of calling them (the first).
#[test]
fn min_max_call_forms_match_php() {
    assert_eq!(
        run(r#####"<?php
namespace N { function t() { var_dump(min(3, 3.0), \min(3, 3.0), max(0, false)); } }
namespace {
var_dump(min(3, 3.0), max(3, 3.0), min(0, false), max(1, true), min(...[3, 3.0]), call_user_func('min', 3, 3.0), call_user_func_array('max', [1, true]));
$f = 'min'; var_dump($f(3, 3.0)); var_dump(array_map('min', [3], [3.0]));
N\t();
}
"#####),
        r#####"float(3)
int(3)
bool(false)
int(1)
int(3)
int(3)
int(1)
int(3)
array(1) {
  [0]=>
  int(3)
}
float(3)
float(3)
int(0)
"#####
    );
}

/// A frameless call that is an argument of a callee unknown at compile time (a namespaced or dynamic call, a method): compiled to the frameless form as C does, its result sent as a value (a by-reference parameter throws) or, through `ZEND_JMP_FRAMELESS`, as a variable (a notice).
#[test]
fn frameless_calls_as_unknown_callee_args_match_php() {
    assert_eq!(
        run(r#####"<?php
namespace N {
    function h(&$x) { var_dump($x); }
    function t($a) {
        var_dump(min($a, 3.0), \min($a, 3.0), max($a, 3.0), \max(0, false), min($a, 3.0, 5));
        echo strlen(min("ab", "abc")), " ", \strlen(\max("ab", "abc")), "\n";
        $f = 'N\h';
        try { $f(min($a, 3.0)); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
        try { h(min($a, 3.0)); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
        var_dump(in_array($a, [1, 2, 3]), \str_contains("abc", "b"), \substr("abcdef", 1, 2));
        var_dump(array_map(fn($x) => max($x, 3.0), [3, 4]));
    }
    t(3);
}
namespace M {
    function min($a, $b) { return "M\\min"; }
    function t($a) { var_dump(min($a, 3.0), \min($a, 3.0)); }
    t(3);
}
namespace {
    function g($x) { var_dump($x); }
    function h2(&$x) { var_dump($x); }
    $a = 3; $g = 'g'; $g(min($a, 3.0)); $g(max($a, 3.0));
    $h = 'h2';
    try { $h(min($a, 3.0)); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { $h(strlen("x")); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    $o = new class { function m($x) { var_dump($x); } function r(&$x) { var_dump($x); } };
    $o->m(min($a, 3.0)); $m = 'm'; $o->$m(max($a, 3.0));
    try { $o->r(min($a, 3.0)); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    echo strlen(min("ab", "abc")), "\n";
    var_dump(min(...[3, 3.0]), call_user_func('min', 3, 3.0), call_user_func_array('max', [1, true]), array_map('min', [3], [3.0]));
}
"#####),
        r#####"float(3)
float(3)
int(3)
int(0)
int(3)
2 3

Notice: Only variables should be passed by reference in Standard input code on line 8
float(3)

Notice: Only variables should be passed by reference in Standard input code on line 9
float(3)
bool(true)
bool(true)
string(2) "bc"
array(2) {
  [0]=>
  int(3)
  [1]=>
  int(4)
}
string(5) "M\min"
float(3)
float(3)
int(3)
Error: h2(): Argument #1 ($x) could not be passed by reference
Error: h2(): Argument #1 ($x) could not be passed by reference
float(3)
int(3)
Error: class@anonymous(): Argument #1 ($x) could not be passed by reference
2
int(3)
int(3)
int(1)
array(1) {
  [0]=>
  int(3)
}
"#####
    );
}

/// The by-reference error and warning name an anonymous class's method as C does, cut at the NUL byte of the class name.
#[test]
fn by_ref_messages_of_anonymous_methods_match_php() {
    assert_eq!(
        run(r#####"<?php
$o = new class { function r(&$x) { var_dump($x); } static function s(&$x) {} };
try { $o->r(1); } catch (Error $e) { echo bin2hex($e->getMessage()), "\n"; }
$c = get_class($o);
try { $c::s(1); } catch (Error $e) { echo bin2hex($e->getMessage()), "\n"; }
call_user_func([$o, 'r'], 1);
call_user_func_array([$o, 'r'], [2]);
try { $o->zz(); } catch (Error $e) { echo bin2hex($e->getMessage()), "\n"; }
"#####),
        r#####"636c61737340616e6f6e796d6f757328293a20417267756d656e74202331202824782920636f756c64206e6f7420626520706173736564206279207265666572656e6365
636c61737340616e6f6e796d6f757328293a20417267756d656e74202331202824782920636f756c64206e6f7420626520706173736564206279207265666572656e6365

Warning: class@anonymous::r(): Argument #1 ($x) must be passed by reference, value given in Standard input code on line 6
int(1)

Warning: class@anonymous::r(): Argument #1 ($x) must be passed by reference, value given in Standard input code on line 7
int(2)
43616c6c20746f20756e646566696e6564206d6574686f6420636c61737340616e6f6e796d6f75733a3a7a7a2829
"#####
    );
}

/// A frameless function's call written through: no frameless form for a
/// reference assignment (`$x = &min(...)`, a notice at run time), the
/// frameless form for `return` and `yield` by reference (as C compiles them).
#[test]
fn frameless_calls_in_write_context_match_php() {
    assert_eq!(
        run(r#####"<?php
namespace N {
    function t($a) {
        $x = &min($a, 3.0); var_dump($x);
        $y = &\max($a, 3.0); var_dump($y);
        foreach (array_slice([1, 2], 0) as &$v) { $v++; } unset($v);
        [&$p] = array_values([7]); var_dump($p);
    }
    function &rn($a) { return min($a, 3.0); }
    function &gn($a) { yield max($a, 3.0); yield \min($a, 3.0); }
    t(3);
    $w = &rn(3); var_dump($w);
    foreach (gn(3) as &$v) { var_dump($v); }
}
namespace {
    function &r($a) { return min($a, 3.0); }
    function t2($a) {
        $x = &min($a, 3.0); var_dump($x);
        $z = &in_array($a, [1, 3]); var_dump($z);
        $w = &r($a); var_dump($w);
        $g = 'printf'; $g("%s\n", max($a, 3.0));
    }
    function &g2($a) { yield min($a, 3.0); }
    t2(3);
    foreach (g2(3) as &$v) { var_dump($v); }
    $o = new stdClass; $a = 3; $o->p = &max($a, 3.0); var_dump($o->p);
}
"#####),
        r#####"
Notice: Only variables should be assigned by reference in Standard input code on line 4
int(3)

Notice: Only variables should be assigned by reference in Standard input code on line 5
int(3)

Notice: Attempting to set reference to non referenceable value in Standard input code on line 7
int(7)

Notice: Only variable references should be returned by reference in Standard input code on line 9
float(3)

Notice: Only variable references should be yielded by reference in Standard input code on line 10
int(3)

Notice: Only variable references should be yielded by reference in Standard input code on line 10
float(3)

Notice: Only variables should be assigned by reference in Standard input code on line 18
int(3)

Notice: Only variables should be assigned by reference in Standard input code on line 19
bool(true)

Notice: Only variable references should be returned by reference in Standard input code on line 16
float(3)
3

Notice: Only variable references should be yielded by reference in Standard input code on line 23
float(3)

Notice: Only variables should be assigned by reference in Standard input code on line 26
int(3)
"#####
    );
}

/// `foreach` over SPL's array iterators (own arrays, wrapped objects, by
/// reference, changed while iterated, subclasses, `IteratorAggregate`s
/// returning SPL, generator and DOM iterators): the one-borrow step and the
/// SPL hook that skips the foreign-iterator check behave as before.
#[test]
fn spl_array_iteration_matches_php() {
    assert_eq!(
        run(r#####"<?php
function show($it) { $o = []; foreach ($it as $k => $v) { $o[] = "$k=" . json_encode($v); } echo implode(',', $o), "\n"; }
$ai = new ArrayIterator(['a' => 1, 'b' => [2], 3, null]);
show($ai); show($ai);
foreach ($ai as $v) { foreach ($ai as $w) {} } var_dump($ai->valid(), $ai->key());
$ai2 = new ArrayIterator([1, 2, 3]);
foreach ($ai2 as &$r) { $r *= 10; } unset($r); show($ai2);
foreach ($ai2 as $k => $v) { if ($k == 0) { $ai2[5] = 99; unset($ai2[1]); } echo "$k:$v "; } echo "\n";
$ao = new ArrayObject(['x' => 1, 'y' => 2]); show($ao);
foreach ($ao as $k => &$v) { $v = "$k!"; } unset($v); show($ao);
class P { public $p1 = 1; protected $p2 = 2; private $p3 = 3; public $p4 = [4]; }
$w = new ArrayObject(new P); show($w); show($w->getIterator());
$wi = new ArrayIterator(new P); show($wi);
$self = new ArrayObject([], ArrayObject::STD_PROP_LIST); $self->dyn = 5; show($self);
$ap = new ArrayObject(['q' => 1], ArrayObject::ARRAY_AS_PROPS); show($ap);
$nested = new ArrayObject(new ArrayObject(['n' => 7])); show($nested);
class MyIt extends ArrayIterator { function current(): mixed { return parent::current() * 2; } }
show(new MyIt([1, 2]));
class MyIt2 extends ArrayIterator {} show(new MyIt2(['z' => 1]));
class MyAo extends ArrayObject {} show(new MyAo([5, 6]));
class MyAo2 extends ArrayObject { function getIterator(): Iterator { return new ArrayIterator([9]); } } show(new MyAo2([5, 6]));
$aoc = new ArrayObject([1, 2], 0, 'MyIt'); show($aoc);
class Agg implements IteratorAggregate { function getIterator(): Iterator { return new ArrayIterator(['g' => 1, 'h' => 2]); } }
show(new Agg); foreach (new Agg as $v) { foreach (new Agg as $u) { echo $v, $u, ' '; } } echo "\n";
class AggGen implements IteratorAggregate { function getIterator(): Generator { yield 'k' => 'gen'; } } show(new AggGen);
$d = new DOMDocument; $d->loadXML('<r><a>1</a><b>2</b></r>');
class AggDom implements IteratorAggregate { function __construct(private $l) {} function getIterator(): Traversable { return $this->l; } }
foreach (new AggDom($d->documentElement->childNodes) as $k => $n) { echo $k, $n->nodeName, ' '; } echo "\n";
show(new IteratorIterator(new ArrayIterator([1, 2])));
show(new LimitIterator(new ArrayIterator(range(1, 6)), 2, 2));
$e = new ArrayIterator([]); show($e); foreach ($e as $v) { echo "never"; }
$ai3 = new ArrayIterator([1, 2, 3]); $ai3->seek(1); foreach ($ai3 as $v) { echo $v; } echo "\n";
$t = 0; $big = new ArrayIterator(range(1, 2000)); for ($i = 0; $i < 3; $i++) { foreach ($big as $k => $v) { $t += $k * $v; } } var_dump($t);
var_dump(iterator_to_array(new ArrayIterator(['a' => 1, 2])), iterator_count(new ArrayObject([1, 2, 3])));
try { foreach (new ArrayIterator(1) as $v) {} } catch (TypeError $x) { echo get_class($x), ': ', $x->getMessage(), "\n"; }
"#####),
        r#####"a=1,b=[2],0=3,1=null
a=1,b=[2],0=3,1=null
bool(false)
NULL
0=10,1=20,2=30
0:10 2:30 5:99 
x=1,y=2
x="x!",y="y!"

Deprecated: ArrayObject::__construct(): Using an object as a backing array for ArrayObject is deprecated, as it allows violating class constraints and invariants in Standard input code on line 12
p1=1,p4=[4]
p1=1,p4=[4]

Deprecated: ArrayIterator::__construct(): Using an object as a backing array for ArrayIterator is deprecated, as it allows violating class constraints and invariants in Standard input code on line 13
p1=1,p4=[4]

Deprecated: Creation of dynamic property ArrayObject::$dyn is deprecated in Standard input code on line 14

q=1

Deprecated: ArrayObject::__construct(): Using an object as a backing array for ArrayObject is deprecated, as it allows violating class constraints and invariants in Standard input code on line 16
n=7
0=2,1=4
z=1
0=5,1=6
0=9
0=2,1=4
g=1,h=2
11 12 21 22 
k="gen"
0a 1b 
0=1,1=2
2=3,3=4

123
int(7999998000)
array(2) {
  ["a"]=>
  int(1)
  [0]=>
  int(2)
}
int(3)
TypeError: ArrayIterator::__construct(): Argument #1 ($array) must be of type array, int given
"#####
    );
}

/// `array_search()` of an integer (in place among integers, generically as
/// soon as anything else is met: strings, floats, bools, null, holes,
/// references) and `substr_count()` of short and long subjects.
#[test]
fn array_search_and_substr_count_match_php() {
    assert_eq!(
        run(r#####"<?php
function f() {
    $sets = [[1, 2, 3], [], [3], ['a' => 1, 'b' => 3, 'c' => 3], [1, '3', 3], [1, 3.0, 3], [1, true, 3], [null, 0, 3], ['3x', 3],
             [PHP_INT_MAX, -1, 0], [0 => 5, 7 => 3, -2 => 3]];
    foreach ($sets as $s) { var_dump(array_search(3, $s), array_search(0, $s), array_search(-1, $s), array_search(3, $s, true)); }
    $h = [1, 2, 3, 4]; unset($h[0], $h[2]); var_dump(array_search(4, $h), array_search(3, $h), array_search(2, $h));
    $x = 3; $r = [1, &$x, 3]; var_dump(array_search(3, $r));
    $big = range(0, 99); unset($big[50]); var_dump(array_search(99, $big), array_search(50, $big));
    foreach (['abcabcabc', 'aaaa', 'ababab', '', 'a', str_repeat('abc', 30), str_repeat('xy', 40) . 'xyx'] as $s) {
        foreach (['bc', 'aa', 'aba', 'abc', 'xyx', 'xy', 'zz'] as $n) { echo substr_count($s, $n), ' '; }
        echo substr_count($s, 'ab', 1), ' ', strlen($s) > 3 ? substr_count($s, 'ab', 1, 3) : '-', "\n";
    }
    try { substr_count('abc', 'b', 5); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
}
f();
"#####),
        r#####"int(2)
bool(false)
bool(false)
int(2)
bool(false)
bool(false)
bool(false)
bool(false)
int(0)
bool(false)
bool(false)
int(0)
string(1) "b"
bool(false)
bool(false)
string(1) "b"
int(1)
bool(false)
bool(false)
int(2)
int(1)
bool(false)
bool(false)
int(2)
int(1)
bool(false)
int(1)
int(2)
int(2)
int(0)
bool(false)
int(2)
int(1)
bool(false)
bool(false)
int(1)
bool(false)
int(2)
int(1)
bool(false)
int(7)
bool(false)
bool(false)
int(7)
int(3)
bool(false)
int(1)
int(1)
int(99)
bool(false)
3 0 0 3 0 0 0 2 0
0 2 0 0 0 0 0 0 0
0 0 1 0 0 0 0 2 1
0 0 0 0 0 0 0 
Fatal error: Uncaught ValueError: substr_count(): Argument #3 ($offset) must be contained in argument #1 ($haystack) in Standard input code:11
Stack trace:
#0 Standard input code(11): substr_count('', 'ab', 1)
#1 Standard input code(15): f()
#2 {main}
  thrown in Standard input code on line 11
"#####
    );
}

/// `is_callable()` of function names in every case (a lower-case name is
/// looked up as it is), long, odd and qualified names, and other values.
#[test]
fn is_callable_names_match_php() {
    assert_eq!(
        run(r#####"<?php
function myfunc() {}
function f() {
    foreach (['strlen', 'StrLen', 'STRLEN', 'myfunc', 'MyFunc', 'nope', '', ':', 'a::b', '\\strlen', 'strlen ', "strlen\0", 'é', 'ArrayObject::count', 'Closure::fromCallable', str_repeat('a', 200), str_repeat('A', 200)] as $n) {
        var_dump(is_callable($n), is_callable($n, true));
    }
    var_dump(is_callable(fn() => 1), is_callable([new ArrayObject, 'count']), is_callable(null), is_callable(1.5));
}
f();
"#####),
        r#####"bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(true)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(true)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(true)
bool(true)
bool(false)
bool(false)
"#####
    );
}

/// `foreach` over `ArrayObject`s (the iterator object made without the
/// `getIterator()` call for `ArrayIterator`/`RecursiveArrayIterator`; a
/// user iterator class, an abstract one, a subclass overriding
/// `getIterator()`, a wrapped object, changes and references while
/// iterating, `yield from`).
#[test]
fn array_object_iteration_matches_php() {
    assert_eq!(
        run(r#####"<?php
function show($it) { $o = []; foreach ($it as $k => $v) { $o[] = "$k=" . json_encode($v); } echo implode(',', $o), "\n"; }
$ao = new ArrayObject(['a' => 1, 'b' => 2, 3]);
show($ao); show($ao);
foreach ($ao as $k => $v) { foreach ($ao as $k2 => $v2) { echo "$k$k2 "; } } echo "\n";
foreach ($ao as $k => $v) { if ($k === 'a') { $ao['z'] = 26; unset($ao['b']); } echo "$k "; } echo "\n";
foreach ($ao as $k => &$v) { if (is_int($v)) $v *= 2; } unset($v); show($ao);
$o1 = new stdClass; $id = spl_object_id($o1); unset($o1);
foreach (new ArrayObject([1]) as $v) {} $o2 = new stdClass; var_dump(spl_object_id($o2) === $id);
$r = new ArrayObject([1, [2, 3]], 0, 'RecursiveArrayIterator'); show($r);
foreach (new RecursiveIteratorIterator($r->getIterator()) as $k => $v) { echo "$k:$v "; } echo "\n";
abstract class AbsIt extends ArrayIterator {}
try { $x = new ArrayObject([1]); $x->setIteratorClass('AbsIt'); foreach ($x as $v) {} } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n", $e->getTraceAsString(), "\n"; }
class CtorIt extends ArrayIterator { function __construct($a = []) { echo "ctor\n"; parent::__construct($a); } }
$c = new ArrayObject([4, 5], 0, 'CtorIt'); show($c);
class SubAo extends ArrayObject {} show(new SubAo(['s' => 1]));
class OvAo extends ArrayObject { function getIterator(): Iterator { echo "own getIterator\n"; return parent::getIterator(); } } show(new OvAo([7]));
$p = new ArrayObject(new ArrayObject(['n' => 1])); show($p);
class Pr { public $a = 1; protected $b = 2; } $w = @new ArrayObject(new Pr); show($w);
$e = new ArrayObject([]); show($e);
var_dump(iterator_to_array(new ArrayObject(['k' => 'v'])), iterator_count(new ArrayObject([1, 2])));
$gen = (function () { yield from new ArrayObject(['g' => 1, 'h' => 2]); })(); show($gen);
$t = 0; $big = new ArrayObject(range(1, 500)); for ($i = 0; $i < 3; $i++) { foreach ($big as $k => $v) { $t += $k + $v; } } var_dump($t);
"#####),
        r#####"a=1,b=2,0=3
a=1,b=2,0=3
aa ab a0 ba bb b0 0a 0b 00 
a 0 z 
a=2,0=6,z=52
bool(false)
0=1,1=[2,3]
0:1 0:2 1:3 
0=4,1=5
s=1
own getIterator
0=7

Deprecated: ArrayObject::__construct(): Using an object as a backing array for ArrayObject is deprecated, as it allows violating class constraints and invariants in Standard input code on line 18
n=1
a=1

array(1) {
  ["k"]=>
  string(1) "v"
}
int(2)
g=1,h=2
int(750000)
"#####
    );
}

/// An `ArrayObject`'s iterator stepping through the object's own array:
/// `exchangeArray()` and writes while iterating, iterators kept and
/// rewound, nested objects, flags, references, two iterators of one object.
#[test]
fn array_object_iterator_steps_match_php() {
    assert_eq!(
        run(r#####"<?php
$ao = new ArrayObject(['a' => 1, 'b' => 2, 'c' => 3]);
foreach ($ao as $k => $v) { echo "$k=$v "; if ($k === 'a') { $ao->exchangeArray(['x' => 9, 'y' => 8]); } } echo "\n";
$ao = new ArrayObject([1, 2, 3]);
$it = $ao->getIterator();
foreach ($it as $k => $v) { echo "$k=$v "; if ($k === 0) { $ao[] = 4; $ao->offsetUnset(1); } } echo "\n";
$it->rewind(); $it->next(); var_dump($it->current(), $it->key());
foreach ($it as $k => $v) { echo "$k=$v "; } echo "\n";
$ao2 = new ArrayObject(['p' => 'q']);
$it2 = $ao->getIterator(); foreach ($it2 as $v) { echo $v; } echo "\n";
$n = @new ArrayObject(new ArrayObject(new ArrayObject(['deep' => 1]))); foreach ($n as $k => $v) { echo "$k=$v\n"; }
foreach ([0, ArrayObject::STD_PROP_LIST, ArrayObject::ARRAY_AS_PROPS] as $fl) { $f = new ArrayObject(['m' => 1, 'n' => 2], $fl); foreach ($f as $k => $v) { echo "$k=$v "; } echo "\n"; }
$r = new ArrayObject([1, 2, 3]); foreach ($r as $k => &$v) { $v = $v * 100; } unset($v); var_dump($r->getArrayCopy());
$x = new ArrayObject([1, 2]); $i1 = $x->getIterator(); $i2 = $x->getIterator();
foreach ($i1 as $a) { foreach ($i2 as $b) { echo "$a$b "; } } echo "\n";
$y = new ArrayObject(['k' => 1]); $g = $y->getIterator(); unset($y); foreach ($g as $k => $v) { echo "$k=$v\n"; }
$big = new ArrayObject(range(0, 999)); $s = 0; foreach ($big as $k => $v) { $s += $v; if ($k == 500) { unset($big[999]); } } var_dump($s);
"#####),
        r#####"a=1 y=8 
0=1 2=3 3=4 
int(3)
int(2)
0=1 2=3 3=4 
134
deep=1
m=1 n=2 
m=1 n=2 
m=1 n=2 
array(3) {
  [0]=>
  int(100)
  [1]=>
  int(200)
  [2]=>
  int(300)
}
11 12 21 22 
k=1
int(498501)
"#####
    );
}

/// Closures freed with and without anything bound (`use`, `$this`,
/// `static` variables): cycles through them are still collected, and
/// destructors run when C runs them.
#[test]
fn closure_frees_and_cycles_match_php() {
    assert_eq!(
        run(r#####"<?php
class D { public $f; function __construct(public $n) {} function __destruct() { echo "destruct {$this->n}\n"; } function mk() { return function () { return $this->n; }; } }
function round1() {
    $d = new D(1); $d->f = function () use ($d) { return $d->n; }; unset($d);
    echo "unset 1\n"; var_dump(gc_collect_cycles() > 0);
    $d = new D(2); $d->f = $d->mk(); unset($d);
    echo "unset 2\n"; var_dump(gc_collect_cycles() > 0);
    $d = new D(3); $d->f = function () { static $keep; $keep = func_get_arg(0); }; ($d->f)($d); unset($d);
    echo "unset 3\n"; var_dump(gc_collect_cycles() >= 0);
    $d = new D(4); $d->f = static function () { return 1; }; unset($d); echo "unset 4\n";
    for ($i = 0; $i < 1000; $i++) { $f = function ($a) { return $a; }; $g = fn() => $i; $h = function () use ($i) { return $i; }; }
    var_dump($f(5), $g(), $h());
    $a = []; for ($i = 0; $i < 5; $i++) { $a[] = function () use (&$a) { return count($a); }; } var_dump($a[0]()); unset($a);
    var_dump(gc_collect_cycles());
}
round1(); echo "end\n";
"#####),
        r#####"unset 1
destruct 1
bool(true)
unset 2
destruct 2
bool(true)
unset 3
destruct 3
bool(true)
destruct 4
unset 4
int(5)
int(999)
int(999)
int(5)
int(6)
end
"#####
    );
}

/// A builtin callback named by a string (`array_map('intval', ...)`) takes
/// the direct internal call: the same results, errors, warnings and
/// backtraces as the generic call (expected output from php 8.5).
#[test]
fn function_name_callbacks_take_the_direct_call() {
    assert_eq!(
        run(r#####"<?php
function dbl($x) { return $x * 2; }
function boom($x) { throw new Exception("boom $x"); }
function bt($x) { $t = debug_backtrace(); foreach ($t as $f) echo $f['function'], isset($f['line']) ? ":".$f['line'] : "", " "; echo "\n"; return $x; }
function byref(&$x) { $x++; return $x; }
class K { static function s($x) { return "s$x"; } }
var_dump(array_map('intval', ["1", "2x", "3.5", "abc"]));
var_dump(array_map('dbl', [1, 2]));
var_dump(array_map('Intval', ["7"]));
var_dump(array_map('\intval', ["8"]));
var_dump(array_map('K::s', [1]));
var_dump(array_filter([1, "2", 3.0, null, "x"], 'is_int'));
var_dump(array_filter(["a" => 1, "b" => "2"], 'is_string'));
$a = ["b", "a", "C"]; usort($a, 'strcmp'); var_dump($a);
$a = ["b", "a", "C"]; usort($a, 'strcasecmp'); var_dump($a);
var_dump(call_user_func('strlen', "abcd"));
var_dump(call_user_func_array('str_repeat', ["ab", 2]));
var_dump(array_map('bt', [1]));
try { array_walk($arr, 'bt'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$arr = [1, 2]; array_walk($arr, 'byref'); var_dump($arr);
var_dump(array_map('byref', [5]));
try { array_map('boom', [1]); } catch (Exception $e) { echo $e->getMessage(), "\n", $e->getTraceAsString(), "\n"; }
try { array_map('nosuchfn', [1]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { array_map('intval', 5); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(array_map('intval', ["10", "11"], ["2", "16"]));
var_dump(array_reduce([1, 2, 3], 'max', 0));
try { var_dump(iterator_to_array(new CallbackFilterIterator(new ArrayIterator([1, "a", 2]), 'is_int'))); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
var_dump(preg_replace_callback('/\d/', 'bt', "a1"));
var_dump(array_map('strtoupper', ["k" => "v", 3 => "w"]));
function gen() { yield 1; }
var_dump(array_map('dbl', []));
var_dump(is_callable('intval'), array_map(null, [1]));
"#####),
        r#####"array(4) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(0)
}
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(4)
}
array(1) {
  [0]=>
  int(7)
}
array(1) {
  [0]=>
  int(8)
}
array(1) {
  [0]=>
  string(2) "s1"
}
array(1) {
  [0]=>
  int(1)
}
array(1) {
  ["b"]=>
  string(1) "2"
}
array(3) {
  [0]=>
  string(1) "C"
  [1]=>
  string(1) "a"
  [2]=>
  string(1) "b"
}
array(3) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "C"
}
int(4)
string(4) "abab"
bt array_map:18 
array(1) {
  [0]=>
  int(1)
}
array_walk(): Argument #1 ($array) must be of type array, null given
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(3)
}

Warning: byref(): Argument #1 ($x) must be passed by reference, value given in Standard input code on line 21
array(1) {
  [0]=>
  int(6)
}
boom 1
#0 [internal function]: boom(1)
#1 Standard input code(22): array_map('boom', Array)
#2 {main}
array_map(): Argument #1 ($callback) must be a valid callback or null, function "nosuchfn" not found or invalid function name
array_map(): Argument #2 ($array) must be of type array, int given
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(17)
}
int(3)
is_int() expects exactly 1 argument, 3 given
bt preg_replace_callback:28 

Warning: Array to string conversion in Standard input code on line 28
string(6) "aArray"
array(2) {
  ["k"]=>
  string(1) "V"
  [3]=>
  string(1) "W"
}
array(0) {
}
bool(true)
array(1) {
  [0]=>
  int(1)
}
"#####
    );
    assert_eq!(
        run(r#####"<?php
declare(strict_types=1);
function f(int $x) { return $x; }
try { var_dump(array_map('f', ["1"])); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { var_dump(array_map('intval', [[1], null, true])); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { var_dump(array_map('strlen', [1])); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { var_dump(usort($a, 'strcmp')); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#####),
        r#####"array(1) {
  [0]=>
  int(1)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(0)
  [2]=>
  int(1)
}
array(1) {
  [0]=>
  int(1)
}
usort(): Argument #1 ($array) must be of type array, null given
"#####
    );
}

/// The callable check of the array functions' callback takes a declared
/// function's exact name at once; other names keep the full check and its
/// messages (expected output from php 8.5).
#[test]
fn array_callback_names_are_checked_as_php_does() {
    assert_eq!(
        run(r#####"<?php
$a = [3, 1, 2];
try { usort($a, 'nosuchfn'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
usort($a, 'StrCmp'); var_dump($a);
try { usort($a, 'C::m'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { usort($a, ''); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(array_filter([1, 0, 2], 'boolval'));
uksort($a, 'strcmp'); var_dump($a);
var_dump(array_reduce([1, 2], 'max'));
"#####),
        r#####"usort(): Argument #2 ($callback) must be a valid callback, function "nosuchfn" not found or invalid function name
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
usort(): Argument #2 ($callback) must be a valid callback, class "C" not found
usort(): Argument #2 ($callback) must be a valid callback, function "" not found or invalid function name
array(2) {
  [0]=>
  int(1)
  [2]=>
  int(2)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
int(2)
"#####
    );
}

/// A closure of a builtin (`$f = intval(...)`) as an array callback is
/// resolved as `zend_is_callable` resolves it, once: the same results,
/// errors and deprecations as php 8.5.
#[test]
fn builtin_closure_callbacks_match_php() {
    assert_eq!(
        run(r#####"<?php
var_dump(array_map(intval(...), ["1", "2x", "3.5", "abc", null, true, 1.9]));
var_dump(array_map(strtoupper(...), ["a" => "x", 5 => "y"]));
var_dump(array_map(trim(...), [" a ", "b\n"]));
var_dump(array_filter([1, "2", null, 3.0], is_int(...)));
var_dump(array_filter([1, "2", null, 3.0], is_numeric(...)));
var_dump(array_map(Closure::fromCallable('strlen'), ["ab", "cde"]));
"#####),
        r#####"array(7) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(0)
  [4]=>
  int(0)
  [5]=>
  int(1)
  [6]=>
  int(1)
}
array(2) {
  ["a"]=>
  string(1) "X"
  [5]=>
  string(1) "Y"
}
array(2) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
}
array(1) {
  [0]=>
  int(1)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  string(1) "2"
  [3]=>
  float(3)
}
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(3)
}
"#####
    );
    assert_eq!(
        run(r#####"<?php
try { var_dump(array_map(strlen(...), [[1]])); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(array_map(str_repeat(...), ["a", "b"], [2, 3]));
var_dump(array_map(intdiv(...), [7], [2]));
try { var_dump(array_map(intdiv(...), [7], [0])); } catch (DivisionByZeroError $e) { echo $e->getMessage(), "\n"; }
var_dump(array_map(htmlspecialchars(...), ["<a>"]));
var_dump(array_map(str_contains(...), ["abc"], ["b"]));
var_dump(array_map(abs(...), [-1, -2.5, "-3"]));
var_dump(array_map(chr(...), [65, 321]));
var_dump(array_map(implode(...), [","], [[1, 2]]));
$o = new ArrayObject([1, 2]);
try { var_dump(array_map($o->count(...), [1])); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
var_dump(array_map(fn($x) => $o->count(), [1]));
var_dump(array_map(array_sum(...), [[1, 2], [3]]));
var_dump(array_map(json_encode(...), [[1], "x"]));
$c = Closure::bind(strlen(...), null, null);
var_dump(array_map($c, ["xyz"]));
var_dump(usort($arr, strcmp(...)) ?? 0);
"#####),
        r#####"strlen(): Argument #1 ($string) must be of type string, array given
array(2) {
  [0]=>
  string(2) "aa"
  [1]=>
  string(3) "bbb"
}
array(1) {
  [0]=>
  int(3)
}
Division by zero
array(1) {
  [0]=>
  string(9) "&lt;a&gt;"
}
array(1) {
  [0]=>
  bool(true)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  float(2.5)
  [2]=>
  int(3)
}

Deprecated: chr(): Providing a value not in-between 0 and 255 is deprecated, this is because a byte value must be in the [0, 255] interval. The value used will be constrained using % 256 in Standard input code on line 9
array(2) {
  [0]=>
  string(1) "A"
  [1]=>
  string(1) "A"
}
array(1) {
  [0]=>
  string(3) "1,2"
}
ArrayObject::count() expects exactly 0 arguments, 1 given
array(1) {
  [0]=>
  int(2)
}
array(2) {
  [0]=>
  int(3)
  [1]=>
  int(3)
}
array(2) {
  [0]=>
  string(3) "[1]"
  [1]=>
  string(3) ""x""
}
array(1) {
  [0]=>
  int(3)
}

Fatal error: Uncaught TypeError: usort(): Argument #1 ($array) must be of type array, null given in Standard input code:18
Stack trace:
#0 Standard input code(18): usort(NULL, Object(Closure))
#1 {main}
  thrown in Standard input code on line 18
"#####
    );
}

/// A named send keeps the parameter's position in its cache slots; one
/// call site reaching different functions, variadics, by-reference
/// parameters, methods, builtins and the errors stay as php 8.5 has them.
#[test]
fn named_sends_follow_the_callee() {
    assert_eq!(
        run(r#####"<?php
function na($a, $b = 2) { return "$a/$b"; }
function nb($b, $a = 9) { return "$b|$a"; }
function v($a, ...$rest) { var_dump($rest); return $a; }
function r(&$x, $y = 0) { $x++; return $y; }
class M { function m($p, $q = 1) { return $p + $q; } static function s($q, $p = 5) { return $p - $q; } }
// One call site, different functions (the cache must follow the callee).
foreach (['na', 'nb', 'na', 'nb'] as $f) { echo $f(b: 3, a: 1), "\n"; }
for ($i = 0; $i < 3; $i++) { echo na(b: $i, a: 1), " ", na(a: $i), "\n"; }
echo v(a: 1, x: 2, y: 3), "\n";
foreach ([1, 2] as $k) { echo v(1, z: $k), "\n"; }
$n = 0; for ($i = 0; $i < 3; $i++) { echo r(y: $i, x: $n), " $n\n"; }
$o = new M; for ($i = 0; $i < 3; $i++) { echo $o->m(q: $i, p: 10), " ", M::s(p: 1, q: $i), "\n"; }
try { na(c: 1); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { na(1, a: 2); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { na(a: 1, a: 2); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { na(b: 1); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
echo str_pad(string: "x", length: 4, pad_type: STR_PAD_LEFT, pad_string: "-"), "\n";
for ($i = 0; $i < 2; $i++) echo json_encode(value: [1], flags: JSON_PRETTY_PRINT), "\n";
$f = fn($a, $b = 0) => $a * 10 + $b; for ($i = 0; $i < 2; $i++) echo $f(b: $i, a: 2), "\n";
function g() { static $c = 0; $c++; return $c; }
echo na(b: g(), a: g()), "\n";
"#####),
        r#####"1/3
3|1
1/3
3|1
1/0 0/2
1/1 1/2
1/2 2/2
array(2) {
  ["x"]=>
  int(2)
  ["y"]=>
  int(3)
}
1
array(1) {
  ["z"]=>
  int(1)
}
1
array(1) {
  ["z"]=>
  int(2)
}
1
0 1
1 2
2 3
10 1
11 0
12 -1
Unknown named parameter $c
Named parameter $a overwrites previous argument
Error: Named parameter $a overwrites previous argument
na(): Argument #1 ($a) not passed
---x
[
    1
]
[
    1
]
20
21
2/1
"#####
    );
}

/// `ZEND_ROPE_END` joins the parts in one allocation of the measured
/// length: short and long results, conversions, exceptions and undefined
/// variables mid-rope, `.=` onto the result and its memory use as php 8.5.
#[test]
fn rope_end_joins_as_php_does() {
    assert_eq!(
        run(r#####"<?php
class S { function __toString(): string { return "obj"; } }
class T { function __toString(): string { throw new Exception("no"); } }
$e = ""; $one = "a"; $six = "bcdefg"; $sev = "hijklmn"; $i = 42; $f = 1.5; $n = null; $t = true; $o = new S;
foreach (["$e$e", "$one$e", "$one$six", "$one$sev", "$six$six$one", "x$i-$f-$n-$t", "<$o>", "é$one€"] as $s) {
    var_dump($s, strlen($s));
}
$r = "p $one q $i"; $r .= " more"; $r .= str_repeat("z", 50); var_dump($r);
$a = [1]; echo "arr: $a[0] {$a[0]}\n";
$arr = [1, 2]; echo @"conv $arr\n";
echo "conv2 $arr\n";
try { echo "start ", "x" . new T . "y", "\n"; } catch (Exception $ex) { echo "caught ", $ex->getMessage(), "\n"; }
try { $z = "a $one " . new T . " b $i"; } catch (Exception $ex) { echo "caught2\n"; }
try { $z = "a $one {${''}} b"; } catch (Error $ex) { echo get_class($ex), "\n"; }
echo "undef: $undefined!\n";
$m0 = memory_get_usage(); $s = "item 1 of $six and $sev"; var_dump(memory_get_usage() - $m0);
$big = str_repeat("w", 5000); $r2 = "[$big]"; var_dump(strlen($r2), $r2[0], $r2[5001]);
var_dump(preg_match('/^.$/u', "{$e}é"));
$h = "k$i"; $map = [$h => 1]; var_dump(isset($map["k42"]), "k$i" === "k42");
"#####),
        r#####"
Warning: Undefined variable $one€ in Standard input code on line 5
string(0) ""
int(0)
string(1) "a"
int(1)
string(7) "abcdefg"
int(7)
string(8) "ahijklmn"
int(8)
string(13) "bcdefgbcdefga"
int(13)
string(10) "x42-1.5--1"
int(10)
string(5) "<obj>"
int(5)
string(2) "é"
int(2)
string(63) "p a q 42 morezzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"
arr: 1 1
conv Array

Warning: Array to string conversion in Standard input code on line 11
conv2 Array
start caught no
caught2

Warning: Undefined variable $ in Standard input code on line 14

Warning: Undefined variable $undefined in Standard input code on line 15
undef: !
int(56)
int(5002)
string(1) "["
string(1) "]"
int(1)
bool(true)
bool(true)
"#####
    );
}

/// `explode()` with a positive limit splits in one pass, at most
/// `limit - 1` times, then keeps the rest (`php_explode`); expected output
/// from php 8.5.
#[test]
fn explode_with_a_limit_matches_php() {
    assert_eq!(
        run(r#####"<?php
$cases = ["a b c", " a b ", "abc", "", "  ", "a  b", "x,y,,z,", ",", "é b ü"];
foreach ($cases as $s) {
    foreach ([PHP_INT_MAX, 1, 2, 3, 4, 10, 0, -1, -2] as $l) {
        echo json_encode([$s, $l, explode(" ", $s, $l), explode(",", $s, $l)]), "\n";
    }
}
foreach (["a::b::c", "::a::", "a:b", "a::::b"] as $s) {
    foreach ([2, 3, 5] as $l) { echo json_encode(explode("::", $s, $l)), "\n"; }
}
$long = str_repeat("ab,", 2000) . "end";
$p = explode(",", $long, 3); var_dump(count($p), strlen($p[2]));
$p = explode(",", $long, 2500); var_dump(count($p), $p[2000]);
$keep = explode(" ", "a b c d e f g h i j", 4); var_dump($keep);
$s = "one two"; $r = explode(" ", $s, 5); $r[] = "x"; var_dump($r, $s);
"#####),
        r#####"["a b c",9223372036854775807,["a","b","c"],["a b c"]]
["a b c",1,["a b c"],["a b c"]]
["a b c",2,["a","b c"],["a b c"]]
["a b c",3,["a","b","c"],["a b c"]]
["a b c",4,["a","b","c"],["a b c"]]
["a b c",10,["a","b","c"],["a b c"]]
["a b c",0,["a b c"],["a b c"]]
["a b c",-1,["a","b"],[]]
["a b c",-2,["a"],[]]
[" a b ",9223372036854775807,["","a","b",""],[" a b "]]
[" a b ",1,[" a b "],[" a b "]]
[" a b ",2,["","a b "],[" a b "]]
[" a b ",3,["","a","b "],[" a b "]]
[" a b ",4,["","a","b",""],[" a b "]]
[" a b ",10,["","a","b",""],[" a b "]]
[" a b ",0,[" a b "],[" a b "]]
[" a b ",-1,["","a","b"],[]]
[" a b ",-2,["","a"],[]]
["abc",9223372036854775807,["abc"],["abc"]]
["abc",1,["abc"],["abc"]]
["abc",2,["abc"],["abc"]]
["abc",3,["abc"],["abc"]]
["abc",4,["abc"],["abc"]]
["abc",10,["abc"],["abc"]]
["abc",0,["abc"],["abc"]]
["abc",-1,[],[]]
["abc",-2,[],[]]
["",9223372036854775807,[""],[""]]
["",1,[""],[""]]
["",2,[""],[""]]
["",3,[""],[""]]
["",4,[""],[""]]
["",10,[""],[""]]
["",0,[""],[""]]
["",-1,[],[]]
["",-2,[],[]]
["  ",9223372036854775807,["","",""],["  "]]
["  ",1,["  "],["  "]]
["  ",2,[""," "],["  "]]
["  ",3,["","",""],["  "]]
["  ",4,["","",""],["  "]]
["  ",10,["","",""],["  "]]
["  ",0,["  "],["  "]]
["  ",-1,["",""],[]]
["  ",-2,[""],[]]
["a  b",9223372036854775807,["a","","b"],["a  b"]]
["a  b",1,["a  b"],["a  b"]]
["a  b",2,["a"," b"],["a  b"]]
["a  b",3,["a","","b"],["a  b"]]
["a  b",4,["a","","b"],["a  b"]]
["a  b",10,["a","","b"],["a  b"]]
["a  b",0,["a  b"],["a  b"]]
["a  b",-1,["a",""],[]]
["a  b",-2,["a"],[]]
["x,y,,z,",9223372036854775807,["x,y,,z,"],["x","y","","z",""]]
["x,y,,z,",1,["x,y,,z,"],["x,y,,z,"]]
["x,y,,z,",2,["x,y,,z,"],["x","y,,z,"]]
["x,y,,z,",3,["x,y,,z,"],["x","y",",z,"]]
["x,y,,z,",4,["x,y,,z,"],["x","y","","z,"]]
["x,y,,z,",10,["x,y,,z,"],["x","y","","z",""]]
["x,y,,z,",0,["x,y,,z,"],["x,y,,z,"]]
["x,y,,z,",-1,[],["x","y","","z"]]
["x,y,,z,",-2,[],["x","y",""]]
[",",9223372036854775807,[","],["",""]]
[",",1,[","],[","]]
[",",2,[","],["",""]]
[",",3,[","],["",""]]
[",",4,[","],["",""]]
[",",10,[","],["",""]]
[",",0,[","],[","]]
[",",-1,[],[""]]
[",",-2,[],[]]
["\u00e9 b \u00fc",9223372036854775807,["\u00e9","b","\u00fc"],["\u00e9 b \u00fc"]]
["\u00e9 b \u00fc",1,["\u00e9 b \u00fc"],["\u00e9 b \u00fc"]]
["\u00e9 b \u00fc",2,["\u00e9","b \u00fc"],["\u00e9 b \u00fc"]]
["\u00e9 b \u00fc",3,["\u00e9","b","\u00fc"],["\u00e9 b \u00fc"]]
["\u00e9 b \u00fc",4,["\u00e9","b","\u00fc"],["\u00e9 b \u00fc"]]
["\u00e9 b \u00fc",10,["\u00e9","b","\u00fc"],["\u00e9 b \u00fc"]]
["\u00e9 b \u00fc",0,["\u00e9 b \u00fc"],["\u00e9 b \u00fc"]]
["\u00e9 b \u00fc",-1,["\u00e9","b"],[]]
["\u00e9 b \u00fc",-2,["\u00e9"],[]]
["a","b::c"]
["a","b","c"]
["a","b","c"]
["","a::"]
["","a",""]
["","a",""]
["a:b"]
["a:b"]
["a:b"]
["a","::b"]
["a","","b"]
["a","","b"]
int(3)
int(5997)
int(2001)
string(3) "end"
array(4) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "c"
  [3]=>
  string(13) "d e f g h i j"
}
array(3) {
  [0]=>
  string(3) "one"
  [1]=>
  string(3) "two"
  [2]=>
  string(1) "x"
}
string(7) "one two"
"#####
    );
}

/// A loose `in_array()` of an integer scans an array of integers only
/// directly; any other element (a numeric string, null, a bool, a float,
/// a reference) keeps `zend_compare`'s rules (expected output from php 8.5).
#[test]
fn in_array_of_an_int_matches_php() {
    assert_eq!(
        run(r#####"<?php
$hays = [[1, 2, 3], [], [0], ["a" => 5, "b" => 6], [1, "4", 3], [1, 2, null], [true], [false, 0], [1.0, 2], [[4]], [1, 4.0], [-1, PHP_INT_MAX], [3 => 4]];
$x = 4; $y = [1, 2]; $y[] = &$x; $hays[] = $y;
$h = [1, 2, 3, 4]; unset($h[1]); $hays[] = $h;
foreach ([4, 0, 1, -1, PHP_INT_MAX, 6, 2] as $n) {
    foreach ($hays as $i => $hay) {
        echo $i, ":", (int) in_array($n, $hay), (int) in_array($n, $hay, false), " ";
    }
    echo "\n";
}
$big = range(1, 1000); var_dump(in_array(1000, $big), in_array(1001, $big), in_array("1000", $big));
"#####),
        r#####"0:00 1:00 2:00 3:00 4:11 5:00 6:11 7:00 8:00 9:00 10:11 11:00 12:11 13:11 14:11 
0:00 1:00 2:11 3:00 4:00 5:11 6:00 7:11 8:00 9:00 10:00 11:00 12:00 13:00 14:00 
0:11 1:00 2:00 3:00 4:11 5:11 6:11 7:00 8:11 9:00 10:11 11:00 12:00 13:11 14:11 
0:00 1:00 2:00 3:00 4:00 5:00 6:11 7:00 8:00 9:00 10:00 11:11 12:00 13:00 14:00 
0:00 1:00 2:00 3:00 4:00 5:00 6:11 7:00 8:00 9:00 10:00 11:11 12:00 13:00 14:00 
0:00 1:00 2:00 3:11 4:00 5:00 6:11 7:00 8:00 9:00 10:00 11:00 12:00 13:00 14:00 
0:11 1:00 2:00 3:00 4:00 5:11 6:11 7:00 8:11 9:00 10:00 11:00 12:00 13:11 14:00 
bool(true)
bool(false)
bool(true)
"#####
    );
}

/// `explode()` of a one-byte separator scans a short string a byte at a
/// time and a longer one by `memchr`: the same pieces on both sides of the
/// limit, with leading, trailing and repeated separators and any limit
/// (expected output from php 8.5).
#[test]
fn explode_of_long_strings_matches_php() {
    assert_eq!(
        run(r#####"<?php
foreach ([15, 16, 17, 40, 300] as $len) {
    $base = substr(str_repeat("ab,cd,,ef,", 40), 0, $len);
    foreach ([$base, ",$base", "$base,", str_repeat("x", $len), str_repeat(",", $len)] as $s) {
        foreach ([PHP_INT_MAX, 2, 3, 1, -1] as $l) {
            $r = explode(",", $s, $l);
            echo $len, " ", $l, " ", count($r), " ", md5(json_encode($r)), "\n";
        }
    }
}
$line = str_repeat("abcdefghij", 30) . "|" . str_repeat("k", 50) . "|end";
var_dump(explode("|", $line)[2], count(explode("|", $line)));
var_dump(explode("\0", "a\0b\0\0c"));
"#####),
        r#####"15 9223372036854775807 6 f04dca43d76ab4eb3e6540d1e9ec9847
15 2 2 0bc840dbe69fbb3ef6123a65ae0890cc
15 3 3 19cfe728d1717af91c0394ae9d24bed0
15 1 1 3d7e90fcc148c8102a5366d653176966
15 -1 5 a680d31389bcac2c5348f265707f578e
15 9223372036854775807 7 f41ce72673b058068d04fcaade90348f
15 2 2 05d838d94c194d6c5edd85701eb3996f
15 3 3 79ef11797d07400a8eb06fe343f380fb
15 1 1 7878eb8f42339829cdc31d564ab7991a
15 -1 6 c3371ab559a46414d2640a957b8b9747
15 9223372036854775807 7 dbb50a77770bdac9b28ad0fa419ac2e0
15 2 2 c5c7d0853611fb3710b0fce40e74623a
15 3 3 3a2e442220a58bad3316b514edd9b9e1
15 1 1 77c875cebb049657c632865a0b78a09b
15 -1 6 f04dca43d76ab4eb3e6540d1e9ec9847
15 9223372036854775807 1 dbeac93a3278d3d6bfe1740e1b476b6a
15 2 1 dbeac93a3278d3d6bfe1740e1b476b6a
15 3 1 dbeac93a3278d3d6bfe1740e1b476b6a
15 1 1 dbeac93a3278d3d6bfe1740e1b476b6a
15 -1 0 d751713988987e9331980363e24189ce
15 9223372036854775807 16 b8a4802404e755aad3a0edc88161f298
15 2 2 ef1167ac545dfd5447e6af5df256c902
15 3 3 bdc5f9c031bfd19ad753e558e858cf50
15 1 1 5211ba420f14cbd961f9eb43c144ed08
15 -1 15 e2e00f850a74395ed14b749bb82ed708
16 9223372036854775807 7 dbb50a77770bdac9b28ad0fa419ac2e0
16 2 2 c5c7d0853611fb3710b0fce40e74623a
16 3 3 3a2e442220a58bad3316b514edd9b9e1
16 1 1 77c875cebb049657c632865a0b78a09b
16 -1 6 f04dca43d76ab4eb3e6540d1e9ec9847
16 9223372036854775807 8 3f9cb2465200184c848e9ac544598442
16 2 2 35fa9618c166649e585937ec9f9cd855
16 3 3 94ef2801ceb432828d5d1c7f80b5dcb1
16 1 1 6237f7cae236d317980a8254835e3674
16 -1 7 f41ce72673b058068d04fcaade90348f
16 9223372036854775807 8 0894327435f57be371f34e5fc3857e24
16 2 2 0c93623b569e829e4d1c07e88f41ccdf
16 3 3 7e1bdc8207b1803808d7a3fbffbf90d2
16 1 1 0fe8ed8d6e7d39b917227237dbf4800b
16 -1 7 dbb50a77770bdac9b28ad0fa419ac2e0
16 9223372036854775807 1 69f1e0f569b73448b18ad908177d31f1
16 2 1 69f1e0f569b73448b18ad908177d31f1
16 3 1 69f1e0f569b73448b18ad908177d31f1
16 1 1 69f1e0f569b73448b18ad908177d31f1
16 -1 0 d751713988987e9331980363e24189ce
16 9223372036854775807 17 d374747412eb69b579c29f717b5579a6
16 2 2 8b84c7c62cac6a07c176488b54d1edc5
16 3 3 7b895832ccd948583fd5412732b3ce46
16 1 1 7b92f8a3c3e0de5a2eef96f4ca341d96
16 -1 16 b8a4802404e755aad3a0edc88161f298
17 9223372036854775807 8 0894327435f57be371f34e5fc3857e24
17 2 2 0c93623b569e829e4d1c07e88f41ccdf
17 3 3 7e1bdc8207b1803808d7a3fbffbf90d2
17 1 1 0fe8ed8d6e7d39b917227237dbf4800b
17 -1 7 dbb50a77770bdac9b28ad0fa419ac2e0
17 9223372036854775807 9 c518375cd1e75026198a22ec6048cb82
17 2 2 813b56e7bc8a41d9391329144e842237
17 3 3 08594d67e1d0f758ce726d2f37d94c43
17 1 1 d2cedb676a6325f05bec26d1a3215229
17 -1 8 3f9cb2465200184c848e9ac544598442
17 9223372036854775807 9 831b46c6bf4b70b11c14e5f71329ae03
17 2 2 012787b3766cb4c76152066b133550ab
17 3 3 3eebecd5455a66c86d4fa04f97aae574
17 1 1 d833ae069e9ec6dbdffa79f764986957
17 -1 8 0894327435f57be371f34e5fc3857e24
17 9223372036854775807 1 04ee8f92c2574f097696b43c0702387b
17 2 1 04ee8f92c2574f097696b43c0702387b
17 3 1 04ee8f92c2574f097696b43c0702387b
17 1 1 04ee8f92c2574f097696b43c0702387b
17 -1 0 d751713988987e9331980363e24189ce
17 9223372036854775807 18 2591fa7b9a917c8c6fd4e160ac1e2a0a
17 2 2 46be73f26c051d48e6ec29b74395dac9
17 3 3 9ceb5a446ae4013b9718af68d43cb041
17 1 1 fce6db1c183795a7d9e0bc8ad85587dd
17 -1 17 d374747412eb69b579c29f717b5579a6
40 9223372036854775807 17 36e80815c9e2a92f3b1e200f6a872dd6
40 2 2 2c061ba2df11d2d1a26edd532394c96c
40 3 3 f5daec6a5b963790667a09f1f1c0679b
40 1 1 0a64568e953d5d7fb1663d186f434c60
40 -1 16 4c39115aeb1f68c9ddb0cc2f7c55a40f
40 9223372036854775807 18 6772b0ff5f1fed38165f4cf3c55067a5
40 2 2 72b54e049333883b2333b6337c119093
40 3 3 9cc70cc0db2f800136cc87ed81b254a7
40 1 1 aa2ad3f64145291fc1cec2fc0aa3cada
40 -1 17 be51889cbe8377f58ca3514e71f12259
40 9223372036854775807 18 a088975bad5dac6bc5d1c6db7f51043f
40 2 2 376a2b615b8a45e9b974084cb4a32364
40 3 3 41f588d8f25413e501c4d5b3f545d794
40 1 1 0673e268f4f8c5f62e42a6306825147d
40 -1 17 36e80815c9e2a92f3b1e200f6a872dd6
40 9223372036854775807 1 784757cff651a75d7f7473a03c25f756
40 2 1 784757cff651a75d7f7473a03c25f756
40 3 1 784757cff651a75d7f7473a03c25f756
40 1 1 784757cff651a75d7f7473a03c25f756
40 -1 0 d751713988987e9331980363e24189ce
40 9223372036854775807 41 f667c293a5fbfd80d0c54b245d835074
40 2 2 673fc9a4a537f4b93c65444f250f24ca
40 3 3 57c5f21de4f541cbbbcf64ddead6c694
40 1 1 6b8d547fdc9f5c022044683de4592c7b
40 -1 40 f9e2f93f5f0431506f5d2e3f23176530
300 9223372036854775807 121 7ff48b0c84e05bbe125b7ba9d7e765e5
300 2 2 700e7812a953c023b46ed1cbd40c73c1
300 3 3 b97191188daf5fce4c7f543a99c9b588
300 1 1 8cc7b3f2d8d5483071083fd42105718d
300 -1 120 a3431ee556c08a329933094380b925c0
300 9223372036854775807 122 3c141805fc903d18d0c7c7cf73785dcb
300 2 2 1d41a21b12168518797f4b032218f91a
300 3 3 578b31060bbb2693da9cfab4bb5be63f
300 1 1 27ff564a104955dc8c72ae7e6e9b102a
300 -1 121 aaa6c74d0423943a6992c44b39747e70
300 9223372036854775807 122 bd2e4422edfdcd6caf9cb987de467534
300 2 2 36fbf209d9fa40a0f8cfd88fcbae0705
300 3 3 c9bf8104662c47d87e26ba823cbcaff1
300 1 1 0851f8d9adb7c74853d718e237e60643
300 -1 121 7ff48b0c84e05bbe125b7ba9d7e765e5
300 9223372036854775807 1 8c831efa39400e307e1e2ba0b0e10a33
300 2 1 8c831efa39400e307e1e2ba0b0e10a33
300 3 1 8c831efa39400e307e1e2ba0b0e10a33
300 1 1 8c831efa39400e307e1e2ba0b0e10a33
300 -1 0 d751713988987e9331980363e24189ce
300 9223372036854775807 301 227fd32877bf0e495e3dafa409983e12
300 2 2 bb24f597f9850abfc323ad6458fe2a95
300 3 3 97a6257010c27b54613d24b4b081c7d0
300 1 1 670d614675c7cbf7acf361d3062f15cd
300 -1 300 5a3be95743fc2d0da28b9a2d2c614a28
string(3) "end"
int(3)
array(4) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(0) ""
  [3]=>
  string(1) "c"
}
"#####
    );
}
