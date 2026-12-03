// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Float and bool rows in functions compiled whole (a `usort()`
//! comparator over floats, `array_filter()` predicates, arithmetic and
//! comparisons of ints and floats, NaN and INF), called often enough to
//! compile, and then with arguments of other kinds. Expected output from
//! `/usr/bin/php8.5 -n`.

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

#[test]
fn floats_and_bools_in_compiled_functions() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(
        br#"<?php
function run() {
    $ints = range(-50, 250);
    echo implode(',', array_filter($ints, fn($x) => $x % 2 == 0 && $x > 5)), "\n";
    echo implode(',', array_filter($ints, fn($x) => $x < 3 || $x >= 290 || $x == 100)), "\n";
    echo implode(',', array_filter($ints, fn($x) => !($x > 3) && $x !== -7)), "\n";
    echo count(array_filter($ints, fn($x) => $x % 3 == 0)), "\n";
    echo json_encode(array_map(fn($x) => $x > 5, [1, 9, 5, 6, PHP_INT_MAX, PHP_INT_MIN])), "\n";
    $fl = [];
    for ($i = 0; $i < 300; $i++) { $fl[] = (($i * 7919) % 301 - 150) / 4; }
    $fl[] = 0.5; $fl[] = -0.0; $fl[] = 1e300; $fl[] = INF; $fl[] = -INF;
    $g = $fl;
    usort($g, fn($x, $y) => $x <=> $y);
    echo $g[0], ' ', $g[1], ' ', $g[150], ' ', $g[count($g) - 1], "\n";
    $g = $fl;
    usort($g, function ($x, $y) { return $x < $y ? -1 : ($x > $y ? 1 : 0); });
    echo $g[0], ' ', $g[1], ' ', $g[150], ' ', $g[count($g) - 1], "\n";
    echo json_encode(array_map(fn($x) => $x * 1.5 + 2, array_slice($fl, 0, 120))) === json_encode(array_map(fn($x) => 2 + $x * 1.5, array_slice($fl, 0, 120))) ? "same\n" : "diff\n";
    echo implode(',', array_map(fn($x) => $x * 1.5 - 0.25, [1.0, 2.0, 3.5])), "\n";
    for ($i = 0; $i < 300; $i++) { $m = array_map(fn($x) => $x * 1.5, [1.0]); }
    echo implode(',', array_map(fn($x) => $x * 1.5, [1.0, 2.0, 3.5, 1e308, INF])), "\n";
    // mixed int/float
    $mix = fn($x, $y) => $x <=> $y;
    $s = 0;
    for ($i = 0; $i < 300; $i++) { $s += $mix($i, 150.0); }
    echo $s, ' ', $mix(PHP_INT_MAX, (float)PHP_INT_MAX), ' ', $mix(5, 5.5), ' ', $mix(NAN, 1.0), ' ', $mix(1.0, NAN), "\n";
    $lt = fn($x, $y) => $x < $y;
    for ($i = 0; $i < 300; $i++) { $lt(1.5, $i); }
    var_dump($lt(NAN, 1.0), $lt(1.0, NAN), $lt(1.5, 2), $lt(2, 1.5), $lt(1.0, 1.0));
    $ge = fn($x, $y) => $x >= $y;
    for ($i = 0; $i < 300; $i++) { $ge(1.5, $i); }
    var_dump($ge(NAN, 1.0), $ge(1.0, NAN), $ge(2.0, 2), $ge(2, 2.5), $ge(PHP_INT_MAX, 9.2233720368547758E+18));
    $eq = fn($x, $y) => $x == $y;
    for ($i = 0; $i < 300; $i++) { $eq(1.5, $i); }
    var_dump($eq(NAN, NAN), $eq(2.0, 2), $eq(0.0, -0.0), $eq(1.5, 1.5), $eq(1.5, 2));
    $ne = fn($x, $y) => $x != $y;
    for ($i = 0; $i < 300; $i++) { $ne(1.5, $i); }
    var_dump($ne(NAN, NAN), $ne(2.0, 2), $ne(1.5, 1.5));
    $id = fn($x, $y) => $x === $y;
    for ($i = 0; $i < 300; $i++) { $id(1.5, 2.5); }
    var_dump($id(2.0, 2.0), $id(2.0, 2), $id(NAN, NAN));
    $nid = fn($x, $y) => $x !== $y;
    for ($i = 0; $i < 300; $i++) { $nid(1.5, 2.5); }
    var_dump($nid(2.0, 2.0), $nid(2.0, 2), $nid(NAN, NAN));
    // a call that is not of the compiled kinds is the interpreter's
    var_dump($lt(1, 2), $lt("1", 2.5), $mix(1, 2), $id(1, 1));
    // int arithmetic still overflows to float
    $add = fn($x, $y) => $x + $y;
    for ($i = 0; $i < 300; $i++) { $add($i, 1); }
    var_dump($add(PHP_INT_MAX, 1), $add(1, 2), $add(1.5, 2));
    // a float result of int/float arithmetic
    $f = fn($x) => $x * 2 + 0.5;
    for ($i = 0; $i < 300; $i++) { $f(1.25); }
    var_dump($f(1.25), $f(3), $f(PHP_INT_MAX));
    $half = function (float $x) { return $x > 1.5; };
    for ($i = 0; $i < 300; $i++) { $half(2.5); }
    var_dump($half(2.5), $half(1), $half("3"));
    $ff = function (float $x): float { return $x * 2.0; };
    for ($i = 0; $i < 300; $i++) { $ff(2.5); }
    var_dump($ff(2.5), $ff(3));
    $fi = function ($x): int { return $x > 1.5 ? 1 : 0; };
    for ($i = 0; $i < 300; $i++) { $fi(2.5); }
    var_dump($fi(2.5), $fi(1.0));
    $fb = function ($x): bool { return $x * 2.0; };
    for ($i = 0; $i < 300; $i++) { try { $fb(2.5); } catch (TypeError $e) {} }
    var_dump($fb(0.0), $fb(2.5));
    $odd = function ($x) { return $x % 2 == 1; };
    for ($i = 0; $i < 300; $i++) { $odd($i); }
    var_dump($odd(3), $odd(4), $odd(-3), $odd("3"));
}
run();
"#,
        "t.php",
    );
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    assert_eq!(
        output,
        r#"6,8,10,12,14,16,18,20,22,24,26,28,30,32,34,36,38,40,42,44,46,48,50,52,54,56,58,60,62,64,66,68,70,72,74,76,78,80,82,84,86,88,90,92,94,96,98,100,102,104,106,108,110,112,114,116,118,120,122,124,126,128,130,132,134,136,138,140,142,144,146,148,150,152,154,156,158,160,162,164,166,168,170,172,174,176,178,180,182,184,186,188,190,192,194,196,198,200,202,204,206,208,210,212,214,216,218,220,222,224,226,228,230,232,234,236,238,240,242,244,246,248,250
-50,-49,-48,-47,-46,-45,-44,-43,-42,-41,-40,-39,-38,-37,-36,-35,-34,-33,-32,-31,-30,-29,-28,-27,-26,-25,-24,-23,-22,-21,-20,-19,-18,-17,-16,-15,-14,-13,-12,-11,-10,-9,-8,-7,-6,-5,-4,-3,-2,-1,0,1,2,100
-50,-49,-48,-47,-46,-45,-44,-43,-42,-41,-40,-39,-38,-37,-36,-35,-34,-33,-32,-31,-30,-29,-28,-27,-26,-25,-24,-23,-22,-21,-20,-19,-18,-17,-16,-15,-14,-13,-12,-11,-10,-9,-8,-6,-5,-4,-3,-2,-1,0,1,2,3
100
[false,true,false,true,true,false]
-INF -37.5 -0.25 INF
-INF -37.5 -0.25 INF
same
1.25,2.75,5
1.5,3,5.25,1.5E+308,INF
-1 0 -1 1 1
bool(false)
bool(false)
bool(true)
bool(false)
bool(false)
bool(false)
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
bool(false)
bool(true)
bool(false)
bool(false)
bool(false)
bool(true)
bool(true)
bool(true)
bool(true)
int(-1)
bool(true)
float(9.223372036854776E+18)
int(3)
float(3.5)
float(3)
float(6.5)
float(1.8446744073709552E+19)
bool(true)
bool(false)
bool(true)
float(5)
float(6)
int(1)
int(0)
bool(false)
bool(true)
bool(true)
bool(false)
bool(false)
bool(true)
"#
    );
}

