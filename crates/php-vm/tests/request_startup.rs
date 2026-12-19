// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A request whose startup fails (ref: main/main.c `php_request_startup`,
//! Zend/zend_API.c `zend_activate_modules`): the modules' `RINIT` handlers
//! run inside one `zend_try`, so a handler that bails out (OPcache's
//! `accel_activate` when a forced restart cannot kill a process holding the
//! cache) ends the walk, `php_request_startup()` returns `FAILURE` and no
//! script runs. The next request starts as usual.

use php_vm::{Vm, VmOptions};
use std::cell::{Cell, RefCell};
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

thread_local! {
    /// Requests the first hook saw start.
    static STARTED: Cell<u32> = const { Cell::new(0) };
    /// Requests in which the hook after it ran.
    static LATER_HOOK_RUNS: Cell<u32> = const { Cell::new(0) };
}

/// Bails out of the first request's startup only.
fn bail_out_once(vm: &mut Vm) {
    let request = STARTED.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    if request == 1 {
        vm.startup_bailout = true;
    }
}

fn later_hook(_: &mut Vm) {
    LATER_HOOK_RUNS.with(|n| n.set(n.get() + 1));
}

#[test]
fn a_startup_hook_that_bails_out_fails_the_request_and_only_that_one() {
    STARTED.with(|n| n.set(0));
    LATER_HOOK_RUNS.with(|n| n.set(0));
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    vm.startup_hooks.push(bail_out_once);
    vm.startup_hooks.push(later_hook);

    // The hooks after the one that bailed out do not run, nor does the
    // script; the status is that of a failed startup.
    assert_eq!(vm.run_script(b"<?php echo 'first';", "t.php"), 1);
    assert!(vm.startup_bailout);
    assert_eq!(STARTED.with(Cell::get), 1);
    assert_eq!(LATER_HOOK_RUNS.with(Cell::get), 0);
    assert_eq!(sink.0.borrow().as_slice(), b"");

    // The failure belongs to that request: the next one runs every hook
    // and its script.
    vm.request_reset();
    assert_eq!(vm.run_script(b"<?php echo 'second';", "t.php"), 0);
    assert!(!vm.startup_bailout);
    assert_eq!(STARTED.with(Cell::get), 2);
    assert_eq!(LATER_HOOK_RUNS.with(Cell::get), 1);
    drop(vm);
    assert_eq!(sink.0.borrow().as_slice(), b"second");
}
