// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Class constant fetches: the ones the compiler substitutes
//! (`zend_try_ct_eval_class_const()`) and the ones served from the
//! run-time cache.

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

fn run_std(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    let output = String::from_utf8(output).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    output
}

/// `self::X` and `ThisClass::X` of a constant the class declared before
/// the method are substituted; not one declared after it, a deprecated
/// one, one in a closure (whose scope can be rebound) by `self`, a trait's
/// or an enum case; a parameter default keeps the constant's name for
/// reflection. Expected output: PHP 8.5's.
#[test]
fn class_constants_substituted_at_compile_time() {
    assert_eq!(
        run_std(
            r#"<?php
// class constants substituted at compile time and the ones that are not
class A {
    const X = 1;
    const ARR = ['a' => 1, 'b' => [2]];
    #[\Deprecated("old")] const OLD = 'old';
    function get() { return [self::X, A::X, \A::X, self::ARR['b'][0], self::LATER, self::OLD]; }
    function closure() { return function () { return self::X; }; }
    function arrow() { return fn() => [self::X, A::X]; }
    function def($p = self::X, $q = A::X) { return $p + $q; }
    const LATER = 'later';
}
class B { const X = 2; }
$a = new A;
var_dump($a->get());
$c = $a->closure(); echo $c(), " ", Closure::bind($c, null, B::class)(), "\n";
$f = $a->arrow(); echo json_encode($f()), " ", json_encode(Closure::bind($f, null, B::class)()), "\n";
echo $a->def(), "\n";
$r = new ReflectionMethod('A', 'def');
foreach ($r->getParameters() as $p) { var_dump($p->isDefaultValueConstant(), $p->getDefaultValueConstantName()); }
trait T { const TC = 't'; function tc() { return [self::TC, static::class]; } }
class UsesT { use T; }
echo json_encode((new UsesT)->tc()), "\n";
class Child extends A { const X = 10; function mine() { return [self::X, parent::X, static::X]; } }
echo json_encode((new Child)->mine()), " ", json_encode((new Child)->get()[0]), "\n";
enum E: int { case One = 1; const C = 5; function v() { return [self::C, self::One->value]; } }
echo json_encode(E::One->v()), "\n";
$anon = new class { const Z = 'z'; function z() { return self::Z; } }; echo $anon->z(), "\n";
class Priv { private const P = 'p'; protected const Q = 'q'; function pq() { return self::P . self::Q; } }
echo (new Priv)->pq(), "\n";
"#
        ),
        r#"
Deprecated: Constant A::OLD is deprecated, old in t.php on line 7
array(6) {
  [0]=>
  int(1)
  [1]=>
  int(1)
  [2]=>
  int(1)
  [3]=>
  int(2)
  [4]=>
  string(5) "later"
  [5]=>
  string(3) "old"
}
1 2
[1,1] [2,1]
2
bool(true)
string(7) "self::X"
bool(true)
string(4) "A::X"
["t","UsesT"]
[10,1,10] 
Deprecated: Constant A::OLD is deprecated, old in t.php on line 7
1
[5,1]
z
pq
"#
    );
}

/// Hits of the run-time cache: `static::` through two classes, inherited
/// `self::`, `parent::`, named, protected and private constants through
/// their scopes, an array element, a string stored into a variable
/// holding a string, and a private constant outside its class (the
/// error, every time). Expected output: PHP 8.5's.
#[test]
fn class_constants_from_the_run_time_cache() {
    assert_eq!(
        run_std(
            r#"<?php
// class constant fetches served from the run-time cache: static::, inherited self::, named, private/protected through scopes
class P { const C = 7; const S = 'str'; protected const PR = 'prot'; const ARR = [1, 2]; }
class O extends P { const D = 5; private const PV = 'priv';
  function run() { $r = []; for ($i = 0; $i < 3; $i++) { $r[] = [static::D, self::C, P::C, self::S, parent::C, static::PR, self::PV, O::ARR[1]]; $x = static::S; $x .= '!'; $r[] = $x; } return $r; }
  static function viaStatic() { return static::D; } }
class Q extends O { const D = 50; }
echo json_encode((new O)->run()[0]), json_encode((new O)->run()[1]), "\n";
echo json_encode((new Q)->run()[0]), "\n";
foreach ([O::class, Q::class, O::class, Q::class] as $c) echo $c::viaStatic(), " "; echo "\n";
function outside() { $r = []; foreach ([1, 2] as $_) { $r[] = O::D; $r[] = P::S; try { $r[] = O::PV; } catch (Error $e) { $r[] = $e->getMessage(); } } return $r; }
echo json_encode(outside()), "\n";
$s = 'tmp'; for ($i = 0; $i < 3; $i++) { $s = O::S; } echo $s, "\n";
"#
        ),
        r#"[5,7,7,"str",7,"prot","priv",2]"str!"
[50,7,7,"str",7,"prot","priv",2]
5 50 5 50 
[5,"str","Cannot access private constant O::PV",5,"str","Cannot access private constant O::PV"]
str
"#
    );
}

/// `self::ARR` of an array constant is fetched at run time, not
/// substituted: a substituted literal was a second handle to the
/// constant's array, and `debug_zval_dump` showed its nested array with a
/// count of 4. Expected output: PHP 8.5's.
#[test]
fn array_constants_keep_their_counts() {
    assert_eq!(
        run_std(
            r#"<?php
class A { const ARR = [1, 'two' => [3]]; const S = 'x';
  function f() { return self::ARR; }
  function g() { return [self::S, self::ARR]; } }
$a = new A;
debug_zval_dump($a->f()); debug_zval_dump(A::ARR); debug_zval_dump($a->g());
"#
        ),
        r#"array(2) refcount(2){
  [0]=>
  int(1)
  ["two"]=>
  array(1) packed refcount(1){
    [0]=>
    int(3)
  }
}
array(2) refcount(2){
  [0]=>
  int(1)
  ["two"]=>
  array(1) packed refcount(1){
    [0]=>
    int(3)
  }
}
array(2) packed refcount(1){
  [0]=>
  string(1) "x" interned
  [1]=>
  array(2) refcount(2){
    [0]=>
    int(1)
    ["two"]=>
    array(1) packed refcount(1){
      [0]=>
      int(3)
    }
  }
}
"#
    );
}
