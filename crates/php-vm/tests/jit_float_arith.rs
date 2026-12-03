// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Loops of float arithmetic (`+`, `-`, `*` with floats, ints and float
//! literals, `$f op= 0.5`, `$f = 0.0`, a comparison against a float
//! literal) run long enough for the trace JIT to compile them: int
//! overflow into a float, `-0.0`, `INF`/`NAN`, ints mixing with floats, and
//! operands that are no numbers. Expected output from
//! `/usr/bin/php8.5 -d memory_limit=1G`.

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
fn float_arithmetic_loops() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(
        br#"<?php
function mandel($w, $h, $max) {
    $count = 0;
    for ($py = 0; $py < $h; $py++) {
        for ($px = 0; $px < $w; $px++) {
            $x0 = $px / $w * 3.5 - 2.5;
            $y0 = $py / $h * 2.0 - 1.0;
            $x = 0.0; $y = 0.0; $i = 0;
            while ($x * $x + $y * $y <= 4.0 && $i < $max) {
                $xt = $x * $x - $y * $y + $x0;
                $y = 2.0 * $x * $y + $y0;
                $x = $xt;
                $i++;
            }
            $count += $i;
        }
    }
    return $count;
}
function fmul() {
    $x = 1.5; $y = 0.0;
    for ($i = 0; $i < 20000; $i++) { $y = $y + $x * 1.0001; }
    return $y;
}
function mixed() {
    $f = 0.5; $s = 0;
    for ($i = 0; $i < 5000; $i++) { $s = $s + $i * 2 - 3; $f = $f * 1.0001 + $i - $i; }
    return [$s, $f];
}
function overflow() {
    $a = PHP_INT_MAX - 3000; $b = 1; $out = 0.0;
    for ($i = 0; $i < 5000; $i++) { $a = $a + $b; $out = $a * 1.0; }
    return [$a, $out];
}
function special() {
    $z = 0.0; $n = -1.0; $r = 0.0; $c = 0;
    for ($i = 0; $i < 3000; $i++) { $r = $z * $n; if ($r < 0.5) { $c++; } }
    $inf = INF; $nan = NAN; $c2 = 0; $c3 = 0;
    for ($i = 0; $i < 3000; $i++) { $q = $inf - $inf; if ($q < 1.0) { $c2++; } if ($nan * 2.0 > 1.0) { $c3++; } }
    return [$r, $c, $c2, $c3, fdiv(1, $r), $q];
}
function plusassign() {
    $f = 0.25; $n = 0;
    for ($i = 0; $i < 5000; $i++) { $f += 0.5; $f -= 0.125; $f *= 1.0001; $n++; }
    return $f;
}
function intthenfloat() {
    $v = 0; $c = 0;
    for ($i = 0; $i < 5000; $i++) { $v = $v + 1.5; if ($v < 100.0) { $c++; } }
    return [$v, $c];
}
function stringy() {
    $x = "3"; $f = 1.5; $s = 0.0;
    for ($i = 0; $i < 3000; $i++) { $s = $s + $f * 2.0; }
    $t = 0.0;
    for ($i = 0; $i < 3000; $i++) { $t = $t + $x * 2.0; }
    $n = null; $u = 0.0;
    for ($i = 0; $i < 3000; $i++) { $u = $u + $n * 2.0 + true * 1.5; }
    return [$s, $t, $u];
}
var_dump(mandel(60, 40, 100));
var_dump(fmul());
var_dump(mixed());
var_dump(overflow());
var_dump(special());
var_dump(plusassign());
var_dump(intthenfloat());
var_dump(stringy());
"#,
        "t.php",
    );
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    assert_eq!(
        output,
        r#"int(64056)
float(30002.999999997224)
array(2) {
  [0]=>
  int(24980000)
  [1]=>
  float(0.8243400279643538)
}
array(2) {
  [0]=>
  float(9.223372036854776E+18)
  [1]=>
  float(9.223372036854776E+18)
}
array(6) {
  [0]=>
  float(-0)
  [1]=>
  int(3000)
  [2]=>
  int(0)
  [3]=>
  int(0)
  [4]=>
  float(-INF)
  [5]=>
  float(NAN)
}
float(2433.205634776799)
array(2) {
  [0]=>
  float(7500)
  [1]=>
  int(66)
}
array(3) {
  [0]=>
  float(9000)
  [1]=>
  float(18000)
  [2]=>
  float(4500)
}
"#
    );
}
