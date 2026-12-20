// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Builtin method calls that take a short way: `ArrayIterator`'s
//! `current()`/`key()`/`valid()` read without the host while the storage
//! is its own and its iterator attached (after unset, append, a shared
//! copy, references, object storage, a subclass, clone, serialization the
//! general way runs), and frameless method calls whose trailing defaults
//! go on the VM stack (`SplObjectStorage::count()`, `DateTime::setTime()`).
//! SPL's reads the call answers from the object without the handler
//! (`ext::QuickMethodFn`): a destructor the released object runs, an
//! unused result, a subclass's override, an empty list's exception,
//! arguments passed, callables.
//! The getters of `Exception` and `Error` read the same way: redeclared,
//! unset (an untyped one warns, a typed one throws) and unserialized
//! properties of the wrong type.
//! Without arguments on a variable or `$this`, `INIT_METHOD_CALL` answers
//! such a read for its `DO_FCALL`: in expressions, unused, dynamic names
//! and first-class callables (which take the general way).
//! `DateTime::getTimestamp()` reads an up-to-date timestamp: after
//! `modify()`, `setTime()`, `setDate()`, `setTimezone()`, on an
//! uninitialised object and with a user override.
//! `iterator_to_array()`/`iterator_count()` of an `ArrayObject` that
//! iterates its own array read it directly (references kept, holes,
//! `exchangeArray()`; a `getIterator()` override, another iterator class,
//! object storage and a lazy object take the iterator). Reflection of the
//! SPL functions: `Traversable|array` parameters, `getClass()` of one-class
//! unions, and the extension SPL, random and date functions belong to.
//! Loops repeat the calls so the later rounds take the short way.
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
fn array_iterator_reads_match_php() {
    assert_eq!(
        run(r#####"<?php
function show($it) { $o=[]; for ($i=0;$i<3;$i++) { $o[] = [$it->valid(), $it->key(), $it->current()]; } echo json_encode($o), "\n"; }
$it = new ArrayIterator(['a'=>1,'b'=>2,'c'=>3]);
show($it); $it->next(); show($it);
unset($it['b']); show($it); $it->next(); show($it);
$it['d'] = 4; show($it); $it->next(); show($it); $it->next(); show($it);
$it->rewind(); show($it);
$copy = $it->getArrayCopy(); show($it); $it->next(); show($it); $it['z']=9; show($it); var_dump($copy);
$arr = [1,2,3]; $it2 = new ArrayIterator($arr); $it2->next(); $arr[] = 4; show($it2);
$o = new stdClass; $o->x = 1; $o->y = 2; $it3 = new ArrayIterator($o); show($it3); $it3->next(); show($it3); $o->x = 5; $o->z=3; $it3->next(); show($it3);
class Sub extends ArrayIterator { function current(): mixed { return 'sub'.parent::current(); } }
$s = new Sub([7,8]); show($s); $s->next(); show($s);
$r = new RecursiveArrayIterator([[1],2]); show($r); $r->next(); show($r);
$x = 1; $ri = new ArrayIterator([&$x, 2]); show($ri); $x = 10; show($ri);
foreach ($it as $k => $v) { echo "$k=$v,", $it->key(), $it->current(), $it->valid() ? 'T':'F', "\n"; }
$e = new ArrayIterator([]); show($e);
$it4 = new ArrayIterator([1,2,3]); foreach ($it4 as $k=>$v) { if ($k==0) $it4->offsetUnset(1); echo $it4->current(), ";"; } echo "\n";
$it5 = new ArrayIterator([1,2]); $it5->seek(1); show($it5); $it5[] = 7; show($it5);
$ao = new ArrayObject([1,2]); $gi = $ao->getIterator(); show($gi); $ao[] = 3; $gi->next(); $gi->next(); show($gi);
$s2 = serialize($it5); $u = unserialize($s2); show($u);
$c = clone $it5; $c->next(); show($c); show($it5);
function g() { $i = new ArrayIterator([1,2,3]); $t=0; for ($i->rewind(); $i->valid(); $i->next()) $t += $i->current() * $i->key(); return $t; } for ($n=0;$n<3000;$n++) $q = g(); var_dump($q);
"#####),
        r#####"[[true,"a",1],[true,"a",1],[true,"a",1]]
[[true,"b",2],[true,"b",2],[true,"b",2]]
[[true,"c",3],[true,"c",3],[true,"c",3]]
[[false,null,null],[false,null,null],[false,null,null]]
[[true,"d",4],[true,"d",4],[true,"d",4]]
[[false,null,null],[false,null,null],[false,null,null]]
[[false,null,null],[false,null,null],[false,null,null]]
[[true,"a",1],[true,"a",1],[true,"a",1]]
[[true,"a",1],[true,"a",1],[true,"a",1]]
[[true,"c",3],[true,"c",3],[true,"c",3]]
[[true,"c",3],[true,"c",3],[true,"c",3]]
array(3) {
  ["a"]=>
  int(1)
  ["c"]=>
  int(3)
  ["d"]=>
  int(4)
}
[[true,1,2],[true,1,2],[true,1,2]]

Deprecated: ArrayIterator::__construct(): Using an object as a backing array for ArrayIterator is deprecated, as it allows violating class constraints and invariants in Standard input code on line 10
[[true,"x",1],[true,"x",1],[true,"x",1]]
[[true,"y",2],[true,"y",2],[true,"y",2]]
[[true,"z",3],[true,"z",3],[true,"z",3]]
[[true,0,"sub7"],[true,0,"sub7"],[true,0,"sub7"]]
[[true,1,"sub8"],[true,1,"sub8"],[true,1,"sub8"]]
[[true,0,[1]],[true,0,[1]],[true,0,[1]]]
[[true,1,2],[true,1,2],[true,1,2]]
[[true,0,1],[true,0,1],[true,0,1]]
[[true,0,10],[true,0,10],[true,0,10]]
a=1,a1T
c=3,c3T
d=4,d4T
z=9,z9T
[[false,null,null],[false,null,null],[false,null,null]]
1;3;
[[true,1,2],[true,1,2],[true,1,2]]
[[true,1,2],[true,1,2],[true,1,2]]
[[true,0,1],[true,0,1],[true,0,1]]
[[true,2,3],[true,2,3],[true,2,3]]
[[true,0,1],[true,0,1],[true,0,1]]
[[true,1,2],[true,1,2],[true,1,2]]
[[true,1,2],[true,1,2],[true,1,2]]
int(8)
"#####
    );
}

#[test]
fn method_defaults_on_the_vm_stack_match_php() {
    assert_eq!(
        run(r#####"<?php
$s = new SplObjectStorage; $s[new stdClass] = 1; $s[new stdClass] = [1,2];
for ($i=0;$i<3;$i++) { echo $s->count(), $s->count(COUNT_RECURSIVE), "\n"; }
try { $s->count('x'); } catch (Throwable $t) { echo get_class($t), ': ', $t->getMessage(), "\n"; }
$d = new DateTime('2020-01-02 03:04:05', new DateTimeZone('UTC'));
for ($i=0;$i<3;$i++) { echo $d->setTime(5, 6)->format('c'), $d->setTime(5, 6, 7, 8)->format(' c u'), "\n"; }
"#####),
        r#####"22
22
22
TypeError: SplObjectStorage::count(): Argument #1 ($mode) must be of type int, string given
2020-01-02T05:06:00+00:00 2020-01-02T05:06:07+00:00 000008
2020-01-02T05:06:00+00:00 2020-01-02T05:06:07+00:00 000008
2020-01-02T05:06:00+00:00 2020-01-02T05:06:07+00:00 000008
"#####
    );
}

#[test]
fn quick_method_reads_match_php() {
    assert_eq!(
        run(r#####"<?php
class D extends SplStack { public $n; function __destruct() { echo "dtor {$this->n}\n"; } }
function mk($n) { $d = new D; $d->n = $n; $d->push($n); return $d; }
for ($i = 0; $i < 3; $i++) { echo mk($i)->top(), "\n"; echo mk($i)->count(), "\n"; }
for ($i = 0; $i < 3; $i++) { mk("u$i")->count(); }
$s = new SplStack;
for ($i = 0; $i < 3; $i++) { try { $s->top(); } catch (RuntimeException $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
$s->push(1); $s->push([1,2]);
for ($i = 0; $i < 3; $i++) { var_dump($s->top(), $s->bottom(), $s->count()); }
$o = new SplObjectStorage; for ($i = 0; $i < 3; $i++) { var_dump($o->count(), $o->count(COUNT_RECURSIVE)); }
try { $o->count(1, 2); } catch (Throwable $t) { echo get_class($t), ': ', $t->getMessage(), "\n"; }
$f = new SplFixedArray(3); for ($i = 0; $i < 3; $i++) { var_dump($f->getSize(), $f->count(), count($f)); }
class C extends ArrayObject { function count(): int { return 42; } }
$c = new C([1]); for ($i = 0; $i < 3; $i++) { var_dump($c->count(), count($c)); }
$a = new ArrayObject([1, 2, 3]); for ($i = 0; $i < 3; $i++) { var_dump($a->count()); $a[] = $i; }
$self = new ArrayObject([], ArrayObject::STD_PROP_LIST); for ($i = 0; $i < 3; $i++) var_dump($self->count());
$it = new ArrayIterator([1, 2]); $r = &$it; for ($i = 0; $i < 3; $i++) { var_dump($r->current()); }
$fn = [$s, 'top']; for ($i = 0; $i < 3; $i++) var_dump($fn());
$cl = $s->top(...); for ($i = 0; $i < 3; $i++) var_dump($cl());
function t() { $q = new SplQueue; $q->enqueue(1); $x = 0; for ($i = 0; $i < 5000; $i++) $x += $q->count() + $q->top(); return $x; } var_dump(t());
"#####),
        r#####"dtor 0
0
dtor 0
1
dtor 1
1
dtor 1
1
dtor 2
2
dtor 2
1
dtor u0
dtor u1
dtor u2
RuntimeException: Can't peek at an empty datastructure
RuntimeException: Can't peek at an empty datastructure
RuntimeException: Can't peek at an empty datastructure
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(1)
int(2)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(1)
int(2)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(1)
int(2)
int(0)
int(0)
int(0)
int(0)
int(0)
int(0)
ArgumentCountError: SplObjectStorage::count() expects at most 1 argument, 2 given
int(3)
int(3)
int(3)
int(3)
int(3)
int(3)
int(3)
int(3)
int(3)
int(42)
int(42)
int(42)
int(42)
int(42)
int(42)
int(3)
int(4)
int(5)
int(0)
int(0)
int(0)
int(1)
int(1)
int(1)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(10000)
"#####
    );
}

#[test]
fn exception_getters_match_php() {
    assert_eq!(
        run(r#####"<?php
class M extends Exception { protected $message = 'redecl'; protected $code = 'x'; }
class N extends Exception { public function __construct() {} }
class P extends Exception { function __construct() { unset($this->message, $this->line); } }
class Q extends Error { public $extra = 1; }
$list = [new Exception('a', 3), new M, new M('given', 5), new N, new P, new Q('q', 9), new ErrorException('ee', 1, E_WARNING, 'f.php', 77), new TypeError('t')];
foreach ($list as $e) {
    for ($i = 0; $i < 3; $i++) {
        try { echo get_class($e), '|'; var_dump($e->getMessage(), $e->getCode(), basename($e->getFile()), $e->getLine()); }
        catch (Throwable $t) { echo get_class($t), ': ', $t->getMessage(), "\n"; }
    }
}
$w = unserialize('O:9:"Exception":2:{s:10:"' . "\0*\0" . 'message";a:0:{}s:7:"' . "\0*\0" . 'code";a:0:{}}');
for ($i = 0; $i < 3; $i++) { var_dump($w->getMessage(), $w->getCode()); }
$x = new Exception('r'); $ref = &Closure::bind(function &() { return $this->message; }, $x, Exception::class)();
for ($i = 0; $i < 3; $i++) { var_dump($x->getMessage()); }
function t() { $e = new RuntimeException('m', 2); $n = 0; for ($i = 0; $i < 5000; $i++) $n += strlen($e->getMessage()) + $e->getCode() + $e->getLine(); return $n; } var_dump(t());
"#####),
        r#####"Exception|string(1) "a"
int(3)
string(19) "Standard input code"
int(6)
Exception|string(1) "a"
int(3)
string(19) "Standard input code"
int(6)
Exception|string(1) "a"
int(3)
string(19) "Standard input code"
int(6)
M|string(6) "redecl"
string(1) "x"
string(19) "Standard input code"
int(6)
M|string(6) "redecl"
string(1) "x"
string(19) "Standard input code"
int(6)
M|string(6) "redecl"
string(1) "x"
string(19) "Standard input code"
int(6)
M|string(5) "given"
int(5)
string(19) "Standard input code"
int(6)
M|string(5) "given"
int(5)
string(19) "Standard input code"
int(6)
M|string(5) "given"
int(5)
string(19) "Standard input code"
int(6)
N|string(0) ""
int(0)
string(19) "Standard input code"
int(6)
N|string(0) ""
int(0)
string(19) "Standard input code"
int(6)
N|string(0) ""
int(0)
string(19) "Standard input code"
int(6)
P|
Warning: Undefined property: P::$message in Standard input code on line 9
Error: Typed property Exception::$line must not be accessed before initialization
P|
Warning: Undefined property: P::$message in Standard input code on line 9
Error: Typed property Exception::$line must not be accessed before initialization
P|
Warning: Undefined property: P::$message in Standard input code on line 9
Error: Typed property Exception::$line must not be accessed before initialization
Q|string(1) "q"
int(9)
string(19) "Standard input code"
int(6)
Q|string(1) "q"
int(9)
string(19) "Standard input code"
int(6)
Q|string(1) "q"
int(9)
string(19) "Standard input code"
int(6)
ErrorException|string(2) "ee"
int(1)
string(5) "f.php"
int(77)
ErrorException|string(2) "ee"
int(1)
string(5) "f.php"
int(77)
ErrorException|string(2) "ee"
int(1)
string(5) "f.php"
int(77)
TypeError|string(1) "t"
int(0)
string(19) "Standard input code"
int(6)
TypeError|string(1) "t"
int(0)
string(19) "Standard input code"
int(6)
TypeError|string(1) "t"
int(0)
string(19) "Standard input code"
int(6)

Warning: Undefined property: Exception::$message in Standard input code on line 14

Warning: Undefined property: Exception::$code in Standard input code on line 14
string(0) ""
NULL

Warning: Undefined property: Exception::$message in Standard input code on line 14

Warning: Undefined property: Exception::$code in Standard input code on line 14
string(0) ""
NULL

Warning: Undefined property: Exception::$message in Standard input code on line 14

Warning: Undefined property: Exception::$code in Standard input code on line 14
string(0) ""
NULL

Warning: Cannot bind closure to scope of internal class Exception, this will be an error in PHP 9 in Standard input code on line 15

Fatal error: Uncaught Error: Value of type null is not callable in Standard input code:15
Stack trace:
#0 {main}
  thrown in Standard input code on line 15
"#####
    );
}

#[test]
fn unset_exception_properties_match_php() {
    assert_eq!(
        run(r#####"<?php
class P extends Exception { function __construct() { unset($this->file, $this->message, $this->code); } }
class E2 extends Error { function __construct() { unset($this->line); } }
$e = new P; foreach (['getFile','getMessage','getCode','getTrace','getPrevious'] as $m) { try { var_dump($e->$m()); } catch (Error $t) { echo $t->getMessage(), "\n"; } }
try { var_dump((new E2)->getLine()); } catch (Error $t) { echo $t->getMessage(), "\n"; }
class U extends Exception { function __construct() { unset($this->trace, $this->previous); } }
$u = new U; foreach (['getTrace','getPrevious','getTraceAsString'] as $m) { try { var_dump($u->$m()); } catch (Error $t) { echo $t->getMessage(), "\n"; } }
"#####),
        r#####"Typed property Exception::$file must not be accessed before initialization

Warning: Undefined property: P::$message in Standard input code on line 4
string(0) ""

Warning: Undefined property: P::$code in Standard input code on line 4
NULL
array(0) {
}
NULL
Typed property Error::$line must not be accessed before initialization
array(0) {
}
NULL
string(9) "#0 {main}"
"#####
    );
}

#[test]
fn quick_reads_at_init_method_call_match_php() {
    assert_eq!(
        run(r#####"<?php
class S extends SplStack { function n() { $t = 0; for ($i = 0; $i < 2000; $i++) { $t += $this->count(); $this->count(); } return $t . '/' . $this->top(); } }
$s = new S; $s->push(5); $s->push(6); echo $s->n(), "\n";
class E extends RuntimeException { function m() { return $this->getMessage() . $this->getCode() . $this->getLine(); } }
$e = new E('msg', 4); for ($i = 0; $i < 3; $i++) echo $e->m(), "\n";
$q = new SplQueue; $q[] = 'a'; $a = [];
for ($i = 0; $i < 3; $i++) { $a[$q->count()] = $q->top() . $q->bottom(); if ($q->count() > 0 && $q->top() === 'a') echo "ok$i\n"; }
var_dump($a, $q->count() + $q->count() * 2, [$q->count(), $q->top()]);
$it = new ArrayIterator(['x' => 1, 'y' => 2]);
for ($it->rewind(); $it->valid(); $it->next()) { echo $it->key(), '=', $it->current(), ' ', $it->valid() ? 'v' : '-', "\n"; }
$e2 = null; try { $e2->getMessage(); } catch (Error $t) { echo $t->getMessage(), "\n"; }
$n = 'getMessage'; echo $e->$n(), "\n";
echo $e->getMessage(...)(), "\n";
"#####),
        r#####"4000/6
msg45
msg45
msg45
ok0
ok1
ok2
array(1) {
  [1]=>
  string(2) "aa"
}
int(3)
array(2) {
  [0]=>
  int(1)
  [1]=>
  string(1) "a"
}
x=1 v
y=2 v
Call to a member function getMessage() on null
msg
msg
"#####
    );
}

#[test]
fn date_timestamp_reads_match_php() {
    assert_eq!(
        run(r#####"<?php
date_default_timezone_set('Europe/Zurich');
$d = new DateTime('2020-03-29 01:30:00');
for ($i = 0; $i < 3; $i++) { echo $d->getTimestamp(), ' '; $d->modify('+1 hour'); echo $d->getTimestamp(), ' '; $d->setTime(2, 30); echo $d->getTimestamp(), ' ', $d->format('c'), "\n"; }
$d->setDate(1901, 12, 13); echo $d->getTimestamp(), "\n"; $d->setTimezone(new DateTimeZone('America/New_York')); echo $d->getTimestamp(), "\n";
$d->setTimestamp(PHP_INT_MAX >> 20); echo $d->getTimestamp(), ' ', $d->format('Y'), "\n";
$im = new DateTimeImmutable('@1700000000.5'); for ($i = 0; $i < 3; $i++) { echo $im->getTimestamp(), ' '; $im = $im->add(new DateInterval('P1M')); } echo "\n";
class U extends DateTime { function __construct() {} }
$u = new U; for ($i = 0; $i < 3; $i++) { try { echo $u->getTimestamp(); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
class V extends DateTimeImmutable { public function getTimestamp(): int { return 7; } }
$v = new V('2000-01-01'); for ($i = 0; $i < 3; $i++) echo $v->getTimestamp(), ' ', $v->format('U'), "\n";
$x = new DateTime('2021-06-01 12:00', new DateTimeZone('+05:30')); for ($i = 0; $i < 3; $i++) { echo $x->getTimestamp(), "\n"; $x->setISODate(2021, 1, $i + 1); }
$y = DateTime::createFromFormat('Y-m-d', '2022-02-30'); echo $y->getTimestamp() > 0 ? 'ok' : 'no', "\n";
$z = new DateTime('last day of next month 25:00'); echo $z->getTimestamp() == strtotime('last day of next month 25:00') ? 'same' : 'diff', "\n";
function t() { $d = new DateTime('2000-01-01 UTC'); $s = 0; for ($i = 0; $i < 3000; $i++) { $s += $d->getTimestamp() % 7; } return $s; } echo t(), "\n";
"#####),
        r#####"1585441800 1585445400 1585445400 2020-03-29T03:30:00+02:00
1585445400 1585449000 1585445400 2020-03-29T03:30:00+02:00
1585445400 1585449000 1585445400 2020-03-29T03:30:00+02:00
-2147549400
-2147549400
8796093022207 280707
1700000000 1702592000 1705270400 
DateObjectError: Object of type U (inheriting DateTime) has not been correctly initialized by calling parent::__construct() in its constructor
DateObjectError: Object of type U (inheriting DateTime) has not been correctly initialized by calling parent::__construct() in its constructor
DateObjectError: Object of type U (inheriting DateTime) has not been correctly initialized by calling parent::__construct() in its constructor
7 946681200
7 946681200
7 946681200
1622529000
1609741800
1609828200
ok

Fatal error: Uncaught DateMalformedStringException: Failed to parse time string (last day of next month 25:00) at position 23 (2): Unexpected character in Standard input code:14
Stack trace:
#0 Standard input code(14): DateTime->__construct('last day of nex...')
#1 {main}
  thrown in Standard input code on line 14
"#####
    );
}

#[test]
fn iterator_to_array_of_array_objects_matches_php() {
    assert_eq!(
        run(r#####"<?php
$x = 1; $ao = new ArrayObject(['a' => &$x, 5 => 2, '7' => 3]);
$r = iterator_to_array($ao); $r['a'] = 9; var_dump($x); var_dump($r);
$l = iterator_to_array($ao, false); $l[0] = 8; var_dump($x); var_dump($l);
$p = new ArrayObject([3, 1]); $it = $p->getIterator(); var_dump($it->current()); iterator_to_array($p); var_dump($it->current(), iterator_count($p));
$arr = [1, 2]; $q = new ArrayObject($arr); $res = iterator_to_array($q); $res[] = 3; var_dump(count($q), count($arr));
$o = new stdClass; $o->a = 1; $o->b = 2; var_dump(iterator_to_array(new ArrayObject($o)));
class MyIt extends ArrayIterator { function current(): mixed { return 'my'; } }
$m = new ArrayObject([1, 2], 0, 'MyIt'); var_dump(iterator_to_array($m));
class Sub extends ArrayObject {} var_dump(iterator_to_array(new Sub(['z' => 1])));
$c = new ArrayObject([1, 2, 3], 0, 'arrayiterator'); var_dump(iterator_to_array($c, false), iterator_count($c));
$c->setIteratorClass('MyIt'); var_dump(iterator_to_array($c), iterator_count($c));
class G extends ArrayObject { function getIterator(): Iterator { echo "G::getIterator\n"; return new ArrayIterator(['g' => 1]); } }
var_dump(iterator_to_array(new G([1])), iterator_count(new G([1])));
$h = new ArrayObject([0 => 'a', 1 => 'b', 2 => 'c']); unset($h[1]); $h[] = 'd'; var_dump(iterator_to_array($h), iterator_to_array($h, false), iterator_count($h));
$h->exchangeArray(['x' => 'y']); var_dump(iterator_to_array($h));
$r = new ReflectionClass(ArrayObject::class); $lazy = $r->newLazyGhost(function ($o) { echo "init\n"; $o->__construct(['l' => 1]); });
var_dump(iterator_to_array($lazy));
$e = new ArrayObject(); var_dump(iterator_to_array($e), iterator_count($e));
$big = new ArrayObject(range(1, 5)); $t = 0; for ($i = 0; $i < 2000; $i++) { $t += count(iterator_to_array($big)) + iterator_count($big); } var_dump($t);
"#####),
        r#####"int(9)
array(3) {
  ["a"]=>
  &int(9)
  [5]=>
  int(2)
  [7]=>
  int(3)
}
int(8)
array(3) {
  [0]=>
  &int(8)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
int(3)
int(3)
int(2)
int(2)
int(2)

Deprecated: ArrayObject::__construct(): Using an object as a backing array for ArrayObject is deprecated, as it allows violating class constraints and invariants in Standard input code on line 7
array(2) {
  ["a"]=>
  int(1)
  ["b"]=>
  int(2)
}
array(2) {
  [0]=>
  string(2) "my"
  [1]=>
  string(2) "my"
}
array(1) {
  ["z"]=>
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
int(3)
array(3) {
  [0]=>
  string(2) "my"
  [1]=>
  string(2) "my"
  [2]=>
  string(2) "my"
}
int(3)
G::getIterator
G::getIterator
array(1) {
  ["g"]=>
  int(1)
}
int(1)
array(3) {
  [0]=>
  string(1) "a"
  [2]=>
  string(1) "c"
  [3]=>
  string(1) "d"
}
array(3) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "c"
  [2]=>
  string(1) "d"
}
int(3)
array(1) {
  ["x"]=>
  string(1) "y"
}

Fatal error: Uncaught Error: Cannot make instance of internal class lazy: ArrayObject is internal in Standard input code:17
Stack trace:
#0 Standard input code(17): ReflectionClass->newLazyGhost(Object(Closure))
#1 {main}
  thrown in Standard input code on line 17
"#####
    );
}

#[test]
fn reflection_get_class_of_unions_matches_php() {
    assert_eq!(
        run(r#####"<?php
class Foo {} class Bar {}
function g(Foo|int $a, ?Foo $b, Foo|Bar $c, Traversable|array $d, iterable $e, int|string $f, Foo|null|false $h) {}
foreach ((new ReflectionFunction('g'))->getParameters() as $p) { $c = @$p->getClass(); echo $p->getName(), '=', $c ? $c->getName() : 'NULL', "\n"; }
$f = (new ReflectionFunction('iterator_to_array'))->getClosure(); echo @(new ReflectionMethod($f, '__invoke'))->getParameters()[0]->getClass()->name, "\n";
"#####),
        r#####"a=Foo
b=Foo
c=NULL
d=Traversable
e=Traversable
f=NULL
h=Foo
Traversable
"#####
    );
}

#[test]
fn reflection_of_iterable_parameters_matches_php() {
    assert_eq!(
        run(r#####"<?php
function f(iterable $x, ?iterable $y, iterable|int $z, iterable $w = []): iterable { return []; }
$r = new ReflectionFunction('f'); foreach ($r->getParameters() as $p) echo $p->getType(), " | ";
echo $r->getReturnType(), "\n";
foreach (['iterator_count', 'iterator_apply', 'iterator_to_array'] as $fn) echo (new ReflectionFunction($fn))->getParameters()[0]->getType(), "\n";
echo new ReflectionFunction('iterator_count');
try { iterator_count(5); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { f(5, null, 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#####),
        r#####"iterable | ?iterable | Traversable|array|int | iterable | iterable
Traversable|array
Traversable
Traversable|array
Function [ <internal:SPL> function iterator_count ] {

  - Parameters [1] {
    Parameter #0 [ <required> Traversable|array $iterator ]
  }
  - Return [ int ]
}
iterator_count(): Argument #1 ($iterator) must be of type Traversable|array, int given
f(): Argument #1 ($x) must be of type Traversable|array, int given, called in Standard input code on line 8
"#####
    );
}

#[test]
fn function_extension_names_match_php() {
    assert_eq!(
        run(
            r#####"<?php echo (new ReflectionFunction("iterator_count"))->getExtensionName(), " ", (new ReflectionFunction("spl_object_hash"))->getExtensionName(), " ", (new ReflectionFunction("class_uses"))->getExtensionName(), " ", (new ReflectionFunction("iterator_apply"))->getExtensionName(), "\n";
"#####
        ),
        r#####"SPL SPL SPL SPL
"#####
    );
}
