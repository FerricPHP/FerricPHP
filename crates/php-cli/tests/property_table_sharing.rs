// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! An object's property table (`zobj->properties`) is an array that C
//! shares: for a class without declared properties and with the standard
//! handlers, `get_object_vars()`, `get_mangled_object_vars()` and
//! `(array)` return the table itself, `clone` shares it (the "fast copy"),
//! and `(object) $array` takes the array itself when its keys are all
//! strings. A write, an unset, a reference fetch, `foreach` and
//! `ArrayObject` separate it first, so the arrays handed out keep their
//! values. `debug_zval_dump()` shows the sharing in the refcounts; the
//! rest of the script checks that no write leaks into a shared copy.
//!
//! Expected: `/usr/bin/php8.5` (php-src master does the same).

use std::process::Command;

const SCRIPT: &str = r#"<?php
error_reporting(E_ALL & ~E_DEPRECATED);
function rc($v) { ob_start(); debug_zval_dump($v); $s = ob_get_clean(); preg_match('/^\S+ (interned|packed refcount\(\d+\)|refcount\(\d+\))/', $s, $m); return $m[1] ?? trim($s); }
class Plain {} class WithP { public $p = 1; }
#[AllowDynamicProperties] class Dyn {}
$o = new stdClass;
echo "1 gov(empty std): ", rc(get_object_vars($o)), "\n";
echo "2 cast(empty std, after gov): ", rc((array)$o), "\n";
$o2 = new stdClass;
echo "3 cast(fresh std): ", rc((array)$o2), "\n";
$o->a = 1; $o->b = 'x';
$a = get_object_vars($o);
echo "4 gov(std a,b) held: ", rc($a), "\n";
$c = (array)$o;
echo "5 cast held: ", rc($c), "\n";
$m = get_mangled_object_vars($o);
echo "6 mangled held: ", rc($m), "\n";
$o->c = 3;
echo "7 after write a: ", rc($a), " keys ", implode(',', array_keys($a)), " obj ", implode(',', array_keys(get_object_vars($o))), "\n";
unset($c, $m);
$a = get_object_vars($o);
foreach ($o as $k => $v) {}
echo "8 after foreach: ", rc($a), "\n";
$a = get_object_vars($o);
$cl = clone $o;
echo "9 after clone: ", rc($a), " clone gov ", rc(get_object_vars($cl)), "\n";
$o->{'1'} = 'num';
echo "10 numeric key gov: ", rc(get_object_vars($o)), " ", var_export(array_keys(get_object_vars($o)), true), "\n";
$p = new Plain; $p->z = 1;
echo "11 Plain dyn gov: ", rc(get_object_vars($p)), "\n";
$w = new WithP; $w->z = 1;
echo "12 WithP gov: ", rc(get_object_vars($w)), " cast ", rc((array)$w), "\n";
$r = new stdClass; $r->x = 1; $ref = &$r->x; $g = get_object_vars($r); $g['x'] = 5; echo "13 ref write-through: ", $r->x, " ", $ref, "\n";
unset($ref); $g = get_object_vars($r); $g['x'] = 9; echo "14 ref1: ", $r->x, "\n";
$e = new ArrayObject(new stdClass); 
$j = json_decode('{"a":1,"b":{"c":2}}');
echo "15 json obj gov: ", rc(get_object_vars($j)), " inner ", rc(get_object_vars($j->b)), "\n";
$u = unserialize('O:8:"stdClass":1:{s:1:"a";i:1;}');
echo "16 unser gov: ", rc(get_object_vars($u)), "\n";
$s = (object)['a' => 1];
echo "17 (object) gov: ", rc(get_object_vars($s)), "\n";
$arr = ['k' => 1]; $s2 = (object)$arr;
echo "18 (object)\$arr gov: ", rc(get_object_vars($s2)), " arr ", rc($arr), "\n";
$x = new stdClass; $x->q = 1; $t = get_object_vars($x); unset($x->q); echo "19 after unset: ", rc($t), " ", count($t), "\n";
$y = new stdClass; $y->q = [1]; $t = get_object_vars($y); $y->q[] = 2; echo "20 dim write: ", count($t['q']), " ", count($y->q), "\n";
$z = new stdClass; $z->n = 1; $t = get_object_vars($z); $z->n++; echo "21 incdec: ", $t['n'], " ", $z->n, "\n";
$z2 = new stdClass; $z2->n = 'a'; $t = get_object_vars($z2); $z2->n .= 'b'; echo "22 concat: ", $t['n'], " ", $z2->n, "\n";
$z3 = new stdClass; $z3->n = 1; $t = get_object_vars($z3); $rr = &$z3->n; $rr = 7; echo "23 ref fetch: ", $t['n'], " ", $z3->n, "\n";
$z4 = new stdClass; $z4->n = 1; $t = get_object_vars($z4); foreach ($z4 as &$v) { $v = 8; } unset($v); echo "24 foreach ref: ", $t['n'], " ", $z4->n, "\n";
$z5 = new stdClass; $z5->n = 1; $t = (array)$z5; $z5->n = 2; echo "25 cast then write: ", $t['n'], " ", $z5->n, "\n";
echo "--\n";
class WithClone { function __clone() { $this->cloned = true; } }
$o = new stdClass; $o->a = 1;
$t = get_object_vars($o);
$ao = new ArrayObject($o); $ao['b'] = 2;
echo "1 ao write: ", json_encode($t), " ", json_encode($o), " ", rc($t), "\n";
$w = new WithClone; $w->x = 1; $t = get_object_vars($w); $c = clone $w;
echo "2 __clone: ", json_encode($t), " ", json_encode($c), " ", rc($t), "\n";
$o = new stdClass; $o->a = 1; $c = clone $o; $c->b = 2;
echo "3 clone write: ", json_encode($o), " ", json_encode($c), "\n";
$o = new stdClass; $o->a = 1; $c = clone $o; $o->a = 9;
echo "4 orig write: ", json_encode($o), " ", json_encode($c), "\n";
$a = ['x' => 1, 'y' => [2]]; $o = (object)$a; $o->x = 5; $o->y[] = 3;
echo "5 (object) write: ", json_encode($a), " ", json_encode($o), "\n";
$a = ['x' => 1]; $o = (object)$a; $a['x'] = 7;
echo "6 arr write: ", json_encode($a), " ", json_encode($o), "\n";
$a = [1, 2]; $o = (object)$a; echo "7 list: ", json_encode($o), " ", rc(get_object_vars($o)), "\n";
$o = new stdClass; $o->a = 1; $s = serialize($o); $u = unserialize($s); $t = get_object_vars($u); $u->b = 1;
echo "8 unser: ", json_encode($t), " ", json_encode($u), "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); var_export($o); echo "\n"; print_r($o); echo "9 ", rc($t), "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); $o2 = $o; $o2->b = 2;
echo "10 alias write: ", json_encode($t), " ", json_encode($o), "\n";
$o = new stdClass; $o->list = []; $t = get_object_vars($o); $o->list['k'] = 1;
echo "11 dim assign: ", json_encode($t), " ", json_encode($o), "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); unset($o->a);
echo "12 unset: ", json_encode($t), " ", json_encode($o), "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); $o->a = &$t['a'];
echo "13 assign ref: ", json_encode($t), " ", json_encode($o), "\n";
$o = new stdClass; $o->a = 1; $t = (array)$o; $t['a'] = 2;
echo "14 cast write: ", json_encode($t), " ", json_encode($o), "\n";
$o = new stdClass; $o->a = 1; foreach (get_object_vars($o) as $k => $v) { $o->$k = $v + 1; } echo "15 loop write: ", json_encode($o), "\n";
$o = new stdClass; $o->a = 1; $o->b = 2; $t = get_object_vars($o); foreach ($o as $k => $v) { unset($o->b); echo "[$k]"; } echo " 16 ", json_encode($t), "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); $gen = (function() use ($o) { foreach ($o as $k => $v) yield $k; })(); foreach ($gen as $k) echo "[$k]"; echo " 17 ", rc($t), "\n";
$o = new stdClass; $o->n = 5; $t = get_object_vars($o); $f = fn() => $o->n *= 2; $f(); echo "18 compound: ", $t['n'], " ", $o->n, "\n";
$o = new stdClass; $o->arr = [1]; $t = get_object_vars($o); array_push($o->arr, 2); echo "19 byref arg: ", count($t['arr']), " ", count($o->arr), "\n";
$o = new stdClass; $o->s = 'x'; $t = get_object_vars($o); $o->s[0] = 'y'; echo "20 str offset: ", $t['s'], " ", $o->s, "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); settype($o->a, 'string'); echo "21 settype: ", var_export($t['a'], true), " ", var_export($o->a, true), "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); $o->{'b'} = 1; $name = 'c'; $o->$name = 3; echo "22 dyn names: ", json_encode($t), " ", json_encode($o), "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); $o->a++; ++$o->a; $o->a--; echo "23 incs: ", $t['a'], " ", $o->a, "\n";
$o = new stdClass; $o->a = null; $t = get_object_vars($o); $o->a ??= 4; echo "24 coalesce: ", var_export($t['a'], true), " ", $o->a, "\n";
$o = new stdClass; $o->a = [1]; $t = get_object_vars($o); $r = &$o->a[0]; $r = 9; echo "25 dim ref: ", $t['a'][0], " ", $o->a[0], "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); list($o->a, $o->b) = [7, 8]; echo "26 list assign: ", json_encode($t), " ", json_encode($o), "\n";
$o = new stdClass; $o->a = 1; $t = get_object_vars($o); extract(['z' => 1]); $o->a = $z + 1; echo "27: ", json_encode($t), " ", json_encode($o), "\n";
"#;

