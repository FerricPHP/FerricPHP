// Derived from php-src Zend/zend_object_handlers.c, Zend/zend_vm_def.h. Similarity metric to original: 4%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Per-place runtime cache of property lookups: php-src's
//! `CACHE_ADDR(opline->extended_value)` slot of `ZEND_FETCH_OBJ_R`/`_IS`/
//! `_W`/`_RW`, `ZEND_ASSIGN_OBJ`, `ZEND_ASSIGN_OBJ_OP`,
//! `ZEND_PRE/POST_INC/DEC_OBJ`, `ZEND_ISSET_ISEMPTY_PROP_OBJ` and
//! `ZEND_UNSET_OBJ` (ref: `Zend/zend_vm_def.h`, `Zend/zend_execute.c`
//! `zend_fetch_property_address`, `Zend/zend_object_handlers.c`
//! `zend_get_property_offset`, `zend_std_write_property`,
//! `zend_std_unset_property`).
//!
//! A property place with a literal name on a CV or `$this` (`$o->p`,
//! `$this->p`) remembers what its last lookup found, keyed by the object's
//! class and the calling scope: a declared property's slot, or that the
//! name is a dynamic property (php-src's `ZEND_DYNAMIC_PROPERTY_OFFSET`).
//! Both key parts decide `zend_get_property_offset`'s answer; php-src's
//! runtime cache belongs to one op array in one scope (a closure rebound
//! to another scope gets its own), ours to the op array alone, so the
//! scope is part of the key. A hit reads or writes the value directly.
//! The same entry serves the element of an array property
//! (`$this->a[$k]` read, assigned, `op=`, `++`/`--`, `isset`) when the
//! offset is a literal or a compiled variable holding an int or a string.
//! A place that does not start with such a head keeps an entry for its
//! last `->name` segment instead (`$list[$i]->p`, `f()->p`); a place with
//! both (`$this->o->p`) has a second entry after the head entries
//! (see [`OpArray::prop_cache`]).
//!
//! Every case the cache does not cover takes the generic place walk
//! unchanged: lazy objects, undefined (uninitialized or unset) slots that
//! `__get`/`__set`/`__isset` may serve, missing dynamic properties,
//! values held by reference (for writes), hooked and virtual properties,
//! classes with native property handlers, readonly and
//! asymmetric-visibility properties for writes, typed properties when the
//! value would need a coercion, objects with a materialized property
//! table for `unset`, and elements that do not exist yet or whose
//! operation could raise a diagnostic. An initialized, accessible
//! declared slot or an existing dynamic property is exactly where
//! `zend_std_read_property` & co. return without consulting `__get`,
//! `__set` or `__isset`, so a hit needs no magic-method check.
//!
//! The hit paths are small and fully inlined into each access: the
//! entry's plain data is copied out of the cache ([`Key`]), classes are
//! compared by address, and the object's data is reached once.

// The probes take the access as a closure and must disappear into it.
#![allow(clippy::inline_always)]

use crate::types::mask;
use crate::vm::Vm;
use php_runtime::Value;

/// Whether `value` may be stored as-is in a property accepting the
/// builtin type bits `accept` (`u32::MAX`: untyped): the side-effect-free
/// subset of `zend_verify_property_type` that needs no coercion, class or
/// callable check.
#[inline]
pub(crate) fn accepts(accept: u32, value: &Value) -> bool {
    if accept == u32::MAX {
        return true;
    }
    // Each type code's bit (`ZEND_TYPE_CONTAINS_CODE`), indexed by the
    // type byte: no switch on the type.
    const BITS: [u32; 11] = [
        mask::NULL,
        mask::NULL,
        mask::FALSE,
        mask::TRUE,
        mask::LONG,
        mask::DOUBLE,
        mask::STRING,
        mask::ARRAY | mask::ITERABLE,
        mask::OBJECT,
        mask::RESOURCE,
        0,
    ];
    accept & BITS[usize::from(value.ty())] != 0
}

impl Vm {}

