// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Float and bool rows in functions compiled whole (a `usort()`
//! comparator over floats, `array_filter()` predicates, arithmetic and
//! comparisons of ints and floats, NaN and INF), called often enough to
//! compile, and then with arguments of other kinds. Expected output from
//! `/usr/bin/php8.5 -n`.

mod common;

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
