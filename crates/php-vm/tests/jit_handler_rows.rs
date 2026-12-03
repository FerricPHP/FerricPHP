// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The trace JIT's handler rows for web-app loops: array literals built in
//! a loop (`[..]` rows pushed onto a list), `(int)`/`(string)`/`(bool)`/
//! `(float)`/`(array)` casts, and properties the inline rows leave (dynamic
//! and typed ones, strings and arrays in them, `.=`, `++`, `isset`, a
//! `__get`/`__set` class, a typed property taking a wrong value mid-loop),
//! each loop long enough to compile. The expected output
//! (`jit_handler_rows/loops.out`) is `/usr/bin/php8.5 -d memory_limit=1G`'s
//! for `jit_handler_rows/loops.php`; a handler that declines leaves the
//! trace for the interpreter's row, so the output must not change.
//! `jit_handler_rows/exits.php` has loops whose cold (or every) iteration
//! echoes or returns, a row the trace leaves at, and a `/` result added
//! into a float.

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
fn array_literal_cast_and_property_loops() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(include_bytes!("jit_handler_rows/loops.php"), "t.php");
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    assert_eq!(output, include_str!("jit_handler_rows/loops.out"));
}

#[test]
fn exit_rows_and_division_results() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(include_bytes!("jit_handler_rows/exits.php"), "t.php");
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    assert_eq!(output, include_str!("jit_handler_rows/exits.out"));
}
