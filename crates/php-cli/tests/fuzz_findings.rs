// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Scripts `fuzz/engine.py` found to crash or to touch freed memory, shrunk.
//! A read of freed memory often goes unnoticed in a plain build: run them
//! under AddressSanitizer with `fuzz/engine.py check` too. Expected output:
//! PHP 8.5.12.

use std::process::Command;

fn run(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run the CLI");
    assert!(
        out.status.code().is_some_and(|c| c != 101),
        "{:?}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_constructor_call_abandoned_by_an_exception() {
    let code = r#"
$it = new RecursiveArrayIterator([]);
class M extends RecursiveIteratorIterator {}
foreach (['RecursiveIteratorIterator', 'M'] as $c) {
    try { new $c($it, Nope::X, RecursiveIteratorIterator::CATCH_GET_CHILD); } catch (Error $e) { echo $e->getMessage(), '|'; }
}
try { new M($it, Nope::X, 1); } catch (Error $e) { echo $e->getMessage(); }"#;
    assert_eq!(
        run(code),
        "Class \"Nope\" not found|Class \"Nope\" not found|Class \"Nope\" not found"
    );
}

#[test]
fn functions_of_one_name_keep_their_own_bodies() {
    // One nested in a function declared before the top-level one.
    let code = r#"
function f() { function test($q) { return "inner"; } }
function test($a) { $b = [$a]; $c = [$b]; $d = [$c]; $e = str_repeat("k", 20); $g = $e . "l"; return $g . count($d); }
echo test(1), test(2);"#;
    assert_eq!(run(code), "kkkkkkkkkkkkkkkkkkkkl1kkkkkkkkkkkkkkkkkkkkl1");
    let code = r#"
if (PHP_VERSION_ID > 1) { function c1($a) { return "first$a"; } } else { function c1($a, $b = 2) { return "second"; } }
if (PHP_VERSION_ID < 1) { function c2($a) { return "first"; } } else { function c2($a, $b = 2) { return "second$a$b"; } }
function o() { function c3() { return "in-o"; } }
function p() { function c3($z = 5) { return "in-p$z"; } }
echo c1(1), ' ', c2(1), ' '; p(); echo c3();"#;
    assert_eq!(run(code), "first1 second12 in-p5");
}

#[test]
fn endless_generator_recursion_throws() {
    // The generators must not use up the memory before the stack ends.
    let code = r#"
ini_set('memory_limit', '1G');
function gen() { $g = gen(); $g->current(); yield 1; }
try { gen()->current(); } catch (Error $e) { echo get_class($e), ' ', substr($e->getMessage(), 0, 26); }
function ok() { yield 7; } echo ' ', ok()->current();"#;
    assert_eq!(run(code), "Error Maximum call stack size of 7");
}

#[test]
fn an_array_replaced_through_a_reference_it_holds() {
    let code = r#"
$b["k1"]["k2"]["k3"] = &$b; $b["k1"]["k2"]["k3"] = null; var_dump($b);
$a[1] = &$a; $a[1] = "x"; var_dump($a);
$o = new stdClass; $o->l = []; $o->l['x']['y'] = &$o; $o->l['x']['y'] = 5; var_dump($o);"#;
    assert_eq!(run(code), "NULL\nstring(1) \"x\"\nint(5)\n");
}

#[test]
fn static_variables_of_evaluated_code() {
    let code = r#"
class V { public $n = 1; }
for ($i = 0; $i < 2; $i++) { eval('static $s = new V, $t = 4; $s->n++; $t++; echo $s->n, $t, " ";'); }
function g() { eval('static $u = new V; $u->n += 2; echo $u->n, " ";'); } g(); g();
function h() { function k() { eval(' static $k = array(10, 11, 12); echo $k[2], " ";'); } } h(); k(); k();
try { eval('static $d = new V(...[1], nope: strlen());'); } catch (Error $e) { echo get_class($e); }"#;
    assert_eq!(run(code), "25 25 3 3 12 12 ArgumentCountError");
}

/// A string offset of an array element or a property, the container freed,
/// overwritten or copied by the error handler or `__toString()` the
/// assignment runs. In the first the handler makes the array grow, where
/// PHP 8.5.12 reads freed memory and may crash; here the byte is written.
#[test]
fn a_string_offset_written_while_its_container_goes_away() {
    let code = r#"
$grow = function () { for ($i = 10; $i < 60; $i++) $GLOBALS['a'][$i] = 1; };
set_error_handler($grow); $a = ['abc']; $a[0][$u] = 'Z'; restore_error_handler();
echo $a[0], count($a);"#;
    assert_eq!(run(code), "Zbc51");
    let code = r#"
class T { public string $p = 'abc'; public $u = 'abc'; }
class Str { function __construct(public $h) {} function __toString() { ($this->h)(); return 'Q'; } }
function t($h) {
    global $a, $o, $c;
    foreach ([
        function () { global $a; return $a[0][$u] = 'Z'; },
        function () { global $a; return $a['k']['x'][1] = 'ZZ'; },
        function () { global $o; return $o->p[1.7] = 'Z'; },
        function () { global $o; return $o->u[1] = 'ZZ'; },
        function () use ($h) { global $a; return $a[0][1] = new Str($h); },
    ] as $f) {
        $a = ['abc', 'k' => ['x' => 'abcdefghijklmnop']]; $o = new T; $c = null;
        set_error_handler($h);
        $r = $f();
        restore_error_handler();
        echo json_encode([$r, $a, $o, $c]), "\n";
    }
    echo "\n";
}
t(function () { global $a, $o; $a = null; $o = null; });
t(function () { global $a, $o; $a[0] = 5; $a['k']['x'] = 'abc'; $o->p = 'xyz'; $o->u = 7; });
t(function () { global $a, $c; $c = $a; $a[0] .= '!'; });"#;
    assert_eq!(run(code), WRITTEN);
}

/// The copy a handler makes of the array is its own.
#[test]
fn an_array_copied_during_a_string_offset_write() {
    let code = r#"
set_error_handler(function () { global $a, $c; var_dump($a); $c = $a; $a[1] = 2; });
$a = ['abc', 1]; $a[0][1.5] = 'Z'; $a[0] = 'other'; echo $c[0], $a[0];"#;
    assert_eq!(
        run(code),
        r#"array(2) {
  [0]=>
  string(3) "abc"
  [1]=>
  int(1)
}
aZcother"#
    );
}

