// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! End-to-end tests: PHP scripts run on a VM with the streams and fileinfo
//! extensions, for how `magic_stream()` uses a stream (stat, one read, the
//! descriptor cast) and ext/pcre's state (its match limits and
//! `preg_last_error()`). Expected output comes from `/usr/bin/php8.5`.

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use php_vm::ext::Extension;
use php_vm::{Vm, VmOptions};

/// A `Write` sink shared with the test.
#[derive(Clone, Default)]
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

/// Runs `code` (without `<?php`) and returns its output.
fn run(code: &str) -> String {
    let sink = Sink::default();
    let streams = php_ext_streams::Streams;
    let fileinfo = php_ext_fileinfo::Fileinfo;
    let strings = php_ext_stdstr::StdStr;
    let pcre = php_ext_pcre::Pcre;
    let exts: [&dyn Extension; 4] = [&streams, &fileinfo, &strings, &pcre];
    let mut vm = Vm::with_extensions(&VmOptions::default(), Box::new(sink.clone()), &exts);
    vm.run_script(format!("<?php {code}").as_bytes(), "test.php");
    drop(vm);
    let out = sink.0.borrow().clone();
    String::from_utf8_lossy(&out).into_owned()
}

/// A user stream that hands out 100 bytes per read: libmagic sees the first
/// chunk only, the stream is stat'ed twice, and the descriptor cast after the
/// read (with its buffer sync, `seek 100`) reports the missing
/// `stream_cast()`; a mode with the `S_IFDIR` bit (a block device's too)
/// means "directory".
#[test]
fn user_stream_is_read_once_and_cast() {
    let out = run(r#"
class W {
    public $context;
    private $pos = 0;
    static $data;
    static $mode = 0100644;
    function stream_open($p, $m, $o, &$op) { $this->pos = 0; return true; }
    function stream_read($n) { $r = substr(self::$data, $this->pos, $n < 100 ? $n : 100); $this->pos += strlen($r); return $r; }
    function stream_eof() { return $this->pos >= strlen(self::$data); }
    function stream_stat() { echo "stat\n"; return ['mode' => self::$mode, 'size' => strlen(self::$data)]; }
    function stream_seek($o, $w) { echo "seek $o\n"; $this->pos = $o; return true; }
    function stream_tell() { return $this->pos; }
    function stream_close() { echo "close\n"; }
}
W::$data = str_repeat("hello world ", 20) . "\x80\x81\xfe\xff" . str_repeat("\0\1\2", 50);
stream_wrapper_register("chunk", "W");
$f = finfo_open();
var_dump(finfo_file($f, "chunk://x"));
W::$mode = 040755;
var_dump(finfo_file($f, "chunk://x"));
W::$mode = 060660;
var_dump(finfo_file($f, "chunk://x"));
W::$mode = 0100644;
$h = fopen("chunk://x", "r");
fread($h, 7);
var_dump(mime_content_type($h), ftell($h));
"#);
    assert_eq!(
        out,
        "stat\nstat\nseek 100\n\nWarning: finfo_file(): W::stream_cast is not implemented! in test.php on line 18\nclose\n\
         string(36) \"ASCII text, with no line terminators\"\n\
         stat\nclose\nstring(9) \"directory\"\n\
         stat\nclose\nstring(9) \"directory\"\n\
         seek 0\nstat\nseek 100\n\nWarning: mime_content_type(): W::stream_cast is not implemented! in test.php on line 26\nseek 7\n\
         string(10) \"text/plain\"\nint(7)\nclose\n"
    );
}

/// The stream's stat reaches libmagic: an ELF shared object whose mode has
/// an execute bit is a "pie executable" (`${x?…:…}`); a buffer has no mode.
#[test]
fn stream_mode_reaches_magic() {
    let out = run(r#"
class E {
    public $context;
    private $pos = 0;
    static $data;
    static $mode;
    function stream_open($p, $m, $o, &$op) { $this->pos = 0; return true; }
    function stream_read($n) { $r = substr(self::$data, $this->pos, $n); $this->pos += strlen($r); return $r; }
    function stream_eof() { return $this->pos >= strlen(self::$data); }
    function stream_stat() { return ['mode' => self::$mode, 'size' => strlen(self::$data)]; }
    function stream_cast($as) { return false; }
}
E::$data = "\x7fELF\x02\x01\x01" . str_repeat("\0", 9) . "\x03\x00\x3e\x00\x01\x00\x00\x00" . str_repeat("\0", 40);
stream_wrapper_register("elf", "E");
$f = finfo_open();
foreach ([0100755, 0100644] as $m) { E::$mode = $m; var_dump(finfo_file($f, "elf://x")); }
var_dump(finfo_buffer($f, E::$data));
"#);
    assert_eq!(
        out,
        "string(55) \"ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV)\"\n\
         string(54) \"ELF 64-bit LSB shared object, x86-64, version 1 (SYSV)\"\n\
         string(54) \"ELF 64-bit LSB shared object, x86-64, version 1 (SYSV)\"\n"
    );
}

/// libmagic's regexes run on ext/pcre: each match resets
/// `preg_last_error()`, and `pcre.backtrack_limit` applies. A failed match
/// makes the test fail: in a binary test the whole identification fails
/// (with no message), and in a text test the remaining text tests are
/// skipped, which leaves the error set.
#[test]
fn magic_regexes_share_pcre_state() {
    let out = run(r##"
$f = new finfo(FILEINFO_NONE);
preg_match('/(?:\D+|<\d+>)*[!?]/', 'foobar foobar foobar');
var_dump(preg_last_error());
var_dump($f->buffer("#!/bin/sh\necho hi\n"), preg_last_error());
ini_set('pcre.backtrack_limit', 1);
var_dump($f->buffer("#!/bin/sh\necho hi\n"), preg_last_error());
var_dump($f->buffer("import os\ndef f():\n    pass\n"), preg_last_error());
ini_set('pcre.backtrack_limit', 1000000);
var_dump($f->buffer("import os\ndef f():\n    pass\n"), preg_last_error());
"##);
    assert_eq!(
        out,
        "int(2)\n\
         string(41) \"POSIX shell script, ASCII text executable\"\nint(0)\n\
         \nWarning: finfo::buffer(): Failed identify data 0:(null) in test.php on line 7\n\
         bool(false)\nint(2)\n\
         string(10) \"ASCII text\"\nint(2)\n\
         string(36) \"Python script, ASCII text executable\"\nint(0)\n"
    );
}
