// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Strings built from literals over several statements: the optimizer folds
//! them (`Zend/Optimizer/sccp.c`), and no variable that a reference, a
//! branch, a loop or a name may change is taken for its first value.
//! Expected output: `/usr/bin/php8.5` with and without opcache.

use std::process::Command;

const SCRIPT: &str = r#"<?php
function regex($in) {
    $lo = 'a-z'; $up = 'A-Z'; $n = 7;
    $brk = $lo . $up . $n;
    $a = '[' . $brk . ']';
    $m = "(?:$a|$up|{$lo}x)";
    $r = '/' . implode('|', [$a . '+', $m . '?', '(?=' . implode(',', [$lo, $up . $m, '$', $n]) . ')']) . '/u';
    return "$r <$in>";
}
echo regex('q'), "\n", regex('r'), "\n";
function by_ref_arg() { $s = 'a'; $f = function () use (&$s) { $s .= 'z'; }; $f(); $f(); return "[$s]" . $s . 'x'; }
echo by_ref_arg(), "\n";
function by_copy() { $s = 'a'; $f = function () use ($s) { $s .= 'z'; return $s . '!'; }; return $f() . $f() . $s; }
echo by_copy(), "\n";
function element_ref() { $s = 'a'; $l = [&$s, 'b']; $l[0] = 'c'; return $s . implode(',', $l); }
echo element_ref(), "\n";
function param_ref(&$p) { $p = 'one'; other(); return $p . '!'; }
function other() { $GLOBALS['g'] = 'two'; }
$g = 'zero'; echo param_ref($g), "\n";
function globl() { global $g; $g = 'three'; other(); return $g . '!'; }
echo globl(), "\n";
function stat1() { static $n = 'q'; $n = $n . 'w'; $x = 'k'; $n .= $x . $x; return $n . $x; }
echo stat1(), stat1(), "\n";
function loop() { $s = 'a'; $sep = '-'; for ($i = 0; $i < 3; $i++) { $s = $s . $sep . $i; $t = 'q' . $sep; } return $s . $t; }
echo loop(), "\n";
function branch($c) { $s = 'a'; if ($c) { $s = 'b'; } $k = 'k'; return $s . 'c' . $k . $s; }
echo branch(0), branch(1), "\n";
function back() { $n = 0; $s = 'x'; again: $r = $s . 'y'; $s = 'z'; if ($n++ < 1) goto again; return $r; }
echo back(), "\n";
function tries($t) { $s = 'a'; try { $s = 'b'; if ($t) throw new Exception('e'); $s = 'c'; } catch (Exception $e) { $s = $s . 'd'; } finally { $r = $s . 'f'; } return $r . $s; }
echo tries(0), tries(1), "\n";
function late($c) { $l = 'L'; if ($c) { return "{$l}one" . $l; } foreach ([1, 2] as $k => $v) { $o[] = "$l$k" . $l . $v; } return implode($l, $o); }
echo late(1), ' ', late(0), "\n";
function each_over() { $v = 'a'; foreach (['p', 'q'] as $v) { $r[] = $v . 'x' . $v; } return implode('', $r) . $v; }
echo each_over(), "\n";
function incr() { $i = 5; $a = 'n' . $i; $i++; $b = $a . $i; $i += 2; $s = 'x'; $s[0] = 'y'; return $b . $i . $s . 'z'; }
echo incr(), "\n";
function names() { $a = 'A'; $b = $a . 'b'; extract(['a' => 'E']); return $a . 'c' . $b; }
echo names(), "\n";
function byname($n) { $a = 'A'; $$n = 'V'; return $a . 'c'; }
echo byname('a'), byname('b'), "\n";
function defined_vars() { $a = 'A'; $b = $a . 'b'; return json_encode(get_defined_vars()) . json_encode(compact('a', 'b')); }
echo defined_vars(), "\n";
function gen() { $a = 'A'; $x = yield $a . 'b'; $b = $a . 'c'; yield $b . $x; }
$i = gen(); echo $i->current(), $i->send('S'), "\n";
function out_param() { $m = 'none'; preg_match('/b/', 'abc', $m); $x = 'x'; return $x . implode('', $m) . $x; }
echo out_param(), "\n";
function mixed_list($q) { $a = 'A'; return implode('|', [$a, $q, $a . 'b', 5, null, 1.5, true]) . implode(',', ['k' => $a, 'j' => 'J']); }
echo mixed_list('Q'), "\n";
function listed() { $a = 'A'; [$b, [, $a]] = ['B', ['C', 'D']]; return $a . '-' . $b . $a; }
echo listed(), "\n";
function undef() { $x = 'x'; return @"$x$y$x" . $x; }
echo undef(), "\n";
function un() { $x = 'x'; unset($x); return @($x . 'q') . 'r'; }
echo un(), "\n";
function match_it($c) { $x = 'x'; $y = match ($c) { 1 => $x . 'one', default => $x . 'other' }; return $c ? $y . $x : "$x$y"; }
echo match_it(1), match_it(0), "\n";
function handler_free() { $x = 'arr'; return "$x: " . implode(', ', [$x, 'b']) . ' ' . strlen($x . 'q'); }
echo handler_free(), "\n";
function glue_is_list() { $x = 'a'; try { return implode($x, 'b') . $x; } catch (TypeError $e) { return $e->getMessage(); } }
echo glue_is_list(), "\n";
class K { function __toString() { return 'K'; } function m() { $s = 'a'; $o = $s . $this . $s; $s = $this; return $o . $s . "b$s"; } }
echo (new K)->m(), "\n";
function dyn_ref() { $s = 'a'; $f = 'setit'; $f($s); $r = 'r'; return $s . $r . 'x'; }
function setit(&$x) { $x = 'set'; }
echo dyn_ref(), "\n";
function big() { $x = '9223372036854775807'; $n = -3; return $x . $n . "$n$n$n"; }
echo big(), "\n";
"#;

const EXPECTED: &str = r#"/[a-zA-Z7]+|(?:[a-zA-Z7]|A-Z|a-zx)?|(?=a-z,A-Z(?:[a-zA-Z7]|A-Z|a-zx),$,7)/u <q>
/[a-zA-Z7]+|(?:[a-zA-Z7]|A-Z|a-zx)?|(?=a-z,A-Z(?:[a-zA-Z7]|A-Z|a-zx),$,7)/u <r>
[azz]azzx
az!az!a
cc,b
two!
two!
qwkkkqwkkwkkk
a-0-1-2q-
ackabckb
zy
cfcbdfbd
LoneL L0L1LL1L2
pxpqxqq
n568yz
EcAb
VcAc
{"a":"A","b":"Ab"}{"a":"A","b":"Ab"}
AbAcS
xbx
A|Q|Ab|5||1.5|1A,J
D-BD
xxx
qr
xonexxxother
arr: arr, b 4
implode(): Argument #2 ($array) must be of type ?array, string given
aKaKbK
setrx
9223372036854775807-3-3-3-3
"#;

fn run(name: &str, options: &[&str]) -> String {
    let dir = std::env::temp_dir().join(format!("const-strings-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("t.php");
    std::fs::write(&path, SCRIPT).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .args(options)
        .arg(&path)
        .output()
        .expect("run the script");
    let _ = std::fs::remove_dir_all(&dir);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn constant_strings_with_and_without_the_optimizer() {
    assert_eq!(run("plain", &[]), EXPECTED);
    let cached = [
        "-d",
        "opcache.enable_cli=1",
        "-d",
        "opcache.file_update_protection=0",
    ];
    assert_eq!(run("cached", &cached), EXPECTED);
}
