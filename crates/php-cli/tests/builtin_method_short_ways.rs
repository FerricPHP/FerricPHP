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
