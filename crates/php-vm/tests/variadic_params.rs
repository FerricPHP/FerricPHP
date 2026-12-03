// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Variadic parameters (`ZEND_RECV_VARIADIC`, `Vm::recv_variadic_plain`):
//! untyped, typed (each argument taken as it is, coerced in coercive mode,
//! a `TypeError` in strict mode), nullable, by reference, an interface
//! type, a union, empty, spread from a list and from string keys, a
//! reference argument, `func_get_args()` beside them; twice, so that the
//! calls run from the tape. Expected output from `/usr/bin/php8.5`.

use super::common;

use php_vm::VmOptions;
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn run(source: &str) -> (i32, String) {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    (status, String::from_utf8(output).expect("UTF-8 output"))
}

#[test]
fn variadic_parameters_match_php_src() {
    assert_eq!(
        run(r#"<?php
function s(string ...$ids) { var_dump($ids); }
function i(int ...$n) { var_dump($n); }
function f(float ...$x) { var_dump($x); }
function m($a, ?string ...$rest) { var_dump($a, $rest, func_get_args(), func_num_args()); }
function r(&...$refs) { foreach ($refs as &$r) { $r .= '!'; } }
function o(Countable ...$c) { echo count($c), "\n"; }
function u(int|string ...$v) { var_dump($v); }
for ($k = 0; $k < 2; $k++) {
  s('a', 'b'); s(); s(1, 2.5, true);
  i(1, 2); i('3', '4'); f(1, 2.5);
  m(1); m(1, 'x', null);
  $p = 'p'; $q = 'q'; r($p, $q); echo "$p $q\n";
  o(new ArrayObject([1]), new ArrayObject([]));
  u(1, 'two', 3);
  try { i('x'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $arr = ['a', 'b', 'c']; s(...$arr); s(...['k' => 'v']);
  $x = 'val'; $ref = &$x; s($ref, $x);
}
"#)
        .1,
        r#"array(2) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
}
array(0) {
}
array(3) {
  [0]=>
  string(1) "1"
  [1]=>
  string(3) "2.5"
  [2]=>
  string(1) "1"
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) {
  [0]=>
  float(1)
  [1]=>
  float(2.5)
}
int(1)
array(0) {
}
array(1) {
  [0]=>
  int(1)
}
int(1)
int(1)
array(2) {
  [0]=>
  string(1) "x"
  [1]=>
  NULL
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  string(1) "x"
  [2]=>
  NULL
}
int(3)
p! q!
2
array(3) {
  [0]=>
  int(1)
  [1]=>
  string(3) "two"
  [2]=>
  int(3)
}
i(): Argument #1 must be of type int, string given, called in t.php on line 16
array(3) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "c"
}
array(1) {
  ["k"]=>
  string(1) "v"
}
array(2) {
  [0]=>
  string(3) "val"
  [1]=>
  string(3) "val"
}
array(2) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
}
array(0) {
}
array(3) {
  [0]=>
  string(1) "1"
  [1]=>
  string(3) "2.5"
  [2]=>
  string(1) "1"
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(2) {
  [0]=>
  float(1)
  [1]=>
  float(2.5)
}
int(1)
array(0) {
}
array(1) {
  [0]=>
  int(1)
}
int(1)
int(1)
array(2) {
  [0]=>
  string(1) "x"
  [1]=>
  NULL
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  string(1) "x"
  [2]=>
  NULL
}
int(3)
p! q!
2
array(3) {
  [0]=>
  int(1)
  [1]=>
  string(3) "two"
  [2]=>
  int(3)
}
i(): Argument #1 must be of type int, string given, called in t.php on line 16
array(3) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "c"
}
array(1) {
  ["k"]=>
  string(1) "v"
}
array(2) {
  [0]=>
  string(3) "val"
  [1]=>
  string(3) "val"
}
"#
    );
}

