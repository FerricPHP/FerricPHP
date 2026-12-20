// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Which releases make a value a possible cycle root, counted by
//! `gc_status()["roots"]` after one operation each.
//!
//! - A temporary operand is released by `zval_ptr_dtor_nogc` (`FREE_OP`):
//!   a value that stays referenced only loses a count (`===`, `!==`,
//!   `match`), and the last handle of an array is destroyed as
//!   `zend_array_destroy` destroys it, making its elements that stay
//!   referenced possible roots (`count([$o])`, `[$o][0]`, `is_array([..])`).
//! - `zend_compare_symbol_tables` makes both arrays it compares possible
//!   roots (`GC_TRY_DTOR_NO_REF`): `==`, `!=`, `<`, `<=>`, `in_array()`;
//!   not one array compared with itself or with the immutable `[]`.
//! - `zend_std_compare_objects` holds a count on both objects and makes
//!   them possible roots (`OBJ_RELEASE`), and their properties tables
//!   too when it compares those; objects without declared properties or
//!   tables compare equal at once, and so do objects sharing one table
//!   (a clone's "fast copy"), whatever it holds.
//!
//! Expected: `/usr/bin/php8.5` (php-src master does the same).

use std::process::Command;

const TEMPORARIES: &str = r#"<?php
class K { public $p = 1; public $self; public $arr; public $arr2; function m() { return 1; } }
function f($v) {}
function fresh() { $c = new K; $c->self = $c; $c->arr = [$c]; $c->arr2 = [1]; return $c; }
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->self === $c; echo 0, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->self !== null; echo 1, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->self == $c; echo 2, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->self instanceof K; echo 3, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = [$c->self]; echo 4, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->self->p; echo 5, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->self ?? 1; echo 6, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = isset($c->self->p); echo 7, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = (bool)$c->self; echo 8, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->self ? 1 : 2; echo 9, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); if ($c->self) {} echo 10, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = match(true) { $c->self === $c => 1, default => 2 }; echo 11, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = get_class($c->self); echo 12, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = count([$c->self]); echo 13, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = [$c->self][0]->p; echo 14, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); f($c->self); echo 15, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->m(); echo 16, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->arr[0]; echo 17, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->arr === []; echo 18, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = count($c->arr); echo 19, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->arr[0] ?? 1; echo 20, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); foreach ($c->arr as $v) {} unset($v); echo 21, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->self->arr[0]; echo 22, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->arr == []; echo 23, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->arr != [1, 2]; echo 24, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->arr <=> []; echo 25, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->arr2 < [2]; echo 26, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = in_array([1], [$c->arr2]); echo 27, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = $c->arr2 == $c->arr2; echo 28, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = [] == []; echo 29, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = clone $c->self; echo 30, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = (array)$c->self; echo 31, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = is_array([$c->self, $c->self]); echo 32, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
unset($x); $c = fresh(); gc_collect_cycles(); $x = gettype([$c][0]); echo 33, " ", gc_status()["roots"], "\n"; unset($c, $x); gc_collect_cycles();
"#;

const TEMPORARIES_EXPECTED: &str = r#"0 0
1 0
2 0
3 0
4 0
5 0
6 0
7 0
8 0
9 0
10 0
11 0
12 0
13 1
14 1
15 1
16 1
17 0
18 0
19 0
20 0
21 1
22 0
23 1
24 2
25 1
26 2
27 2
28 0
29 0
30 0
31 0
32 1
33 1
"#;

const COMPARISONS: &str = r#"<?php
class K { public $p = 1; public $self; public $arr; }
$c = new K; $c->self = $c; $c->arr = [$c];
gc_collect_cycles(); echo "a ", gc_status()["roots"], "\n";
$c->arr == [];
echo "b ", gc_status()["roots"], "\n"; gc_collect_cycles();
$a = $c->arr; gc_collect_cycles(); echo "b1 ", gc_status()["roots"], "\n";
$a == [];
echo "c ", gc_status()["roots"], "\n"; gc_collect_cycles();
$a == [1, 2];
echo "d ", gc_status()["roots"], "\n"; gc_collect_cycles();
$c->arr < [];
echo "e ", gc_status()["roots"], "\n"; gc_collect_cycles();
$d = [1]; $d == [];
echo "f ", gc_status()["roots"], "\n"; gc_collect_cycles();
$o = new stdClass; $d2 = [$o]; $d2 == [];
echo "g ", gc_status()["roots"], "\n"; gc_collect_cycles();
class W { public $p = 1; }
$o = new stdClass; $o->x = NAN; $c = clone $o;
var_dump($o == $c);
$o2 = new stdClass; $o2->x = NAN;
var_dump($o == $o2);
gc_collect_cycles();
$a = new stdClass; $a->p = 1; $b = new stdClass; $b->p = 1;
$r = $a == $b; echo "std: ", gc_status()['roots'], "\n"; gc_collect_cycles();
$e1 = new stdClass; $e2 = new stdClass;
$r = $e1 == $e2; echo "empty std: ", gc_status()['roots'], "\n"; gc_collect_cycles();
$r = $e1 == $a; echo "empty vs props: ", gc_status()['roots'], "\n"; gc_collect_cycles();
$w1 = new W; $w2 = new W;
$r = $w1 == $w2; echo "declared: ", gc_status()['roots'], "\n"; gc_collect_cycles();
$v = get_object_vars($w1); unset($v); gc_collect_cycles();
$r = $o == $c; echo "shared: ", gc_status()['roots'], "\n";
"#;

const COMPARISONS_EXPECTED: &str = r#"a 0
b 1
b1 0
c 1
d 2
e 1
f 1
g 1
bool(true)
bool(false)
std: 5
empty std: 0
empty vs props: 4
declared: 2
shared: 2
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
fn temporaries_are_released_without_becoming_roots() {
    let (out, err) = run("release-roots-tmps", TEMPORARIES);
    assert_eq!(out, TEMPORARIES_EXPECTED, "stderr: {err}");
}

#[test]
fn comparisons_make_their_tables_and_objects_roots() {
    let (out, err) = run("release-roots-cmp", COMPARISONS);
    assert_eq!(out, COMPARISONS_EXPECTED, "stderr: {err}");
}
