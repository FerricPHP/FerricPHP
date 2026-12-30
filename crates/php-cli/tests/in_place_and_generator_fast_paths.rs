// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Observability oracle tests for:
//! 1. In-place `Generator::send()` / `next()` / `valid()` / `current()` /
//!    `key()` fast paths (unstarted, `debug_backtrace()`, `yield from`,
//!    yield-by-ref, throwing destructors on return, exceptions, re-entrancy,
//!    unused yield values with destructors, polymorphic `Iterator` call sites).
//! 2. Unique-temporary (`rc == 1`) in-place string and packed array builtins
//!    (`debug_zval_dump()` refcounts on shared vs temporary inputs, cached
//!    string hash invalidation, UTF-8 validity flags, array internal pointer
//!    resets, lone vs shared reference unwrapping, destructors on sliced
//!    elements, GC root counts, and empty interned results).
//!
//! Expected output: `/usr/bin/php8.5 -n -d memory_limit=1G`.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(source: &str) -> String {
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

#[test]
fn in_place_and_generator_fast_paths_match_php85() {
    assert_eq!(run(SOURCE), EXPECTED);
}

const SOURCE: &str = r#####"<?php
// Comprehensive boundary oracle test for Candidate 1 (Generator calls / quick getters)
// and Candidate 2 (rc == 1 in-place string & array builtins).
// Must match `/usr/bin/php8.5 -n -d memory_limit=1G` BYTE FOR BYTE!

echo "=== 1. Generator::send / next / valid / current / key boundaries ===\n";

// 1a. Unstarted generator: send() first auto-starts to first yield, then sends
$g = (function () {
    echo "start\n";
    $a = yield "y1";
    echo "got1:"; var_dump($a);
    $b = yield "k2" => "y2";
    echo "got2:"; var_dump($b);
    return "ret";
})();
var_dump($g->send("s1"));
var_dump($g->key(), $g->current(), $g->valid());
var_dump($g->send("s2"));
var_dump($g->valid(), $g->key(), $g->current(), $g->getReturn());
// send() / next() / valid() / current() / key() on finished generator
var_dump($g->send("after"));
var_dump($g->valid(), $g->key(), $g->current());

// 1b. debug_backtrace() inside generator resumed via send() and next()
$btGen = (function () {
    $v = yield "init";
    $bt = debug_backtrace(0);
    echo "bt_send:", count($bt), ":", ($bt[0]['class'] ?? ''), "->", ($bt[0]['function'] ?? ''), " arg0=", ($bt[0]['args'][0] ?? 'none'), "\n";
    yield "after_send";
    $bt2 = debug_backtrace(0);
    echo "bt_next:", count($bt2), ":", ($bt2[0]['class'] ?? ''), "->", ($bt2[0]['function'] ?? ''), "\n";
    yield "after_next";
})();
var_dump($btGen->current());
var_dump($btGen->send("hello_bt"));
$btGen->next();
var_dump($btGen->current());

// 1c. yield from delegation with send/valid/current/key/next
function innerGen() {
    $x = yield "ik1" => "iv1";
    $y = yield "ik2" => "iv2:$x";
    return "iret:$y";
}
function outerGen() {
    $r = yield from innerGen();
    yield "ok" => "ov:$r";
}
$og = outerGen();
var_dump($og->valid(), $og->key(), $og->current());
var_dump($og->send("A"));
var_dump($og->key(), $og->current());
var_dump($og->send("B"));
var_dump($og->key(), $og->current());
$og->next();
var_dump($og->valid(), $og->key(), $og->current());

// 1d. Generator yielding by reference
$refVal = 10;
$rg = (function &() use (&$refVal) {
    yield $refVal;
    $in = yield $refVal;
    $refVal = $in;
    yield $refVal;
})();
var_dump($rg->current());
var_dump($rg->send(99));
var_dump($rg->send(42));
var_dump($refVal);

