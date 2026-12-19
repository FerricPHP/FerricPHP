// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Delayed `memory_limit` fatals (`zend_mm_delayed_error` /
//! `zend_handle_delayed_oom`) with the real request allocator installed.
//! One test: the counters and the pending violation are process-wide.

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

fn run(source: &str, memory_limit: &str) -> String {
    run_traced(source, memory_limit, false)
}

/// [`run`], with `fatal_error_backtraces` as given.
fn run_traced(source: &str, memory_limit: &str, backtraces: bool) -> String {
    let sink = Sink::default();
    let options = VmOptions {
        ini: [
            ("display_errors".to_string(), "1".to_string()),
            ("memory_limit".to_string(), memory_limit.to_string()),
            // As run-tests.php runs the .phpt tests these port, unless asked.
            (
                "fatal_error_backtraces".to_string(),
                if backtraces { "1" } else { "0" }.to_string(),
            ),
        ]
        .into_iter()
        .collect(),
    };
    let mut vm = Vm::new(&options, Box::new(sink.clone()));
    let _status = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let out = sink.0.borrow().clone();
    String::from_utf8(out).expect("UTF-8 output")
}

#[test]
fn delayed_oom_is_raised_at_interrupt_points() {
    let _memlimit_guard = crate::lock();
    // oom_after_main_script.phpt, with a statement after the call: the
    // instructions after the allocation that crossed the limit still run,
    // the main script's too (a function's return checks nothing), and the
    // fatal is raised where the script ends, before the shutdown
    // functions. It names the line of the op that last saved its own
    // before the allocation: the loop's `.=` on line 4, since joining two
    // strings (`$a . $a` on line 5) allocates without `SAVE_OPLINE()`.
    // (What PHP 8.5.13 prints for this script.)
    let out = run(
        r#"<?php
register_shutdown_function(function () { echo "Shutdown\n"; });
function test() {
    $a = 'aaaaaaaaaaaaaaaa'; for ($i = 0; $i < 18; $i++) { $a .= $a; }
    $b = $a . $a;
    echo "Done\n";
}
test();
echo "after\n";
"#,
        "8M",
    );
    assert_eq!(
        out,
        "Done\nafter\n\nFatal error: Allowed memory size of 8388608 bytes exhausted \
         (tried to allocate 4198400 bytes) in t.php on line 4\nShutdown\n"
    );

    // oom_unserialize_*.phpt: unserialize() stops at the element that
    // crossed the limit (a complete parse would cross the hard limit) and
    // reports nothing itself; the fatal follows the call.
    let out = run(
        r#"<?php
$s = 'a:150000:{';
for ($j = 0; $j < 150; $j++) {
    $c = '';
    for ($i = 0; $i < 1000; $i++) { $k = $j * 1000 + $i; $c .= "i:$k;i:$k;"; }
    $s .= $c;
}
$s .= '}';
ini_set('memory_limit', '8M');
var_dump(unserialize($s));
echo "not reached\n";
"#,
        "128M",
    );
    assert!(
        out.starts_with(
            "\nFatal error: Allowed memory size of 8388608 bytes exhausted (tried to allocate "
        ),
        "{out}"
    );
    assert!(out.ends_with(" bytes) in t.php on line 10\n"), "{out}");

    // bug45392.phpt: reporting the memory-limit fatal discards the output
    // buffers without running user handlers (`php_error_cb`), so neither
    // the buffered text nor the handler's output is printed.
    let out = run(
        r#"<?php
echo "2\n";
ob_start(function ($buffer) { return "handler ran\n"; });
ob_start();
$i = 0;
while ($i++ < 5000) {
    echo str_repeat("may not be displayed ", 42);
}
ob_end_clean();
echo "not reached\n";
"#,
        "2M",
    );
    assert!(
        out.starts_with("2\n\nFatal error: Allowed memory size of 2097152 bytes exhausted"),
        "{out}"
    );
    assert!(
        !out.contains("may not be displayed") && !out.contains("handler ran"),
        "{out}"
    );
}

/// gh18847.phpt / gh17727.phpt: a recursion that runs out of memory is
/// stopped by the delayed fatal at a call (`ZEND_VM_ENTER_EX`'s interrupt
/// check), and its backtrace stops after the first frame
/// (`zend_fetch_debug_backtrace`'s `skip_frame: if (ZEND_HAS_OOM())`)
/// instead of allocating a frame for every level.
#[test]
fn an_out_of_memory_recursion_has_a_one_frame_trace() {
    let _memlimit_guard = crate::lock();
    let out = run_traced(
        r#"<?php
function g($n) { $x = [$n]; return g($n + 1); }
g(1);
echo "not reached\n";
"#,
        "8M",
        true,
    );
    assert!(
        out.starts_with(
            "\nFatal error: Allowed memory size of 8388608 bytes exhausted (tried to allocate "
        ),
        "{out}"
    );
    let trace = out.split_once("Stack trace:\n").map_or("", |(_, t)| t);
    assert!(trace.starts_with("#0 t.php(2): g("), "{out}");
    assert!(trace.ends_with(")\n#1 {main}\n"), "{out}");
    assert_eq!(trace.lines().count(), 2, "{out}");
}
