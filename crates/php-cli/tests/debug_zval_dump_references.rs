// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `debug_zval_dump()` of a short string held through a reference: the
//! reference holds the string once (php-src's `zend_reference`), however
//! many variables share it, besides the variables holding the string
//! itself and the argument slot. Expected output from `php8.5 -n`.

use std::io::Write;
use std::process::{Command, Stdio};

const SCRIPT: &str = r#"<?php
function c() {
  $s = str_repeat('x', 3); debug_zval_dump($s);
  $r = &$s; debug_zval_dump($s); debug_zval_dump($r);
  $t = &$r; debug_zval_dump($t);
  $s .= 'y'; debug_zval_dump($s);
  $u = $s; debug_zval_dump($s); debug_zval_dump($u);
  unset($r, $t); debug_zval_dump($s);
  $l = str_repeat('long', 10); $lr = &$l; debug_zval_dump($l);
  $a = [str_repeat('z', 2)]; $q = &$a[0]; debug_zval_dump($a);
  $f = function () use (&$s) { debug_zval_dump($s); }; $f();
}
c();
$g = str_repeat('g', 2); $gr = &$g; debug_zval_dump($g);
function inner() { debug_zval_dump($GLOBALS['g']); } inner();
"#;

const EXPECTED: &str = r#"string(3) "xxx" refcount(2)
string(3) "xxx" refcount(2)
string(3) "xxx" refcount(2)
string(3) "xxx" refcount(2)
string(4) "xxxy" refcount(2)
string(4) "xxxy" refcount(3)
string(4) "xxxy" refcount(3)
string(4) "xxxy" refcount(3)
string(40) "longlonglonglonglonglonglonglonglonglong" refcount(2)
array(1) packed refcount(2){
  [0]=>
  reference refcount(2) {
    string(2) "zz" refcount(1)
  }
}
string(4) "xxxy" refcount(3)
string(2) "gg" refcount(2)
string(2) "gg" refcount(2)
"#;

#[test]
fn a_reference_holds_its_string_once() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("php runs");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(SCRIPT.as_bytes())
        .expect("write");
    let out = child.wait_with_output().expect("php ends");
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
}
