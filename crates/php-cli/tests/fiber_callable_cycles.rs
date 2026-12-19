// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A fiber keeps its callable until it is freed, also once it has
//! terminated (php-src master since fc76b3aae2, #23994: only
//! `zend_fiber_object_free` releases the `fci_cache`), so a callable that
//! captures the fiber (`use (&$fiber)`, as ReactPHP's `async()`) makes a
//! cycle only the collector frees. PHP 8.5 released the callable when the
//! fiber returned: there the finished fiber was freed at once and
//! `gc_collect_cycles()` found 0. Expected: php-src master (cb90f9a2377).

use std::process::Command;

#[test]
fn a_finished_fiber_keeps_its_callable() {
    let code = r#"
function mk() { $fiber = null; $fiber = new Fiber(function () use (&$fiber) { return 1; }); $fiber->start(); }
mk(); echo gc_collect_cycles(), ' ';
function mk2() { $fiber = null; $fiber = new Fiber(function () use (&$fiber) { Fiber::suspend(); }); $fiber->start(); }
mk2(); echo gc_collect_cycles(), ' ';
function mk3() { $fiber = null; $fiber = new Fiber(function () use (&$fiber) { throw new Exception; }); try { $fiber->start(); } catch (Exception $e) {} }
mk3(); echo gc_collect_cycles(), ' ';
$w = null;
function mk4() { global $w; $o = new stdClass; $o->f = new Fiber(function () use ($o) { return 1; }); $w = WeakReference::create($o->f); $o->f->start(); }
mk4(); echo $w->get() === null ? 'freed' : 'kept', ' ', gc_collect_cycles(), ' ', $w->get() === null ? 'freed' : 'kept';
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run the CLI");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "2 2 2 kept 3 freed");
}