// 1e. Destructor throwing during generator return via send()
class ThrowDtor {
    public function __destruct() {
        throw new RuntimeException("dtor_boom");
    }
}
$dg = (function () {
    $o = new ThrowDtor();
    yield "before_dtor";
    // $o destructs on generator return
})();
var_dump($dg->current());
try {
    $dg->send("go");
    echo "NO_THROW\n";
} catch (RuntimeException $e) {
    echo "CAUGHT:", $e->getMessage(), "\n";
}
var_dump($dg->valid());

// 1f. Exception thrown inside generator on send(), and throw() followed by send()
$eg = (function () {
    $v = yield "e1";
    if ($v === "boom") {
        throw new InvalidArgumentException("gen_boom");
    }
    yield "e2";
})();
var_dump($eg->current());
try {
    $eg->send("boom");
} catch (InvalidArgumentException $e) {
    echo "CAUGHT_GEN:", $e->getMessage(), "\n";
}
var_dump($eg->valid(), $eg->send("after_exc"));

// 1g. Re-entrant send() on running generator
$selfG = null;
$selfG = (function () use (&$selfG) {
    yield "r1";
    try {
        $selfG->send("nested");
    } catch (Error $e) {
        echo "REENTRANT:", $e->getMessage(), "\n";
    }
    yield "r2";
})();
var_dump($selfG->current());
var_dump($selfG->send("go"));

// 1h. Unused yield result (send_target == None) receiving an object with destructor
class TraceDtor {
    public function __construct(public string $tag) {}
    public function __destruct() { echo "dtor:{$this->tag}\n"; }
}
$ug = (function () {
    yield "u1";
    echo "after_u1\n";
    yield "u2";
})();
var_dump($ug->current());
var_dump($ug->send(new TraceDtor("unused")));

// 1i. Polymorphic call site mixing Generator and ArrayIterator
function driveIter(Iterator $it): string {
    $out = [];
    while ($it->valid()) {
        $out[] = $it->key() . "=" . $it->current();
        $it->next();
    }
    return implode(",", $out);
}
echo "poly1:", driveIter(new ArrayIterator(["a" => 1, "b" => 2])), "\n";
echo "poly2:", driveIter((function () { yield "x" => 10; yield "y" => 20; })()), "\n";
echo "poly3:", driveIter(new ArrayIterator(["c" => 3])), "\n";

echo "=== 2. String rc==1 in-place + debug_zval_dump + hash invalidation ===\n";

$base = str_repeat("AbCdEfGh", 3); // 24 bytes (heap counted)
// 2a. debug_zval_dump parity on shared vs temporary inputs
debug_zval_dump(strtolower($base));
debug_zval_dump(strtolower($base . "Z"));
debug_zval_dump(strtoupper($base));
debug_zval_dump(strtoupper($base . "z"));
debug_zval_dump(ucfirst($base));
debug_zval_dump(ucfirst($base . "z"));
debug_zval_dump(lcfirst($base));
debug_zval_dump(lcfirst($base . "z"));
debug_zval_dump(ucwords($base . " foo"));
debug_zval_dump(strrev($base));
debug_zval_dump(strrev($base . "!"));
debug_zval_dump(str_rot13($base));
debug_zval_dump(str_rot13($base . "!"));
debug_zval_dump(urlencode($base));
debug_zval_dump(urlencode($base . "!"));
debug_zval_dump(rawurlencode($base));
debug_zval_dump(rawurlencode($base . "A"));
debug_zval_dump(urldecode($base));
debug_zval_dump(urldecode($base . "A"));
debug_zval_dump(urldecode($base . "%20"));
debug_zval_dump(rawurldecode($base . "+%21"));
debug_zval_dump(stripslashes($base));
debug_zval_dump(stripslashes($base . "A"));
debug_zval_dump(stripslashes($base . "\\'\\a"));
echo bin2hex(stripslashes($base . "\\0\\a")), "\n";
debug_zval_dump(stripslashes("\\"));
debug_zval_dump(stripcslashes($base));
debug_zval_dump(stripcslashes($base . "A"));
debug_zval_dump(stripcslashes($base . "\\n\\x41\\102"));
debug_zval_dump(quoted_printable_decode($base));
debug_zval_dump(quoted_printable_decode($base . "A"));
debug_zval_dump(quoted_printable_decode($base . "=3D=20"));
debug_zval_dump(quoted_printable_decode("=\r\n"));
debug_zval_dump(rtrim($base . "   "));
debug_zval_dump(rtrim(str_repeat(" ", 20)));
debug_zval_dump(chop($base . "   "));
debug_zval_dump(trim($base . "   "));
debug_zval_dump(ltrim($base . "A"));
debug_zval_dump(basename($base . ".php", ".php"));
debug_zval_dump(basename("/foo/bar/" . $base));
debug_zval_dump(dirname("/a/b/c/" . $base));
debug_zval_dump(dirname("/a/b/c/" . $base, 2));
debug_zval_dump(dirname("plain_no_slash_0123456789"));
debug_zval_dump(dirname("///"));
debug_zval_dump(addcslashes($base, "z"));
debug_zval_dump(addcslashes($base . "A", "z"));
debug_zval_dump(str_replace("Ab", "Xy", $base . "12"));
debug_zval_dump(str_replace("ZZ", "YY", $base . "12"));
debug_zval_dump(str_ireplace("ab", "Xy", $base . "12"));
debug_zval_dump(str_replace(["Ab", "Cd"], ["12", "34"], $base . "12"));

