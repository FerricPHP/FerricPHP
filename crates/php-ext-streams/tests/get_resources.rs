// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `EG(regular_list)`, the request's resource list. `get_resources()` lists
//! `stream filter` resources while they are attached, whether or not the
//! script kept them: `apply_filter_to_stream()` (ext/standard/streamsfuncs.c)
//! keeps a reference in it. And the list is the request's own memory
//! (`zend_init_rsrc_list()` at each request start), which zend_test's custom
//! heap handlers see made before they see it freed.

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

/// The VM interrupt flag is process-wide: this binary's VMs run one at a
/// time.
static VM_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn run(code: &str) -> String {
    let _serial = VM_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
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

/// The expected output is php8.5's for the same script.
#[test]
fn stream_filters_are_listed_while_attached() {
    // (No count() here: this VM has only the extension under test.)
    let out = run(r"
function n($a) { $n = 0; foreach ($a as $_) { $n++; } return $n; }
$f = fopen('php://memory', 'w+');
stream_filter_append($f, 'string.rot13');
$x = stream_filter_append($f, 'string.toupper');
$last = null;
foreach (get_resources() as $id => $r) { $last = $id; }
var_dump($last === (int) $x);
echo n(get_resources('stream filter')), PHP_EOL;
stream_filter_remove($x);
echo n(get_resources('stream filter')), PHP_EOL;
fclose($f);
echo n(get_resources('stream filter')), PHP_EOL;
");
    assert_eq!(out, "bool(true)\n2\n1\n0\n");
}

/// With zend_test's custom heap handlers on from the request's start, the
/// trace of a script using a `php://memory` stream frees (or moves with a
/// realloc) only blocks it reported made: php-src allocates the stream's
/// blocks and `EG(regular_list)`'s buckets with `emalloc` during the
/// request, after `RINIT` installed the handlers. Both the stream registry
/// and the streams layer's copy of its INI settings were made when the CLI
/// opened `STDIN`, before the request, and the request's first stream
/// freed them (growing the one, re-reading the other). (The check runs
/// between two marker allocations the script makes: what the CLI frees
/// before and after the script is not the streams'.)
#[test]
fn zend_mm_trace_frees_only_blocks_it_saw_made() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .args(["-d", "zend_test.zend_mm_custom_handlers.enabled=1", "-r"])
        .arg(
            r"$marker = str_repeat('m', 77000 + $argc);
$f = fopen('php://memory', 'w+');
fwrite($f, 'hello');
rewind($f);
echo fread($f, 5) . PHP_EOL;
fclose($f);
unset($f);
$g = fopen('php://memory', 'w+');
echo (fread($g, 1) === '' ? 'empty' : 'not empty') . PHP_EOL;
$end = str_repeat('e', 78000 + $argc);
",
        )
        .output()
        .expect("spawn php");
    // One write a line: the handlers print straight to descriptor 1, between
    // the script's own writes.
    let trace = String::from_utf8_lossy(&out.stdout);
    assert!(trace.contains("\nhello\n"), "{trace}");
    assert!(trace.contains("\nempty\n"), "{trace}");
    // The markers: ZStrs of 77001 and 78001 bytes (with the header and the
    // NUL, rounded up). What the CLI frees after the script is not checked.
    let is_marker = |size: usize, len: usize| (len..len + 64).contains(&size);
    let addr = |s: &str| s.trim().to_string();
    let mut made = std::collections::HashSet::new();
    let (mut checking, mut ended) = (false, false);
    let mut unseen = Vec::new();
    for line in trace.lines() {
        if let Some(rest) = line.strip_prefix("Allocated ") {
            let (size, at) = rest.split_once(" bytes at ").expect("an allocation");
            made.insert(addr(at));
            let size = size.parse().expect("a size");
            if is_marker(size, 78_001) {
                ended = true;
                break;
            }
            checking |= is_marker(size, 77_001);
        } else if let Some(at) = line.strip_prefix("Freed memory at ") {
            if !made.remove(&addr(at)) && checking {
                unseen.push(line.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("Realloc of ") {
            let (_, ptrs) = rest.split_once(" bytes from ").expect("a realloc");
            let (from, to) = ptrs.split_once(" to ").expect("a realloc");
            if !made.remove(&addr(from)) && checking && addr(from) != "(nil)" {
                unseen.push(line.to_string());
            }
            made.insert(addr(to));
        }
    }
    assert!(
        checking && ended,
        "no marker allocations in the trace:\n{trace}"
    );
    assert!(
        unseen.is_empty(),
        "blocks freed but never reported made: {unseen:?}"
    );
}
