// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Loops of `foreach` over arrays (by value, with and without the key,
//! nested, over arrays holding every kind of value, an empty array and an
//! object), `$a[$i][$j] = scalar` writes (also over elements that are
//! objects) and string interpolation (parts that turn from strings into
//! ints and floats mid-loop), run long enough for the trace JIT to compile
//! them. Expected output from `/usr/bin/php8.5 -d memory_limit=1G`.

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
fn foreach_dims_and_rope_loops() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(
        br##"<?php
function fe_v() {
    $a = range(1, 3000); $s = 0;
    foreach ($a as $v) { $s += $v; }
    return $s;
}
function fe_kv() {
    $a = []; for ($i = 0; $i < 3000; $i++) { $a["k$i"] = $i * 2; }
    $s = 0; $n = 0;
    foreach ($a as $k => $v) { $s += $v; $n += strlen($k); }
    return [$s, $n];
}
function fe_mixed() {
    $a = [];
    for ($i = 0; $i < 2000; $i++) { $a[] = ($i % 7 == 0) ? "s$i" : (($i % 5 == 0) ? 1.5 : $i); }
    $a[1500] = [1]; $a[1600] = null; $a[1700] = true;
    $out = 0; $str = 0; $other = 0;
    foreach ($a as $k => $v) {
        if (is_int($v)) { $out += $v; } elseif (is_string($v)) { $str += strlen($v); } else { $other++; }
    }
    return [$out, $str, $other];
}
function fe_nested() {
    $m = [];
    for ($i = 0; $i < 60; $i++) { $m[] = range($i, $i + 49); }
    $s = 0;
    foreach ($m as $row) { foreach ($row as $c) { $s += $c; } }
    return $s;
}
function fe_empty_obj() {
    $s = 0;
    for ($r = 0; $r < 200; $r++) {
        foreach ([] as $v) { $s++; }
        foreach (new ArrayIterator([1, 2, 3]) as $v) { $s += $v; }
        foreach ([1, 2, 3] as $v) { $s += $v; }
    }
    return $s;
}
function dims() {
    $a = [];
    for ($i = 0; $i < 60; $i++) { for ($j = 0; $j < 60; $j++) { $a[$i][$j] = $i * $j; } }
    $s = 0;
    for ($i = 0; $i < 60; $i++) { for ($j = 0; $j < 60; $j++) { $s += $a[$i][$j]; } }
    $b = [];
    for ($i = 0; $i < 3000; $i++) { $b["x"] = $i; $b[$i % 10]["y"] = "v$i"; }
    return [$s, $b["x"], $b[3]["y"], count($b)];
}
function dims_obj() {
    $a = []; $c = [];
    for ($i = 0; $i < 3000; $i++) { $a[$i % 3] = new ArrayObject([$i]); $a[$i % 3] = 1; $c[1][2] = $i; }
    return [$a, $c];
}
function rope() {
    $s = 0; $name = "n"; $f = 1.5; $arr = [];
    for ($i = 0; $i < 3000; $i++) {
        $x = "a{$i}b{$name}c";
        $s += strlen($x);
        $y = "v=$i/" . ($i + 1) . "!";
        $s += strlen($y);
        if ($i == 2500) { $name = 7; }
        if ($i == 2800) { $name = $f; }
    }
    return [$s, $x, $y];
}
var_dump(fe_v());
var_dump(fe_kv());
var_dump(fe_mixed());
var_dump(fe_nested());
var_dump(fe_empty_obj());
var_dump(dims());
var_dump(dims_obj());
var_dump(rope());
"##,
        "t.php",
    );
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    assert_eq!(
        output,
        r##"int(4501500)
array(2) {
  [0]=>
  int(8997000)
  [1]=>
  int(13890)
}
array(3) {
  [0]=>
  int(1372570)
  [1]=>
  int(1270)
  [2]=>
  int(342)
}
int(162000)
int(2400)
array(4) {
  [0]=>
  int(3132900)
  [1]=>
  int(2999)
  [2]=>
  string(5) "v2993"
  [3]=>
  int(11)
}
array(2) {
  [0]=>
  array(3) {
    [0]=>
    int(1)
    [1]=>
    int(1)
    [2]=>
    int(1)
  }
  [1]=>
  array(1) {
    [1]=>
    array(1) {
      [2]=>
      int(2999)
    }
  }
}
array(3) {
  [0]=>
  int(57071)
  [1]=>
  string(10) "a2999b1.5c"
  [2]=>
  string(12) "v=2999/3000!"
}
"##
    );
}
