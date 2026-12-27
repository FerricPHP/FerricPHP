// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `memory_get_usage()` as `php://memory` and `php://temp` grow and shrink,
//! with the real request allocator installed (one test: the counter is
//! process-wide). C keeps the data in a `zend_string` that
//! `zend_string_frealloc` and `zend_string_ftruncate` resize to the block
//! `zend_mm` gives `len + 32` bytes (main/streams/memory.c). The expected
//! values are `/usr/bin/php8.5`'s, plus 8 bytes where a huge block is
//! created: master's `zend_mm_huge_list` node is 32 bytes, 8.5's 24.

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use php_vm::ext::Extension;
use php_vm::{Vm, VmOptions};

#[derive(Clone)]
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

const SCRIPT: &[u8] = br#"<?php
echo "start\n";
$f = fopen('php://memory', 'w+');
fwrite($f, 'xxxxxxxx');
$p = memory_get_usage();
for ($i = 9; $i <= 400; $i++) {
    fwrite($f, 'x');
    $m = memory_get_usage();
    if ($m != $p) {
        echo $i, ":", $m - $p, " ";
        $p = $m;
    }
}
echo "\n";
for ($i = 1; $i <= 60; $i++) {
    fwrite($f, str_repeat('y', 100));
    $m = memory_get_usage();
    if ($m != $p) {
        echo 400 + 100 * $i, ":", $m - $p, " ";
        $p = $m;
    }
}
echo "\n";
$e = memory_get_usage();
fseek($f, 100);
fwrite($f, 'overwrite');
$g = memory_get_usage();
fseek($f, 7000);
fwrite($f, 'past');
$h = memory_get_usage();
echo $g - $e, " ", $h - $g, " ";
foreach ([5000, 100, 3000, 8] as $size) {
    $e = memory_get_usage();
    ftruncate($f, $size);
    echo memory_get_usage() - $e, " ";
}
echo "\n";
fclose($f);
$f = fopen('php://memory', 'w+');
fwrite($f, 'xxxxxxxx');
$e = memory_get_usage();
fwrite($f, str_repeat('z', 3 << 20));
$g = memory_get_usage();
fwrite($f, str_repeat('z', 10));
echo $g - $e, " ", memory_get_usage() - $g, "\n";
fclose($f);
$t = fopen('php://temp', 'w+');
fwrite($t, 'xxxxxxxx');
$e = memory_get_usage();
fwrite($t, str_repeat('t', 1000));
$g = memory_get_usage();
fwrite($t, str_repeat('t', 1000));
echo $g - $e, " ", memory_get_usage() - $g, "\n";
"#;

/// Line by line (after "start", which takes the first output's own
/// allocation out of the deltas). Each stream starts with 8 bytes: up to
/// 7 are held in the string's handle, which allocates nothing where C
/// takes 32 bytes (`INLINE_SHORT`, TODO.md).
/// 1. One byte at a time: the length at which the data's block moves and
///    by how much (`len + 32` walks the bins from bin 40).
/// 2. 100 bytes at a time: the bins, then the first page block at 4100.
/// 3. An overwrite and a write past the end within the block (0 and 0);
///    `ftruncate` to 5000 (the same two pages), 100 (bin 160), 3000 (bin
///    3072) and 8 (bin 40).
/// 4. 3 MiB onto 8 bytes: its pages and node; 10 bytes more fit them.
/// 5. `php://temp`'s inner memory stream: bins 1280 and 2048.
const EXPECTED: &str = "start\n\
9:8 17:8 25:8 33:16 49:16 65:16 81:16 97:32 129:32 161:32 193:32 225:64 289:64 353:64 \n\
500:192 700:128 800:128 900:128 1000:256 1300:256 1600:256 1800:256 2100:512 2600:512 \
3100:1024 4100:4096 \n\
0 0 0 -8032 2912 -3032 \n\
3149816 0\n\
1240 768\n";

const CHILD_ENV: &str = "PHP_MEMORY_STREAM_USAGE_CHILD";

/// Runs the test function `name` of this module alone, in a child process
/// of the test binary with `env` set: other tests' threads count into the
/// same process-wide counter (their thread-local destructors free after
/// they released the lock), which a delta of a few bytes would show.
fn run_in_child(name: &str, env: &str) {
    let exe = std::env::current_exe().expect("test binary path");
    let prefix = module_path!().split_once("::").map_or("", |(_, rest)| rest);
    let name = if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}::{name}")
    };
    let out = std::process::Command::new(exe)
        .args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(env, "1")
        .output()
        .expect("spawn child");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}{stderr}");
    // The child ran the test rather than filtering it out.
    assert!(stdout.contains("1 passed"), "{stdout}{stderr}");
}

#[test]
fn memory_streams_resize_their_data_as_zend_string_frealloc_does() {
    if std::env::var_os(CHILD_ENV).is_none() {
        run_in_child(
            "memory_streams_resize_their_data_as_zend_string_frealloc_does",
            CHILD_ENV,
        );
        return;
    }
    let _memlimit_guard = crate::lock();
    // Room for all the output up front: a growing buffer would show in
    // `memory_get_usage()` between two echoes.
    let sink = Sink(Rc::new(RefCell::new(Vec::with_capacity(4096))));
    let strings = php_ext_stdstr::StdStr;
    let streams = php_ext_streams::Streams;
    let exts: [&dyn Extension; 2] = [&strings, &streams];
    let mut vm = Vm::with_extensions(&VmOptions::default(), Box::new(sink.clone()), &exts);
    let status = vm.run_script(SCRIPT, "memory_stream_usage.php");
    drop(vm);
    assert_eq!(status, 0);
    assert_eq!(String::from_utf8_lossy(&sink.0.borrow()), EXPECTED);
}