// 2b. Cached hash invalidation: string hashed as array key BEFORE in-place mutation!
$k = "KeyName_0123456789_ABC";
$map = [$k => "orig"];
// Mutate a unique string that already had its hash computed
$k2 = "KeyName_" . str_repeat("A", 12);
$tmpMap = [$k2 => 1];
unset($tmpMap); // now $k2 has rc==1 AND its hash was computed!
$low = strtolower($k2 . ""); // concat temp; also test direct temp from array key:
$keys = array_keys(["KeyName_0123456789_XYZ" => 1]);
$k3 = strtolower(substr($keys[0], 0));
$lookup = ["keyname_0123456789_xyz" => "FOUND_LOW", "KEYNAME_0123456789_XYZ" => "FOUND_UP"];
var_dump($lookup[$k3] ?? "MISS");
$k4 = strtoupper(substr($keys[0], 0));
var_dump($lookup[$k4] ?? "MISS");
$k5 = strrev(strrev($keys[0] . "!"));
$lookup[$k5] = "REV_OK";
var_dump($lookup[$keys[0] . "!"] ?? "MISS");

// 2c. UTF-8 validity & invalid UTF-8 with custom trim / strrev
$utf = "héllo_wörld_0123456789";
$revUtf = strrev($utf . "!"); // invalid UTF-8 bytes after reverse!
var_dump(preg_match('//u', $revUtf));
$trimmedUtf = rtrim($utf . "\xc3\xa9", "\xa9"); // strips half of UTF-8 char -> invalid UTF-8!
var_dump(preg_match('//u', $trimmedUtf));
$rotUtf = str_rot13($utf . "!");
var_dump(preg_match('//u', $rotUtf), $rotUtf);

// 2d. Original shared variable MUST be completely untouched
var_dump($base);

echo "=== 3. Array rc==1 in-place + pointer + lone ref + GC roots ===\n";

// 3a. Internal pointer reset on in-place reverse/slice/pad
$src = range(10, 29);
function makePackedWithEndPtr(): array {
    $a = range(10, 29);
    end($a);
    next($a); // past the end
    return $a;
}
$r1 = array_reverse(makePackedWithEndPtr());
var_dump(key($r1), current($r1), count($r1), $r1[0], $r1[19]);
$s1 = array_slice(makePackedWithEndPtr(), 3, 12);
var_dump(key($s1), current($s1), count($s1), $s1[0], $s1[11]);
$s2 = array_slice(makePackedWithEndPtr(), 0, 12, true);
var_dump(key($s2), current($s2), count($s2), $s2[0], $s2[11]);
$s3 = array_slice(makePackedWithEndPtr(), 5, 10, true);
var_dump(key($s3), current($s3), count($s3), array_key_first($s3));
$p1 = array_pad(makePackedWithEndPtr(), 25, "pad");
var_dump(key($p1), current($p1), count($p1), $p1[19], $p1[24]);

