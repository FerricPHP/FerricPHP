// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The function a warning raised while an `include` opens its stream names
//! (`php_verror`'s `get_active_function_name()` and `get_active_class_name()`):
//! `main()` at the top level, the including function, `Class::method()` for a
//! method or a static method, and a closure's `{closure:file:line}()`, also
//! after a user filter's constructor threw while the stream was opened.

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use php_vm::ext::Extension;
use php_vm::{Vm, VmOptions};

/// A `Write` sink shared with the test.
#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn run(code: &str) -> String {
    let sink = Sink::default();
    let streams = php_ext_streams::Streams;
    let exts: [&dyn Extension; 1] = [&streams];
    let opts = VmOptions { ini: vec![] };
    let mut vm = Vm::with_extensions(&opts, Box::new(sink.clone()), &exts);
    vm.run_script(format!("<?php {code}").as_bytes(), "test.php");
    drop(vm);
    let out = sink.0.borrow().clone();
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn include_warnings_name_the_including_function() {
    assert_eq!(
        run(r#"
class SampleFilter extends php_user_filter { private $data = \FOO; }
stream_filter_register('sample.filter', SampleFilter::class);
function f() { include 'php://filter/read=sample.filter/resource=php://memory'; }
class K { function m() { include 'php://filter/read=sample.filter/resource=php://memory'; } static function s() { include 'php://filter/read=sample.filter/resource=php://memory'; } }
try { include 'php://filter/read=sample.filter/resource=php://memory'; } catch (Throwable $e) { echo $e::class, ': ', $e->getMessage(), "\n"; }
try { f(); } catch (Throwable $e) { echo $e::class, ': ', $e->getMessage(), "\n"; }
try { (new K)->m(); } catch (Throwable $e) { echo $e::class, "\n"; }
try { K::s(); } catch (Throwable $e) { echo $e::class, "\n"; }
try { (function () { include 'php://filter/read=sample.filter/resource=php://memory'; })(); } catch (Throwable $e) { echo $e::class, "\n"; }
"#),
        r#"
Warning: main(): Unable to create or locate filter "sample.filter" in test.php on line 6

Warning: main(): Unable to create filter (sample.filter) in test.php on line 6
Error: Undefined constant "FOO"

Warning: f(): Unable to create or locate filter "sample.filter" in test.php on line 4

Warning: f(): Unable to create filter (sample.filter) in test.php on line 4
Error: Undefined constant "FOO"

Warning: K::m(): Unable to create or locate filter "sample.filter" in test.php on line 5

Warning: K::m(): Unable to create filter (sample.filter) in test.php on line 5
Error

Warning: K::s(): Unable to create or locate filter "sample.filter" in test.php on line 5

Warning: K::s(): Unable to create filter (sample.filter) in test.php on line 5
Error

Warning: {closure:test.php:10}(): Unable to create or locate filter "sample.filter" in test.php on line 10

Warning: {closure:test.php:10}(): Unable to create filter (sample.filter) in test.php on line 10
Error
"#
    );
}
