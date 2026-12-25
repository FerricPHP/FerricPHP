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
