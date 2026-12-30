// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Integration oracle tests for Candidates 3-7:
//! 3. JSON fast decoder (`stdClass` handle ordering, depth > 64 handoff,
//!    numeric/duplicate/NUL keys, escapes, surrogates, Clinger floats,
//!    `JSON_BIGINT_AS_STRING`, `JSON_THROW_ON_ERROR`, invalid UTF-8 flags).
//! 4. PCRE bytecode fast-path & zero-copy wrappers (`FastMatcher` classes,
//!    2..5-arg `preg_match_all`, `preg_replace` with `$limit`/`$count`,
//!    `preg_split`, `preg_grep`, `pcre.backtrack_limit` guard).
//! 5. VM return & CV teardown (`gc_status()['roots']` on empty vs non-empty
//!    array references, globals/by-ref params, early returns, closures,
//!    destructors, `try`/`finally`).
//! 6. Zero-copy stream filters & zlib (`zlib.deflate`/`zlib.inflate` direct
//!    filter path across >128 KiB, corrupt `ErrFatal`, direct regular-file
//!    STDIO `fread`/`stream_get_contents`).
//! 7. `Vm::request_reset` persistent worker reuse (`php-cgi -T`: clean request
//!    isolation, `opcache.preload` preservation with static reset, and
//!    recovery after uncaught-exception abnormal bailout).
//!
//! Expected output for Candidates 3-6: `/usr/bin/php8.5 -n -d memory_limit=1G`.

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