/// A call's result assigned by reference (`$a['k'] = &f()`, the notice, then
/// an assignment by value), the array changed, copied or freed by the
/// notice's error handler.
#[test]
fn a_result_assigned_by_reference_while_its_array_changes() {
    let code = r#"
class D { function __construct(public $n) {} function __destruct() { echo "~$this->n "; } }
function f() { return 'new'; }
function d() { return new D('result'); }
function t($h, $f) {
    global $a, $c; $a = ['k' => 'old', 'l' => ['m' => 1]]; $c = null; $GLOBALS['g'] = 'g';
    set_error_handler($h);
    try { $r = $f(); } catch (Exception $e) { $r = $e->getMessage(); }
    restore_error_handler();
    echo json_encode([$r, $a, $c]), "\n";
}
$set = function () { global $a; $a['k'] = 5; $a['l']['m'] = 6; };
$copy = function () { global $a, $c; $c = $a; $a['q'] = 1; $a['l']['q'] = 1; };
$throw = function () { global $a; $a = null; throw new Exception('T'); };
foreach ([$set, $copy, $throw] as $h) {
    t($h, function () { global $a; return $a['k'] = &f(); });
    t($h, function () { global $a; return $a['l']['m'] = &f(); });
    t($h, function () { global $a; return $a[] = &f(); });
    t($h, function () { global $a; $a['k'] = new D('element'); $a['k'] = &d(); $a = null; });
}
$g = 1; set_error_handler(function () { unset($GLOBALS['g']); }); $GLOBALS['g'] = &f(); echo $g;"#;
    assert_eq!(run(code), ASSIGNED);
}