const EXPECTED: &str = r#"1 gov(empty std): refcount(3)
2 cast(empty std, after gov): refcount(3)
3 cast(fresh std): refcount(2)
4 gov(std a,b) held: refcount(4)
5 cast held: refcount(5)
6 mangled held: refcount(6)
7 after write a: refcount(5) keys a,b obj a,b,c
8 after foreach: refcount(3)
9 after clone: refcount(5) clone gov refcount(5)
10 numeric key gov: refcount(2) array (
  0 => 'a',
  1 => 'b',
  2 => 'c',
  3 => 1,
)
11 Plain dyn gov: refcount(3)
12 WithP gov: refcount(2) cast refcount(2)
13 ref write-through: 5 5
14 ref1: 5
15 json obj gov: refcount(3) inner refcount(3)
16 unser gov: refcount(3)
17 (object) gov: refcount(4)
18 (object)$arr gov: refcount(5) arr refcount(5)
19 after unset: refcount(3) 1
20 dim write: 1 2
21 incdec: 1 2
22 concat: a ab
23 ref fetch: 1 7
24 foreach ref: 1 8
25 cast then write: 1 2
--
1 ao write: {"a":1} {"a":1,"b":2} refcount(3)
2 __clone: {"x":1} {"x":1,"cloned":true} refcount(4)
3 clone write: {"a":1} {"a":1,"b":2}
4 orig write: {"a":9} {"a":1}
5 (object) write: {"x":1,"y":[2]} {"x":5,"y":[2,3]}
6 arr write: {"x":7} {"x":1}
7 list: {"0":1,"1":2} packed refcount(2)
8 unser: {"a":1} {"a":1,"b":1}
(object) array(
   'a' => 1,
)
stdClass Object
(
    [a] => 1
)
9 refcount(4)
10 alias write: {"a":1} {"a":1,"b":2}
11 dim assign: {"list":[]} {"list":{"k":1}}
12 unset: {"a":1} {}
13 assign ref: {"a":1} {"a":1}
14 cast write: {"a":2} {"a":1}
15 loop write: {"a":2}
[a] 16 {"a":1,"b":2}
[a] 17 refcount(3)
18 compound: 5 10
19 byref arg: 1 2
20 str offset: x y
21 settype: 1 '1'
22 dyn names: {"a":1} {"a":1,"b":1,"c":3}
23 incs: 1 2
24 coalesce: NULL 4
25 dim ref: 1 9
26 list assign: {"a":1} {"a":7,"b":8}
27: {"a":1} {"a":2}
"#;

