// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! zend_test's observed heap (`ext/zend_test/zend_mm_custom_handlers.c`):
//! given on the command line, `zend_test.zend_mm_custom_handlers.enabled=1`
//! installs it at module startup, before the request starts, and the
//! request's frees are reported as when `ini_set()` installs it during the
//! request ("Freed memory at %p" for the block "Allocated ... at %p" named).
//! Expected: php-src master's handlers (the oracle has no zend_test).

use std::process::Command;

/// A 50000-byte string made and freed while the heap is observed.
const SCRIPT: &str = r#"$s = str_repeat("x", 50000); unset($s); echo "done\n";"#;

fn run(ini: &[&str], code: &str) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_php"));
    cmd.args(["-n", "-d", "extension=zend_test"]);
    for d in ini {
        cmd.args(["-d", d]);
    }
    let out = cmd.args(["-r", code]).output().expect("run the CLI");
    assert!(out.status.success(), "{:?}", out.status);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The address of the string's block: the first allocation of its size.
fn string_block(out: &str) -> &str {
    out.lines()
        .find_map(|l| {
            let rest = l.strip_prefix("Allocated ")?;
            let (size, addr) = rest.split_once(" bytes at ")?;
            let size: usize = size.parse().ok()?;
            (50_000..50_100).contains(&size).then_some(addr)
        })
        .unwrap_or_else(|| panic!("no allocation of the string in {out}"))
}

fn assert_string_freed(out: &str) {
    let addr = string_block(out);
    let freed = format!("Freed memory at {addr}");
    assert!(
        out.lines().any(|l| l == freed),
        "{freed} missing from {out}"
    );
}

#[test]
fn installed_at_startup_reports_the_requests_frees() {
    let out = run(&["zend_test.zend_mm_custom_handlers.enabled=1"], SCRIPT);
    assert!(
        out.starts_with("Prev handlers at (nil), (nil), (nil), (nil), (nil)\nHeap at 0x"),
        "{out}"
    );
    assert!(out.ends_with(" restored in ZendMM\n"), "{out}");
    assert_string_freed(&out);
}

#[test]
fn installed_by_ini_set_reports_the_frees_too() {
    let code = format!(
        "ini_set('zend_test.zend_mm_custom_handlers.enabled', 1); {SCRIPT} \
         ini_set('zend_test.zend_mm_custom_handlers.enabled', 0);"
    );
    let out = run(&[], &code);
    assert!(out.starts_with("Prev handlers at (nil)"), "{out}");
    assert_string_freed(&out);
}

/// Every block the script's frees and reallocations name was reported
/// before (allocated, or the result of a reallocation): C's
/// `observe_realloc` prints every `erealloc`, so the trace never names a
/// block it did not show being made. `file_get_contents()` truncates its
/// buffer to the file's size, a shrinking reallocation.
#[test]
fn every_block_freed_was_reported_made() {
    let code = r#"echo "BEGIN\n"; $x = file_get_contents(__FILE__); unset($x); echo "END\n";"#;
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let file = dir.join("zend_mm_custom_handlers_trace.php");
    std::fs::write(&file, format!("<?php {code}")).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "extension=zend_test"])
        .args(["-d", "zend_test.zend_mm_custom_handlers.enabled=1"])
        .arg(&file)
        .output()
        .expect("run the CLI");
    assert!(out.status.success(), "{:?}", out.status);
    let out = String::from_utf8_lossy(&out.stdout);
    let mut known = std::collections::HashSet::new();
    let mut in_script = false;
    let mut named = 0;
    for line in out.lines() {
        match line {
            "BEGIN" => in_script = true,
            "END" => in_script = false,
            _ => {}
        }
        if let Some(rest) = line.strip_prefix("Allocated ") {
            let (_, addr) = rest.split_once(" bytes at ").expect("an address");
            known.insert(addr.to_owned());
        } else if let Some(addr) = line.strip_prefix("Freed memory at ") {
            assert!(
                !in_script || known.contains(addr),
                "{line}: never reported made in {out}"
            );
            named += usize::from(in_script);
            known.remove(addr);
        } else if let Some(rest) = line.strip_prefix("Realloc of ") {
            let (_, addrs) = rest.split_once(" bytes from ").expect("addresses");
            let (old, new) = addrs.split_once(" to ").expect("two addresses");
            assert!(
                !in_script || known.contains(old),
                "{line}: never reported made in {out}"
            );
            named += usize::from(in_script);
            known.remove(old);
            known.insert(new.to_owned());
        }
    }
    assert!(named > 0, "{out}");
}

/// The blocks a whole traced request names, from the handlers' install to
/// their restore: C's request frees nothing it made before RINIT
/// installed them, so every free and reallocation names a block the trace
/// showed made. Not the script name the SAPI gave (freed with the request,
/// after RSHUTDOWN), not a list of RINIT hooks copied around their calls,
/// not a frame an extension's RINIT made calling `headers_sent()` (zlib's
/// reads `SG(headers_sent)`).
fn assert_trace_names_only_blocks_it_made(out: &str) {
    let mut known = std::collections::HashSet::new();
    let mut named = 0;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("Allocated ") {
            let (size, addr) = rest.split_once(" bytes at ").expect("an address");
            // `init_executor` made the VM stack's 256 KiB page before RINIT.
            assert_ne!(size, "262144", "the VM stack page in the trace: {out}");
            known.insert(addr.to_owned());
        } else if let Some(addr) = line.strip_prefix("Freed memory at ") {
            assert!(known.remove(addr), "{line}: never reported made in {out}");
            named += 1;
        } else if let Some(rest) = line.strip_prefix("Realloc of ") {
            let (_, addrs) = rest.split_once(" bytes from ").expect("addresses");
            let (old, new) = addrs.split_once(" to ").expect("two addresses");
            assert!(known.remove(old), "{line}: never reported made in {out}");
            known.insert(new.to_owned());
            named += 1;
        }
    }
    assert!(named > 0, "{out}");
}

/// A `php://memory` stream written, rewound and read back.
const STREAM_SCRIPT: &str =
    r#"$f = fopen("php://memory", "w+"); fwrite($f, "abc"); rewind($f); var_dump(fread($f, 3));"#;

#[test]
fn a_traced_file_script_frees_only_blocks_it_made() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let file = dir.join("zend_mm_custom_handlers_request.php");
    std::fs::write(&file, format!("<?php {STREAM_SCRIPT}")).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "extension=zend_test"])
        .args(["-d", "zend_test.zend_mm_custom_handlers.enabled=1"])
        .arg(&file)
        .output()
        .expect("run the CLI");
    assert!(out.status.success(), "{:?}", out.status);
    let out = String::from_utf8_lossy(&out.stdout);
    assert!(out.contains("string(3) \"abc\"\n"), "{out}");
    assert_trace_names_only_blocks_it_made(&out);
}

#[test]
fn a_traced_command_line_script_frees_only_blocks_it_made() {
    let out = run(
        &["zend_test.zend_mm_custom_handlers.enabled=1"],
        STREAM_SCRIPT,
    );
    assert!(out.contains("string(3) \"abc\"\n"), "{out}");
    assert_trace_names_only_blocks_it_made(&out);
}
