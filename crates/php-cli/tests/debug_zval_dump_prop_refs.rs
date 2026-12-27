// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `debug_zval_dump()` of an object walks the object's own property table
//! (`zval_object_property_dump` -> `php_debug_zval_dump`): a property that
//! holds a reference nothing else shares is printed as
//! `reference refcount(1) { ... }`, as an array element is, where
//! `var_dump()` and `print_r()` show the bare value. Such a reference is
//! what `$r = &$o->p; unset($r);`, `array_pop($o->list)` and `sort($o->list)`
//! leave behind, in declared, protected, private and dynamic properties.
//!
//! Expected: `/usr/bin/php8.5 -n` (php-src master's `ext/standard/var.c`
//! reads the same).

use std::process::Command;

const SCRIPT: &str = r#"<?php
#[AllowDynamicProperties] class D { public $x = 1; public $list = [1, 2]; protected $p = 'p'; private $q = 2.5; public ?int $t = null;
    function touch() { $r = &$this->p; $s = &$this->q; } }
$d = new D; $r = &$d->x; debug_zval_dump($d); unset($r); debug_zval_dump($d);
array_pop($d->list); $d->touch(); debug_zval_dump($d); var_dump($d); print_r($d); echo "\n";
$o = new stdClass; $o->list = [1, 2]; $o->n = 1; sort($o->list); $o->list[] = 5; $k = &$o->n; debug_zval_dump($o); unset($k); debug_zval_dump($o);
$c = clone $o; debug_zval_dump($c);
$n = new D; $n->inner = $o; $in = &$n->inner; unset($in); debug_zval_dump($n);
"#;

const EXPECTED: &str = r#"object(D)#1 (5) refcount(2){
  ["x"]=>
  reference refcount(2) {
    int(1)
  }
  ["list"]=>
  array(2) packed refcount(2){
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
  ["p":protected]=>
  string(1) "p" interned
  ["q":"D":private]=>
  float(2.5)
  ["t"]=>
  NULL
}
object(D)#1 (5) refcount(2){
  ["x"]=>
  reference refcount(1) {
    int(1)
  }
  ["list"]=>
  array(2) packed refcount(2){
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
  ["p":protected]=>
  string(1) "p" interned
  ["q":"D":private]=>
  float(2.5)
  ["t"]=>
  NULL
}
object(D)#1 (5) refcount(2){
  ["x"]=>
  reference refcount(1) {
    int(1)
  }
  ["list"]=>
  reference refcount(1) {
    array(1) packed refcount(1){
      [0]=>
      int(1)
    }
  }
  ["p":protected]=>
  reference refcount(1) {
    string(1) "p" interned
  }
  ["q":"D":private]=>
  reference refcount(1) {
    float(2.5)
  }
  ["t"]=>
  NULL
}
object(D)#1 (5) {
  ["x"]=>
  int(1)
  ["list"]=>
  array(1) {
    [0]=>
    int(1)
  }
  ["p":protected]=>
  string(1) "p"
  ["q":"D":private]=>
  float(2.5)
  ["t"]=>
  NULL
}
D Object
(
    [x] => 1
    [list] => Array
        (
            [0] => 1
        )

    [p:protected] => p
    [q:D:private] => 2.5
    [t] => 
)

object(stdClass)#2 (2) refcount(2){
  ["list"]=>
  reference refcount(1) {
    array(3) packed refcount(1){
      [0]=>
      int(1)
      [1]=>
      int(2)
      [2]=>
      int(5)
    }
  }
  ["n"]=>
  reference refcount(2) {
    int(1)
  }
}
object(stdClass)#2 (2) refcount(2){
  ["list"]=>
  reference refcount(1) {
    array(3) packed refcount(1){
      [0]=>
      int(1)
      [1]=>
      int(2)
      [2]=>
      int(5)
    }
  }
  ["n"]=>
  reference refcount(1) {
    int(1)
  }
}
object(stdClass)#3 (2) refcount(2){
  ["list"]=>
  reference refcount(1) {
    array(3) packed refcount(1){
      [0]=>
      int(1)
      [1]=>
      int(2)
      [2]=>
      int(5)
    }
  }
  ["n"]=>
  reference refcount(1) {
    int(1)
  }
}
object(D)#4 (6) refcount(2){
  ["x"]=>
  int(1)
  ["list"]=>
  array(2) packed refcount(2){
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
  ["p":protected]=>
  string(1) "p" interned
  ["q":"D":private]=>
  float(2.5)
  ["t"]=>
  NULL
  ["inner"]=>
  reference refcount(1) {
    object(stdClass)#2 (2) refcount(2){
      ["list"]=>
      reference refcount(1) {
        array(3) packed refcount(1){
          [0]=>
          int(1)
          [1]=>
          int(2)
          [2]=>
          int(5)
        }
      }
      ["n"]=>
      reference refcount(1) {
        int(1)
      }
    }
  }
}
"#;

#[test]
fn debug_zval_dump_shows_a_propertys_unshared_reference() {
    let path = std::env::temp_dir().join(format!("dzd-prop-refs-{}.php", std::process::id()));
    std::fs::write(&path, SCRIPT).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(&path)
        .output()
        .expect("run the script");
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        EXPECTED,
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
