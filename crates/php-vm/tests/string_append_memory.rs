// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `memory_get_usage()` around `.=`, with the real request allocator
//! installed (one test: the counter is process-wide). C's
//! `zend_string_extend` asks `zend_mm` for `len + 32` bytes, so a string
//! stays in place while that fits its bin or pages, and moves to the bin or
//! pages of the request otherwise; huge blocks also hold a 32-byte
//! `zend_mm_huge_list` node. The expected values are `/usr/bin/php8.5`'s,
//! plus 8 bytes for each huge block a delta creates: master's node is 32
//! bytes where 8.5's is 24. Each string starts from a concat, which is
//! `zend_string_alloc(len)` in both (8.5's `str_repeat` asks 7 bytes more).

use super::common;

use php_vm::VmOptions;
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

#[derive(Clone)]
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

const SCRIPT: &[u8] = br#"<?php
foreach ([[1, 2], [1, 1], [2, 1], [1, 3], [3, 1], [1, 0.5]] as [$x, $y]) {
    $e = memory_get_usage();
    $u = 'c' . str_repeat('c', (int) ($x * 1048576) - 1);
    $u .= str_repeat('d', (int) ($y * 1048576));
    echo memory_get_usage() - $e, " ";
    unset($u);
}
echo "\n";
foreach ([100, 1000, 3000, 5000, 100000, 2000000, 2093000, 2100000] as $n) {
    $u = 'c' . str_repeat('c', $n - 1);
    $e = memory_get_usage();
    $u .= str_repeat('d', 10);
    $f = memory_get_usage();
    for ($i = 0; $i < 50; $i++) {
        $u .= 'xyzw';
    }
    echo $f - $e, "/", memory_get_usage() - $f, " ";
    unset($u);
}
echo "\n";
foreach ([100, 1000, 3030, 4060, 2092990] as $n) {
    $u = 'c' . str_repeat('c', $n - 1);
    $p = memory_get_usage();
    for ($i = 0; $i < 300; $i++) {
        $u .= 'x';
        $m = memory_get_usage();
        if ($m != $p) {
            echo strlen($u), ":", $m - $p, " ";
            $p = $m;
        }
    }
    echo "\n";
    unset($u);
}
$e = memory_get_usage();
$u = 'abc';
$u .= str_repeat('z', 100);
$f = memory_get_usage();
$v = 'q' . str_repeat('q', 199);
$g = memory_get_usage();
$w = $v;
$w .= 'r';
$h = memory_get_usage();
$a = str_repeat('a', 90);
$i = memory_get_usage();
$t = ($a . 'b') . 'c';
echo $f - $e, " ", $g - $f, " ", $h - $g, " ", memory_get_usage() - $i, "\n";
unset($u, $v, $w, $a, $t);
foreach ([4096, 10] as $step) {
    $piece = str_repeat('s', $step);
    $u = 'b' . str_repeat('b', 2031615);
    $e = $p = memory_get_usage();
    $moves = 0;
    while (strlen($u) < 2162688) {
        $u .= $piece;
        $m = memory_get_usage();
        if ($m != $p) {
            $moves++;
            $p = $m;
        }
    }
    echo memory_get_usage() - $e, " ", $moves, "\n";
    unset($u);
}
"#;

/// Line by line:
/// 1. `x` MiB `.=` `y` MiB: the result's pages (and node, when huge).
/// 2. `n` bytes, `.= 10 bytes`, then 50 `.= 'xyzw'`: in place unless
///    `len + 32` leaves the bin (100, 3000) or the large pages (2093000:
///    one page and the node, as the block turns huge).
/// 3.–7. One byte at a time from `n`: the length at which the block moves,
///    and by how much (bins of four steps to a doubling; a 1024-byte step
///    from bin 2048 to 3072; the first large page block; large to huge).
/// 8. An interned start gets a new string (`zend_string_alloc`, bin 128); a
///    fresh 200-byte one is bin 256; a shared one is copied rather than
///    extended (bin 256); `TMP . CONST` extends the temporary (bin 128).
/// 9.–10. 2 MiB − 64 KiB grown by 4 KiB and by 10 bytes past 2 MiB +
///    64 KiB: the same pages, node and 32 page-count changes either way.
const EXPECTED: &str = "3149856 2101280 3149856 4198432 4198432 1576960 \n\
32/224 0/0 0/1024 0/0 0/0 0/0 0/4128 0/0 \n\
101:32 129:32 161:32 193:32 225:64 289:64 353:64 \n\
1249:256 \n\
3041:1024 \n\
4065:4096 \n\
2093025:4128 \n\
128 256 256 128\n\
131104 32\n\
131104 32\n";

const CHILD_ENV: &str = "PHP_STRING_APPEND_MEMORY_CHILD";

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
fn appends_grow_strings_as_zend_string_extend_does() {
    if std::env::var_os(CHILD_ENV).is_none() {
        run_in_child("appends_grow_strings_as_zend_string_extend_does", CHILD_ENV);
        return;
    }
    let _memlimit_guard = crate::lock();
    // Room for all the output up front: a growing buffer would show in
    // `memory_get_usage()` between two echoes.
    let sink = Sink(Rc::new(RefCell::new(Vec::with_capacity(4096))));
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(SCRIPT, "string_append_memory.php");
    drop(vm);
    assert_eq!(status, 0);
    assert_eq!(String::from_utf8_lossy(&sink.0.borrow()), EXPECTED);
}
