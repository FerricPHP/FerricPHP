// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `memory_get_usage()` as streams open, close and lose their resource,
//! with the real request allocator installed (in a child process: the
//! counter is process-wide). In php-src master a stream is a `php_stream`
//! (240 bytes, bin 256) and its `zend_resource` (32), plus what its ops
//! keep: a plain file's `php_stdio_stream_data` (192) and `orig_path`
//! (`estrndup`, bin of `strlen + 1`); a memory stream's
//! `php_stream_memory_data` (24) and "php://memory" (bin 16); a temp
//! stream's `php_stream_temp_data` (48), "php://temp" (bin 16) and its
//! enclosed memory stream with a resource of its own; a directory stream
//! nothing more (its `DIR` is libc's). `fclose()` frees all but the
//! resource, which goes with the last reference. The values are
//! `/usr/bin/php8.5`'s plus 32 for each `php_stream` (8.5's is 224 bytes:
//! master added `num_filters` to both filter chains and `poll_watchers`).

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

const SCRIPT: &str = r#"<?php
$path = 'PATH';
$dir = 'DIR';
function op($k, $path, $dir) {
    switch ($k) {
        case 'file': return fopen($path, 'r');
        case 'memory': return fopen('php://memory', 'w+');
        case 'temp': return fopen('php://temp', 'w+');
        case 'dir': return opendir($dir);
    }
}
foreach (['file', 'memory', 'temp', 'dir'] as $k) {
    for ($i = 0; $i < 2; $i++) {
        $h = op($k, $path, $dir);
        if ($k == 'dir') closedir($h); else fclose($h);
        unset($h);
    }
    $a = memory_get_usage();
    $h = op($k, $path, $dir);
    $b = memory_get_usage();
    if ($k == 'dir') closedir($h); else fclose($h);
    $c = memory_get_usage();
    unset($h);
    $d = memory_get_usage();
    echo "$k ", $b - $a, " ", $c - $b, " ", $d - $c, "\n";
}
"#;

/// `zend_mm`'s bin for a small block of `n` bytes.
fn bin(n: usize) -> usize {
    const BINS: [usize; 30] = [
        8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512,
        640, 768, 896, 1024, 1280, 1536, 1792, 2048, 2560, 3072,
    ];
    BINS.into_iter().find(|&b| b >= n).expect("a small block")
}

const CHILD_ENV: &str = "PHP_STREAM_RESOURCE_USAGE_CHILD";

/// Runs the test function `name` of this module alone, in a child process
/// of the test binary with `env` set: other tests' threads count into the
/// same process-wide counter.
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
    assert!(stdout.contains("1 passed"), "{stdout}{stderr}");
}

#[test]
fn streams_take_what_php_stream_and_zend_resource_take() {
    if std::env::var_os(CHILD_ENV).is_none() {
        run_in_child(
            "streams_take_what_php_stream_and_zend_resource_take",
            CHILD_ENV,
        );
        return;
    }
    let _memlimit_guard = crate::lock();
    let dir = std::env::temp_dir().join(format!("stream-usage-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("data.txt");
    std::fs::write(&file, b"data\n").expect("temp file");
    let path = file.to_str().expect("UTF-8 temp path").to_string();
    let script = SCRIPT.replace("'PATH'", &format!("'{path}'")).replace(
        "'DIR'",
        &format!("'{}'", dir.to_str().expect("UTF-8 temp path")),
    );
    let sink = Sink(Rc::new(RefCell::new(Vec::with_capacity(4096))));
    let strings = php_ext_stdstr::StdStr;
    let streams = php_ext_streams::Streams;
    let exts: [&dyn Extension; 2] = [&strings, &streams];
    let mut vm = Vm::with_extensions(&VmOptions::default(), Box::new(sink.clone()), &exts);
    let status = vm.run_script(script.as_bytes(), "stream_resource_usage.php");
    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(status, 0);
    let file_data = 256 + 192 + bin(path.len() + 1);
    let expected = format!(
        "file {} -{file_data} -32\n\
         memory 328 -296 -32\n\
         temp 664 -632 -32\n\
         dir 288 -256 -32\n",
        file_data + 32
    );
    assert_eq!(String::from_utf8_lossy(&sink.0.borrow()), expected);
}
