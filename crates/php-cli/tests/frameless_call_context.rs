// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A frameless call (`ZEND_FRAMELESS_ICALL_*`, run without a frame of its
//! own) is the active function only while the frame that made it is
//! current (`zend_active_function_ex`): not in a callback it makes
//! (`implode()` calling `__toString()`), nor in another fiber while the
//! fiber that made it is suspended inside it. There a builtin's warning
//! names that builtin, and `strict_types` is the running code's. Symfony
//! Mailer's `SocketStreamTest` overlaps two TLS handshakes in fibers.
//! Expected output from `php8.5 -n`.

use std::process::Command;

const SCRIPT: &str = r#"<?php
declare(strict_types=1);
class P { public int $n = 0; }
set_error_handler(function ($no, $m, $f, $l) { echo "handler: $m line $l\n"; return true; });
function checks($where) {
    hex2bin("abc");
    try { str_repeat(5, 1); echo "$where str_repeat: no error\n"; } catch (TypeError $e) { echo "$where ", $e->getMessage(), "\n"; }
    try { $p = new P; $p->n = "5"; echo "$where prop: no error\n"; } catch (TypeError $e) { echo "$where ", $e->getMessage(), "\n"; }
}
$o = new class { function __toString(): string { checks('callback'); return "x"; } };
var_dump(implode(',', [$o]));
$s = new class { function __toString(): string { Fiber::suspend(); hex2bin("abc"); return "y"; } };
$a = new Fiber(function () use ($s) { return implode(',', [$s]); });
$a->start();
$b = new Fiber(function () { checks('fiber'); Fiber::suspend(); hex2bin("ab0"); });
$b->start();
hex2bin("a");
$a->resume();
$b->resume();
var_dump($a->getReturn());
"#;

const EXPECTED: &str = r#"handler: hex2bin(): Hexadecimal input string must have an even length line 6
callback str_repeat(): Argument #1 ($string) must be of type string, int given
callback Cannot assign string to property P::$n of type int
string(1) "x"
handler: hex2bin(): Hexadecimal input string must have an even length line 6
fiber str_repeat(): Argument #1 ($string) must be of type string, int given
fiber Cannot assign string to property P::$n of type int
handler: hex2bin(): Hexadecimal input string must have an even length line 17
handler: hex2bin(): Hexadecimal input string must have an even length line 12
handler: hex2bin(): Hexadecimal input string must have an even length line 15
string(1) "y"
"#;

#[test]
fn a_frameless_call_is_active_only_in_its_callers_frame() {
    let dir = std::env::temp_dir().join(format!("frameless_context_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("main.php");
    std::fs::write(&file, SCRIPT).expect("write script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(&file)
        .output()
        .expect("run php");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "status {:?}", out.status);
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
}
