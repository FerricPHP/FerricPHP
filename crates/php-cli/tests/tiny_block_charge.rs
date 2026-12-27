// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A request under 16 bytes costs 16, as `ZEND_MM_HEAP_PROTECTION` (on by
//! default) serves it from the bin of `ZEND_MM_MIN_USEABLE_BIN_SIZE`. The
//! probe is a user-wrapper stream's `orig_path`, an `estrdup()` of the
//! path: what `fopen()` costs for paths of 6, 14, 15 and 25 bytes with
//! the NUL. Expected: php8.5's differences (the same for 6 to 15 bytes,
//! 16 more for 25).

use std::process::Command;

const SCRIPT: &str = r#"
class W {
    public $context;
    function stream_open($path, $mode, $options, &$opened) { return true; }
    function stream_close() {}
}
stream_wrapper_register("xy", "W");
$base = null;
foreach (["xy://", "xy://abcdefgh", "xy://abcdefghi", "xy://abcdefghijklmnopqrs"] as $p) {
    $f = fopen($p, "r"); fclose($f); unset($f);
    $a = memory_get_usage();
    $f = fopen($p, "r");
    $b = memory_get_usage();
    fclose($f); unset($f);
    $base ??= $b - $a;
    printf("%d %d\n", strlen($p) + 1, $b - $a - $base);
}
"#;

#[test]
fn a_request_under_16_bytes_costs_16() {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", SCRIPT])
        .output()
        .expect("run the CLI");
    assert!(out.status.success(), "{:?}", out.status);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "6 0\n14 0\n15 0\n25 16\n"
    );
}