/// The collector sees a shared table as a node of its own (`get_gc`
/// returns `zobj->properties`), and freeing one holder of a shared table
/// only drops a count (`zend_object_dtor_dynamic_properties`): nothing in
/// it becomes a possible root, so `gc_status()` counts none.
const GC_SCRIPT: &str = r#"<?php
class D { public $n; function __destruct() { echo "destruct {$this->n}\n"; } }
$o = new stdClass; $o->self = $o; $o->d = new D; $o->d->n = 'one';
$a = get_object_vars($o);
unset($o);
echo "collected: ", gc_collect_cycles(), "\n";
echo "alive: ", $a['d']->n, " ", get_class($a['self']), " ", $a['self']->d->n, "\n";
unset($a);
echo "collected: ", gc_collect_cycles(), "\n";
$arr = ['x' => null]; $o = (object)$arr; $o->x = $o; unset($arr);
echo "collected: ", gc_collect_cycles(), "\n";
unset($o);
echo "collected: ", gc_collect_cycles(), "\n";
$o = new stdClass; $o->p = new stdClass; $k = $o->p; $c = clone $o; gc_collect_cycles();
echo "roots before: ", gc_status()['roots'], "\n";
unset($c);
echo "roots after a shared table's release: ", gc_status()['roots'], "\n";
unset($o, $k); gc_collect_cycles();
$o = new stdClass; $o->self = $o; $o->d = new D; $o->d->n = 'two';
$c = clone $o;
echo "roots after clone: ", gc_status()['roots'], "\n";
unset($o);
echo "roots after unset: ", gc_status()['roots'], "\n";
echo "collected: ", gc_collect_cycles(), "\n";
echo "clone: ", $c->d->n, "\n";
unset($c);
echo "roots after the clone's release: ", gc_status()['roots'], "\n";
echo "end\n";
"#;

const GC_EXPECTED: &str = r#"collected: 0
alive: one stdClass one
collected: destruct one
2
collected: 0
collected: 1
roots before: 0
roots after a shared table's release: 0
roots after clone: 0
roots after unset: 1
collected: 0
clone: two
roots after the clone's release: 0
end
destruct two
"#;

fn run(name: &str, script: &str) -> (String, String) {
    let path = std::env::temp_dir().join(format!("{name}-{}.php", std::process::id()));
    std::fs::write(&path, script).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(&path)
        .output()
        .expect("run the script");
    let _ = std::fs::remove_file(&path);
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn objects_share_their_property_table_as_c_does() {
    let (out, err) = run("property-table", SCRIPT);
    assert_eq!(out, EXPECTED, "stderr: {err}");
}

#[test]
fn shared_property_tables_are_collected_as_c_collects_them() {
    let (out, err) = run("property-table-gc", GC_SCRIPT);
    assert_eq!(out, GC_EXPECTED, "stderr: {err}");
}