#[test]
fn strict_variadic_parameters_match_php_src() {
    assert_eq!(
        run(r#"<?php declare(strict_types=1);
function s(string ...$ids) { var_dump($ids); }
function f(float ...$x) { var_dump($x); }
s('a'); f(1, 2.5);
try { s(1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#)
        .1,
        r#"array(1) {
  [0]=>
  string(1) "a"
}
array(2) {
  [0]=>
  float(1)
  [1]=>
  float(2.5)
}
s(): Argument #1 must be of type string, int given, called in t.php on line 5
"#
    );
}

/// Planned calls of variadic functions with more arguments than compiled
/// variables (the extras wait in the argument buffer), typed, methods,
/// closures, by name, spread, `func_get_args()` and backtraces.
#[test]
fn variadic_calls_past_the_compiled_variables_match_php_src() {
    assert_eq!(
        run(r#"<?php
function v(...$a) { return $a; }
function w($x, ...$r) { return [$x, $r, func_num_args(), func_get_args()]; }
function t(int $x, string ...$r) { return [$x, $r]; }
function bt(...$a) { return array_map(fn($f) => $f['function'] . ':' . count($f['args'] ?? []), debug_backtrace()); }
class M { function m(...$a) { return count($a); } static function s($p, ...$q) { return $q; } }
function gen() { return 9; }
for ($k = 0; $k < 3; $k++) {
  var_dump(v(1, 2, 3), v(1, 2, 3, 4, 5, 6), v(1, 2, 3, 4, 5, 6, 7, 8), w(1, 2, 3, 4), t(1, 'a', 'b', 'c'));
  var_dump(v(gen(), gen() + 1, v(1, 2)), bt(1, 2, 3), (new M)->m(1, 2, 3, 4), M::s(1, 2, 3));
  try { t(1, 'a', [], 'c'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $f = 'v'; var_dump($f(1, 2, 3)); $c = fn(...$z) => $z; var_dump($c(1, 2, 3));
  var_dump(v(...[1, 2, 3]), v(1, ...[2, 3]), w(...['x' => 1]));
}
"#).1,
        r#"array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(6) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
  [4]=>
  int(5)
  [5]=>
  int(6)
}
array(8) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
  [4]=>
  int(5)
  [5]=>
  int(6)
  [6]=>
  int(7)
  [7]=>
  int(8)
}
array(4) {
  [0]=>
  int(1)
  [1]=>
  array(3) {
    [0]=>
    int(2)
    [1]=>
    int(3)
    [2]=>
    int(4)
  }
  [2]=>
  int(4)
  [3]=>
  array(4) {
    [0]=>
    int(1)
    [1]=>
    int(2)
    [2]=>
    int(3)
    [3]=>
    int(4)
  }
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  array(3) {
    [0]=>
    string(1) "a"
    [1]=>
    string(1) "b"
    [2]=>
    string(1) "c"
  }
}
array(3) {
  [0]=>
  int(9)
  [1]=>
  int(10)
  [2]=>
  array(2) {
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
}
array(1) {
  [0]=>
  string(4) "bt:3"
}
int(4)
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(3)
}
t(): Argument #3 must be of type string, array given, called in t.php on line 11
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(4) {
  [0]=>
  int(1)
  [1]=>
  array(0) {
  }
  [2]=>
  int(1)
  [3]=>
  array(1) {
    [0]=>
    int(1)
  }
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(6) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
  [4]=>
  int(5)
  [5]=>
  int(6)
}
array(8) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
  [4]=>
  int(5)
  [5]=>
  int(6)
  [6]=>
  int(7)
  [7]=>
  int(8)
}
array(4) {
  [0]=>
  int(1)
  [1]=>
  array(3) {
    [0]=>
    int(2)
    [1]=>
    int(3)
    [2]=>
    int(4)
  }
  [2]=>
  int(4)
  [3]=>
  array(4) {
    [0]=>
    int(1)
    [1]=>
    int(2)
    [2]=>
    int(3)
    [3]=>
    int(4)
  }
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  array(3) {
    [0]=>
    string(1) "a"
    [1]=>
    string(1) "b"
    [2]=>
    string(1) "c"
  }
}
array(3) {
  [0]=>
  int(9)
  [1]=>
  int(10)
  [2]=>
  array(2) {
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
}
array(1) {
  [0]=>
  string(4) "bt:3"
}
int(4)
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(3)
}
t(): Argument #3 must be of type string, array given, called in t.php on line 11
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(4) {
  [0]=>
  int(1)
  [1]=>
  array(0) {
  }
  [2]=>
  int(1)
  [3]=>
  array(1) {
    [0]=>
    int(1)
  }
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(6) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
  [4]=>
  int(5)
  [5]=>
  int(6)
}
array(8) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
  [4]=>
  int(5)
  [5]=>
  int(6)
  [6]=>
  int(7)
  [7]=>
  int(8)
}
array(4) {
  [0]=>
  int(1)
  [1]=>
  array(3) {
    [0]=>
    int(2)
    [1]=>
    int(3)
    [2]=>
    int(4)
  }
  [2]=>
  int(4)
  [3]=>
  array(4) {
    [0]=>
    int(1)
    [1]=>
    int(2)
    [2]=>
    int(3)
    [3]=>
    int(4)
  }
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  array(3) {
    [0]=>
    string(1) "a"
    [1]=>
    string(1) "b"
    [2]=>
    string(1) "c"
  }
}
array(3) {
  [0]=>
  int(9)
  [1]=>
  int(10)
  [2]=>
  array(2) {
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
}
array(1) {
  [0]=>
  string(4) "bt:3"
}
int(4)
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(3)
}
t(): Argument #3 must be of type string, array given, called in t.php on line 11
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(4) {
  [0]=>
  int(1)
  [1]=>
  array(0) {
  }
  [2]=>
  int(1)
  [3]=>
  array(1) {
    [0]=>
    int(1)
  }
}
"#
    );
}

/// The release order at a variadic call's return: the compiled variables
/// first, then the extra arguments (`zend_leave_helper`).
#[test]
fn variadic_extras_are_released_after_the_variables() {
    assert_eq!(
        run(r#"<?php
class D { function __construct(public $n) {} function __destruct() { echo "~{$this->n} "; } }
function v($a, ...$rest) { $local = new D('local'); echo "in "; return count($rest); }
function w(...$all) { unset($all); echo "unset "; return 1; }
for ($k = 0; $k < 3; $k++) {
  echo v(new D('a'), new D('b'), new D('c'), new D('d'), new D('e')), "\n";
  echo w(new D('x'), new D('y')), "\n";
  $keep = new D('kept'); echo v(new D('p'), $keep), "\n"; unset($keep); echo "\n";
  echo v(1), "\n";
}
"#)
        .1,
        r#"in ~a ~local ~b ~c ~d ~e 4
unset ~x ~y 1
in ~p ~local 1
~kept 
in ~local 0
in ~a ~local ~b ~c ~d ~e 4
unset ~x ~y 1
in ~p ~local 1
~kept 
in ~local 0
in ~a ~local ~b ~c ~d ~e 4
unset ~x ~y 1
in ~p ~local 1
~kept 
in ~local 0
"#
    );
}
