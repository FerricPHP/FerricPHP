// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! User methods called from native code (magic property methods,
//! `ArrayAccess`, `Iterator`, `__toString()`): the direct call path and
//! the generic one it leaves the rest to.

use super::common;

use php_vm::{Vm, VmOptions};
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

/// [`run`] with the standard library ([`common::vm_with_stdlib`]).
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

fn run(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    let output = String::from_utf8(output).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    output
}

/// `__get()`/`__set()`/`__isset()`/`__unset()`, `ArrayAccess` (appends,
/// `??`, `empty()`, a throwing `offsetSet()`, a backtrace from
/// `offsetUnset()`, a by-reference `offsetGet()` with a static
/// variable), a `#[\Deprecated]` `__toString()`, `Iterator` and
/// generator `IteratorAggregate` loops, the `__get()` recursion guard, a
/// throwing `__toString()` and `__call()`, under `strict_types`.
/// Expected output: php-src's (PHP 8.4 CLI).
#[test]
fn native_to_user_method_calls() {
    let src = r#"<?php
declare(strict_types=1);
class M {
    private $data = [];
    function __get($n) { echo "get $n\n"; return $this->$n ?? strtoupper($n); }
    function __set($n, $v) { echo "set $n\n"; $this->data[$n] = $v; }
    function __isset($n) { return $n === 'yes'; }
    function __unset($n) { echo "unset $n\n"; }
}
$m = new M; var_dump($m->foo, isset($m->yes), isset($m->no)); $m->bar = 1; unset($m->baz);
class A implements ArrayAccess {
    public $d = [];
    function offsetExists(mixed $o): bool { echo "exists ", var_export($o, true), "\n"; return isset($this->d[$o]); }
    function offsetGet(mixed $o): mixed { return $this->d[$o] ?? 'none'; }
    function offsetSet(mixed $o, mixed $v): void { if ($o === null) { $this->d[] = $v; } else { $this->d[$o] = $v; } }
    function offsetUnset(mixed $o): void { unset($this->d[$o]); }
}
class T implements ArrayAccess {
    function offsetExists($o): bool { return true; }
    function offsetGet($o): mixed { return "got $o"; }
    function offsetSet($o, $v): void { throw new RuntimeException("no set $o"); }
    function offsetUnset($o): void { debug_print_backtrace(); }
}
$a = new A; $a['x'] = 1; $a[] = 2; var_dump($a['x'], $a['y'], isset($a['x']), empty($a['x']), $a[0] ?? 'd'); unset($a['x']); var_dump($a->d);
$t = new T; var_dump($t['5']); try { $t['k'] = 1; } catch (RuntimeException $e) { echo get_class($e), ': ', $e->getMessage(), ' line ', $e->getLine(), "\n"; } unset($t[1]);
try { var_dump($t['abc']); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
class R implements ArrayAccess { function offsetExists($o): bool { return true; } function &offsetGet($o): mixed { static $x = 0; $x++; return $x; } function offsetSet($o, $v): void {} function offsetUnset($o): void {} }
$r = new R; var_dump($r[1], $r[2]);
class D { #[\Deprecated("use other")] function __toString(): string { return 'dep'; } }
echo (string) new D, "\n";
class It implements Iterator { private $i = 0; function __construct(private array $a) {} function current(): mixed { return $this->a[$this->i]; } function key(): mixed { return $this->i; } function next(): void { $this->i++; } function rewind(): void { $this->i = 0; } function valid(): bool { return $this->i < count($this->a); } }
foreach (new It(['a', 'b']) as $k => $v) { echo "$k=$v "; } echo "\n";
class G implements IteratorAggregate { function getIterator(): Iterator { yield 1; yield 2; } } foreach (new G as $v) { echo $v; } echo "\n";
class Rec { function __get($n) { return $this->$n; } } var_dump((new Rec)->loop);
class Str { function __toString(): string { throw new LogicException('ts'); } } try { echo new Str; } catch (LogicException $e) { echo 'caught ', $e->getMessage(), "\n"; }
class V { function __call($n, $a) { return "$n:" . count($a); } } $v = new V; echo $v->anything(1, 2), "\n";
"#;
    let expected = r#"get foo
string(3) "FOO"
bool(true)
bool(false)
set bar
unset baz
exists 'x'
exists 'x'
exists 0
int(1)
string(4) "none"
bool(true)
bool(false)
int(2)
array(1) {
  [0]=>
  int(2)
}
string(5) "got 5"
RuntimeException: no set k line 21
#0 t.php(25): T->offsetUnset(1)
string(7) "got abc"
int(1)
int(2)

Deprecated: Method D::__toString() is deprecated, use other in t.php on line 30
dep
0=a 1=b 
12

Warning: Undefined property: Rec::$loop in t.php on line 34
NULL
caught ts
anything:2
"#;
    assert_eq!(run(src), expected);
}

/// The methods native code calls (`ArrayAccess`, `Countable`,
/// `IteratorAggregate`, `Iterator`, `__toString()`, `__get()`, callbacks)
/// end their nested execution with the plain return on the tape
/// (`Vm::return_plain` at the base): values, destructor order, an
/// exception thrown from one, a return value the declared type coerces.
/// Expected output: php-src's (PHP 8.5).
#[test]
fn methods_called_from_native_code_return_on_the_tape() {
    assert_eq!(
        run_std(
            r#"<?php
class D { function __construct(public $n) {} function __destruct() { echo "~D{$this->n} "; } }
class AA implements ArrayAccess, IteratorAggregate, Countable {
  public $d = [];
  function offsetSet($k, $v): void { if ($k === 'boom') throw new Exception("boom"); $this->d[$k] = $v; }
  function offsetGet($k): mixed { return $this->d[$k] ?? new D("miss$k"); }
  function offsetExists($k): bool { return isset($this->d[$k]); }
  function offsetUnset($k): void { unset($this->d[$k]); }
  function getIterator(): Iterator { return new ArrayIterator($this->d); }
  function count(): int { return count($this->d) + $this->extra(); }
  function extra() { return 100; }
}
class S { function __construct(public $n) {} function __toString(): string { return $this->n . "/" . strlen($this->n); } }
class Bad { function __toString(): string { return 42; } }
class G { private $x = ['a' => 1]; function __get($n) { return $this->x[$n] ?? "no-$n"; } function __isset($n) { return $n === 'a'; } }
class It implements Iterator { private $i = 0; function current(): mixed { return $this->i * 10; } function key(): mixed { return "k$this->i"; }
  function next(): void { $this->i++; } function rewind(): void { $this->i = 0; } function valid(): bool { return $this->i < 3; } }
$a = new AA;
for ($i = 0; $i < 3; $i++) { $a[$i] = $i * 2; $a["s$i"] = new D("v$i"); }
echo $a[1], " ", $a[2], " ", isset($a[1]) ? "y" : "n", isset($a[9]) ? "y" : "n", " ", count($a), "\n";
$m = $a[7]; echo get_class($m), " "; unset($m); echo "\n";
unset($a["s1"]); echo "\n";
try { $a['boom'] = 1; } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; }
foreach ($a as $k => $v) echo $k, "=", is_object($v) ? $v->n : $v, " "; echo "\n";
$s = new S("hey"); for ($i = 0; $i < 3; $i++) echo (string)$s, " ", "x$s", " "; echo "\n";
try { echo (string)new Bad; } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$g = new G; echo $g->a, " ", $g->b, " ", isset($g->a) ? 1 : 0, isset($g->q) ? 1 : 0, "\n";
foreach (new It as $k => $v) echo "$k:$v "; echo "\n";
echo implode(",", array_map(fn($x) => $x * 2, [1, 2, 3])), "\n";
$arr = [3, 1, 2]; usort($arr, fn($p, $q) => $p <=> $q); echo implode(",", $arr), "\n";
echo json_encode(array_filter([1, 0, 2, 3], function ($v) { return $v > 1; })), "\n";
$a = null; echo "end\n";
"#
        ),
        r#"2 4 yn 106
D ~Dmiss7 
~Dv1 
caught boom
0=0 s0=v0 1=2 2=4 s2=v2 
hey/3 xhey/3 hey/3 xhey/3 hey/3 xhey/3 
421 no-b 10
k0:0 k1:10 k2:20 
2,4,6
1,2,3
{"2":2,"3":3}
~Dv0 ~Dv2 end
"#
    );
}

/// `(string) $obj` of a user `__toString()` is called at once from the
/// tape (`declined_cast_object`): keys built from objects, a throwing
/// method, an object without one, nested conversions, an exception's own
/// conversion. Expected output: php-src's (PHP 8.5).
#[test]
fn string_casts_of_objects_call_to_string() {
    assert_eq!(
        run_std(
            r#"<?php
class S { function __construct(public $n) {} function __toString(): string { return "<{$this->n}>"; } }
class T { function __toString(): string { throw new RuntimeException("no"); } }
class N {}
class Nest { function __construct(public $in) {} function __toString(): string { return "[" . (string)$this->in . "]"; } }
$s = new S(1); $arr = [];
for ($i = 0; $i < 3; $i++) { $k = new S($i); $arr[(string)$k] = $i; $x = (string)$s; }
echo json_encode($arr), " $x\n";
try { $y = (string)new T; } catch (RuntimeException $e) { echo "caught ", $e->getMessage(), "\n"; }
try { $y = (string)new N; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo (string)new Nest(new Nest(new S("z"))), "\n";
$e = new Exception("msg"); $str = (string)$e; echo strlen($str) > 10 ? "exc ok" : "exc bad", "\n";
$t = new S("tmp"); echo strtoupper((string)$t), " ", (string)(new S("direct")), "\n";
"#
        ),
        r#"{"<0>":0,"<1>":1,"<2>":2} <1>
caught no
Error: Object of class N could not be converted to string
[[<z>]]
exc ok
<TMP> <direct>
"#
    );
}

/// Destructors (`__destruct()` called from the safe point's queue) whose
/// body the tape does not enter return through the plain return at the
/// base (`Vm::return_plain_base`): order of destruction, nested objects,
/// an exception thrown from one, a resurrected object, a destructor
/// returning early, the queue's buffer reused. Expected output: php-src's
/// (PHP 8.5).
#[test]
fn destructors_run_in_order_and_return_plainly() {
    assert_eq!(
        run_std(
            r#"<?php
class D { public $n; public $child; static $keep = [];
  function __construct($n, $child = null) { $this->n = $n; $this->child = $child; }
  function __destruct() { echo "~{$this->n} "; if ($this->n === 'res') { self::$keep[] = $this; } } }
class T { function __destruct() { throw new RuntimeException("from dtor"); } }
class Short { public $x; function __destruct() { $this->x = 1; echo "s "; } }
class Ret { function __destruct() { return; } }
for ($i = 0; $i < 3; $i++) { $d = new D("a$i"); } echo "| "; unset($d); echo "\n";
$x = new D("outer", new D("inner", new D("deep"))); $x = null; echo "\n";
try { $t = new T; unset($t); echo "not reached\n"; } catch (RuntimeException $e) { echo "caught ", $e->getMessage(), "\n"; }
$r = new D("res"); unset($r); echo count(D::$keep), " kept\n";
for ($i = 0; $i < 3; $i++) { new Short; } echo "\n";
for ($i = 0; $i < 3; $i++) { new Ret; } echo "rets\n";
function f() { $l = new D("local"); return 5; } echo f(), "\n";
$arr = [new D("e1"), new D("e2")]; $arr = []; echo "\n";
D::$keep = []; echo "\nend\n";
"#
        ),
        r"~a0 ~a1 | ~a2 
~outer ~inner ~deep 
caught from dtor
~res 1 kept
s s s 
rets
~local 5
~e1 ~e2 

end
"
    );
}

/// Methods native code calls by name (`Vm::call_method_by_name`: SPL's
/// `accept()`) are remembered per class and name: several classes at one
/// call, classes declared later under fresh names, callback and recursive
/// filters. Expected output: php-src's (PHP 8.5).
#[test]
fn methods_called_by_name_from_native_code_per_class() {
    assert_eq!(
        run_std(
            r#"<?php
// methods called by name from native code, cached per class and name
class F1 extends FilterIterator { function accept(): bool { return $this->current() % 2 == 0; } }
class F2 extends FilterIterator { function accept(): bool { return $this->current() > 2; } }
foreach ([new F1(new ArrayIterator([1,2,3,4])), new F2(new ArrayIterator([1,2,3,4])), new F1(new ArrayIterator([5,6]))] as $it) {
  foreach ($it as $k => $v) echo "$k=$v "; echo "| ";
}
echo "\n";
// a class redefined per eval: same name, other class
for ($i = 0; $i < 3; $i++) { $c = "G$i"; eval("class $c extends FilterIterator { function accept(): bool { return \$this->key() != $i; } }"); foreach (new $c(new ArrayIterator([10,20,30])) as $k => $v) echo "$k "; echo "/ "; }
echo "\n";
$it = new CallbackFilterIterator(new ArrayIterator(range(1, 6)), fn($v) => $v % 3 == 0); echo implode(",", iterator_to_array($it, false)), "\n";
class R extends RecursiveFilterIterator { function accept(): bool { return true; } }
$r = new RecursiveIteratorIterator(new R(new RecursiveArrayIterator([1, [2, [3]], 4]))); echo implode(",", iterator_to_array($r, false)), "\n";
"#
        ),
        r"1=2 3=4 | 2=3 3=4 | 1=6 | 
1 2 / 0 2 / 0 1 / 
3,6
1,2,3,4
"
    );
}

/// The iterator methods SPL calls by name on a user iterator it wraps
/// (`valid()`, `current()`, `key()`, `next()`, `rewind()`, `accept()`,
/// `hasChildren()`, `getChildren()`) are kept per class
/// (`Class::named_method`): inherited and overridden methods, a method
/// declared in other case, several classes through one wrapper, a
/// throwing method. Expected output: php-src's (PHP 8.5).
#[test]
fn iterator_methods_called_by_name_per_class() {
    assert_eq!(
        run_std(
            r#"<?php
// user iterators SPL calls by name: per-class methods, inherited and overridden, any case
class It implements Iterator {
  protected $i = 0;
  function __construct(protected array $a) {}
  function current(): mixed { return $this->a[$this->i]; }
  function key(): mixed { return $this->i; }
  function next(): void { $this->i++; }
  function rewind(): void { $this->i = 0; }
  function VALID(): bool { return $this->i < count($this->a); }
}
class Up extends It { function current(): mixed { return strtoupper(parent::current()); } }
class Two extends Up { function valid(): bool { return $this->i < 2; } }
foreach ([new It(['a', 'b', 'c']), new Up(['a', 'b', 'c']), new Two(['a', 'b', 'c']), new It(['z'])] as $o) {
  foreach (new IteratorIterator($o) as $k => $v) echo "$k=$v "; echo "| ";
}
echo "\n";
class Odd extends FilterIterator { function accept(): bool { return $this->key() % 2 == 1; } }
echo implode(",", iterator_to_array(new Odd(new Up(['a', 'b', 'c', 'd'])), false)), "\n";
class RI implements RecursiveIterator {
  private $i = 0;
  function __construct(private array $a) {}
  function current(): mixed { return is_array($this->a[$this->i]) ? 'arr' : $this->a[$this->i]; }
  function key(): mixed { return $this->i; }
  function next(): void { $this->i++; }
  function rewind(): void { $this->i = 0; }
  function valid(): bool { return $this->i < count($this->a); }
  function hasChildren(): bool { return is_array($this->a[$this->i]); }
  function getChildren(): RI { return new RI($this->a[$this->i]); }
}
echo implode(",", iterator_to_array(new RecursiveIteratorIterator(new RI([1, [2, [3, 4]], 5]), RecursiveIteratorIterator::SELF_FIRST), false)), "\n";
class Boom extends It { function current(): mixed { throw new LogicException("boom at {$this->i}"); } }
try { foreach (new IteratorIterator(new Boom([1])) as $v) echo $v; } catch (LogicException $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$l = new LimitIterator(new Up(['p', 'q', 'r', 's']), 1, 2); foreach ($l as $k => $v) echo "$k=$v "; echo "\n";
"#
        ),
        "0=a 1=b 2=c | 0=A 1=B 2=C | 0=A 1=B | 0=z | \nB,D\n1,arr,2,arr,3,4,5\nLogicException: boom at 0\n1=Q 2=R \n"
    );
}

/// Calls whose arguments are class constants (`f(A::X)`,
/// `$o->m(static::X, self::X)`), planned with the constant read from the
/// fetch's cache entry: the first call's miss, a private constant from
/// outside its class (the error, every time), a parameter type refusing
/// the value, an undefined function before its argument's fetch, an
/// unknown class. Expected output: PHP 8.5's.
#[test]
fn calls_with_class_constant_arguments() {
    assert_eq!(
        run_std(
            r#"<?php
// calls whose arguments are class constants: planned, and handed back on a miss
class K { const A = 1; const S = 'str'; const ARR = [1, 2]; private const P = 'p';
  function m($x, $y = 0) { return $x + $y; }
  function viaStatic() { $r = 0; for ($i = 0; $i < 5; $i++) { $r += $this->m(static::A, self::A); } return $r; }
  static function priv() { return f(self::P); } }
class K2 extends K { const A = 10; }
function f($x) { return is_array($x) ? count($x) : $x; }
function g(int $x, string $s) { return "$x:$s"; }
$o = new K; $t = 0;
for ($i = 0; $i < 5; $i++) { $t += f(K::A); $t += $o->m(K::A, K2::A); echo g(K::A, K::S), " "; }
echo "\n", $t, " ", f(K::ARR), " ", (new K)->viaStatic(), " ", (new K2)->viaStatic(), " ", K::priv(), "\n";
try { for ($i = 0; $i < 2; $i++) echo f(K::P); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { for ($i = 0; $i < 2; $i++) echo g(K::S, K::S); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo nope(K::A); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { echo f(Missing::A); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#
        ),
        r#"1:str 1:str 1:str 1:str 1:str 
60 2 10 55 p
Error: Cannot access private constant K::P
TypeError: g(): Argument #1 ($x) must be of type int, string given, called in t.php on line 14
Call to undefined function nope()
Class "Missing" not found
"#
    );
}

/// Closures called directly (`$f()`): bound and by-reference `use` variables, `$this` of a closure made in a method, a closure freed after its call, one unsetting itself, static closures, closures with static variables, recursion, `Closure::bind`. Expected output: php-src's (PHP 8.5).
#[test]
fn closure_calls_return_plainly() {
    assert_eq!(
        run_std(
            r#"<?php
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~{$this->n} "; } }
class K { public $v = 5; function make() { return fn($x) => $x + $this->v; } function maker2() { return function ($x) { return $x * $this->v; }; } }
$k = 3; $f = fn($x) => $x + $k; $g = function ($x) use ($k, &$acc) { $acc += $x; return $x * $k; };
for ($i = 0; $i < 3; $i++) echo $f($i), ",", $g($i), " "; echo "acc=$acc\n";
$o = new K; $m = $o->make(); $m2 = $o->maker2(); for ($i = 0; $i < 3; $i++) echo $m($i), "/", $m2($i), " "; echo "\n";
// closure freed while/after its call
$h = function () { return new D("ret"); }; $r = $h(); unset($h); echo $r->n, " "; unset($r); echo "\n";
echo (function ($a) { return $a . "!"; })("iife"), "\n";
$once = function () use (&$once) { $once = null; return "self-unset"; }; echo $once(), " ", var_export($once, true), "\n";
$dd = new D("captured"); $c = function () use ($dd) { return $dd->n; }; unset($dd); echo $c(), " "; unset($c); echo "| after\n";
function gen() { $s = static fn($x) => $x * 2; return $s(21); } echo gen(), "\n";
$cnt = function () { static $n = 0; return ++$n; }; echo $cnt(), $cnt(), $cnt(), "\n";
$rec = function ($n) use (&$rec) { return $n <= 0 ? 0 : $n + $rec($n - 1); }; echo $rec(10), "\n";
echo implode(",", array_map(fn($x) => $x * $k, [1, 2, 3])), "\n";
$bound = Closure::bind(function () { return $this->v; }, new K, K::class); echo $bound(), "\n";
echo memory_get_usage() > 0 ? "mem ok" : "", "\n";
"#
        ),
        r"3,0 4,3 5,6 acc=3
5/0 6/5 7/10 
ret ~ret 
iife!
self-unset NULL
captured ~captured | after
42
123
55
3,6,9
5
mem ok
"
    );
}

/// Callbacks native code calls (`array_map()`, `array_filter()`, `usort()`, `array_walk()`) on frames readied by `calls::push_callback_from_native`: methods and static methods as callbacks, `$this` in an arrow function, defaults, typed parameters and returns, a type error, an exception, destructors of results, `func_num_args()` and `debug_backtrace()`. Expected output: php-src's (PHP 8.5).
#[test]
fn callbacks_from_builtins_return_plainly() {
    assert_eq!(
        run_std(
            r#"<?php
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~{$this->n} "; } }
class S { public $f = 10; function m($x) { return $x + $this->f; } static function st($x) { return $x * 2; } function viaThis() { return array_map(fn($x) => $x + $this->f, [1, 2]); } }
$k = 2; $s = new S;
echo implode(",", array_map(fn($x) => $x * $k, [1, 2, 3])), "\n";
echo implode(",", array_map([$s, 'm'], [1, 2])), " ", implode(",", array_map('S::st', [1, 2])), " ", implode(",", $s->viaThis()), "\n";
echo implode(",", array_filter([1, 2, 3, 4, 5], function ($v) use ($k) { return $v % $k == 0; })), "\n";
$a = [5, 3, 9, 1]; usort($a, fn($x, $y) => $x <=> $y); echo implode(",", $a), "\n";
echo implode(",", array_map(fn($x, $y = 7) => $x + $y, [1, 2])), "\n";
echo implode(",", array_map(function (int $x): string { return "<$x>"; }, [1, 2])), "\n";
try { array_map(function (int $x) { return $x; }, ["no"]); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { array_map(function ($x) { throw new RuntimeException("cb $x"); }, [1]); } catch (RuntimeException $e) { echo "caught ", $e->getMessage(), "\n"; }
$objs = array_map(fn($i) => new D("m$i"), [1, 2]); echo count($objs), " "; $objs = null; echo "\n";
$sum = 0; array_walk($a, function ($v) use (&$sum) { $sum += $v; }); echo $sum, "\n";
echo implode(",", array_map(fn($x) => func_num_args(), [1, 2])), "\n";
function cbt($x) { return count(debug_backtrace()); } echo implode(",", array_map('cbt', [1])), "\n";
echo json_encode(array_map(null, [1, 2], [3, 4])), "\n";
$gen = function () { yield 1; yield 2; }; echo implode(",", iterator_to_array($gen())), "\n";
echo implode(",", array_map(fn($x) => strtoupper($x), ['a', 'b'])), "\n";
"#
        ),
        r"2,4,6
11,12 2,4 11,12
2,4
1,3,5,9
8,9
<1>,<2>
TypeError: {closure:t.php:11}(): Argument #1 ($x) must be of type int, string given
caught cb 1
2 ~m1 ~m2 
18
1,1
2
[[1,3],[2,4]]
1,2
A,B
"
    );
}