/// The same with the element gone: the write is given up. PHP 8.5.12 writes
/// to freed memory there, and may crash.
#[test]
fn a_result_assigned_by_reference_to_an_element_that_goes_away() {
    let code = r#"
function f() { return 'new'; }
set_error_handler(function () { $GLOBALS['a'] = null; });
$a = ['k' => 'old', 'l' => ['m' => 1]]; $r = $a['k'] = &f(); echo json_encode([$a, $r]);
$a = ['k' => 'old', 'l' => ['m' => 1]]; $r = $a['l']['m'] = &f(); echo json_encode([$a, $r]);
set_error_handler(function () { unset($GLOBALS['a']['k']); });
$a = ['k' => 'old', 'l' => 1]; $a['k'] = &f(); echo json_encode($a);
set_error_handler(function () { for ($i = 0; $i < 50; $i++) $GLOBALS['a'][$i] = 1; });
$a = ['k' => 'old']; $a['k'] = &f(); echo $a['k'], count($a);"#;
    assert_eq!(run(code), r#"[null,"new"][null,"new"]{"l":1}new51"#);
}

/// No error handler, but an output callback that the warning's text runs.
#[test]
fn a_string_offset_written_while_an_output_callback_frees_its_array() {
    let code = r#"
$a = ['abc', 'k' => ['x' => 1]];
ob_start(function ($b) { $GLOBALS['a'] = null; return ''; }, 1);
$a[0][1.5] = 'Z'; ob_end_clean(); var_dump($a);"#;
    assert_eq!(run(code), "NULL\n");
}

/// The slot of `new`'s result holds what an op before left in it.
#[test]
fn a_new_object_of_a_class_that_does_not_exist() {
    let code = r#"
class A {}
class P {
    function one() { try { $r = new A; } catch (Throwable $e) {} }
    function three() { try { $r = new Missing; } catch (Throwable $e) { echo $e->getMessage(), "\n"; } }
}
$p = new P; for ($i = 0; $i < 3; $i++) { $p->one(); $p->three(); }
error_reporting(0);
foreach ([fn() => new $anon, fn() => new ("foo")] as $f) {
    try { $f(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
}"#;
    let missing = "Class \"Missing\" not found\n".repeat(3);
    let last = "Class name must be a valid object or a string\nClass \"foo\" not found\n";
    assert_eq!(run(code), missing + last);
}

/// An element of a `false` container fetched for writing: the handler of the
/// deprecation frees, keeps or replaces the array just made, or throws.
#[test]
fn an_element_of_false_whose_array_goes_away() {
    let code = r#"
$h = [
    function ($n, $m) { echo $m[0]; $GLOBALS['t'] = null; },
    function ($n, $m) { echo $m[0]; $GLOBALS['c'] = $GLOBALS['t']; },
    function ($n, $m) { echo $m[0]; },
    function ($n, $m) { echo $m[0]; throw new Exception($m[0]); },
];
$f = [
    function () { global $t; $t['f'][] = &$x; },
    function () { global $t; $t['f']['a']['b'] = 1; },
    function () { global $t; $t['f'][][] = 1; },
    function () { global $t; $t['f']['q'] = &$x; },
    function () { global $t; $r = &$t['f']['z']; $r = 2; },
    function () { $v = false; $v[] = &$x; echo json_encode($v); },
    function () { $v = false; $v['a']['b'] = 1; echo json_encode($v); },
    function () { global $t; $t['f']['a']['b'] .= 'x'; },
    function () { global $t; $t['f'][$u]['b'] = 1; },
];
foreach ($h as $handler) {
    foreach ($f as $i => $run) {
        $t = ['f' => false]; $c = null;
        set_error_handler($handler);
        try { $run(); } catch (Throwable $e) { echo $e->getMessage(); }
        restore_error_handler();
        echo $i, json_encode([$t, $c]), "\n";
    }
}"#;
    assert_eq!(run(code), OF_FALSE);
}

/// An undefined property incremented or assigned to with an operator, or one
/// assigned an undefined variable, whose object the warning's handler frees.
/// PHP 8.5.12 crashes on these.
#[test]
fn an_undefined_property_whose_object_goes_away() {
    let code = r#"
set_error_handler(function ($n, $m) { echo $m[0]; $GLOBALS['i'] = null; });
foreach ([
    fn() => ++$GLOBALS['i']->p->q,
    fn() => $GLOBALS['i']->p->q++,
    fn() => ++$GLOBALS['i']->q,
    fn() => $GLOBALS['i']->p->q .= 'x',
    function () { $GLOBALS['i']->p->q['z'] .= 'e'; },
    fn() => $GLOBALS['i']->p->q = $w,
    fn() => $GLOBALS['i']->p->{$w} = 1,
] as $f) { $i = new stdClass; $i->p = new stdClass; echo json_encode([$f(), $i]); }"#;
    assert_eq!(
        run(code),
        r#"U[1,null]U[null,null]U[1,null]U["x",null]UU[null,null]U[null,null]U[1,null]"#
    );
}

const OF_FALSE: &str = r#"ACannot assign by reference to an array dimension of an object0[null,null]
A1[null,null]
A2[null,null]
ACannot assign by reference to an array dimension of an object3[null,null]
A4[null,null]
A[null]5[null,null]
A{"a":{"b":1}}6[null,null]
AU7[null,null]
AU8[null,null]
A0[{"f":[null]},{"f":[null]}]
A1[{"f":{"a":{"b":1}}},{"f":{"a":{"b":1}}}]
A2[{"f":[[1]]},{"f":[[1]]}]
A3[{"f":{"q":null}},{"f":{"q":null}}]
A4[{"f":{"z":2}},{"f":{"z":2}}]
A[null]5[{"f":false},{"f":false}]
A{"a":{"b":1}}6[{"f":false},{"f":false}]
AUU7[{"f":{"a":{"b":"x"}}},{"f":{"a":{"b":"x"}}}]
AUU8[{"f":{"":{"b":1}}},{"f":{"":{"b":1}}}]
A0[{"f":[null]},null]
A1[{"f":{"a":{"b":1}}},null]
A2[{"f":[[1]]},null]
A3[{"f":{"q":null}},null]
A4[{"f":{"z":2}},null]
A[null]5[{"f":false},null]
A{"a":{"b":1}}6[{"f":false},null]
AUU7[{"f":{"a":{"b":"x"}}},null]
AUU8[{"f":{"":{"b":1}}},null]
AA0[{"f":[null]},null]
AA1[{"f":{"a":null}},null]
AA2[{"f":[null]},null]
AA3[{"f":{"q":null}},null]
AA4[{"f":{"z":null}},null]
AA5[{"f":false},null]
AA6[{"f":false},null]
AA7[{"f":[]},null]
AA8[{"f":[]},null]
"#;

const ASSIGNED: &str = r#"["new",{"k":"new","l":{"m":6}},null]
["new",{"k":5,"l":{"m":"new"}},null]
["new",{"k":5,"l":{"m":6},"0":"new"},null]
~element ~result [null,null,null]
["new",{"k":"old","l":{"m":1,"q":1},"q":1},{"k":"new","l":{"m":1}}]
["new",{"k":"old","l":{"m":1,"q":1},"q":1},{"k":"old","l":{"m":"new"}}]
["new",{"k":"old","l":{"m":1,"q":1},"0":null,"q":1},{"k":"old","l":{"m":1},"0":"new"}]
~element [null,null,{"k":{"n":"result"},"l":{"m":1}}]
~result ["T",null,null]
["T",null,null]
["T",null,null]
~element ~result ["T",null,null]
new"#;

const WRITTEN: &str = r#"[null,null,null,null]
[null,null,null,null]
[null,null,null,null]
[null,null,null,null]
[null,null,null,null]

[null,{"0":5,"k":{"x":"abc"}},{"p":"xyz","u":7},null]
[null,{"0":5,"k":{"x":"abc"}},{"p":"xyz","u":7},null]
[null,{"0":5,"k":{"x":"abc"}},{"p":"xyz","u":7},null]
[null,{"0":5,"k":{"x":"abc"}},{"p":"xyz","u":7},null]
[null,{"0":5,"k":{"x":"abc"}},{"p":"xyz","u":7},null]

[null,{"0":"abc!!","k":{"x":"abcdefghijklmnop"}},{"p":"abc","u":"abc"},{"0":"abc!","k":{"x":"abcdefghijklmnop"}}]
["Z",{"0":"abc!","k":{"x":"aZcdefghijklmnop"}},{"p":"abc","u":"abc"},{"0":"abc","k":{"x":"aZcdefghijklmnop"}}]
["Z",{"0":"abc!","k":{"x":"abcdefghijklmnop"}},{"p":"aZc","u":"abc"},{"0":"abc","k":{"x":"abcdefghijklmnop"}}]
["Z",{"0":"abc!","k":{"x":"abcdefghijklmnop"}},{"p":"abc","u":"aZc"},{"0":"abc","k":{"x":"abcdefghijklmnop"}}]
["Q",{"0":"abc!","k":{"x":"abcdefghijklmnop"}},{"p":"abc","u":"abc"},{"0":"aQc","k":{"x":"abcdefghijklmnop"}}]

"#;
