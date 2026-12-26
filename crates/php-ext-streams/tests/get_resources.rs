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

/// Runs `code` with the `php` binary (`-n`), returning its output.
fn php(code: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .output()
        .expect("spawn php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `EG(regular_list)` is a packed `HashTable` of 8 buckets made at the
/// request's first resource (`STDIN`), which grows to 16 at resource 8 and
/// to 32 at resource 16 (`zend_hash_packed_grow()`: 160 bytes more, then
/// 320, the bins of 264 and 520). Between them a `php://memory` stream
/// costs master's 328 bytes (php8.5's 296 plus the 32 its `php_stream`
/// grew by): two streams opened first, the default context's and the
/// first stream's setup are out of the series.
#[test]
fn the_regular_list_grows_as_a_packed_table() {
    let out = php(r"$w1 = fopen('php://memory', 'r');
$w2 = fopen('php://memory', 'r');
$h = array_fill(0, 32, null);
for ($i = 0; $i < 14; $i++) {
    $a = memory_get_usage();
    $f = fopen('php://memory', 'r');
    $b = memory_get_usage();
    $h[$i] = $f;
    echo get_resource_id($f), ' ', $b - $a, PHP_EOL;
}");
    let expected: String = (7..=20)
        .map(|n| {
            let grown = match n {
                8 => 160,
                16 => 320,
                _ => 0,
            };
            format!("{n} {}\n", 328 + grown)
        })
        .collect();
    assert_eq!(out, expected);
}

/// `get_resources()` lists every entry of the regular list, a closed one
/// as `Unknown`; `get_resources('Unknown')` the closed ones; a type name is
/// looked up as a C string (`zend_fetch_list_dtor_id()`), and one no
/// extension registered is a `ValueError`. (php8.5's output; `process` and
/// `stream filter` are registered types nothing in the script made.)
#[test]
fn get_resources_lists_the_regular_list_by_type() {
    let out = php(r#"$w1 = fopen('php://memory', 'r');
$x = fopen('php://memory', 'r');
fclose($x);
$t = [];
foreach (get_resources() as $id => $r) { $t[] = "$id:" . get_resource_type($r); }
echo implode(' ', $t), PHP_EOL;
echo implode(' ', array_keys(get_resources('Unknown'))), PHP_EOL;
echo count(get_resources('stream')), ' ', count(get_resources('stream-context')), PHP_EOL;
foreach (['nope', 'Unknown ', "stream\0x", 'process', 'stream filter', 'userfilter.bucket'] as $ty) {
    try { echo count(get_resources($ty)), PHP_EOL; } catch (ValueError $e) { echo $e->getMessage(), PHP_EOL; }
}"#);
    let bad = "get_resources(): Argument #1 ($type) must be a valid resource type";
    assert_eq!(
        out,
        format!(
            "1:stream 2:stream 3:stream 4:stream-context 5:stream 6:Unknown\n6\n4 1\n\
             {bad}\n{bad}\n4\n0\n0\n0\n"
        )
    );
}

/// A user wrapper object's `$context` is the context's own resource
/// (`user_stream_create_object()` adds a reference to it), and master
/// attaches an explicit context to the stream it opened
/// (`_php_stream_open_wrapper_ex()`, main/streams/streams.c), the default
/// one never. `debug_zval_dump()` counts its own argument: inside
/// `stream_open()` the default context is held by `FG(default_context)` and
/// the property, an explicit one also by `$c` and `fopen()`'s argument.
/// php8.5 prints the same but for the stream's reference: 3 rather than 4
/// while `$g` is open.
#[test]
fn a_user_streams_context_is_the_contexts_own_resource() {
    let out = php(r"class W {
    public $context;
    function stream_open($p, $m, $o, &$op) { debug_zval_dump($this->context); return true; }
    function stream_close() {}
}
stream_wrapper_register('ww', 'W');
$f = fopen('ww://a', 'r');
$c = stream_context_create();
$g = fopen('ww://b', 'r', false, $c);
debug_zval_dump($c);
unset($f, $g);
debug_zval_dump($c);
$h = fopen('ww://c', 'r', false, $c);
unset($c);
echo count(get_resources('stream-context')), PHP_EOL;");
    assert_eq!(
        out,
        "resource(5) of type (stream-context) refcount(3)\n\
         resource(7) of type (stream-context) refcount(4)\n\
         resource(7) of type (stream-context) refcount(4)\n\
         resource(7) of type (stream-context) refcount(2)\n\
         resource(7) of type (stream-context) refcount(4)\n\
         2\n"
    );
}

/// An explicit context gains a reference from each stream it was opened
/// with (master), plain or user-space, and one from the user wrapper
/// object's `$context`, which is the same resource. (php8.5: 2, 2, 3, 3.)
#[test]
fn an_explicit_context_is_held_by_its_streams() {
    let out = php(r"class W {
    public $context;
    function stream_open($p, $m, $o, &$op) { return true; }
    function stream_close() {}
    function stream_eof() { return true; }
}
stream_wrapper_register('ww', 'W');
$c = stream_context_create();
debug_zval_dump($c);
$p = fopen('php://memory', 'r', false, $c);
debug_zval_dump($c);
$g = fopen('ww://b', 'r', false, $c);
debug_zval_dump($c);
$o = stream_get_meta_data($g)['wrapper_data'];
debug_zval_dump($o->context);
var_dump($o->context === $c);");
    assert_eq!(
        out,
        "resource(5) of type (stream-context) refcount(2)\n\
         resource(5) of type (stream-context) refcount(3)\n\
         resource(5) of type (stream-context) refcount(5)\n\
         resource(5) of type (stream-context) refcount(5)\n\
         bool(true)\n"
    );
}

/// `debug_zval_dump()` prints a resource's own count (`GC_REFCOUNT()`):
/// each variable, array element, property, argument and reference holding
/// it, the attached filter's kept reference, `DIRG(default_dir)` for the
/// last directory opened, and an explicit context's stream. (php8.5's
/// output but for the last line: master's stream holds `$c`, 8.5's 2.)
#[test]
fn debug_zval_dump_counts_a_resources_holders() {
    let out = php(r"debug_zval_dump(STDIN);
$s = STDOUT; debug_zval_dump($s);
$f = fopen('php://memory', 'r');
debug_zval_dump($f);
$a = [$f, $f];
debug_zval_dump($a);
debug_zval_dump($f);
$g = $f; $h = &$g;
debug_zval_dump($f);
debug_zval_dump([$f]);
function k($x) { debug_zval_dump($x); debug_zval_dump(func_get_args()); }
k($f);
$x = stream_filter_append($f, 'string.rot13');
debug_zval_dump($x);
stream_filter_remove($x);
debug_zval_dump($x);
fclose($f);
debug_zval_dump($f);
$d = opendir('.');
debug_zval_dump($d);
$o = new stdClass; $o->r = $d; debug_zval_dump($o);
$p = proc_open(['true'], [], $pipes);
debug_zval_dump($p);
proc_close($p);
debug_zval_dump($p);
debug_zval_dump(stream_context_get_default());
$c = stream_context_create(); $t = fopen('php://temp', 'r', false, $c);
debug_zval_dump($c);");
    let stream = |n: u32| format!("resource(5) of type (stream) refcount({n})\n");
    let expected = [
        "resource(1) of type (stream) refcount(2)\n".to_string(),
        "resource(2) of type (stream) refcount(3)\n".to_string(),
        stream(2),
        "array(2) packed refcount(2){\n  [0]=>\n  ".to_string(),
        stream(3),
        "  [1]=>\n  ".to_string(),
        stream(3),
        "}\n".to_string(),
        stream(4),
        stream(5),
        "array(1) packed refcount(1){\n  [0]=>\n  ".to_string(),
        stream(5),
        "}\n".to_string(),
        stream(6),
        "array(1) packed refcount(1){\n  [0]=>\n  ".to_string(),
        stream(6),
        "}\n".to_string(),
        "resource(6) of type (stream filter) refcount(3)\n".to_string(),
        "resource(6) of type (Unknown) refcount(2)\n".to_string(),
        "resource(5) of type (Unknown) refcount(5)\n".to_string(),
        "resource(7) of type (stream) refcount(3)\n".to_string(),
        "object(stdClass)#1 (1) refcount(2){\n  [\"r\"]=>\n  \
         resource(7) of type (stream) refcount(3)\n}\n"
            .to_string(),
        "resource(8) of type (process) refcount(2)\n".to_string(),
        "resource(8) of type (Unknown) refcount(2)\n".to_string(),
        "resource(4) of type (stream-context) refcount(2)\n".to_string(),
        "resource(9) of type (stream-context) refcount(3)\n".to_string(),
    ]
    .concat();
    assert_eq!(out, expected);
}

/// Master's stream holds its explicit context's resource
/// (`php_stream_context_set()` in `_php_stream_open_wrapper_ex()`) until it
/// is freed (`zend_list_delete(context->res)`, the last step of
/// `_php_stream_free()`): the context stays listed after the script drops
/// it, its options are the stream's, and it goes with the stream. (php8.5
/// does not attach it: the context goes with `unset($c)`, the stream has no
/// options and no context is listed while `$g` is open.)
#[test]
fn a_stream_keeps_its_contexts_resource_listed() {
    let out = php(r"$c = stream_context_create(['x' => ['y' => 1]]);
$f = fopen('php://memory', 'r', false, $c);
$n = (int) $c;
unset($c);
var_dump(get_resource_type(get_resources()[$n]));
echo json_encode(stream_context_get_options($f)), PHP_EOL;
fclose($f);
var_dump(isset(get_resources()[$n]));
$g = fopen('php://temp', 'r', false, stream_context_create(['a' => ['b' => 2]]));
echo count(get_resources('stream-context')), PHP_EOL;
unset($g);
echo count(get_resources('stream-context')), PHP_EOL;");
    assert_eq!(
        out,
        "string(14) \"stream-context\"\n{\"x\":{\"y\":1}}\nbool(false)\n1\n0\n"
    );
}