#[cfg(test)]
#[allow(clippy::needless_raw_string_hashes)]
mod tests {
    use crate::{Vm, VmOptions};
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Sink(Rc<RefCell<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn run(src: &str) -> String {
        let sink = Sink::default();
        let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
        vm.run_script(src.as_bytes(), "t.php");
        drop(vm);
        let out = sink.0.borrow().clone();
        php_runtime::message::text(&out).into_owned()
    }

    #[test]
    fn accepts_matches_type_bits() {
        use super::accepts;
        use crate::types::mask;
        use php_runtime::Value;
        assert!(accepts(u32::MAX, &Value::Null));
        assert!(accepts(mask::LONG, &Value::Int(1)));
        assert!(!accepts(mask::DOUBLE, &Value::Int(1)));
        assert!(accepts(mask::LONG | mask::NULL, &Value::Null));
        assert!(!accepts(mask::BOOL, &Value::Null));
        assert!(accepts(mask::TRUE, &Value::Bool(true)));
        assert!(!accepts(mask::TRUE, &Value::Bool(false)));
        assert!(accepts(
            mask::ITERABLE,
            &Value::Array(php_runtime::ZArray::new())
        ));
        assert!(!accepts(
            mask::ANY,
            &Value::Reference(php_runtime::PhpRef::new(Value::Null))
        ));
    }

    /// Repeated reads, writes, compound assignments, `++`/`--` and
    /// `isset`/`empty` of one place, as a loop hits the cache.
    #[test]
    fn cached_accesses_in_a_loop() {
        let src = r#"<?php
class Foo {
    public $b = 0;
    public int $t = 5;
    public float $f = 1.5;
    function run() {
        $x = 0;
        for ($i = 0; $i < 3; $i++) {
            $x += $this->b;
            $this->b = $i;
            $this->b += 2;
            ++$this->b;
            $this->b--;
            $this->t++;
            $this->f += 1;
            $this->t *= 2;
            $s = isset($this->b) ? 'set' : 'unset';
            $e = empty($this->b) ? 'empty' : 'full';
            echo "$x {$this->b} {$this->t} {$this->f} $s $e\n";
        }
        $this->t = PHP_INT_MAX;
        try { $this->t++; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        $this->b = PHP_INT_MAX;
        $this->b++;
        var_dump($this->b);
        $this->b = 1;
        try { $this->b %= 0; } catch (DivisionByZeroError $e) { echo $e->getMessage(), "\n"; }
        try { $this->t = "x"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        $this->t = "7";
        var_dump($this->t);
    }
}
(new Foo)->run();
$o = new Foo;
for ($i = 0; $i < 3; $i++) { $o->b = $i * 10; echo $o->b, " "; }
echo "\n";
"#;
        let expected = "0 2 12 2.5 set full\n2 3 26 3.5 set full\n5 4 54 4.5 set full\n\
Cannot increment property Foo::$t of type int past its maximal value\n\
float(9.223372036854776E+18)\n\
Modulo by zero\n\
Cannot assign string to property Foo::$t of type int\n\
int(7)\n\
0 10 20 \n";
        assert_eq!(run(src), expected);
    }

    /// One place seeing objects of different classes, a subclass shadowed
    /// by a private property of the scope, and a closure rebound to
    /// another scope: the entry is keyed by class and scope.
    #[test]
    fn class_and_scope_key_the_entry() {
        let src = r#"<?php
class A { private $p = 'A-private'; function get($o) { return $o->p; } }
class B extends A { public $p = 'B-public'; }
class C { public $p = 'C'; }
$a = new A; $b = new B; $c = new C;
foreach ([$a, $b, $c, $b, $a] as $o) { echo $a->get($o), "\n"; }
function rd($o) { return $o->p; }
foreach ([$b, $c, $b] as $o) { echo rd($o), "\n"; }
class P { private $q = 'P-private'; }
class Q { private $q = 'Q-private'; }
$f = function () { return $this->q; };
foreach ([new P, new Q, new P] as $o) {
    echo Closure::bind($f, $o, get_class($o))(), "\n";
}
try { echo Closure::bind($f, new P, Q::class)(), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#;
        let expected = "A-private\nA-private\nC\nA-private\nA-private\n\
B-public\nC\nB-public\n\
P-private\nQ-private\nP-private\n\
Cannot access private property P::$q\n";
        assert_eq!(run(src), expected);
    }

    /// Unset slots go back to `__get`/`__set`/`__isset`, references stay
    /// shared, readonly properties still throw and hooks still run, after
    /// the place has cached the slot.
    #[test]
    fn uncovered_cases_take_the_generic_walk() {
        let src = r#"<?php
class M {
    public $p = 1;
    function __get($n) { echo "get $n\n"; return 42; }
    function __set($n, $v) { echo "set $n\n"; }
    function __isset($n) { echo "isset $n\n"; return true; }
}
function touch_m(M $m) {
    $x = $m->p;
    $m->p = 2;
    $s = isset($m->p);
    return "$x " . var_export($s, true);
}
$m = new M;
echo touch_m($m), "\n";
unset($m->p);
echo touch_m($m), "\n";
class R { public $v = 1; public readonly int $ro; function __construct() { $this->ro = 1; } }
$r = new R;
$x = 5;
$r->v = &$x;
for ($i = 0; $i < 2; $i++) { $r->v = $i + 10; }
var_dump($x);
for ($i = 0; $i < 2; $i++) {
    try { $r->ro = 2; } catch (Error $e) { echo $e->getMessage(), "\n"; }
    try { $r->ro++; } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
class H { public int $h = 0 { set { echo "hook\n"; $this->h = $value * 2; } } }
$h = new H;
for ($i = 1; $i <= 2; $i++) { $h->h = $i; echo $h->h, "\n"; }
"#;
        let expected = "1 true\n\
get p\nset p\nisset p\n42 true\n\
int(11)\n\
Cannot modify readonly property R::$ro\nCannot modify readonly property R::$ro\n\
Cannot modify readonly property R::$ro\nCannot modify readonly property R::$ro\n\
hook\n2\nhook\n4\n";
        assert_eq!(run(src), expected);
    }

    /// A chain starting with a cached property (`$this->a[$i]`,
    /// `$this->o->p`) goes on from the cached value, with the later
    /// segments' warnings and `??` semantics.
    #[test]
    fn cached_head_of_a_longer_chain() {
        let src = r#"<?php
class N {
    public $a = [1, 2, 3];
    public $o;
    public $n = null;
    function __construct() { $this->o = new stdClass; $this->o->p = 'deep'; }
    function run() {
        $s = 0;
        for ($i = 0; $i < 3; $i++) { $s += $this->a[$i]; }
        echo $s, "\n";
        for ($i = 0; $i < 2; $i++) { echo $this->o->p, "\n"; }
        echo $this->a[7] ?? 'dflt', "\n";
        echo $this->n['k'] ?? 'null-head', "\n";
        echo $this->n->q ?? 'null-obj', "\n";
        echo $this->a[5], "|\n";
        echo $this->n->q, "|\n";
    }
}
(new N)->run();
"#;
        let expected = "6\ndeep\ndeep\ndflt\nnull-head\nnull-obj\n\
\nWarning: Undefined array key 5 in t.php on line 15\n|\n\
\nWarning: Attempt to read property \"q\" on null in t.php on line 16\n|\n";
        assert_eq!(run(src), expected);
    }

    /// Dynamic properties: existing ones are read, written, incremented
    /// and tested directly; missing ones still reach `__get`, creation
    /// still deprecates, and a static name still notices.
    #[test]
    fn dynamic_properties() {
        let src = r#"<?php
$o = new stdClass;
$o->v = 1;
for ($i = 0; $i < 3; $i++) {
    $o->v = $o->v + $i;
    $o->v++;
    $o->v += 2;
    echo $o->v, isset($o->v) ? 'y' : 'n', empty($o->w) ? 'e' : 'f', "\n";
}
$o->w = 0;
echo empty($o->w) ? "e\n" : "f\n";
$r = 5;
$o->v = &$r;
for ($i = 0; $i < 2; $i++) { $o->v = $i; }
echo $r, "\n";
class D { public $decl = 1; function __get($n) { return "magic-$n"; } }
$d = new D;
for ($i = 0; $i < 2; $i++) { echo $d->dyn, "\n"; }
$d->dyn = 'real';
for ($i = 0; $i < 2; $i++) { echo $d->dyn, "\n"; }
unset($d->dyn);
echo $d->dyn, "\n";
class S { public static $st = 1; }
$s = new S;
for ($i = 0; $i < 2; $i++) { echo $s->st, "|\n"; }
"#;
        let expected = r#"4ye
8ye
13ye
e
1
magic-dyn
magic-dyn

Deprecated: Creation of dynamic property D::$dyn is deprecated in t.php on line 19
real
real
magic-dyn

Notice: Accessing static property S::$st as non static in t.php on line 25

Warning: Undefined property: S::$st in t.php on line 25
|

Notice: Accessing static property S::$st as non static in t.php on line 25

Warning: Undefined property: S::$st in t.php on line 25
|
"#;
        assert_eq!(run(src), expected);
    }

    /// Writes inside a cached property (`$this->a[] = v`, `$this->a[$k]
    /// op= v`) walk from the slot: copy-on-write, undefined-key warnings,
    /// string offsets and typed auto-vivification behave as before.
    #[test]
    fn writes_inside_a_cached_property() {
        let src = r#"<?php
class L {
    public $items = [];
    public array $typed = [];
    public ?array $maybe = null;
    public $cnt = ['a' => 0];
    public $str = 'abc';
    function run() {
        for ($i = 0; $i < 3; $i++) {
            $this->items[] = $i;
            $this->typed['k' . $i] = $i * 2;
            $this->cnt['a'] += $i;
        }
        $this->maybe[] = 1;
        $copy = $this->items;
        $this->items[] = 99;
        echo cnt($copy), ' ', cnt($this->items), "\n";
        echo enc([$this->items, $this->typed, $this->maybe, $this->cnt]), "\n";
        $this->cnt['zz'] .= 'q';
        echo $this->cnt['zz'], "\n";
        $this->str[1] = 'X';
        echo $this->str, "\n";
    }
}
(new L)->run();
class TI { public int $n = 0; }
$t = new TI;
try { $t->n[] = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
$o = new L;
for ($i = 0; $i < 2; $i++) { $o->items['x'][] = $i; }
echo enc($o->items), "\n";
function cnt($a) { $n = 0; foreach ($a as $_) { $n++; } return $n; }
function enc($v) {
    if (!is_array($v)) { return is_string($v) ? "\"$v\"" : var_export($v, true); }
    $list = true; $i = 0; foreach ($v as $k => $_) { if ($k !== $i++) { $list = false; break; } }
    $parts = []; foreach ($v as $k => $x) { $parts[] = ($list ? '' : "\"$k\":") . enc($x); }
    return ($list ? '[' : '{') . implode(',', $parts) . ($list ? ']' : '}');
}
"#;
        let expected = r#"3 4
[[0,1,2,99],{"k0":0,"k1":2,"k2":4},[1],{"a":3}]

Warning: Undefined array key "zz" in t.php on line 19
q
aXc
Cannot use a scalar value as an array
{"x":[0,1]}
"#;
        assert_eq!(run(src), expected);
    }

    /// `isset()`/`empty()` of a chain take the container from the cache.
    #[test]
    fn isset_of_a_chain_with_a_cached_head() {
        let src = r#"<?php
class K {
    public $a = ['k' => 1, 'z' => 0, 'n' => null];
    public $o;
    public $n = null;
    function __construct() { $this->o = new stdClass; $this->o->p = 'x'; }
    function run() {
        for ($i = 0; $i < 2; $i++) {
            var_dump(isset($this->a['k']), isset($this->a['n']), isset($this->a['q']),
                empty($this->a['z']), empty($this->a['k']), isset($this->o->p), isset($this->o->q),
                isset($this->n['x']), empty($this->n->x), isset($this->a[$i]));
        }
    }
}
(new K)->run();
"#;
        let expected = r#"bool(true)
bool(false)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(false)
bool(true)
bool(false)
"#;
        assert_eq!(run(src), expected);
    }

    /// `++`/`--` inside a cached property (`$this->c['a']++`): both the
    /// read-modify-write walk and the write-back start from the slot.
    #[test]
    fn incdec_inside_a_cached_property() {
        let src = r#"<?php class AO implements ArrayAccess { public $a; function __construct($a) { $this->a = $a; } function offsetExists($k): bool { return isset($this->a[$k]); } function &offsetGet($k): mixed { return $this->a[$k]; } function offsetSet($k, $v): void { $this->a[$k] = $v; } function offsetUnset($k): void { unset($this->a[$k]); } }
class Cnt {
    public $c = ['a' => 0];
    public array $t = [1.5];
    public $o;
    function __construct() { $this->o = new AO(['n' => 1]); }
    function run() {
        for ($i = 0; $i < 3; $i++) {
            $this->c['a']++;
            ++$this->c['b'];
            $x = $this->t[0]--;
            $this->o['n']++;
        }
        echo enc($this->c), ' ', enc($this->t), ' ', $x, ' ', $this->o['n'], "\n";
        $y = $this->c['a']++;
        $z = --$this->c['a'];
        echo "$y $z\n";
    }
}
(new Cnt)->run();
function enc($v) {
    if (!is_array($v)) { return is_string($v) ? "\"$v\"" : var_export($v, true); }
    $list = true; $i = 0; foreach ($v as $k => $_) { if ($k !== $i++) { $list = false; break; } }
    $parts = []; foreach ($v as $k => $x) { $parts[] = ($list ? '' : "\"$k\":") . enc($x); }
    return ($list ? '[' : '{') . implode(',', $parts) . ($list ? ']' : '}');
}
"#;
        let expected = r#"
Warning: Undefined array key "b" in t.php on line 10
{"a":3,"b":3} [-1.5] -0.5 4
3 3
"#;
        assert_eq!(run(src), expected);
    }

    /// References to cached properties (`&$this->p`, by-reference
    /// arguments, `foreach` by reference, `&$this->a[$k]`): typed
    /// properties still become type sources of the reference.
    #[test]
    fn references_to_cached_properties() {
        let src = r#"<?php
class Rf {
    public $p = 1;
    public $list = [3, 1, 2];
    public int $t = 1;
    public $a = ['k' => 0];
    function run() {
        for ($i = 0; $i < 2; $i++) {
            $r = &$this->p;
            $r += 10;
            unset($r);
        }
        srt($this->list);
        foreach ($this->list as &$v) { $v *= 2; }
        unset($v);
        $q = &$this->t;
        try { $q = "x"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        $q = 5;
        $w = &$this->a['k'];
        $w = 9;
        echo $this->p, ' ', enc($this->list), ' ', $this->t, ' ', enc($this->a), "\n";
    }
}
(new Rf)->run();
$o = new Rf;
for ($i = 0; $i < 2; $i++) { push($o->list, $i); }
echo enc($o->list), "\n";
function srt(array &$a) {
    $v = []; foreach ($a as $x) { $v[] = $x; }
    $n = 0; foreach ($v as $_) { $n++; }
    for ($i = 1; $i < $n; $i++) { for ($j = $i; $j > 0 && $v[$j - 1] > $v[$j]; $j--) { $t = $v[$j]; $v[$j] = $v[$j - 1]; $v[$j - 1] = $t; } }
    $a = $v;
}
function push(array &$a, $v) { $a[] = $v; }
function enc($v) {
    if (!is_array($v)) { return is_string($v) ? "\"$v\"" : var_export($v, true); }
    $list = true; $i = 0; foreach ($v as $k => $_) { if ($k !== $i++) { $list = false; break; } }
    $parts = []; foreach ($v as $k => $x) { $parts[] = ($list ? '' : "\"$k\":") . enc($x); }
    return ($list ? '[' : '{') . implode(',', $parts) . ($list ? ']' : '}');
}
"#;
        let expected = r#"Cannot assign string to reference held by property Rf::$t of type int
21 [2,4,6] 5 {"k":9}
[3,1,2,0,1]
"#;
        assert_eq!(run(src), expected);
    }

    /// Constructors initializing typed properties: an uninitialized slot
    /// that was never unset takes an accepted value directly; coercions,
    /// type errors and `__set()` after `unset()` keep the generic path.
    #[test]
    fn typed_slots_initialized_through_the_cache() {
        let src = r#"<?php
class Dep {}
class Svc {
    public int $n;
    public ?Dep $d;
    public string $s;
    public float $f;
    function __construct(int $n, ?Dep $d) {
        $this->n = $n;
        $this->d = $d;
        $this->s = "s$n";
        $this->f = $n;
    }
}
$all = [];
for ($i = 0; $i < 3; $i++) { $all[] = new Svc($i, $i ? new Dep : null); }
var_dump($all[2]);
class U {
    public int $x;
    function __set($n, $v) { echo "__set $n\n"; }
    function reset() { unset($this->x); }
    function put($v) { $this->x = $v; }
}
$u = new U;
$u->put(1);
$u->reset();
$u->put(2);
var_dump($u);
$w = new U;
try { $w->put("abc"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$w->put("42");
var_dump($w->x);
"#;
        let expected = r#"object(Svc)#4 (4) {
  ["n"]=>
  int(2)
  ["d"]=>
  object(Dep)#5 (0) {
  }
  ["s"]=>
  string(2) "s2"
  ["f"]=>
  float(2)
}
__set x
object(U)#6 (0) {
  ["x"]=>
  uninitialized(int)
}
Cannot assign string to property U::$x of type int
int(42)
"#;
        assert_eq!(run(src), expected);
    }

    /// Class-typed properties: instances of the one named class (or a
    /// subclass / implementation) are stored directly; others still get
    /// the `TypeError`, `self` types keep the generic check.
    #[test]
    fn class_typed_properties() {
        let src = r#"<?php
interface Shape {}
class Sq implements Shape {}
class BigSq extends Sq {}
class Other {}
class Holder {
    public ?Sq $sq = null;
    public Shape $shape;
    public self $me;
    function set($v) {
        try { $this->sq = $v; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        try { $this->shape = $v; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        $this->me = $this;
    }
}
$h = new Holder;
foreach ([new Sq, new BigSq, new Other, null, new Sq] as $v) {
    $h->set($v);
    echo get_class($h->sq ?? new stdClass), ' ', isset($h->shape) ? get_class($h->shape) : '-', "\n";
}
"#;
        let expected = r#"Sq Sq
BigSq BigSq
Cannot assign Other to property Holder::$sq of type ?Sq
Cannot assign Other to property Holder::$shape of type Shape
BigSq BigSq
Cannot assign null to property Holder::$shape of type Shape
stdClass BigSq
Sq Sq
"#;
        assert_eq!(run(src), expected);
    }

    /// `unset()` of cached properties (declared, typed, never initialized,
    /// dynamic) and writes into the unset slots: `__unset`/`__set`/`__get`
    /// still run where php-src calls them, a materialized property table
    /// keeps its counts, destructors run at the unset, readonly still throws.
    #[test]
    #[allow(clippy::too_many_lines)] // one oracle-checked script
    fn unset_and_rewrite_through_the_cache() {
        let src = r#"<?php
class A {
    public $u = 1;
    public int $t = 2;
    public int $never;
    function run() {
        for ($i = 0; $i < 3; $i++) {
            unset($this->u);
            var_dump(isset($this->u));
            $this->u = $i;
            unset($this->t);
            $this->t = $i * 2;
            echo $this->u, ' ', $this->t, "\n";
        }
        unset($this->u);
        echo $this->u, "|\n";
        unset($this->never);
        try { echo $this->never; } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
        $this->never = 5;
        echo $this->never, "\n";
        var_dump($this);
    }
}
$a = new A; $a->run();
class M {
    public $p = 1;
    public int $q = 1;
    function __set($n, $v) { echo "__set($n)\n"; }
    function __get($n) { echo "__get($n)\n"; return 42; }
    function __unset($n) { echo "__unset($n)\n"; }
    function run() {
        for ($i = 0; $i < 2; $i++) {
            unset($this->p);
            unset($this->p);
            $this->p = 5;
            echo $this->p, "\n";
            unset($this->q);
            $this->q = 7;
        }
    }
}
$m = new M; $m->run();
class T { public $a = 1; public $b = 2; public $c = 3; }
function f(T $t) {
    foreach ($t as $k => $v) { echo "$k=$v "; }
    echo "\n";
    unset($t->b);
    var_dump($t);
    $t->b = 'B';
    var_dump($t);
    foreach ($t as $k => $v) { echo "$k=$v "; }
    echo "\n";
}
$t1 = new T; f($t1); $t2 = new T; f($t2);
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "destruct {$this->n}\n"; } }
class H {
    public $d;
    function run() {
        for ($i = 0; $i < 3; $i++) {
            $this->d = new D($i);
            echo "before unset $i\n";
            unset($this->d);
            echo "after unset $i\n";
        }
    }
}
$hh = new H; $hh->run();
$o = new stdClass;
for ($i = 0; $i < 3; $i++) {
    $o->x = $i;
    unset($o->x);
    var_dump(isset($o->x));
    $o->x = "again $i";
    echo $o->x, "\n";
}
var_dump($o);
class Dyn {}
$d = new Dyn;
for ($i = 0; $i < 2; $i++) { $d->z = $i; unset($d->z); }
var_dump($d);
class RO { public function __construct(public readonly int $r = 1) {} function un() { unset($this->r); } }
$ro = new RO;
for ($i = 0; $i < 2; $i++) { try { $ro->un(); } catch (Error $e) { echo $e->getMessage(), "\n"; } }
class W { public $a = 1; public $b = 2; }
$w = new W;
for ($i = 0; $i < 2; $i++) { $w->dyn = 1; unset($w->a); $w->a = $i; }
var_dump($w);
"#;
        let expected = r#"bool(false)
0 0
bool(false)
1 2
bool(false)
2 4

Warning: Undefined property: A::$u in t.php on line 16
|
Error: Typed property A::$never must not be accessed before initialization
5
object(A)#1 (2) {
  ["t"]=>
  int(4)
  ["never"]=>
  int(5)
}
__unset(p)
__set(p)
__get(p)
42
__set(q)
__unset(p)
__unset(p)
__set(p)
__get(p)
42
__unset(q)
__set(q)
a=1 b=2 c=3 
object(T)#3 (2) {
  ["a"]=>
  int(1)
  ["c"]=>
  int(3)
}
object(T)#3 (3) {
  ["a"]=>
  int(1)
  ["b"]=>
  string(1) "B"
  ["c"]=>
  int(3)
}
a=1 b=B c=3 
a=1 b=2 c=3 
object(T)#4 (2) {
  ["a"]=>
  int(1)
  ["c"]=>
  int(3)
}
object(T)#4 (3) {
  ["a"]=>
  int(1)
  ["b"]=>
  string(1) "B"
  ["c"]=>
  int(3)
}
a=1 b=B c=3 
before unset 0
destruct 0
after unset 0
before unset 1
destruct 1
after unset 1
before unset 2
destruct 2
after unset 2
bool(false)
again 0
bool(false)
again 1
bool(false)
again 2
object(stdClass)#6 (1) {
  ["x"]=>
  string(7) "again 2"
}

Deprecated: Creation of dynamic property Dyn::$z is deprecated in t.php on line 79

Deprecated: Creation of dynamic property Dyn::$z is deprecated in t.php on line 79
object(Dyn)#7 (0) {
}
Cannot unset readonly property RO::$r
Cannot unset readonly property RO::$r

Deprecated: Creation of dynamic property W::$dyn is deprecated in t.php on line 86
object(W)#9 (3) {
  ["a"]=>
  int(1)
  ["b"]=>
  int(2)
  ["dyn"]=>
  int(1)
}
"#;
        assert_eq!(run(src), expected);
    }

    /// `$this->a[$k]` read, assigned, `op=`, `++`/`--`, `.=` and tested from
    /// the cached slot: copy-on-write, references inside the array, numeric
    /// string keys, overflow, undefined keys, diagnostics of the generic walk,
    /// typed and readonly array properties, `ArrayAccess` objects.
    #[test]
    #[allow(clippy::too_many_lines)] // one oracle-checked script
    fn elements_of_cached_array_properties() {
        let src = r#"<?php
class L {
    public $a = ['x' => 1, 'y' => 2.5, 's' => 'str', 5 => 10];
    public array $ta = [1, 2, 3];
    public $n = null;
    public $str = 'abc';
    function run() {
        $k = 'x'; $five = 5; $num = '5'; $y = 'y'; $s = 's';
        for ($i = 0; $i < 3; $i++) {
            $this->a[$k]++;
            ++$this->a[$five];
            $this->a[$y] += 1;
            $this->a[$s] .= $i;
            $this->a[$num] *= 2;
            $this->a[$k] |= 16;
            $this->ta[$i] = $i * 10;
            $this->a['new' . $i] = $i;
            $x = $this->a[$k] + $this->a[$five];
            echo $x, ' ', $this->ta[$i], ' ', $this->a[$num], ' ', $this->a['y'], "\n";
        }
        echo dump($this->a), "\n", dump($this->ta), "\n";
        $copy = $this->a;
        $this->a['x'] = 'changed';
        echo $copy['x'], ' ', $this->a['x'], "\n";
        $r = &$this->a['x'];
        $this->a['x'] = 'via-ref';
        echo $r, "\n";
        $this->a['x'] .= '!';
        $this->a['x'] = 7;
        $this->a['x']++;
        echo $r, "\n";
        unset($r);
        $this->n[$k] = 1;
        echo dump($this->n), "\n";
        $this->str[1] = 'X';
        echo $this->str, "\n";
        echo $this->a['missing'] ?? 'dflt', "\n";
        echo isset($this->a[$k]) ? 'y' : 'n', isset($this->a['missing']) ? 'y' : 'n', empty($this->a[$k]) ? 'e' : 'f', empty($this->a['nope']) ? 'e' : 'f', "\n";
        $k = 'o';
        $this->a[$k] = PHP_INT_MAX;
        $this->a[$k]++;
        var_dump($this->a[$k]);
        $this->a[$k] = PHP_INT_MAX;
        $this->a[$k] += 1;
        var_dump($this->a[$k]);
        $this->a[$k] = PHP_INT_MIN;
        $x = $this->a[$k]--;
        var_dump($x, $this->a[$k]);
        $this->a[$k] = 2.5;
        $x = $this->a[$k]++;
        $this->a[$k] *= 3;
        $this->a[$k] -= 0.5;
        var_dump($x, $this->a[$k]);
        echo $this->a['nokey'], "|\n";
        $this->a['nokey2']++;
        var_dump($this->a['nokey2']);
        $this->a['nokey3'] .= 'z';
        var_dump($this->a['nokey3']);
        $this->a[$k] = 1.5;
        $this->a[$k] |= 1;
        var_dump($this->a[$k]);
        $this->a[$k] = '12';
        $this->a[$k] += 1;
        var_dump($this->a[$k]);
        $this->a[$k] = 10;
        try { $this->a[$k] %= 0; } catch (DivisionByZeroError $e) { echo $e->getMessage(), "\n"; }
        $this->a[$k] /= 4;
        var_dump($this->a[$k]);
        $this->a[-3] = 'neg';
        $this->a['007'] = 'str-key';
        $this->a['7'] = 'int-key';
        echo dump($this->a), "\n";
    }
}
function dump($v) {
    if (!is_array($v)) { return is_string($v) ? "\"$v\"" : var_export($v, true); }
    $parts = []; foreach ($v as $k => $x) { $parts[] = var_export($k, true) . '=>' . dump($x); }
    return '[' . implode(',', $parts) . ']';
}
(new L)->run();
class R2 {
    public function __construct(public readonly array $ro = [1]) {}
    function run() {
        $z = 0;
        try { $this->ro[$z] = 2; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        try { $this->ro[$z]++; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        try { $this->ro[$z] += 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        echo $this->ro[$z], isset($this->ro[$z]) ? 'y' : 'n', "\n";
    }
}
(new R2)->run(); (new R2)->run();
class AA implements ArrayAccess {
    private $d = [];
    function offsetExists($o): bool { echo "exists $o\n"; return isset($this->d[$o]); }
    function offsetGet($o): mixed { echo "get $o\n"; return $this->d[$o] ?? null; }
    function offsetSet($o, $v): void { echo "set $o\n"; $this->d[$o] = $v; }
    function offsetUnset($o): void { unset($this->d[$o]); }
}
class HasAA {
    public $aa;
    function __construct() { $this->aa = new AA; }
    function run() { $k = 'q'; for ($i = 0; $i < 2; $i++) { $this->aa[$k] = $i; echo $this->aa[$k], "\n"; var_dump(isset($this->aa[$k])); } }
}
(new HasAA)->run();
class TA {
    public ?array $maybe = null;
    public int|array $ia = 5;
    public array $list = [];
    function run() {
        $k = 'k';
        $this->maybe[$k] = 1;
        try { $this->ia[$k] = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        for ($i = 0; $i < 3; $i++) { $this->list[$i] = $i; $this->list[$i] += 10; }
        echo dump($this->maybe), dump($this->list), "\n";
    }
}
(new TA)->run();
set_error_handler(function ($no, $msg) { echo "handler: $msg\n"; return true; });
class EH { public $a = ['k' => 1]; function run() { $u = 'undefined-key'; $this->a[$u]++; $this->a[$u] .= 'x'; echo $this->a[$u], "\n"; } }
(new EH)->run();
"#;
        let expected = r#"40 0 22 3.5
65 10 46 4.5
114 20 94 5.5
['x'=>20,'y'=>5.5,'s'=>"str012",5=>94,'new0'=>0,'new1'=>1,'new2'=>2]
[0=>0,1=>10,2=>20]
20 changed
via-ref
8
['x'=>1]
aXc
dflt
ynfe
float(9.223372036854776E+18)
float(9.223372036854776E+18)
int(-9223372036854775808)
float(-9.223372036854776E+18)
float(2.5)
float(10)

Warning: Undefined array key "nokey" in t.php on line 54
|

Warning: Undefined array key "nokey2" in t.php on line 55
int(1)

Warning: Undefined array key "nokey3" in t.php on line 57
string(1) "z"

Deprecated: Implicit conversion from float 1.5 to int loses precision in t.php on line 60
int(1)
int(13)
Modulo by zero
float(2.5)
['x'=>8,'y'=>5.5,'s'=>"str012",5=>94,'new0'=>0,'new1'=>1,'new2'=>2,'o'=>2.5,'nokey2'=>1,'nokey3'=>"z",-3=>"neg",'007'=>"str-key",7=>"int-key"]
Cannot indirectly modify readonly property R2::$ro
Cannot indirectly modify readonly property R2::$ro
Cannot indirectly modify readonly property R2::$ro
1y
Cannot indirectly modify readonly property R2::$ro
Cannot indirectly modify readonly property R2::$ro
Cannot indirectly modify readonly property R2::$ro
1y
set q
get q
0
exists q
bool(true)
set q
get q
1
exists q
bool(true)
Cannot use a scalar value as an array
['k'=>1][0=>10,1=>11,2=>12]
handler: Undefined array key "undefined-key"
1x
"#;
        assert_eq!(run(src), expected);
    }

    /// The last `->name` of `$list[$i]->p`, `f()->p`, `$this->o->p` keeps its
    /// own entry: classes alternating at one site, scopes and visibility,
    /// `__get` for unset or missing properties, typed and protected
    /// properties, null in a chain, a property holding a reference.
    #[test]
    #[allow(clippy::too_many_lines)] // one oracle-checked script
    fn later_segments_have_their_own_entry() {
        let src = r#"<?php
class P { public $p = 'P'; protected $prot = 'prot'; private $priv = 'priv'; public int $t; }
class Q extends P { public $p = 'Q'; }
class Z { public $p = 'Z'; function __get($n) { return "magic $n"; } }
function first(array $list) { return $list[0]->p; }
function mk($o) { return $o; }
$std = new stdClass;
$std->p = 'std';
$objs = [new P, new Q, new Z, new P, $std, new Q];
foreach ($objs as $o) { echo first([$o]), ' ', mk($o)->p, "\n"; }
$z = new Z;
unset($z->p);
echo first([$z]), "\n";
echo mk($z)->nope ?? 'isnull', "\n";
$list = [new Q];
for ($i = 0; $i < 3; $i++) { echo $list[0]->p, $list[0]?->p, "\n"; }
for ($i = 0; $i < 2; $i++) { echo $list[0]->undef, "|\n"; }
for ($i = 0; $i < 2; $i++) { try { echo mk(new P)->t, "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; } }
for ($i = 0; $i < 2; $i++) { try { echo mk(new P)->prot, "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; } }
for ($i = 0; $i < 2; $i++) { echo mk(new P)->prot ?? 'quiet', "\n"; }
class S {
    private $s = 'S-private';
    static function rd($arr) { return $arr[0]->s; }
}
class SubS extends S { public $s = 'SubS-public'; }
for ($i = 0; $i < 2; $i++) { echo S::rd([new S]), ' ', S::rd([new SubS]), ' ', first2([new SubS]), "\n"; }
function first2($l) { return $l[0]->s; }
try { echo first2([new S]); } catch (Error $e) { echo $e->getMessage(), "\n"; }
class Node { public $next; public $v; function __construct($v, $n = null) { $this->v = $v; $this->next = $n; } }
class Walker {
    public $head;
    function __construct() { $this->head = new Node(1, new Node(2, new Node(3))); }
    function run() {
        for ($i = 0; $i < 2; $i++) {
            echo $this->head->v, $this->head->next->v, $this->head->next->next->v, "\n";
            $n = $this->head;
            echo $n->next->v, $n->next->next->v, "\n";
        }
        $this->head->next = null;
        echo $this->head->next->v ?? 'end', "\n";
        echo $this->head->next->v, "|\n";
    }
}
(new Walker)->run();
$rf = new P;
$x = 'refd';
$rf->p = &$x;
for ($i = 0; $i < 2; $i++) { echo first([$rf]), "\n"; $x .= '!'; }
$arr = [[new Q]];
for ($i = 0; $i < 2; $i++) { echo $arr[0][0]->p, "\n"; }
$f = function () { return $this->priv; };
for ($i = 0; $i < 2; $i++) { echo Closure::bind(function ($l) { return $l[0]->priv; }, null, P::class)([new P]), "\n"; }
"#;
        let expected = r#"P P
Q Q
Z Z
P P
std std
Q Q
magic p
magic nope
QQ
QQ
QQ

Warning: Undefined property: Q::$undef in t.php on line 17
|

Warning: Undefined property: Q::$undef in t.php on line 17
|
Typed property P::$t must not be accessed before initialization
Typed property P::$t must not be accessed before initialization
Cannot access protected property P::$prot
Cannot access protected property P::$prot
quiet
quiet
S-private S-private SubS-public
S-private S-private SubS-public
Cannot access private property S::$s
123
23
123
23
end

Warning: Attempt to read property "v" on null in t.php on line 41
|
refd
refd!
Q
Q
priv
priv
"#;
        assert_eq!(run(src), expected);
    }

    /// Class-typed properties remember the class of an accepted object (a
    /// subclass, an interface implementation), rejections still throw; and
    /// `isset()`/`empty()` of every kind of value, directly, through a
    /// reference and as array elements.
    #[test]
    #[allow(clippy::too_many_lines)] // one oracle-checked script
    fn class_typed_stores_and_isset_values() {
        let src = r#"<?php
interface Shape {}
class Sq implements Shape {}
class BigSq extends Sq {}
class Other {}
class Holder {
    public ?Sq $sq = null;
    public Shape $shape;
    public Sq|int $u = 0;
    public object $any;
    public Holder $self2;
    function set($v) {
        try { $this->sq = $v; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        try { $this->shape = $v; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        try { $this->u = $v; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        try { $this->any = $v; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        echo get_class($this->sq ?? new stdClass), ' ', isset($this->shape) ? get_class($this->shape) : '-', ' ', is_object($this->u) ? get_class($this->u) : $this->u, "\n";
    }
}
$h = new Holder;
foreach ([new Sq, new Sq, new BigSq, new Other, new Sq, new BigSq, null, new Other, 5, new Sq] as $v) { $h->set($v); }
class Box { public Holder $h; function put($x) { $this->h = $x; } }
$b = new Box;
for ($i = 0; $i < 3; $i++) { $b->put(new Holder); }
try { $b->put(new Box); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$b->put(new Holder);
echo get_class($b->h), "\n";
class E {
    public $v;
    function t($v) {
        $this->v = $v;
        return (isset($this->v) ? 'S' : 's') . (empty($this->v) ? 'E' : 'e');
    }
}
$e = new E;
foreach ([null, false, true, 0, 1, -1, 0.0, -0.0, 1.5, "", "0", "00", " ", "a", [], [0], new stdClass] as $v) { echo $e->t($v), ' '; }
echo "\n";
$r = 0;
$e->v = &$r;
echo isset($e->v) ? 'S' : 's', empty($e->v) ? 'E' : 'e', "\n";
$r = "x";
echo isset($e->v) ? 'S' : 's', empty($e->v) ? 'E' : 'e', "\n";
class EA { public $a = ['z' => 0, 'n' => null, 'o' => '0', 'f' => 0.0, 'e' => [], 't' => 'yes'];
    function run() { foreach (['z', 'n', 'o', 'f', 'e', 't', 'missing'] as $k) { echo $k, ':', isset($this->a[$k]) ? 'S' : 's', empty($this->a[$k]) ? 'E' : 'e', ' '; } echo "\n"; } }
(new EA)->run(); (new EA)->run();
"#;
        let expected = r#"Sq Sq Sq
Sq Sq Sq
BigSq BigSq BigSq
Cannot assign Other to property Holder::$sq of type ?Sq
Cannot assign Other to property Holder::$shape of type Shape
Cannot assign Other to property Holder::$u of type Sq|int
BigSq BigSq BigSq
Sq Sq Sq
BigSq BigSq BigSq
Cannot assign null to property Holder::$shape of type Shape
Cannot assign null to property Holder::$u of type Sq|int
Cannot assign null to property Holder::$any of type object
stdClass BigSq BigSq
Cannot assign Other to property Holder::$sq of type ?Sq
Cannot assign Other to property Holder::$shape of type Shape
Cannot assign Other to property Holder::$u of type Sq|int
stdClass BigSq BigSq
Cannot assign int to property Holder::$sq of type ?Sq
Cannot assign int to property Holder::$shape of type Shape
Cannot assign int to property Holder::$any of type object
stdClass BigSq 5
Sq Sq Sq
Cannot assign Box to property Box::$h of type Holder
Holder
sE SE Se SE Se Se SE SE Se SE SE Se Se Se SE Se Se 
SE
Se
z:SE n:sE o:SE f:SE e:SE t:Se missing:sE 
z:SE n:sE o:SE f:SE e:SE t:Se missing:sE 
"#;
        assert_eq!(run(src), expected);
    }

    /// `$this->a[] = v` from the cached slot: the result value, copy-on-write,
    /// next keys after explicit ones, auto-vivification of null, strings and
    /// `ArrayAccess` objects, a full array, an array held by reference. (The
    /// readonly lines are php-src master's "Cannot indirectly modify".)
    #[test]
    #[allow(clippy::too_many_lines)] // one oracle-checked script
    fn appends_to_cached_array_properties() {
        let src = r#"<?php
class AA implements ArrayAccess {
    function offsetExists($o): bool { return false; }
    function offsetGet($o): mixed { return null; }
    function offsetSet($o, $v): void { echo "offsetSet(", var_export($o, true), ", $v)\n"; }
    function offsetUnset($o): void {}
}
class Bag {
    public $items = [];
    public array $typed = [];
    public $none;
    public $str = 'ab';
    public $obj;
    public $full = [PHP_INT_MAX => 'last'];
    function __construct() { $this->obj = new AA; }
    function run() {
        for ($i = 0; $i < 3; $i++) {
            $this->items[] = $i;
            $r = ($this->typed[] = $i * 2);
            echo $r, ' ';
        }
        echo "\n";
        $copy = $this->items;
        $this->items[] = 'more';
        echo implode(',', $copy), ' | ', implode(',', $this->items), "\n";
        $this->items[10] = 'ten';
        $this->items[] = 'eleven';
        $this->items['k'] = 'str';
        $this->items[] = 'twelve';
        foreach ($this->items as $k => $v) { echo "$k=$v "; }
        echo "\n";
        $this->none[] = 'vivified';
        echo implode(',', $this->none), "\n";
        try { $this->str[] = 'c'; } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
        $this->obj[] = 'to-object';
        for ($i = 0; $i < 2; $i++) {
            try { $this->full[] = 'overflow'; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        }
        $ref = &$this->items;
        $this->items[] = 'through-ref';
        echo count2($ref), "\n";
        unset($ref);
        $this->items[] = 'after';
        echo count2($this->items), "\n";
    }
}
function count2($a) { $n = 0; foreach ($a as $_) { $n++; } return $n; }
$b = new Bag;
$b->run();
class RoBag { public function __construct(public readonly array $list = []) {} function add($v) { $this->list[] = $v; } }
$rb = new RoBag;
for ($i = 0; $i < 2; $i++) { try { $rb->add($i); } catch (Error $e) { echo $e->getMessage(), "\n"; } }
$std = new stdClass;
$std->list = [];
for ($i = 0; $i < 3; $i++) { $std->list[] = $i; }
echo implode(',', $std->list), "\n";
"#;
        let expected = r#"0 2 4 
0,1,2 | 0,1,2,more
0=0 1=1 2=2 3=more 10=ten 11=eleven k=str 12=twelve 
vivified
Error: [] operator not supported for strings
offsetSet(NULL, to-object)
Cannot add element to the array as the next element is already occupied
Cannot add element to the array as the next element is already occupied
9
10
Cannot indirectly modify readonly property RoBag::$list
Cannot indirectly modify readonly property RoBag::$list
0,1,2
"#;
        assert_eq!(run(src), expected);
    }

    /// A property holding a reference (`$r = &$this->p`, `foreach` by
    /// reference, by-reference arguments): writes, `++`, `op=`, `.=` and
    /// element writes go through it; typed references keep their checks.
    #[test]
    #[allow(clippy::too_many_lines)] // one oracle-checked script
    fn writes_through_references_held_by_properties() {
        let src = r#"<?php
class RefHolder {
    public $b = 0;
    public $s = 'x';
    public $a = [1, 2, 3];
    public int $typed = 0;
    public array $ta = [5];
    function run() {
        $r = &$this->b;
        $rs = &$this->s;
        $ra = &$this->a;
        $rt = &$this->typed;
        $rta = &$this->ta;
        for ($i = 0; $i < 3; $i++) {
            $this->b = $i;
            $this->b++;
            $this->b += 10;
            $this->s .= $i;
            $this->a[$i] = $i * 100;
            $this->a[] = 'app';
            $this->a[$i]++;
            $this->a[$i] .= '!';
            $this->typed = $i;
            $this->typed++;
            $this->ta[] = $i;
            $this->ta[0] += 1;
        }
        echo $r, ' ', $rs, ' ', implode(',', $ra), ' ', $rt, ' ', implode(',', $rta), "\n";
        try { $this->typed = 'abc'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        $rt = PHP_INT_MAX;
        try { $this->typed++; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        echo $rt, "\n";
        foreach ($this->a as &$v) { $v = "v$v"; }
        unset($v);
        $this->a[0] = 'after-foreach';
        echo implode(',', $this->a), "\n";
        sort2($this->a);
        $this->a[] = 'after-sort';
        echo implode(',', $this->a), "\n";
        unset($r);
        $this->b = 'no-longer-shared';
        echo $this->b, "\n";
    }
}
function sort2(array &$a) { $a[] = 'sorted'; }
$h = new RefHolder;
$h->run();
$o = new stdClass;
$x = 1;
$o->v = &$x;
for ($i = 0; $i < 3; $i++) { $o->v = $o->v + 1; $o->v++; $o->v *= 2; $o->v .= ''; }
var_dump($x);
class Self2 { public $p; function run() { $this->p = [1]; $this->p[0] = &$this->p; $this->p[1] = 'x'; echo count3($this->p), "\n"; } }
function count3($a) { $n = 0; foreach ($a as $_) { $n++; } return $n; }
$s2 = new Self2;
$s2->run();
"#;
        let expected = r#"13 x012 1!,101!,201!,app,app,app 3 8,0,1,2
Cannot assign string to property RefHolder::$typed of type int
Cannot increment a reference held by property RefHolder::$typed of type int past its maximal value
9223372036854775807
after-foreach,v101!,v201!,vapp,vapp,vapp
after-foreach,v101!,v201!,vapp,vapp,vapp,sorted,after-sort
no-longer-shared
string(2) "36"
2
"#;
        assert_eq!(run(src), expected);
    }

    /// `$this->o->p = v`, `++`, `op=`, `.=` and `isset()` on the object a
    /// cached head holds (also a readonly head), with the last segment's
    /// entry: typed, private, dynamic and referenced properties, a null or
    /// int head, a class change, a head holding `$this`, `__get` heads.
    #[test]
    #[allow(clippy::too_many_lines)] // one oracle-checked script
    fn writes_through_a_cached_head_object() {
        let src = r#"<?php
class Inner { public $v = 0; public int $n = 0; public $s = 'a'; public ?Inner $next = null; private $priv = 'p'; }
class Sub extends Inner { public $v = 100; }
class Outer {
    public $in;
    public readonly Inner $ro;
    public $none = null;
    public $num = 5;
    public $self;
    function __construct() { $this->in = new Inner; $this->ro = new Inner; $this->self = $this; }
    function run() {
        for ($i = 0; $i < 3; $i++) {
            $this->in->v = $i;
            $this->in->v++;
            $this->in->v += 10;
            $this->in->s .= $i;
            $this->in->n = $i * 2;
            $this->in->n++;
            $this->ro->v = $i;
            $this->ro->n += 3;
            $r = isset($this->in->v) ? 'S' : 's';
            $e = empty($this->in->s) ? 'E' : 'e';
            echo $this->in->v, ' ', $this->in->s, ' ', $this->in->n, ' ', $this->ro->v, ' ', $this->ro->n, " $r$e\n";
        }
        try { $this->in->n = 'x'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        $this->in->n = PHP_INT_MAX;
        try { $this->in->n++; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        try { $this->none->v = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        try { $this->num->v = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        echo isset($this->none->v) ? 'S' : 's', isset($this->in->missing) ? 'S' : 's', "\n";
        try { $this->in->priv = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
        $this->in->dyn = 'dynamic';
        echo $this->in->dyn, "\n";
        $this->in = new Sub;
        for ($i = 0; $i < 2; $i++) { $this->in->v++; echo $this->in->v, "\n"; }
        $this->self->num = 42;
        $this->self->num++;
        echo $this->num, "\n";
        $this->in->next = new Inner;
        $this->in->next->v = 'deep';
        echo $this->in->next->v, "\n";
        $x = 1;
        $this->in->v = &$x;
        $this->in->v = 7;
        $this->in->v++;
        echo $x, "\n";
        try { $this->ro = new Inner; } catch (Error $e) { echo $e->getMessage(), "\n"; }
    }
}
$o = new Outer;
$o->run();
$m = new Outer;
for ($i = 0; $i < 2; $i++) { $m->in->v = "m$i"; $m->in->v .= '!'; echo $m->in->v, isset($m->in->v) ? '+' : '-', "\n"; }
class Magic { private $hidden; function __get($n) { echo "__get($n)\n"; return $this->inner ??= new Inner; } public $inner; }
$g = new Magic;
$g->hidden->v = 5;
"#;
        let expected = r#"11 a0 1 0 3 Se
12 a01 3 1 6 Se
13 a012 5 2 9 Se
Cannot assign string to property Inner::$n of type int
Cannot increment property Inner::$n of type int past its maximal value
Attempt to assign property "v" on null
Attempt to assign property "v" on int
ss
Cannot access private property Inner::$priv

Deprecated: Creation of dynamic property Inner::$dyn is deprecated in t.php on line 32
dynamic
101
102
43
deep
8
Cannot modify readonly property Outer::$ro
m0!+
m1!+
__get(hidden)
"#;
        assert_eq!(run(src), expected);
    }

    /// A read of a missing property through a variable other than `$this`
    /// (a copy of `$this`, the object from `global`) inside that property's
    /// own `__get()`: the guard is active, so the read is the plain one and
    /// warns (`Zend/tests/magic_methods/bug66609.phpt`). The magic read's
    /// cached route skipped the guard and returned null silently. Output
    /// from PHP 8.5.12.
    #[test]
    fn a_guarded_magic_read_through_a_variable_warns() {
        let src = r#"<?php
class C { public function __get($x) { $o = $this; return $o->q; } }
$c = new C; var_dump($c->q);
class E { public function __get($x) { global $e; $r = $e->q; return $r; } }
$e = new E; var_dump($e->q);
"#;
        let expected = "\nWarning: Undefined property: C::$q in t.php on line 2\nNULL\n\nWarning: Undefined property: E::$q in t.php on line 4\nNULL\n";
        assert_eq!(run(src), expected);
    }
}