#[test]
fn comparisons_arithmetic_and_types_in_compiled_functions() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(
        br###"<?php
function run2() {
    $warm = function ($f, ...$a) {
        $n = count($a);
        for ($i = 0; $i < 300; $i++) {
            try {
                if ($n == 1) { $f($a[0]); } elseif ($n == 2) { $f($a[0], $a[1]); } else { $f($a[0], $a[1], $a[2]); }
            } catch (\Throwable $e) {}
        }
    };
    // every comparison, spread over int/float pairs
    $vals = [0, 1, -1, 5, PHP_INT_MAX, PHP_INT_MIN, 9007199254740993, 0.0, -0.0, 0.5, 5.0, -1.0, 1e300, INF, -INF, NAN, 9.2233720368547758E+18, 9007199254740992.0];
    $ops = [
        'lt' => fn($x, $y) => $x < $y,
        'le' => fn($x, $y) => $x <= $y,
        'gt' => fn($x, $y) => $x > $y,
        'ge' => fn($x, $y) => $x >= $y,
        'eq' => fn($x, $y) => $x == $y,
        'ne' => fn($x, $y) => $x != $y,
        'id' => fn($x, $y) => $x === $y,
        'ni' => fn($x, $y) => $x !== $y,
        'sp' => fn($x, $y) => $x <=> $y,
    ];
    foreach ($ops as $name => $op) {
        $warm($op, 1.5, 2.5);
        $warm($op, 1, 2);
        $out = '';
        foreach ($vals as $x) {
            foreach ($vals as $y) {
                $r = $op($x, $y);
                $out .= is_bool($r) ? ($r ? 'T' : 'F') : ($r + 1);
            }
        }
        echo $name, ' ', md5($out), ' ', $out === '' ? 'empty' : strlen($out), "\n";
    }
    // arithmetic over int/float pairs, including overflow
    $ar = [
        'add' => fn($x, $y) => $x + $y,
        'sub' => fn($x, $y) => $x - $y,
        'mul' => fn($x, $y) => $x * $y,
    ];
    foreach ($ar as $name => $op) {
        $warm($op, 1.5, 2.5);
        $warm($op, 3, 4);
        $out = '';
        foreach ($vals as $x) {
            foreach ($vals as $y) {
                $out .= var_export($op($x, $y), true) . ';';
            }
        }
        echo $name, ' ', md5($out), "\n";
    }
    // float arithmetic with literals, constant mixes
    $poly = fn($x) => $x * $x * 0.5 - $x + 3;
    $warm($poly, 1.5);
    foreach ([0.0, -0.0, 1.5, 3, INF, -INF, NAN, 1e200, PHP_INT_MAX] as $v) { var_dump($poly($v)); }
    // bool logic
    $logic = fn($a, $b) => ($a > 1 && $b < 5) || !($a == $b);
    $warm($logic, 2, 3);
    $warm($logic, 2.5, 3.5);
    $o = '';
    foreach ([0, 1, 2, 3, 5, 2.5, 3.5, 5.5, NAN, INF] as $a) { foreach ([0, 1, 2, 3, 5, 2.5, 3.5, 5.5, NAN, INF] as $b) { $o .= $logic($a, $b) ? 'T' : 'F'; } }
    echo $o, "\n";
    $andv = fn($a, $b) => $a > 1 && $b > 1;
    $orv = fn($a, $b) => $a > 1 || $b > 1;
    $notv = fn($a) => !($a > 1);
    $warm($andv, 2, 3); $warm($orv, 2, 3); $warm($notv, 2);
    $warm($andv, 2.5, 3.5); $warm($orv, 2.5, 3.5); $warm($notv, 2.5);
    var_dump($andv(2, 3), $andv(0, 3), $andv(2.5, 0.5), $orv(0, 0), $orv(0, 2.5), $orv(NAN, 0.5), $notv(NAN), $notv(2.5), $notv(0.5));
    // truthiness of ints and bools
    $tb = fn($x) => (bool)$x;
    $warm($tb, 3);
    var_dump($tb(0), $tb(3), $tb(-1), $tb(0.0), $tb(-0.0), $tb("0"), $tb(null), $tb([]));
    $nb = fn($x) => !$x;
    $warm($nb, 3);
    var_dump($nb(0), $nb(3), $nb(0.0), $nb(true));
    // ternaries on floats and ints
    $mx = fn($x, $y) => $x > $y ? $x : $y;
    $warm($mx, 1.5, 2.5);
    var_dump($mx(1.5, 2.5), $mx(2.5, 1.5), $mx(NAN, 1.5), $mx(1.5, NAN), $mx(-0.0, 0.0), $mx(1, 2), $mx(1, 2.5), $mx(3, 2.5));
    $mi = fn($x, $y) => $x > $y ? $x : $y;
    $warm($mi, 1, 2);
    var_dump($mi(1, 2), $mi(2, 1), $mi(1.5, 1), $mi(1, 1.5), $mi(PHP_INT_MAX, 1.0));
    // declared types: coercions must happen
    $pf = function (float $x) { return $x + 1; };
    $warm($pf, 1.5);
    var_dump($pf(1), $pf(2.5), $pf("2"), $pf(PHP_INT_MAX), $pf(true));
    $pi = function (int $x) { return $x * 2; };
    $warm($pi, 3);
    var_dump($pi(3), $pi(2.0), $pi("4"), $pi(false));
    try { var_dump($pi("x")); } catch (TypeError $e) { echo get_class($e), "\n"; }
    $rf = function ($x): float { return $x; };
    $warm($rf, 1.5);
    var_dump($rf(1.5), $rf(2), $rf(PHP_INT_MAX), $rf(-0.0));
    $ri = function ($x): int { return $x; };
    $warm($ri, 3);
    var_dump($ri(3), $ri(2.0), $ri(true), $ri("7"));
    try { var_dump($ri("x")); } catch (TypeError $e) { echo get_class($e), "\n"; }
    $rb = function ($x): bool { return $x > 1; };
    $warm($rb, 3);
    var_dump($rb(3), $rb(0), $rb(1.5));
    $rbi = function ($x): bool { return $x; };
    $warm($rbi, true);
    var_dump($rbi(true), $rbi(false), $rbi(1), $rbi(0), $rbi(0.0), $rbi(2.5));
    $ri2 = function ($x): int { return $x > 1; };
    for ($i = 0; $i < 300; $i++) { $ri2(3); }
    var_dump($ri2(3), $ri2(0));
    $rn = function ($x): ?float { return $x * 2.0; };
    $warm($rn, 1.5);
    var_dump($rn(1.5), $rn(2));
    $ru = function ($x): int|float { return $x + 1; };
    $warm($ru, 1.5); $warm($ru, 1);
    var_dump($ru(1.5), $ru(1), $ru(PHP_INT_MAX));
    $rv = function ($x): void { $y = $x * 2.0; };
    $warm($rv, 1.5);
    var_dump($rv(1.5));
    // bool values inside arithmetic and comparisons
    $bi = fn($x, $y) => $x + $y;
    $warm($bi, 1, 2);
    var_dump($bi(true, 2), $bi(1, true), $bi(true, true), $bi(1.5, true), $bi(null, 1));
    $bc = fn($x, $y) => $x == $y;
    $warm($bc, 1, 2);
    var_dump($bc(true, 1), $bc(1, true), $bc(false, 0), $bc(true, 2), $bc(true, 0.5), $bc(null, 0), $bc("1", 1.0));
    // mixed return kinds must not be miscompiled
    $mk = fn($x) => $x > 0 ? 1 : 1.5;
    for ($i = 0; $i < 300; $i++) { $mk($i); }
    var_dump($mk(1), $mk(-1));
    $mk2 = fn($x) => $x > 0 ? true : 0;
    for ($i = 0; $i < 300; $i++) { $mk2($i); }
    var_dump($mk2(1), $mk2(-1));
    // usort / array_filter / array_map with floats and bools
    $fl = [];
    for ($i = 0; $i < 200; $i++) { $fl[] = (($i * 7919) % 211 - 100) / 8; }
    $fl[] = -0.0; $fl[] = 0.0; $fl[] = 1e300; $fl[] = -1e300;
    $s = $fl; usort($s, fn($a, $b) => $b <=> $a);
    echo md5(json_encode($s)), "\n";
    $s = $fl; usort($s, fn($a, $b) => ($a > $b) - ($a < $b));
    echo md5(json_encode($s)), "\n";
    echo count(array_filter($fl, fn($x) => $x > 0.5 && $x <= 10.0)), ' ', count(array_filter($fl, fn($x) => !($x >= 0))), "\n";
    echo md5(json_encode(array_map(fn($x) => $x * 0.25 + 1, $fl))), "\n";
    echo md5(json_encode(array_map(fn($x) => $x > 0, $fl))), "\n";
    echo md5(json_encode(array_map(fn($x) => $x <=> 0.5, $fl))), "\n";
    // many different signatures against one function
    $sg = fn($a, $b, $c) => $a + $b * $c;
    for ($i = 0; $i < 300; $i++) { $sg(1.5, 2, 3); }
    var_dump($sg(1.5, 2, 3), $sg(1, 2.5, 3), $sg(1, 2, 3.5), $sg(1, 2, 3), $sg(1.5, 2.5, 3.5), $sg("1", 2, 3));
    // float locals through loops
    $acc = function ($n) { $s = $n; $t = $n * 0.5; $k = 0; while ($k < 10) { $s = $s + $t; $t = $t - 0.25; $k = $k + 1; } return $s; };
    $warm($acc, 3);
    var_dump($acc(3), $acc(2.5), $acc(0), $acc(-0.0));
    // int overflow mid-loop
    $ov = function ($x) { $k = 0; while ($k < 70) { $x = $x * 2; $k = $k + 1; } return $x; };
    $warm($ov, 1);
    var_dump($ov(1), $ov(3), $ov(-1), $ov(0));
    $ov2 = function ($x, $y) { return $x - $y; };
    $warm($ov2, 5, 3);
    var_dump($ov2(PHP_INT_MIN, 1), $ov2(0, PHP_INT_MIN), $ov2(PHP_INT_MAX, -1));
    // strict_types-independent call forms
    var_dump(call_user_func($pf, 2), array_map($pf, [1, 2.5]));
}
run2();
"###,
        "t.php",
    );
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    assert_eq!(
        output,
        r###"lt 31e28f7e9adebe7fe0012aa5577d593f 324
le 6f32192d964341a4aeb0405cb6e4a242 324
gt 2aaaa0bde6d4b21e3a493fb34475f1b6 324
ge 71ec5b481f2f4fcc1bc4904dd8059b32 324
eq 4c8113a693f3d6c678608b2333ccf66a 324
ne f3e62ac59ff6380ab8a674fc18f8d14a 324
id 8332b1f64bec6f563c5a769ca4da004c 324
ni a30483ede5d5afd5bee7ca211beab727 324
sp c654cfcb09c390ebed73819662fabc43 324
add a3867f2e4bfde3c47e73b29134036325
sub a560a22760f72840006d85e8624eb9d6
mul fd5a78228663f8153d6f3a3a29a4c421
float(3)
float(3)
float(2.625)
float(4.5)
float(NAN)
float(INF)
float(NAN)
float(INF)
float(4.253529586511731E+37)
FTTTTTTTTTTFTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTFTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTFTTTTTTTTTTTTTTTTTTTTTF
bool(true)
bool(false)
bool(false)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(true)
bool(false)
bool(false)
bool(false)
bool(false)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
float(2.5)
float(2.5)
float(1.5)
float(NAN)
float(0)
int(2)
float(2.5)
int(3)
int(2)
int(2)
float(1.5)
float(1.5)
int(9223372036854775807)
float(2)
float(3.5)
float(3)
float(9.223372036854776E+18)
float(2)
int(6)
int(4)
int(8)
int(0)
TypeError
float(1.5)
float(2)
float(9.223372036854776E+18)
float(-0)
int(3)
int(2)
int(1)
int(7)
TypeError
bool(true)
bool(false)
bool(true)
bool(true)
bool(false)
bool(true)
bool(false)
bool(false)
bool(true)
int(1)
int(0)
float(3)
float(4)
float(2.5)
int(2)
float(9.223372036854776E+18)
NULL
int(3)
int(2)
int(2)
float(2.5)
int(1)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
int(1)
float(1.5)
bool(true)
int(0)
6126b58ea904befac7b001dd7055d5b8
c4c1aa43be98994fd55738a9364681ea
73 95
389a5795e269d402642ddfc6b326c5e5
3036a08858c4df4bd4a139074d02bf53
48cd19a4d71a34c1c486c3df68881a69
float(7.5)
float(8.5)
float(8)
int(7)
float(10.25)
int(7)
float(6.75)
float(3.75)
float(-11.25)
float(-11.25)
float(1.1805916207174113E+21)
float(3.541774862152234E+21)
float(-1.1805916207174113E+21)
int(0)
float(-9.223372036854776E+18)
float(9.223372036854776E+18)
float(9.223372036854776E+18)
float(3)
array(2) {
  [0]=>
  float(2)
  [1]=>
  float(3.5)
}
"###
    );
}
