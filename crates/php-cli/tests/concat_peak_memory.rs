// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ZEND_CONCAT` with a temporary left operand extends the temporary's
//! string in place (`zend_string_extend`, `Zend/zend_vm_def.h`): for
//! `'[' . $big . ']'` the string of `'[' . $big` grows by a byte, so one new
//! string is alive besides `$big`, never two. `memory_get_peak_usage()` and
//! `memory_limit` see it (`Zend/tests/oom_json_decode_007.phpt` builds its
//! input this way, just below its limit).
//! Expected: `/usr/bin/php8.5 -n` ("one one fits").

use std::process::Command;

#[test]
fn a_concat_chain_keeps_one_new_string_alive() {
    let code = r#"
$big = str_repeat(',{}', 1024 * 1024);
$one = strlen($big) + 65536;
memory_reset_peak_usage();
$before = memory_get_usage();
$json = '[' . $big . ']';
echo memory_get_peak_usage() - $before < 1.5 * $one ? 'one' : 'two';
unset($json);
memory_reset_peak_usage();
$before = memory_get_usage();
$json = "[$big]" . ']' . ']';
echo memory_get_peak_usage() - $before < 1.5 * $one ? ' one' : ' two';
unset($json);
ini_set('memory_limit', (string) (memory_get_usage(true) + (int) (1.5 * $one)));
$json = '[' . $big . ']';
echo ' fits';
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run the CLI");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "one one fits");
    assert!(out.status.success(), "{:?}", out.status);
}