fn run_cli(source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args([
            "-n",
            "-d",
            "memory_limit=1G",
            "-d",
            "log_errors=0",
            "-d",
            "display_errors=1",
            "-d",
            "error_reporting=-1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(source.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    assert!(
        out.status.success(),
        "php exited with {:?}, stderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn run_cgi(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg0("php-cgi")
        .current_dir(dir)
        .args(["-n", "-q", "-d", "log_errors=0", "-d", "display_errors=1"])
        .args(args)
        .output()
        .expect("run php-cgi");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn candidates_3_to_6_match_php85() {
    assert_eq!(run_cli(SOURCE), EXPECTED);
}

/// php-src master (`ext/pcre/php_pcre.c:3133`) destroys the partial result and
/// returns `false` when `preg_grep()` encounters an execution error such as
/// invalid UTF-8 under `/u`.
#[test]
fn preg_grep_invalid_utf8_matches_php_master() {
    assert_eq!(
        run_cli(
            r#"<?php
var_dump(preg_grep('/^a/u', ["a", "\xff", "ab"]), preg_last_error());
// Second call hits the warm in-place `preg_grep` cache path as well.
var_dump(preg_grep('/^a/u', ["a", "\xff", "ab"]), preg_last_error());
"#
        ),
        "bool(false)\nint(4)\nbool(false)\nint(4)\n"
    );
}

/// Candidate 7: persistent `php-cgi -T` worker reuse preserves `opcache.preload`
/// declarations across requests while resetting user constants, functions,
/// classes, static variables, static properties, INI changes, output buffers,
/// session rewrite vars, object handles, and abnormal uncaught-exception state.
#[test]
fn worker_request_reset_isolates_state_and_preserves_preload() {
    let root = std::env::temp_dir().join(format!("c7-worker-reset-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");
    let root = root.canonicalize().expect("canonicalize temp dir");

    std::fs::write(
        root.join("preload.php"),
        r#"<?php
class PreCounter {
    public static int $n = 0;
    public static function bump(): int { return ++self::$n; }
}
function pre_static(): int {
    static $s = 0;
    return ++$s;
}
"#,
    )
    .expect("write preload.php");

    std::fs::write(
        root.join("req.php"),
        r#"<?php
define('REQ_ONLY_CONST', 42);
function req_only_fn(): int { return REQ_ONLY_CONST; }
class ReqOnlyClass { public int $v = 1; }
$o = new ReqOnlyClass();
$p1 = PreCounter::bump();
$p2 = pre_static();
$prec = ini_get('precision');
ini_set('precision', '6');
output_add_rewrite_var('tok', 'abc');
echo "id=", spl_object_id($o), " pre=", $p1, ":", $p2, " fn=", req_only_fn(), " prec=", $prec, "
";
"#,
    )
    .expect("write req.php");

    std::fs::write(
        root.join("bail.php"),
        r#"<?php
$arr = [1, 2, 3];
foreach ($arr as $v) {
    if ($v === 2) {
        echo "before_throw
";
        throw new RuntimeException("boom");
    }
}
"#,
    )
    .expect("write bail.php");

    let preload_arg = format!("opcache.preload={}/preload.php", root.display());
    let out = run_cgi(
        &root,
        &[
            "-d",
            "opcache.enable=1",
            "-d",
            &preload_arg,
            "-T",
            "3",
            "req.php",
        ],
    );
    assert_eq!(
        out,
        "id=1 pre=1:1 fn=42 prec=14
"
        .repeat(3)
    );

    // Repeated abnormal bailout mid-foreach must reset cleanly every request.
    let bail_out = run_cgi(&root, &["-T", "3", "bail.php"]);
    assert_eq!(
        bail_out
            .matches(
                "before_throw
"
            )
            .count(),
        3,
        "each of 3 bailout requests should execute cleanly: {bail_out}"
    );
    assert_eq!(
        bail_out.matches("Uncaught RuntimeException: boom").count(),
        3,
        "each of 3 bailout requests should report its uncaught exception: {bail_out}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

const SOURCE: &str = r#####"<?php
// Comprehensive oracle test covering Candidates 3-6 (JSON, PCRE, VM Return/CV, Streams/Zlib).
// Expected output generated verbatim by `/usr/bin/php8.5 -n -d memory_limit=1G`.

echo "=== C3: JSON ===\n";
// stdClass handle order (nested + depth > 64 fallback preserving earlier handles)
$j1 = json_decode('{"a":{"b":1},"c":{},"d":[{}],"e":{"f":{}}}');
var_dump($j1);
$deep = '[{},{},' . str_repeat('[', 70) . '{}' . str_repeat(']', 70) . ']';
$j2 = json_decode($deep);
echo "deep_handles=", spl_object_id($j2[0]), ",", spl_object_id($j2[1]);
$cur = $j2[2];
for ($i = 0; $i < 70; $i++) { $cur = $cur[0]; }
echo ",", spl_object_id($cur), "\n";

// Numeric keys, duplicate short & long keys, escapes, surrogates, -0 vs -0.0, Clinger floats, bigint
$j3 = '{"0":1,"-5":2,"01":3,"-0":4,"9223372036854775807":5,"9223372036854775808":6,"long_duplicate_key_12345":1,"long_duplicate_key_12345":2,"u":"A\u00e9\u20ac\ud83d\ude00\n\t\"\\\\","z":[-0,-0.0,1.5e-2,9007199254740991,9223372036854775807,-9223372036854775808,9223372036854775808]}';
var_dump(json_decode($j3, true, 512, JSON_BIGINT_AS_STRING));
var_dump(json_decode($j3, false, 512, JSON_BIGINT_AS_STRING));

// Leading NUL property error vs assoc allowed, and value error precedence
var_dump(json_decode('{"\u0000bad":1}'), json_last_error());
$nulAssoc = json_decode('{"\u0000bad":1}', true);
var_dump(bin2hex(array_key_first($nulAssoc)), $nulAssoc["\0bad"], json_last_error());
var_dump(json_decode('{"\u0000bad":invalid}'), json_last_error());

// JSON_THROW_ON_ERROR preserves json_last_error()
json_decode('1');
try {
    json_decode('{"bad":', true, 512, JSON_THROW_ON_ERROR);
} catch (JsonException $e) {
    echo "throw_code=", $e->getCode(), " last=", json_last_error(), "\n";
}

// Invalid UTF-8 ignore / substitute (both short <=1024 and long >1024)
$badShort = "\"a\xffb\xe0\x80c\"";
var_dump(json_decode($badShort, true, 512, JSON_INVALID_UTF8_IGNORE));
var_dump(bin2hex(json_decode($badShort, true, 512, JSON_INVALID_UTF8_SUBSTITUTE)));
$badLong = '"' . str_repeat('x', 1200) . "\xff" . str_repeat('y', 100) . '"';
echo "long_ign=", strlen(json_decode($badLong, true, 512, JSON_INVALID_UTF8_IGNORE)),
     " long_sub=", strlen(json_decode($badLong, true, 512, JSON_INVALID_UTF8_SUBSTITUTE)), "\n";

// Sibling objects do not share long key refcounts; empty string is interned
$sib = json_decode('[{"long_shared_key_check":1},{"long_shared_key_check":2}]', true);
echo "sib_keys=", implode(',', array_keys($sib[0])), ":", implode(',', array_keys($sib[1])), "\n";

echo "=== C4: PCRE ===\n";
// ByteClass, AnchoredClass (trailing \n with and without /D), Literal, PrefixFilter
var_dump(
    preg_match('/^[a-z0-9_-]+$/', "valid_slug-2026"),
    preg_match('/^[a-z0-9_-]+$/', "valid_slug-2026\n"),
    preg_match('/^[a-z0-9_-]+$/D', "valid_slug-2026\n"),
    preg_match('/^[a-z0-9_-]+$/', "bad!"),
    preg_match('/[&<>"\']/', "plain text"),
    preg_match('/[&<>"\']/', "a < b"),
    preg_match('/foo/', "xxfooyy"),
    preg_match('/foo/i', "xxFOOyy"),
    preg_match('/src="([^"]+)"/', '<p>no image</p>', $m0),
    $m0,
    preg_match('/src="([^"]+)"/', '<img src="pic.png">', $m1),
    $m1
);

// preg_match_all: 2-arg, 3-arg, 4-arg SET_ORDER|OFFSET_CAPTURE|UNMATCHED_AS_NULL, 5-arg offset, named, (*MARK)
echo "all2=", preg_match_all('/a(b+)c/', 'xxabbbcyyabbc'), "\n";
echo "all3=", preg_match_all('/a(b+)c/', 'xxabbbcyyabbc', $ma3), " "; var_dump($ma3);
echo "all4=", preg_match_all('/(a)(b)?/', 'aab', $ma4, PREG_SET_ORDER | PREG_OFFSET_CAPTURE | PREG_UNMATCHED_AS_NULL), " "; var_dump($ma4);
echo "all5=", preg_match_all('/a(b+)c/', 'xxabbbcyyabbc', $ma5, 0, 5), " "; var_dump($ma5);
echo "all5neg=", preg_match_all('/a(b+)c/', 'xxabbbcyyabbc', $ma5n, 0, -5), " "; var_dump($ma5n);
echo "all_named=", preg_match_all('/(?P<k>\w+)=(?P<v>\d+)/', 'x=1 y=2', $man), " "; var_dump($man);
echo "all_mark=", preg_match_all('/a(*MARK:A)|b(*MARK:B)/', 'ab', $mam), " "; var_dump($mam);

// preg_replace: 3/4/5-arg, limit=0, $count, zero-match, backrefs
$cnt = -1;
var_dump(preg_replace('/\s+/', '-', 'a  b   c', -1, $cnt), $cnt);
var_dump(preg_replace('/\s+/', '-', 'a  b   c', 1, $cnt), $cnt);
var_dump(preg_replace('/\s+/', '-', 'a  b   c', 0, $cnt), $cnt);
var_dump(preg_replace('/[^a-z]/', '', 'alreadyclean', -1, $cnt), $cnt);
var_dump(preg_replace('|^www\.|', '', 'www.example.com', -1, $cnt), $cnt);
var_dump(preg_replace('/(\w+)=(\d+)/', '$1:$2', 'k=7', -1, $cnt), $cnt);

// preg_split: 2/3/4-arg & flags
var_dump(preg_split('/,+/', 'a,b,,c,d'));
var_dump(preg_split('/,+/', 'a,b,,c,d', 3));
var_dump(preg_split('/(,)+/', ',a,,b,', -1, PREG_SPLIT_NO_EMPTY | PREG_SPLIT_DELIM_CAPTURE | PREG_SPLIT_OFFSET_CAPTURE));

// preg_grep: normal, invert, invalid UTF-8 /u
$garr = ['item_1', 'other_2', 'item_3', 'x' => 'item_9'];
var_dump(preg_grep('/^item_[0-9]+$/', $garr));
var_dump(preg_grep('/^item_[0-9]+$/', $garr, PREG_GREP_INVERT));
var_dump(preg_grep('/^café/u', ["café_1", "tea_2", "café_3"]), preg_last_error());

// Backtrack limit soundness guard
ini_set('pcre.backtrack_limit', '2');
var_dump(preg_match('/(a+)+b/', 'aaaaaaaaaac'), preg_last_error());
ini_restore('pcre.backtrack_limit');

echo "=== C5: VM Return & CV Teardown ===\n";
// Empty-array ref vs non-empty array ref GC root parity
gc_collect_cycles();
$r0 = gc_status()['roots'];
$ea = []; $ref_ea = &$ea; unset($ref_ea);
$r1 = gc_status()['roots'];
$na = [1]; $ref_na = &$na; unset($ref_na);
$r2 = gc_status()['roots'];
echo "gc_roots=", ($r1 - $r0), ":", ($r2 - $r1), "\n";

// Globals, by-ref params, early return, scalar-typed, closures, destructors, try/finally
$GV_I = 10; $GV_S = "hello_global";
function c5_glob_ref(int &$x): int {
    global $GV_I, $GV_S;
    $x += 1;
    return $x + $GV_I + strlen($GV_S);
}
function c5_early(int $n): int {
    if ($n >= 0) {
        return $n + 5;
    }
    $a = [$n]; $b = [$a];
    return count($b);
}
class C5Dtor {
    public function __construct(public string $tag) {}
    public function __destruct() { echo "dtor:", $this->tag, "\n"; }
}
function c5_dtor_order(): string {
    $d1 = new C5Dtor("first");
    $d2 = new C5Dtor("second");
    return "done";
}
function c5_try_fin(int $n): int {
    $x = $n + 1;
    try {
        return $x;
    } finally {
        echo "fin:", $x, "\n";
        $x = 999;
    }
}
$rx = 4;
echo "glob_ref=", c5_glob_ref($rx), " rx=", $rx, "\n";
echo "early=", c5_early(3), ",", c5_early(-1), "\n";
echo "dtor_ret=", c5_dtor_order(), "\n";
echo "try_fin=", c5_try_fin(7), "\n";
$cl = (function (int $a) use ($GV_I): int { return $a + $GV_I; });
echo "closure=", $cl(5), "\n";

echo "=== C6: Streams & Zlib ===\n";
// Large payload > 128 KiB crossing multiple 64 KiB filter_direct steps (both repetitive & mixed)
$parts = [];
for ($i = 0; $i < 4000; $i++) {
    $parts[] = "row=$i:" . str_repeat("A", ($i % 19) + 1) . ":" . md5((string)$i) . "\n";
}
$raw = implode('', $parts);
$fp = fopen('php://memory', 'w+b');
$wf = stream_filter_append($fp, 'zlib.deflate', STREAM_FILTER_WRITE);
fwrite($fp, $raw);
stream_filter_remove($wf);
$compLen = ftell($fp);
rewind($fp);
stream_filter_append($fp, 'zlib.inflate', STREAM_FILTER_READ);
$gotAll = stream_get_contents($fp);
fclose($fp);

// Chunked fread(8192) through zlib.inflate + rewind
$comp = gzdeflate($raw, 6);
$fp2 = fopen('php://memory', 'w+b');
fwrite($fp2, $comp);
rewind($fp2);
stream_filter_append($fp2, 'zlib.inflate', STREAM_FILTER_READ);
$gotChunked = '';
while (!feof($fp2)) {
    $gotChunked .= fread($fp2, 8192);
}
fclose($fp2);
echo "zlib_match=", ($gotAll === $raw ? '1' : '0'), ":", ($gotChunked === $raw ? '1' : '0'), " len=", strlen($raw), " comp>0=", ($compLen > 0 ? '1' : '0'), "\n";

// Corrupt deflate stream triggers ErrFatal notice cleanly
$fpBad = fopen('php://memory', 'w+b');
fwrite($fpBad, "\xff\xff\xff\xff\xff\xff\xff\xff");
rewind($fpBad);
stream_filter_append($fpBad, 'zlib.inflate', STREAM_FILTER_READ);
$badOut = @stream_get_contents($fpBad);
echo "bad_inflate_len=", strlen($badOut), " eof=", (feof($fpBad) ? '1' : '0'), "\n";
fclose($fpBad);

// Regular file direct STDIO reads (multi-chunk, odd sizes, fseek, stream_get_contents)
$tmp = tempnam(sys_get_temp_dir(), 'c6_stdio_');
$filePayload = str_repeat("0123456789abcdef", 4096) . "TAIL"; // 65540 bytes
file_put_contents($tmp, $filePayload);
$f = fopen($tmp, 'rb');
$p1 = fread($f, 16384);
$p2 = fread($f, 100);
$pos = ftell($f);
$p3 = stream_get_contents($f);
fclose($f);
@unlink($tmp);
echo "stdio_match=", (($p1 . $p2 . $p3) === $filePayload ? '1' : '0'), " pos=", $pos, "\n";
"#####;

const EXPECTED: &str = r#####"=== C3: JSON ===
object(stdClass)#2 (4) {
  ["a"]=>
  object(stdClass)#1 (1) {
    ["b"]=>
    int(1)
  }
  ["c"]=>
  object(stdClass)#3 (0) {
  }
  ["d"]=>
  array(1) {
    [0]=>
    object(stdClass)#4 (0) {
    }
  }
  ["e"]=>
  object(stdClass)#6 (1) {
    ["f"]=>
    object(stdClass)#5 (0) {
    }
  }
}
deep_handles=7,8,9
array(9) {
  [0]=>
  int(1)
  [-5]=>
  int(2)
  ["01"]=>
  int(3)
  ["-0"]=>
  int(4)
  [9223372036854775807]=>
  int(5)
  ["9223372036854775808"]=>
  int(6)
  ["long_duplicate_key_12345"]=>
  int(2)
  ["u"]=>
  string(14) "Aé€😀
	"\"
  ["z"]=>
  array(7) {
    [0]=>
    int(0)
    [1]=>
    float(-0)
    [2]=>
    float(0.015)
    [3]=>
    int(9007199254740991)
    [4]=>
    int(9223372036854775807)
    [5]=>
    int(-9223372036854775808)
    [6]=>
    string(19) "9223372036854775808"
  }
}
object(stdClass)#10 (9) {
  ["0"]=>
  int(1)
  ["-5"]=>
  int(2)
  ["01"]=>
  int(3)
  ["-0"]=>
  int(4)
  ["9223372036854775807"]=>
  int(5)
  ["9223372036854775808"]=>
  int(6)
  ["long_duplicate_key_12345"]=>
  int(2)
  ["u"]=>
  string(14) "Aé€😀
	"\"
  ["z"]=>
  array(7) {
    [0]=>
    int(0)
    [1]=>
    float(-0)
    [2]=>
    float(0.015)
    [3]=>
    int(9007199254740991)
    [4]=>
    int(9223372036854775807)
    [5]=>
    int(-9223372036854775808)
    [6]=>
    string(19) "9223372036854775808"
  }
}
NULL
int(9)
string(8) "00626164"
int(1)
int(0)
NULL
int(4)
throw_code=4 last=0
string(3) "abc"
string(24) "61efbfbd62efbfbdefbfbd63"
long_ign=1300 long_sub=1303
sib_keys=long_shared_key_check:long_shared_key_check
=== C4: PCRE ===
int(1)
int(1)
int(0)
int(0)
int(0)
int(1)
int(1)
int(1)
int(0)
array(0) {
}
int(1)
array(2) {
  [0]=>
  string(13) "src="pic.png""
  [1]=>
  string(7) "pic.png"
}
all2=2
all3=2 array(2) {
  [0]=>
  array(2) {
    [0]=>
    string(5) "abbbc"
    [1]=>
    string(4) "abbc"
  }
  [1]=>
  array(2) {
    [0]=>
    string(3) "bbb"
    [1]=>
    string(2) "bb"
  }
}
all4=2 array(2) {
  [0]=>
  array(3) {
    [0]=>
    array(2) {
      [0]=>
      string(1) "a"
      [1]=>
      int(0)
    }
    [1]=>
    array(2) {
      [0]=>
      string(1) "a"
      [1]=>
      int(0)
    }
    [2]=>
    array(2) {
      [0]=>
      NULL
      [1]=>
      int(-1)
    }
  }
  [1]=>
  array(3) {
    [0]=>
    array(2) {
      [0]=>
      string(2) "ab"
      [1]=>
      int(1)
    }
    [1]=>
    array(2) {
      [0]=>
      string(1) "a"
      [1]=>
      int(1)
    }
    [2]=>
    array(2) {
      [0]=>
      string(1) "b"
      [1]=>
      int(2)
    }
  }
}
all5=1 array(2) {
  [0]=>
  array(1) {
    [0]=>
    string(4) "abbc"
  }
  [1]=>
  array(1) {
    [0]=>
    string(2) "bb"
  }
}
all5neg=1 array(2) {
  [0]=>
  array(1) {
    [0]=>
    string(4) "abbc"
  }
  [1]=>
  array(1) {
    [0]=>
    string(2) "bb"
  }
}
all_named=2 array(5) {
  [0]=>
  array(2) {
    [0]=>
    string(3) "x=1"
    [1]=>
    string(3) "y=2"
  }
  ["k"]=>
  array(2) {
    [0]=>
    string(1) "x"
    [1]=>
    string(1) "y"
  }
  [1]=>
  array(2) {
    [0]=>
    string(1) "x"
    [1]=>
    string(1) "y"
  }
  ["v"]=>
  array(2) {
    [0]=>
    string(1) "1"
    [1]=>
    string(1) "2"
  }
  [2]=>
  array(2) {
    [0]=>
    string(1) "1"
    [1]=>
    string(1) "2"
  }
}
all_mark=2 array(2) {
  [0]=>
  array(2) {
    [0]=>
    string(1) "a"
    [1]=>
    string(1) "b"
  }
  ["MARK"]=>
  array(2) {
    [0]=>
    string(1) "A"
    [1]=>
    string(1) "B"
  }
}
string(5) "a-b-c"
int(2)
string(7) "a-b   c"
int(1)
string(8) "a  b   c"
int(0)
string(12) "alreadyclean"
int(0)
string(11) "example.com"
int(1)
string(3) "k:7"
int(1)
array(4) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "c"
  [3]=>
  string(1) "d"
}
array(3) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(3) "c,d"
}
array(5) {
  [0]=>
  array(2) {
    [0]=>
    string(1) ","
    [1]=>
    int(0)
  }
  [1]=>
  array(2) {
    [0]=>
    string(1) "a"
    [1]=>
    int(1)
  }
  [2]=>
  array(2) {
    [0]=>
    string(1) ","
    [1]=>
    int(3)
  }
  [3]=>
  array(2) {
    [0]=>
    string(1) "b"
    [1]=>
    int(4)
  }
  [4]=>
  array(2) {
    [0]=>
    string(1) ","
    [1]=>
    int(5)
  }
}
array(3) {
  [0]=>
  string(6) "item_1"
  [2]=>
  string(6) "item_3"
  ["x"]=>
  string(6) "item_9"
}
array(1) {
  [1]=>
  string(7) "other_2"
}
array(2) {
  [0]=>
  string(7) "café_1"
  [2]=>
  string(7) "café_3"
}
int(0)
int(0)
int(0)
=== C5: VM Return & CV Teardown ===
gc_roots=0:1
glob_ref=27 rx=5
early=8,1
dtor_ret=dtor:first
dtor:second
done
try_fin=fin:8
8
closure=15
=== C6: Streams & Zlib ===
zlib_match=1:1 len=210845 comp>0=1
bad_inflate_len=0 eof=1
stdio_match=1 pos=16484
"#####;