// 3b. Lone reference unwrapping inside rc==1 temporary arrays
function makeWithLoneRef(): array {
    $a = [1, 2, 3, 4, 5, 6, 7, 8];
    $r = &$a[2];
    unset($r); // $a[2] is now a lone IS_REFERENCE (rc==1)!
    return $a;
}
$revRef = array_reverse(makeWithLoneRef());
debug_zval_dump($revRef[5]); // must NOT be &int(3)!
$slRef = array_slice(makeWithLoneRef(), 1, 5);
debug_zval_dump($slRef[1]);  // must NOT be &int(3)!
$padRef = array_pad(makeWithLoneRef(), 12, 99);
debug_zval_dump($padRef[2]); // must NOT be &int(3)!

// 3c. Shared reference inside rc==1 temporary arrays MUST stay a reference!
$ext = 777;
function makeWithSharedRef(&$ext): array {
    return [1, 2, &$ext, 4, 5, 6, 7, 8];
}
$revShared = array_reverse(makeWithSharedRef($ext));
$ext = 888;
var_dump($revShared[5]); // must see 888!
$slShared = array_slice(makeWithSharedRef($ext), 1, 5);
$ext = 999;
var_dump($slShared[1]); // must see 999!

// 3d. Destructors on sliced-off elements + GC root counts
$rootsBefore = gc_status()['roots'];
$slicedObj = array_slice([new TraceDtor("drop0"), new TraceDtor("keep1"), new TraceDtor("keep2"), new TraceDtor("drop3")], 1, 2);
echo "after_slice\n";
unset($slicedObj);
echo "after_unset\n";
var_dump(gc_status()['roots'] - $rootsBefore);

// 3e. Empty slice returns interned/empty array, not leaked backing
$emptySl = array_slice(range(0, 10), 20, 5);
debug_zval_dump($emptySl);

echo "=== DONE ===\n";

// 4. Warm-loop checks (ensuring cached method slots & FLF paths run repeatedly)
$wg = (function () {
    for ($i = 0; $i < 5; $i++) {
        $in = yield "wk$i" => $i * 10;
        if ($in !== null) {
            echo "wgot:$in\n";
        }
    }
    return "wdone";
})();
for ($i = 0; $i < 3; $i++) {
    echo $wg->valid() ? "V" : "X", ":", $wg->key(), "=", $wg->current(), ";";
    $wg->next();
}
echo "\n";
var_dump($wg->send("S1"), $wg->send("S2"), $wg->valid(), $wg->getReturn());
"#####;

