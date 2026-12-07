// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Regressions from `ext/opcache/tests/jit` that run on C's ops once
//! opcache keeps them: an error handler that releases or throws while an
//! op holds its container, `$this` sent by reference, and a binary op's
//! line. The expected output is `/usr/bin/php8.5`'s, or master's where the
//! two differ (noted).
use php_vm::{Vm, VmOptions};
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

/// Runs `source` as `t.php` and returns its output.
fn run(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let _ = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

/// `ZEND_ASSIGN_DIM` of `$c[] = $undef` (`assign_dim_015`): the container
/// is made an array and held before the value's warning; a handler that
/// releases it drops the assignment; `false`'s deprecation comes first; a
/// string or scalar container throws without reading the value; a handler
/// that throws, at either, leaves the element appended.
#[test]
fn append_of_an_undefined_value_holds_the_container() {
    let out = run(r#"<?php
set_error_handler(function ($no, $msg) use (&$v) { echo "E: $msg\n"; $v = 0; });
$v[] = $u;
var_dump($v);
set_error_handler(function ($no, $msg) { echo "E: $msg\n"; });
$f = false;
$f[] = $u;
var_dump($f);
$s = "abc";
try { $s[] = $u; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$i = 1;
try { $i[] = $u; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$a = [1];
$r = ($a[] = $u);
var_dump($a, $r);
set_error_handler(function ($no, $msg) { echo "T: $msg\n"; throw new Exception("from handler"); });
$t = [1];
try { $t[] = $u; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
var_dump($t);
$f = false;
try { $f[] = $u; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
var_dump($f);
"#);
    assert_eq!(
        out,
        "E: Undefined variable $u\nint(0)\n\
         E: Automatic conversion of false to array is deprecated\n\
         E: Undefined variable $u\narray(1) {\n  [0]=>\n  NULL\n}\n\
         Error: [] operator not supported for strings\n\
         Error: Cannot use a scalar value as an array\n\
         E: Undefined variable $u\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  NULL\n}\nNULL\n\
         T: Undefined variable $u\nfrom handler\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  NULL\n}\n\
         T: Automatic conversion of false to array is deprecated\nfrom handler\n\
         array(1) {\n  [0]=>\n  NULL\n}\n"
    );
}

/// `zend_fetch_dimension_address_read` holds a string container across
/// the offset's warnings: one the handler released reads as `null`
/// (`fetch_dim_is_string_offset_004`,
/// `fetch_dim_is_undef_offset_frees_string`), short (not counted) and
/// long strings alike; one still held elsewhere is read, and so is an
/// interned one (a literal), which is never freed (`str_offset_005`).
/// (The leading numeric offset `"1x"` is master's: 8.5 reads `"b"`.)
#[test]
fn a_string_released_by_the_offset_warning_reads_as_null() {
    let out = run(r#"<?php
set_error_handler(function ($no, $msg) { echo "W: $msg\n"; $GLOBALS['s'] = null; });
function r1() { global $s; return $s["1x"] ?? "d1"; }
function r2() { global $s; return $s[$undef] ?? "d2"; }
function r3() { global $s; return $s[$undef]; }
$s = str_repeat("abc", 2); var_dump(r1());
$s = str_repeat("abc", 2); var_dump(r2());
$s = str_repeat("abc", 2); var_dump(r3());
$s = str_repeat("abcdefgh", 4); var_dump(r1());
$s = str_repeat("abcdefgh", 4); var_dump(r2());
$keep = $s = str_repeat("abcdefgh", 4); var_dump(r2());
$s = 'abc'; var_dump(r3());
$s = 'abc'; var_dump(r2());
"#);
    assert_eq!(
        out,
        "W: Illegal string offset \"1x\"\nstring(2) \"d1\"\n\
         W: Undefined variable $undef\nstring(2) \"d2\"\n\
         W: Undefined variable $undef\nNULL\n\
         W: Illegal string offset \"1x\"\nstring(2) \"d1\"\n\
         W: Undefined variable $undef\nstring(2) \"d2\"\n\
         W: Undefined variable $undef\nstring(1) \"a\"\n\
         W: Undefined variable $undef\nW: String offset cast occurred\nstring(1) \"a\"\n\
         W: Undefined variable $undef\nstring(1) \"a\"\n"
    );
}

/// `ZEND_FETCH_DIM_RW` of an undefined variable whose warning's handler
/// throws (`fetch_dim_rw_004`): the fetch goes on with the exception
/// pending, its own error chained to it; a missing key is then not added
/// (`zend_undefined_index_write` sees `EG(exception)`), and its warning
/// reaches no handler.
#[test]
fn a_read_write_fetch_goes_on_after_its_handler_threw() {
    let out = run(r#"<?php
set_error_handler(function ($no, $msg) { echo "H: $msg\n"; throw new Exception("first"); });
$k = [];
try {
    $y[$k]++;
} catch (Throwable $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
    $p = $e->getPrevious();
    echo $p ? get_class($p) . ": " . $p->getMessage() : "no previous", "\n";
}
try {
    $z["a"]++;
} catch (Throwable $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
    var_dump($e->getPrevious(), $z);
}
"#);
    assert_eq!(
        out,
        "H: Undefined variable $y\n\
         TypeError: Cannot access offset of type array on array\n\
         Exception: first\n\
         H: Undefined variable $z\n\
         Exception: first\nNULL\narray(0) {\n}\n"
    );
}

/// `$this` sent to a function resolved at run time that takes it by
/// reference (`send_ref_001`): `ZEND_FETCH_THIS` to a `VAR` and
/// `ZEND_SEND_VAR_EX`, which makes the temporary a reference; `$this`
/// itself is untouched.
#[test]
fn this_is_sent_by_reference_as_a_temporary() {
    let out = run(r#"<?php
function byref(&$o) { $o = 5; }
class A {
    function f() {
        for ($i = 0; $i < 3; $i++) {
            byref($this);
        }
        var_dump($this instanceof A);
        echo get_class($this), "\n";
    }
}
(new A)->f();
"#);
    assert_eq!(out, "bool(true)\nA\n");
}

/// A binary op takes the line its operands left in `CG(zend_lineno)`,
/// the last one compiled (`shift_right_004`), not its own first line.
#[test]
fn a_binary_op_is_on_the_line_of_its_last_operand() {
    let out = run(r#"<?php
set_error_handler(function ($no, $msg, $file, $line) { echo "L$line: $msg\n"; });
$x = 1;
$v = $x +
  "5 apples";
echo $v, "\n";
try {
    $w = $x
      + $x
      + "z";
} catch (TypeError $e) {
    echo "L", $e->getLine(), ": ", $e->getMessage(), "\n";
}
"#);
    assert_eq!(
        out,
        "L5: A non-numeric value encountered\n6\n\
         L10: Unsupported operand types: int + string\n"
    );
}
