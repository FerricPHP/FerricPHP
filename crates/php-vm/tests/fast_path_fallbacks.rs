// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What the executor's fast paths leave to their full handlers, and when
//! a release they make runs a destructor: `ZEND_FETCH_CLASS` of an object
//! (a temporary's last holder destructed inside the op, before the
//! constant is read), `ZEND_FETCH_R` of a global by a literal name (a
//! reference's value copied, a missing one warned about), a one-argument
//! builtin whose fast handler declines (a string to convert, an argument
//! of the wrong type), a destructor a builtin's release queued, an
//! increment that overflows, and an argument sent from an undefined or
//! referenced variable. The expected output is `/usr/bin/php8.5 -n` on
//! each script (ref: Zend/zend_vm_def.h `ZEND_FETCH_CLASS`,
//! `ZEND_FETCH_R`, `ZEND_DO_ICALL`, `ZEND_PRE_INC`, `ZEND_SEND_VAR`).

#![allow(clippy::needless_raw_string_hashes)]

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

fn run(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

/// `(new C)::X` and `g()::X` destruct the temporary inside
/// `ZEND_FETCH_CLASS` (its `FREE_OP2`), before the constant is echoed; a
/// variable's object lives on until it is unset.
#[test]
fn a_temporary_class_operand_is_destructed_inside_the_fetch() {
    let src = r#"<?php
class C { const X = 1; function __destruct() { echo "d\n"; } }
echo (new C)::X, "\n";
$o = new C; echo $o::X, "\n"; unset($o);
function g() { return new C; }
echo g()::X, "\n";
"#;
    assert_eq!(run(src), "d\n1\n1\nd\nd\n1\n");
}

/// `$GLOBALS['gv']` of a global bound by reference reads the value (a
/// copy: incrementing it changes nothing); a missing one is `null`, with
/// "Undefined global variable" unless silenced.
#[test]
fn a_global_read_by_name_copies_the_value_or_warns() {
    let src = r#"<?php
$gv = 5; $r = &$gv;
function rg() {
    $x = $GLOBALS['gv']; $x++; echo $x, ' ', $GLOBALS['gv'], "\n";
    echo @$GLOBALS['nope'] ?? 'null', "\n";
    echo $GLOBALS['nope2'], "|\n";
}
rg();
"#;
    assert_eq!(
        run(src),
        "6 5\nnull\n\nWarning: Undefined global variable $nope2 in t.php on line 6\n|\n"
    );
}

/// `abs()`, `strlen()` and `count()` of what their fast handlers do not
/// take: a numeric string converted, `PHP_INT_MIN` made a float, a wrong
/// type the full handler's `TypeError`.
#[test]
fn builtins_whose_fast_handler_declines_run_whole() {
    let src = r#"<?php
var_dump(abs("-5"), abs(-PHP_INT_MAX - 1), abs(-2.5), strlen("abc"), count([1,2]));
try { abs("x"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { strlen([]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#;
    assert_eq!(
        run(src),
        "int(5)\nfloat(9.223372036854776E+18)\nfloat(2.5)\nint(3)\nint(2)\n\
         abs(): Argument #1 ($num) must be of type int|float, string given\n\
         strlen(): Argument #1 ($string) must be of type string, array given\n"
    );
}

/// An object `array_pop()` releases (its result unused) is destructed by
/// the call; one it returns lives until unset; an overwritten loop
/// variable's object goes at each assignment.
#[test]
fn a_release_inside_a_builtin_runs_the_destructor_there() {
    let src = r#"<?php
class C { function __destruct() { echo "d\n"; } }
$a = [new C]; array_pop($a); echo "after pop\n";
$b = [new C]; $p = array_pop($b); echo "kept\n"; unset($p);
for ($i = 0; $i < 3; ++$i) { $s = new C; } echo "loop\n"; $s = null;
"#;
    assert_eq!(run(src), "d\nafter pop\nkept\nd\nd\nd\nloop\nd\n");
}

/// `++` of `PHP_INT_MAX` becomes a float; `++` through a reference
/// increments the referenced int; an argument from an undefined variable
/// is `null` (silenced) or the coalesced default.
#[test]
fn increments_and_arguments_outside_the_fast_paths() {
    let src = r#"<?php
$z = PHP_INT_MAX; ++$z; var_dump($z);
$q = 1; $qr = &$q; ++$q; var_dump($q);
function sv($v) { return $v; } echo sv($undef ?? 'u'), "\n"; echo @sv($undef2), "|\n";
"#;
    assert_eq!(
        run(src),
        "float(9.223372036854776E+18)\nint(2)\nu\n|\n"
    );
}
