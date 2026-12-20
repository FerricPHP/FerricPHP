// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `$v = new C(...)` over the last handle of an object of `C`: the new
//! object is made before the old one is freed (`ZEND_NEW`, then the
//! assignment's release), so handles alternate as the free list hands them
//! out, and memory use is what making an object and freeing the old one
//! gives. Expected outputs are php-src's (`/usr/bin/php8.5 -n`, the same as
//! master here). The request allocator is installed, so
//! `memory_get_usage()` counts as it does in a script.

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

/// One run at a time: the allocator's counts are the process's.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `source` as `t.php` (including shutdown); its output.
fn run(source: &str) -> String {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let _ = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

/// The handle numbers alternate as the free list hands them out (the new
/// object takes its handle before the old one's goes back), with and
/// without a constructor, and the slots are a new object's.
#[test]
fn handles_alternate_and_slots_are_new() {
    let _memlimit_guard = crate::lock();
    let out = run(r#"<?php
class P { public $a = 1; public $b = 2.5; }
class Q { public $x; function __construct($x) { $this->x = $x; } }
function plain($n) { $ids = []; for ($i = 0; $i < $n; $i++) { $o = new P; $ids[] = spl_object_id($o) . ':' . $o->a . ':' . $o->b; $o->a = $i + 5; $o->b = null; } return implode(',', $ids); }
function ctor($n) { $ids = []; for ($i = 0; $i < $n; $i++) { $o = new Q($i); $ids[] = spl_object_id($o) . ':' . $o->x; } return implode(',', $ids); }
echo plain(8), "\n", ctor(8), "\n";
"#);
    assert_eq!(
        out,
        "1:1:2.5,2:1:2.5,1:1:2.5,2:1:2.5,1:1:2.5,2:1:2.5,1:1:2.5,2:1:2.5\n2:0,1:1,2:2,1:3,2:4,1:5,2:6,1:7\n"
    );
}

/// The old object kept by another handle or a weak reference, or with a
/// destructor, a dynamic property, an unset slot, a slot holding an array,
/// an argument computed for the call or read from the variable itself,
/// or of another class: destructors, handles and values are php-src's.
#[test]
fn objects_kept_destructed_or_changed() {
    let _memlimit_guard = crate::lock();
    let out = run(r#"<?php
class P { public $a = 1; }
class D { function __destruct() { echo "d"; } }
#[AllowDynamicProperties] class Dyn { public $a = 0; }
class Q { public $x; function __construct($x) { $this->x = $x; } }
class Sub extends P {}
function f($n) {
    $keep = [];
    for ($i = 0; $i < $n; $i++) { $o = new P; $keep[] = $o; }
    for ($i = 0; $i < $n; $i++) { $d = new D; }
    for ($i = 0; $i < $n; $i++) { $y = new Dyn; $y->extra = 1; }
    for ($i = 0; $i < $n; $i++) { $u = new P; unset($u->a); }
    for ($i = 0; $i < $n; $i++) { $s = new Q("s$i"); }
    $arr = [1];
    for ($i = 0; $i < $n; $i++) { $t = new Q($arr); }
    $q = new Q(0);
    for ($i = 0; $i < $n; $i++) { $q = new Q($q); }
    for ($i = 0; $i < $n; $i++) { $m = ($i % 2) ? new Sub : new P; }
    // A weakly referenced object (its weak reference must see it go).
    for ($i = 0; $i < $n; $i++) { $v = new P; $w = WeakReference::create($v); }
    echo "|", count($keep), isset($u->a) ? 'set' : 'unset', $s->x;
}
f(6);
"#);
    assert_eq!(out, "ddddd|6unsets5d");
}

/// The possible roots: an object a constructor ran for is one, in the
/// buffer once however often the variable is assigned; the count follows
/// an object another variable keeps.
#[test]
fn possible_roots_are_php_srcs() {
    let _memlimit_guard = crate::lock();
    let out = run(r#"<?php
class Q { public $x; function __construct($x) { $this->x = $x; } }
function f($n) {
    gc_collect_cycles();
    $before = gc_status()['roots'];
    $seen = [];
    for ($i = 0; $i < $n; $i++) { $o = new Q($i); $seen[] = gc_status()['roots'] - $before; if ($i == 3) { $keep = $o; } }
    unset($keep);
    $seen[] = gc_status()['roots'] - $before;
    return implode(',', $seen);
}
echo f(8);
"#);
    assert_eq!(out, "1,1,1,1,2,2,2,2,1");
}

/// Memory use and its peak do not move once the loop is under way.
#[test]
fn memory_use_and_peak_stay() {
    let _memlimit_guard = crate::lock();
    let out = run(r#"<?php
class P { public $a = 1; }
function f($n) {
    $o = new P; $o = new P; $o = new P;
    $m = memory_get_usage(); $pk = memory_get_peak_usage();
    for ($i = 0; $i < $n; $i++) { $o = new P; }
    return (memory_get_usage() - $m) . ',' . (memory_get_peak_usage() - $pk);
}
echo f(50);
"#);
    assert_eq!(out, "0,0");
}

/// Objects holding strings: the handles, the values and the memory use
/// are php-src's.
#[test]
fn objects_holding_strings() {
    let _memlimit_guard = crate::lock();
    let out = run(r#"<?php
class Q { public $x; public $y = "dflt"; function __construct($x) { $this->x = $x; } }
function ids($n) {
    $ids = [];
    for ($i = 0; $i < $n; $i++) { $s = "v" . $i; $o = new Q($s); $ids[] = spl_object_id($o) . ':' . $o->x . ':' . $o->y; }
    return implode(',', $ids);
}
function mem($n) {
    $s = "w" . $n;
    $o = new Q($s); $o = new Q($s); $o = new Q($s);
    $m = memory_get_usage(); $pk = memory_get_peak_usage();
    for ($i = 0; $i < $n; $i++) { $o = new Q($s); }
    return (memory_get_usage() - $m) . ',' . (memory_get_peak_usage() - $pk) . ',' . $o->x;
}
echo ids(8), "\n", mem(50), "\n";
"#);
    assert_eq!(
        out,
        "1:v0:dflt,2:v1:dflt,1:v2:dflt,2:v3:dflt,1:v4:dflt,2:v5:dflt,1:v6:dflt,2:v7:dflt\n0,0,w50\n"
    );
}

/// A weak reference sees its object freed by the assignment of a new
/// one, and a `WeakMap` loses the key that goes.
#[test]
fn weak_references_see_their_objects_go() {
    let _memlimit_guard = crate::lock();
    let out = run(r#"<?php
class P { public $a = 1; }
function f($n) {
    $v = new P; $w = WeakReference::create($v);
    for ($i = 0; $i < $n; $i++) { $z = new P; }
    $v = new P;
    echo var_export($w->get(), true), "|";
    $map = new WeakMap; $k = new P; $map[$k] = 1; $k = new P;
    echo count($map);
}
f(6);
"#);
    assert_eq!(out, "NULL|0");
}
