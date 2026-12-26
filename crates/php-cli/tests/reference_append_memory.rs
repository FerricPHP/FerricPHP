// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `.=` through a reference (`$r = &$s`, a by-reference parameter, a
//! by-reference `use`) works on the referenced string in place, as C's
//! `ZEND_ASSIGN_OP` does after `ZVAL_DEREF` (`zend_string_extend`): no copy
//! per append, so memory and its peak are C's, and a string grown that way
//! reaches the memory limit at once
//! (`ext/opcache/tests/jit/gh25304.phpt`). Expected: `/usr/bin/php8.5 -n`,
//! plus master's 8 more bytes of a huge block's `zend_mm_huge_list` node.

use std::process::Command;
use std::time::{Duration, Instant};

fn run(limit: &str, code: &str) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", &format!("memory_limit={limit}"), "-r", code])
        .output()
        .expect("run the CLI");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn appends_through_a_reference_extend_the_string_in_place() {
    let (status, out) = run(
        "128M",
        r#"$s = ""; $r = &$s; $m0 = memory_get_usage();
for ($i = 0; $i < 3000; $i++) $r .= "abcdefgh";
echo memory_get_usage() - $m0, " ", strlen($s), "\n";"#,
    );
    assert_eq!((status, out.as_str()), (Some(0), "24576 24000\n"));
    // A huge string: a copy per append would have peaked at twice its size.
    // php-src master's figures: php8.5 gives 3002392 3002496, 8 bytes
    // less each, as its `zend_mm_huge_list` node has no `prev` (24 bytes,
    // master's 32).
    let (status, out) = run(
        "128M",
        r#"$t = ""; $q = &$t; $m0 = memory_get_usage();
for ($i = 0; $i < 300000; $i++) $q .= "abcdefghij";
echo memory_get_usage() - $m0, " ", memory_get_peak_usage() - $m0, "\n";"#,
    );
    assert_eq!((status, out.as_str()), (Some(0), "3002400 3002504\n"));
}

#[test]
fn a_string_grown_through_a_by_reference_use_reaches_the_limit() {
    let started = Instant::now();
    let (status, out) = run(
        "16M",
        r#"$f = function ($b) use (&$storage) { $storage .= $b; };
$t = str_repeat("x", 150);
for (;;) $f($t);"#,
    );
    assert_eq!(status, Some(255));
    assert!(
        out.contains("Fatal error: Allowed memory size of 16777216 bytes exhausted"),
        "{out}"
    );
    // A copy per append took minutes to get there.
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}
