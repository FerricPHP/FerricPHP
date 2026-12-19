// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What php-src decides about a script while compiling it, observable when
//! it runs (ref: `Zend/zend_compile.c`):
//!
//! - A static call binds at compile time to a method of a class already in
//!   the class table (`zend_compile_static_call`): an internal class, or one
//!   of this file's top-level classes early-bound before the call. A bound
//!   call sends each variable with `ZEND_SEND_VAR` on its own line, and a
//!   by-reference parameter, variadics included, gets a reference; an
//!   unbound one sends with `ZEND_SEND_VAR_EX` on the argument list's line.
//! - Functions and classes in a top-level `{ }` block are top-level
//!   (`zend_compile_top_stmt` recurses into the block): hoisted.
//! - `"Foo"::class` of a string literal (or of literals concatenated)
//!   resolves at compile time (`zend_try_compile_const_expr_resolve_class_name`).
//!
//! Expected output from `/usr/bin/php8.5 -n`.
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

fn run_status(source: &str) -> (i32, String) {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    (status, output)
}

fn run(source: &str) -> String {
    let (status, output) = run_status(source);
    assert_eq!(status, 0, "{output}");
    output
}

/// Bound calls (an internal class, a class whose parent is in the file, a
/// class extending an internal one, a class declared before a function
/// that calls it) warn on each argument's line; unbound ones (a class with
/// an interface, a class declared after the call) on the list's first
/// line.
#[test]
fn static_call_arguments_warn_on_the_lines_binding_gives_them() {
    assert_eq!(
        run(r#"<?php
set_error_handler(function ($no, $str, $file, $line) { echo "E$no line $line: $str\n"; return true; });
try { Closure::bind(
$u1,
$u2
); } catch (TypeError $e) { echo get_class($e), "\n"; }
class P { static function s($a, $b) {} }
class Q extends P {}
Q::s(
$u3,
$u4
);
interface I {}
class R implements I { static function s($a, $b) {} }
R::s(
$u5,
$u6
);
T::s(
$u7,
$u8
);
class T { static function s($a, $b) {} }
class U extends ArrayObject { static function s($a, $b) {} }
U::s(
$u9,
$u10
);
function h() {
C2::s(
$w1,
$w2
);
}
class C2 { static function s($a, $b) {} }
h();
"#),
        "E2 line 4: Undefined variable $u1
E2 line 5: Undefined variable $u2
TypeError
E2 line 10: Undefined variable $u3
E2 line 11: Undefined variable $u4
E2 line 16: Undefined variable $u5
E2 line 16: Undefined variable $u6
E2 line 20: Undefined variable $u7
E2 line 20: Undefined variable $u8
E2 line 26: Undefined variable $u9
E2 line 27: Undefined variable $u10
E2 line 31: Undefined variable $w1
E2 line 31: Undefined variable $w2
"
    );
}

/// A bound call to a method with a by-reference variadic parameter passes
/// every argument by reference.
#[test]
fn bound_call_passes_by_reference_variadics_by_reference() {
    assert_eq!(
        run(r"<?php
class C { static function v(&...$a) { foreach ($a as &$x) $x = 9; } }
C::v($p, $q, $r);
var_dump($p, $q, $r);
"),
        "int(9)\nint(9)\nint(9)\n"
    );
}

/// Declarations inside top-level blocks, nested ones too, are hoisted.
#[test]
fn declarations_in_top_level_blocks_are_hoisted() {
    assert_eq!(
        run(r#"<?php
var_dump(new A);
f();
{ class A {} }
{ function f() { echo "f\n"; } }
namespace\g();
{ { function g() { echo "g\n"; } } }
"#),
        "object(A)#1 (0) {\n}\nf\ng\n"
    );
}

/// `::class` of a string literal: one leading backslash dropped, no import
/// or namespace applied; `self` and `static` resolved as names.
#[test]
fn class_name_of_a_string_literal_resolves_at_compile_time() {
    assert_eq!(
        run(r#"<?php
namespace N;
var_dump("Foo"::class, "\\Foo\\Bar"::class, ("Fo" . "o")::class);
class K { static function f() { return ["self"::class, "static"::class]; } }
class L extends K {}
var_dump(L::f());
"#),
        "string(3) \"Foo\"
string(7) \"Foo\\Bar\"
string(3) \"Foo\"
array(2) {
  [0]=>
  string(3) \"N\\K\"
  [1]=>
  string(3) \"N\\L\"
}
"
    );
    let (status, out) = run_status("<?php\nvar_dump(\"\\\\self\"::class);\n");
    assert_eq!(status, 255);
    assert_eq!(
        out,
        "\nFatal error: '\\self' is an invalid class name in t.php on line 2\nStack trace:\n#0 {main}\n"
    );
}