const EXPECTED: &str = r#####"=== 1. Generator::send / next / valid / current / key boundaries ===
start
got1:string(2) "s1"
string(2) "y2"
string(2) "k2"
string(2) "y2"
bool(true)
got2:string(2) "s2"
NULL
bool(false)
NULL
NULL
string(3) "ret"
NULL
bool(false)
NULL
NULL
string(4) "init"
bt_send:2:->{closure:Standard input code:26} arg0=none
string(10) "after_send"
bt_next:2:->{closure:Standard input code:26}
string(10) "after_next"
bool(true)
string(3) "ik1"
string(3) "iv1"
string(5) "iv2:A"
string(3) "ik2"
string(5) "iv2:A"
string(9) "ov:iret:B"
string(2) "ok"
string(9) "ov:iret:B"
bool(false)
NULL
NULL
int(10)
int(10)
int(42)
int(42)
string(11) "before_dtor"
CAUGHT:dtor_boom
bool(false)
string(2) "e1"
CAUGHT_GEN:gen_boom
bool(false)
NULL
string(2) "r1"
REENTRANT:Cannot resume an already running generator
string(2) "r2"
string(2) "u1"
after_u1
dtor:unused
string(2) "u2"
poly1:a=1,b=2
poly2:x=10,y=20
poly3:c=3
=== 2. String rc==1 in-place + debug_zval_dump + hash invalidation ===
string(24) "abcdefghabcdefghabcdefgh" refcount(1)
string(25) "abcdefghabcdefghabcdefghz" refcount(1)
string(24) "ABCDEFGHABCDEFGHABCDEFGH" refcount(1)
string(25) "ABCDEFGHABCDEFGHABCDEFGHZ" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(2)
string(25) "AbCdEfGhAbCdEfGhAbCdEfGhz" refcount(1)
string(24) "abCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(25) "abCdEfGhAbCdEfGhAbCdEfGhz" refcount(1)
string(28) "AbCdEfGhAbCdEfGhAbCdEfGh Foo" refcount(1)
string(24) "hGfEdCbAhGfEdCbAhGfEdCbA" refcount(1)
string(25) "!hGfEdCbAhGfEdCbAhGfEdCbA" refcount(1)
string(24) "NoPqRsTuNoPqRsTuNoPqRsTu" refcount(1)
string(25) "NoPqRsTuNoPqRsTuNoPqRsTu!" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(27) "AbCdEfGhAbCdEfGhAbCdEfGh%21" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(25) "AbCdEfGhAbCdEfGhAbCdEfGhA" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(25) "AbCdEfGhAbCdEfGhAbCdEfGhA" refcount(1)
string(25) "AbCdEfGhAbCdEfGhAbCdEfGh " refcount(1)
string(26) "AbCdEfGhAbCdEfGhAbCdEfGh+!" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(25) "AbCdEfGhAbCdEfGhAbCdEfGhA" refcount(1)
string(26) "AbCdEfGhAbCdEfGhAbCdEfGh'a" refcount(1)
4162436445664768416243644566476841624364456647680061
string(0) "" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(25) "AbCdEfGhAbCdEfGhAbCdEfGhA" refcount(1)
string(27) "AbCdEfGhAbCdEfGhAbCdEfGh
AB" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(25) "AbCdEfGhAbCdEfGhAbCdEfGhA" refcount(1)
string(26) "AbCdEfGhAbCdEfGhAbCdEfGh= " refcount(1)
string(0) "" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(0) "" interned
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(25) "AbCdEfGhAbCdEfGhAbCdEfGhA" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(6) "/a/b/c" refcount(1)
string(4) "/a/b" refcount(1)
string(1) "." refcount(1)
string(1) "/" refcount(1)
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh" refcount(1)
string(25) "AbCdEfGhAbCdEfGhAbCdEfGhA" refcount(1)
string(26) "XyCdEfGhXyCdEfGhXyCdEfGh12" refcount(1)
string(26) "AbCdEfGhAbCdEfGhAbCdEfGh12" refcount(1)
string(26) "XyCdEfGhXyCdEfGhXyCdEfGh12" refcount(1)
string(26) "1234EfGh1234EfGh1234EfGh12" refcount(1)
string(9) "FOUND_LOW"
string(8) "FOUND_UP"
string(6) "REV_OK"
bool(false)
bool(false)
int(1)
string(25) "uéyyb_jöeyq_0123456789!"
string(24) "AbCdEfGhAbCdEfGhAbCdEfGh"
=== 3. Array rc==1 in-place + pointer + lone ref + GC roots ===
int(0)
int(29)
int(20)
int(29)
int(10)
int(0)
int(13)
int(12)
int(13)
int(24)
int(0)
int(10)
int(12)
int(10)
int(21)
int(5)
int(15)
int(10)
int(5)
int(0)
int(10)
int(25)
int(29)
string(3) "pad"
int(3)
int(3)
int(3)
int(888)
int(999)
dtor:drop0
dtor:drop3
after_slice
dtor:keep1
dtor:keep2
after_unset
int(0)
array(0) interned {
}
=== DONE ===
V:wk0=0;V:wk1=10;V:wk2=20;
wgot:S1
wgot:S2
int(40)
NULL
bool(false)
string(5) "wdone"
"#####;
