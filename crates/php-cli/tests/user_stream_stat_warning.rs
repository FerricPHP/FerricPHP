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

/// `new SplFileObject()` and `SplFileInfo::openFile()` ask whether the name
/// is a directory with their warnings made exceptions already. What is
/// expected is what PHP 8.5.4 and php-src master print.
#[test]
fn an_spl_file_object_needs_url_stat() {
    let code = r#"class U
{
    public $context;
    function stream_open($path) { echo "open $path\n"; return true; }
    function stream_read($n) { return ''; }
    function stream_write($s) { echo "write $s\n"; return strlen($s); }
    function stream_eof() { return true; }
    function stream_close() { echo "close\n"; }
}
class WithStat extends U { function url_stat($path, $flags) { return false; } }
class Dir extends U { function url_stat($path, $flags) { return ['mode' => 040755]; } }
stream_wrapper_register('none', 'U');
stream_wrapper_register('stat', 'WithStat');
stream_wrapper_register('dir', 'Dir');
$ways = [
    'new' => fn($url) => new SplFileObject($url, 'w'),
    'openFile' => fn($url) => (new SplFileInfo($url))->openFile('w'),
];
foreach (['none', 'stat', 'dir'] as $wrapper) {
    foreach ($ways as $way => $open) {
        echo "$wrapper, $way: ";
        try {
            $file = $open("$wrapper://1");
            $file->fwrite('x');
            unset($file);
        } catch (Exception $e) {
            echo get_class($e), ': ', $e->getMessage(), "\n";
        }
    }
}
var_dump(is_dir('none://1'), fwrite(fopen('none://1', 'w'), 'y'));
"#;
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args([
            "-n",
            "-d",
            "display_errors=1",
            "-d",
            "log_errors=0",
            "-r",
            code,
        ])
        .output()
        .expect("run the CLI");
    let expected = r#"none, new: RuntimeException: SplFileObject::__construct(): U::url_stat is not implemented!
none, openFile: RuntimeException: SplFileInfo::openFile(): U::url_stat is not implemented!
stat, new: open stat://1
write x
close
stat, openFile: open stat://1
write x
close
dir, new: LogicException: Cannot use SplFileObject with directories
dir, openFile: LogicException: Cannot use SplFileObject with directories

Warning: is_dir(): U::url_stat is not implemented! in Command line code on line 31
open none://1
write y
close
bool(false)
int(1)
"#;
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}
