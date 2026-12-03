// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A NAN array key is not representable as an int (Warning), and
//! `zend_dval_to_lval_safe()` then also reports the precision loss
//! (Deprecated), because NAN passes `ZEND_DOUBLE_FITS_LONG`; INF and out of
//! range floats only warn. Expected output from `/usr/bin/php8.5 -n`.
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
    let status = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    output
}

#[test]
fn nan_key_warns_then_deprecates() {
    assert_eq!(
        run("<?php\n$a = []; $a[NAN] = 1; $a[INF] = 2; echo json_encode($a), \"\\n\";\n"),
        "\nWarning: The float NAN is not representable as an int, cast occurred in t.php on line 2\n\
         \nDeprecated: Implicit conversion from float NAN to int loses precision in t.php on line 2\n\
         \nWarning: The float INF is not representable as an int, cast occurred in t.php on line 2\n\
         [2]\n"
    );
}
