// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Reading a whole user-wrapper stream whose class has no `stream_stat()`:
//! php-src master reports "`V::stream_stat` is not implemented!" after the
//! reads (8.5 printed it straight after `stream_open()`). Expected output:
//! php-src master (cb90f9a2377).

use std::process::Command;

#[test]
fn stream_stat_warning_follows_the_reads() {
    let dir = std::env::temp_dir().join(format!("user_stream_stat_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let script = dir.join("a.php");
    std::fs::write(&script, r#"<?php
class V {
    public $context; private $p = 0; private $d = "hello world";
    function stream_open($path, $mode, $options, &$opened) { echo "open\n"; return true; }
    function stream_read($n) { echo "read $n\n"; $r = substr($this->d, $this->p, $n); $this->p += strlen($r); return $r; }
    function stream_eof() { echo "eof\n"; return $this->p >= strlen($this->d); }
}
stream_wrapper_register('vv', 'V');
var_dump(file_get_contents('vv://x'));
$f = fopen('vv://y', 'r');
var_dump(stream_get_contents($f));
"#).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1"])
        .arg(&script)
        .output()
        .expect("run the script");
    let _ = std::fs::remove_dir_all(&dir);
    let text =
        String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "FILE/");
    assert_eq!(
        text,
        r#"open
read 8192
eof
read 8192
eof

Warning: file_get_contents(): V::stream_stat is not implemented! in FILE/a.php on line 9
string(11) "hello world"
open
read 8192
eof
read 8192
eof

Warning: stream_get_contents(): V::stream_stat is not implemented! in FILE/a.php on line 11
string(11) "hello world"
"#
    );
}
