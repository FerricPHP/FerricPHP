// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `new` of a class that is not found leaves its result undefined, as
//! C's `ZEND_NEW` does: `ZEND_HANDLE_EXCEPTION` frees the throwing op's
//! result, and the slot still holds what an earlier frame left there (an
//! object here, whose count it would release). Expected output from
//! `php8.5 -n`.

use std::io::Write;
use std::process::{Command, Stdio};

const SCRIPT: &str = r#"<?php
class O { function __destruct() { echo "~O\n"; } }
$keep = new O;
function g($o) { $x = $o; $y = $o; $z = $o; $w = $o; }
function f() { $o = new \Nope; }
function h() { $a = 1; $o = new Nope(1, $a); }
function k() { return new Nope; }
class K { function m() { new \Nope; } }
foreach (['f', 'h', 'k', [new K, 'm']] as $c) {
    for ($i = 0; $i < 3; $i++) {
        g($keep);
        try { $c(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    }
}
debug_zval_dump($keep);
unset($keep);
echo "end\n";
"#;

const EXPECTED: &str = r#"Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
Class "Nope" not found
object(O)#1 (0) refcount(2){
}
~O
end
"#;

#[test]
fn new_of_a_missing_class_frees_nothing_it_did_not_make() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("php runs");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(SCRIPT.as_bytes())
        .expect("write");
    let out = child.wait_with_output().expect("php ends");
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
