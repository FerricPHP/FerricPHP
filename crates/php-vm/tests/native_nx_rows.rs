// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Rows of functions compiled whole that the float/bool analysis
//! (`exec/tape/jit/nx.rs`) takes: float literal assignment, `$a = $b`,
//! `$a = $b = x`, `/` (exact int quotient, float quotient, a zero
//! divisor, `PHP_INT_MIN / -1`), inexact int / int quotients (the code keeps
//! a version of its rows per kind of the quotient, so such functions stay
//! native; some return an int on one path and a float on another),
//! `+= -= *= /=` with floats, float
//! truthiness (NaN is true, `0.0` and `-0.0` false) and `==`/`===`/`!=`/`!==`
//! against `null`, `true`, `false`, strings and arrays. Every function is
//! called 300 times first so it runs as machine code, then with other
//! arguments. Expected output (`native_nx_rows.out`) from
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
fn float_assign_div_eq_rows_match_php() {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    // The name the expected output was recorded under (its warnings cite it).
    vm.run_script(include_bytes!("native_nx_rows.php"), "/tmp/nx/t.php");
    drop(vm);
    let out = sink.0.borrow().clone();
    assert_eq!(
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(include_bytes!("native_nx_rows.out"))
    );
}
