// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `array_key_exists($name, $GLOBALS)`, which does not copy the whole
//! symbol table for the one entry it asks for, by its op and as a call;
//! other uses of `$GLOBALS` see all of it. Expected output from
//! `php8.5 -n`.

use std::process::Command;

const SCRIPT: &str = r#"<?php
namespace {
$set = 1; $null = null; $ref = &$set; ${'12'} = 'numeric'; $gone = 1; unset($gone); $obj = new stdClass;
function direct($n) { return array_key_exists($n, $GLOBALS); }
function show(...$a) { foreach ($a as $v) { echo $v === true ? 'y' : ($v === false ? 'n' : $v); } echo "\n"; }
}
namespace N {
function called($n) { return array_key_exists($n, $GLOBALS); }
function pre($p, $n) { return isset($GLOBALS[$p . $n]) || array_key_exists($p . $n, $GLOBALS); }
function named($n) { return array_key_exists(array: $GLOBALS, key: $n); }
function other($n) { return in_array($n, $GLOBALS, true); }
}
namespace {
foreach (['set', 'null', 'ref', '12', 12, '012', 'gone', 'none', 'GLOBALS', '', 1.0, true, '_GET'] as $n) {
    show(direct($n), N\called($n), N\named($n), N\pre('', $n));
}
show(array_key_exists('null', $GLOBALS), array_key_exists('nil', $GLOBALS), array_key_exists(12, $GLOBALS), array_key_exists('12', $GLOBALS));
show(N\other(null), count($GLOBALS) > 10);
set_error_handler(function ($no, $m) { echo $m, "\n"; return true; });
foreach (['direct', 'N\called'] as $f) { try { $f([]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
function undef() { return array_key_exists($u, $GLOBALS); }
show(undef());
$fn = 'array_key_exists'; show($fn('null', $GLOBALS), $fn('nil', $GLOBALS));
eval('namespace M; function array_key_exists($k, $a) { return count($a) > 5; } \show(array_key_exists("nil", $GLOBALS));');
function loc() { $loc = 1; return [array_key_exists('loc', $GLOBALS), array_key_exists('obj', $GLOBALS)]; }
show(...loc());
}
"#;

const EXPECTED: &str = r#"yyyy
yyyy
yyyy
yyyy
yyyy
nnnn
nnnn
nnnn
nnnn
nnnn
nnnn
nnnn
yyyy
ynyy
yy
Cannot access offset of type array on array
array_key_exists(): Argument #1 ($key) must be a valid array offset type
Undefined variable $u
n
yn
y
ny
"#;

#[test]
fn a_key_of_globals_is_asked_as_of_a_copy() {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", SCRIPT.trim_start_matches("<?php")])
        .output()
        .expect("run php");
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
}

/// `$GLOBALS` sent second to a call that is no internal function's: a
/// static method called with `->`, a constructor, a static call, a
/// callable array or string, a `__call` trampoline called with `->` or
/// dynamically. The call frame's function was read as an internal
/// function's to see whether it is `array_key_exists`; a prepared call's
/// or a trampoline's record segfaulted (WordPress's
/// `$this->assertArrayHasKey('link', $GLOBALS)`). Expected: `php8.5 -n`.
#[test]
fn globals_sent_second_to_a_method_call() {
    const CALLS: &str = r#"
namespace N;
class A {
    public static function has($key, $array) { return \array_key_exists($key, $array) ? 'y' : 'n'; }
    public function __call($name, $args) { return \array_key_exists($args[0], $args[1]) ? 'Y' : 'N'; }
    public function t() {
        return $this->has('link', $GLOBALS) . $this->has('nope', $GLOBALS)
            . static::has('link', $GLOBALS) . $this->magic('link', $GLOBALS) . $this->magic('nope', $GLOBALS);
    }
}
class B { public $r; public function __construct($k, $a) { $this->r = \array_key_exists($k, $a) ? 'y' : 'n'; } }
$link = 1;
$f = 'array_key_exists';
echo (new A)->t(), ' ', (new B('link', $GLOBALS))->r, (new B('nope', $GLOBALS))->r, A::has('link', $GLOBALS),
    [new A, 'has']('link', $GLOBALS), 'N\A::has'('link', $GLOBALS), [new A, 'magic']('link', $GLOBALS),
    [new A, 'magic']('nope', $GLOBALS), ' ', array_key_exists('link', $GLOBALS) ? 'y' : 'n',
    array_key_exists('nope', $GLOBALS) ? 'y' : 'n', $f('link', $GLOBALS) ? 'y' : 'n',
    \array_key_exists('link', $GLOBALS) ? 'y' : 'n', "\n";
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", CALLS])
        .output()
        .expect("run php");
    assert!(out.status.success(), "status {:?}", out.status);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ynyYN ynyyyYN ynyy\n");
}
