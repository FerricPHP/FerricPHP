// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Partial function application (`f($a, ?)`, `f(?, b: ?)`, `f(1, ...)`):
//! the behaviour that php-src's `Zend/tests/partial_application` suite
//! leaves open. That covers the names the generated closure gives its
//! parameters and used variables, its parameter list, defaults and
//! references, the errors raised when it is created, its own name and its
//! `$this`/scope, and what a variadic placeholder forwards.
//!
//! PHP 8.5 has no partial application, so there is no binary to measure
//! against. Every expected output is derived from php-src master's C source
//! (commit cb90f9a2): Zend/zend_partial.c, the partial-application parts of
//! Zend/zend_compile.c, Zend/zend_vm_def.h, Zend/zend_execute.c,
//! Zend/zend_closures.c and Zend/zend_ast.c. Each test names the C function
//! that its expectations follow. Only the formatting of the output that is
//! not about partial application (reflection, `var_dump`, stack traces,
//! error texts) was checked with `/usr/bin/php8.5 -n`.
//!
//! The scripts run with `-n`, so opcache's optimizer does not run.
//! `CALLABLE_CONVERT_PARTIAL`'s `const_args` stays 0 and every bound
//! argument is a used variable of the closure; none is compiled into its
//! op_array as a constant.

use std::path::PathBuf;
use std::process::Command;

/// Runs `script` from `<tmpdir>/partial_application_<name>.php` with
/// `php -n` and compares its standard output with `expected`. The closure
/// name of a partial application made at the top level contains the
/// script's path, which the scripts replace with `FILE`.
fn check(name: &str, script: &str, expected: &str) {
    let path =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("partial_application_{name}.php"));
    std::fs::write(&path, script).expect("write script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(&path)
        .output()
        .expect("spawn php");
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        expected,
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "php exited with {}", out.status);
}

/// `zp_assign_names()` (zend_partial.c 186-277), and the order of the
/// closure's used variables (`zp_compile()` 825-892, `zp_bind()`).
/// A placeholder keeps its parameter's name. A placeholder past the last
/// declared parameter takes the variadic parameter's name plus the first
/// free number counting from 0. A bound argument takes its parameter's
/// name, or the variadic's, with the first free number counting from 2.
/// The extra named arguments are `$extra_named_params` and the closure
/// being applied is `$fn`, each numbered from 2 on a clash. The used
/// variables are `$fn` first, then the bound arguments in argument order,
/// then the extra named arguments.
#[test]
fn generated_names_avoid_every_clash() {
    check(
        "names",
        r###"<?php
function used(Closure $f): string {
    $r = new ReflectionFunction($f);
    $params = [];
    foreach ($r->getParameters() as $p) {
        $params[] = ($p->isVariadic() ? '...$' : '$') . $p->getName();
    }
    return 'params(' . implode(', ', $params) . ') used(' . implode(', ', array_keys($r->getClosureUsedVariables())) . ')';
}

// $fn and $fn2 are taken by a placeholder and a bound argument.
$cl = function ($fn, $fn2, $x) { return "$fn|$fn2|$x"; };
$p = $cl(?, 'B', ?);
echo used($p), ' => ', $p('A', 'C'), "\n";

// A bound argument named $fn keeps the name; the closure becomes $fn2.
$cl = function ($fn, $b) { return "$fn-$b"; };
$p = $cl('F', ?);
echo used($p), ' => ', $p('B'), "\n";
var_dump((new ReflectionFunction($p))->getClosureUsedVariables()['fn2'] === $cl);

// The extra named arguments come last.
$cl = function ($fn, ...$rest) { return json_encode([$fn, $rest]); };
$p = $cl(?, 5, k: 6);
echo used($p), ' => ', $p('A'), "\n";
function g($extra_named_params, ...$rest) { return json_encode([$extra_named_params, $rest]); }
$p = g(?, k: 1);
echo used($p), ' => ', $p('X'), "\n";

// Placeholders past the declared parameters skip the taken $b0.
function v($b0, ...$b) { return json_encode([$b0, $b]); }
$p = v(?, ?, ?);
echo used($p), ' => ', $p(1, 2, 3), "\n";
$p = v(?, ?, ...);
echo used($p), ' => ', $p(1, 2, 3, 4), "\n";

// Bound arguments are named after the placeholders, so they give way.
function w($args0, ...$args) { return json_encode([$args0, $args]); }
$p = w(1, ?);
echo used($p), ' => ', $p(9), "\n";
function r($a, ...$rest) { return json_encode([$a, $rest]); }
$p = r(1, 2, 3, ?);
echo used($p), ' => ', $p(4), "\n";
$p = r(1, 2, 3, ?, ...);
echo used($p), ' => ', $p(4, 5), "\n";
"###,
        r###"params($fn, $x) used(fn3, fn2) => A|B|C
params($b) used(fn2, fn) => F-B
bool(true)
params($fn) used(fn2, rest, extra_named_params) => ["A",{"0":5,"k":6}]
params($extra_named_params) used(extra_named_params2) => ["X",{"k":1}]
params($b0, $b1, $b2) used() => [1,[2,3]]
params($b0, $b1, ...$b) used() => [1,[2,3,4]]
params($args0) used(args02) => [1,[9]]
params($rest0) used(a, rest, rest2) => [1,[2,3,4]]
params($rest0, ...$rest) used(a, rest2, rest3) => [1,[2,3,4,5]]
"###,
    );
}

/// `zp_compile()` 748-808 and 835-866: positional placeholders first, then
/// named ones in the order written, then those `...` adds, in declaration
/// order. `zp_compute_num_required()` makes every parameter before the last
/// required one that `...` adds required. Only parameters after that take a
/// default, which `zp_get_param_default_value()` copies from the
/// function's `RECV_INIT`, or from an internal function's arg_info, where
/// a constant stays a constant expression. A placeholder past the declared
/// parameters is required; `...` on a variadic function adds the variadic
/// parameter (896-910).
#[test]
fn parameter_order_counts_and_copied_defaults() {
    check(
        "shape",
        r###"<?php
function shape(Closure $f): void {
    $r = new ReflectionFunction($f);
    echo $r->getNumberOfParameters(), ' params, ', $r->getNumberOfRequiredParameters(), ' required, ',
        $r->isVariadic() ? 'variadic' : 'not variadic', "\n";
    foreach ($r->getParameters() as $p) {
        echo '  #', $p->getPosition(), ' ', $p->isVariadic() ? '...$' : '$', $p->getName();
        if ($p->isDefaultValueAvailable()) {
            echo ' = ', var_export($p->getDefaultValue(), true);
        } elseif ($p->isOptional()) {
            echo ' (optional)';
        }
        echo "\n";
    }
}

function h($a, $b = 'B', $c = [1, 2], $d = null) { return json_encode(func_get_args()); }
$p = h(c: ?, ...);
shape($p);
echo $p(['C'], 'A'), "\n";

function o($a = 1, ...$r) { return json_encode(func_get_args()); }
shape(o(?, ?));
shape(o(?, ?, ...));

$n = number_format(?, ...);
shape($n);
echo $n(1234.5), ' ', $n(1234.5, 1, ',', '.'), "\n";

$s = str_pad(?, ?, ...);
$pad = (new ReflectionFunction($s))->getParameters()[3];
var_dump($pad->getName(), $pad->getDefaultValue(), $pad->isDefaultValueConstant(), $pad->getDefaultValueConstantName());
echo '[', $s('ab', 5), "]\n";
"###,
        r###"4 params, 2 required, not variadic
  #0 $c
  #1 $a
  #2 $b = 'B'
  #3 $d = NULL
["A","B",["C"],null]
2 params, 2 required, not variadic
  #0 $a
  #1 $r0
3 params, 2 required, variadic
  #0 $a
  #1 $r0
  #2 ...$r (optional)
4 params, 1 required, not variadic
  #0 $num
  #1 $decimals = 0
  #2 $decimal_separator = '.'
  #3 $thousands_separator = ','
1,235 1.234,5
string(8) "pad_type"
int(1)
bool(true)
string(13) "STR_PAD_RIGHT"
[ab   ]
"###,
    );
}

/// `zp_arg_must_be_sent_by_ref()` (zend_partial.c 457-467) as `zp_compile()`
/// uses it. A placeholder for a by-reference parameter is a by-reference
/// parameter (840-843, 900-902). A bound by-reference argument is a
/// `use (&$x)` variable (874-876) holding the caller's reference, so later
/// calls and later writes to the caller's variable see each other. A
/// function that returns by reference gives a closure that does (997).
#[test]
fn by_reference_bound_arguments_and_placeholders() {
    check(
        "references",
        r###"<?php
function inc(&$x, $by) { $x += $by; return $x; }

$n = 1;
$f = inc($n, ?);
$r = new ReflectionFunction($f);
var_dump($r->getParameters()[0]->isPassedByReference());
echo $f(2), ' ', $f(3), ' ', $n, "\n";
$n = 100;
echo $f(1), "\n";
var_dump($r->getClosureUsedVariables());

$g = inc(?, 10);
var_dump((new ReflectionFunction($g))->getParameters()[0]->isPassedByReference());
$m = 5;
echo $g($m), ' ', $m, "\n";

$push = array_push(?, ...);
$params = (new ReflectionFunction($push))->getParameters();
var_dump($params[0]->isPassedByReference(), $params[1]->isVariadic());
$list = [1];
echo $push($list, 2, 3), ' ', json_encode($list), "\n";

function &first(array &$arr) { return $arr[0]; }
var_dump((new ReflectionFunction(first(?)))->returnsReference());
"###,
        r###"bool(false)
3 6 6
101
array(1) {
  ["x"]=>
  &int(101)
}
bool(true)
15 15
bool(true)
bool(true)
3 [1,2,3]
bool(true)
"###,
    );
}

/// The errors thrown while the closure is being created. The count checks
/// are `zp_args_check()` (zend_partial.c 103-134): "exactly" whenever the
/// target has no optional parameter, even a variadic target
/// (`zp_args_underflow()` 81-82), and the name comes from
/// `get_function_or_method_name()`. A required parameter that a named
/// placeholder skips is `zp_compile_forwarding_call()` 541-548. A named
/// placeholder is `ZEND_SEND_PLACEHOLDER` → `zend_handle_named_arg()`
/// (zend_execute.c 5563-5624), with the variadic case caught by
/// `zp_args_check()` 108-117.
#[test]
fn creation_errors_name_the_target() {
    check(
        "errors",
        r###"<?php
function v($a, $b, ...$c) {}
function one($a, $b = 0) {}
class S { static function m($a, $b, $c = 1) {} }

$cases = [
    'variadic target, too few' => fn () => v(?),
    'internal target, too few' => fn () => str_pad(?),
    'static method, too few' => fn () => S::m(?),
    'required parameter skipped by a named placeholder' => fn () => S::m(c: ?),
    'named placeholder for a bound position' => fn () => one(1, a: ?),
    'named placeholder for an unknown parameter' => fn () => one(zz: ?),
    'named placeholder collected by the variadic' => fn () => v(1, 2, zz: ?),
];
foreach ($cases as $label => $make) {
    try {
        $make();
        echo $label, ": created\n";
    } catch (Throwable $e) {
        echo $label, ': ', $e::class, ': ', $e->getMessage(), "\n";
    }
}
"###,
        r###"variadic target, too few: ArgumentCountError: Partial application of v() expects exactly 2 arguments, 1 given
internal target, too few: ArgumentCountError: Partial application of str_pad() expects at least 2 arguments, 1 given
static method, too few: ArgumentCountError: Partial application of S::m() expects at least 2 arguments, 1 given
required parameter skipped by a named placeholder: ArgumentCountError: S::m(): Argument #1 ($a) not passed
named placeholder for a bound position: Error: Named parameter $a overwrites previous argument
named placeholder for an unknown parameter: Error: Unknown named parameter $zz
named placeholder collected by the variadic: Error: Cannot use named placeholder for unknown or variadic parameter $zz
"###,
    );
}

/// `zp_bind()` (zend_partial.c 1083-1135) checks each bound argument with
/// `zend_check_type_ex(..., current_frame = true, ...)`, which takes
/// strict_types from the frame that creates the closure. This script has
/// none, so the check coerces in place. The used variable holds the
/// coerced value, and a by-reference argument is coerced through the
/// reference, as a call would. A value that the target's variadic
/// parameter takes is checked against that parameter's type, and the error
/// names no parameter (`get_function_arg_name()` only knows the declared
/// ones).
#[test]
fn bound_arguments_are_type_checked_in_the_creating_scope() {
    check(
        "bound_types",
        r###"<?php
function t(int $i, $p) { return $i; }
function fl(float $x, $p) { return $x; }
function vi(int ...$n) { return json_encode($n); }
function tr(int &$x, $p) { return $x; }
function used(Closure $f): void {
    var_dump((new ReflectionFunction($f))->getClosureUsedVariables());
}

used(t("3", ?));
used(fl(5, ?));
$p = vi("7", ?);
used($p);
echo $p(8), "\n";
$s = "42";
$q = tr($s, ?);
var_dump($s);

foreach ([fn () => t("abc", ?), fn () => vi(1, "x", ?)] as $make) {
    try {
        $make();
    } catch (TypeError $e) {
        echo $e::class, ': ', $e->getMessage(), "\n";
    }
}
"###,
        r###"array(1) {
  ["i"]=>
  int(3)
}
array(1) {
  ["x"]=>
  float(5)
}
array(1) {
  ["n"]=>
  int(7)
}
[7,8]
int(42)
TypeError: t(): Argument #1 ($i) must be of type int, string given
TypeError: vi(): Argument #2 must be of type int, string given
"###,
    );
}

/// `zend_compile_partial_name()` (zend_compile.c 4168-4209) names the
/// closure after the op_array that compiles the expression. That gives
/// `Class::function()` in a method, with the trait's name for a trait method
/// whichever class uses it. In a closure it is that closure's own name,
/// without `()`. At the top level it is the file. The name is the
/// generated op_array's `function_name` (`zend_accel_compile_pfa()`,
/// ext/opcache/ZendAccelerator.c 2263). Line numbers matter here.
#[test]
fn names_follow_the_declaring_function() {
    check(
        "function_names",
        r###"<?php
namespace NS;

function g($a, $b) { return $a . $b; }
function name(\Closure $f): string { return str_replace(__FILE__, 'FILE', (new \ReflectionFunction($f))->getName()); }

function nf() { return g(?, 'f'); }
class K {
    function m() { return g(?, 'm'); }
    static function s() { return g(?, 's'); }
    function inClosure() { return (function () { return g(?, 'c'); })(); }
}
trait T { function tm() { return g(?, 't'); } }
class U { use T; }
function outer() {
    $c = function () {
        return g(?, 'o');
    };
    return $c();
}
function arrow() { $a = fn () => g(?, 'a'); return $a(); }

foreach ([nf(), (new K)->m(), K::s(), (new K)->inClosure(), (new U)->tm(), outer(), arrow(), g(?, 'top')] as $f) {
    echo name($f), ' => ', $f('x'), "\n";
}
"###,
        r###"{closure:pfa:NS\nf():7} => xf
{closure:pfa:NS\K::m():9} => xm
{closure:pfa:NS\K::s():10} => xs
{closure:pfa:{closure:NS\K::inClosure():11}:11} => xc
{closure:pfa:NS\T::tm():13} => xt
{closure:pfa:{closure:NS\outer():16}:17} => xo
{closure:pfa:{closure:NS\arrow():21}:21} => xa
{closure:pfa:FILE:23} => xtop
"###,
    );
}

/// A partial application inside a constant expression is named when the
/// expression is compiled (`zend_compile_const_expr_fcc()`, zend_compile.c
/// 12349), by the op_array active then. That is the file for a global or
/// class constant, and the function or method for a parameter default.
/// `zend_ast_evaluate_inner()` (zend_ast.c 1347-1381) passes that name to
/// `zend_partial_create()`.
#[test]
fn constant_expression_names_follow_the_declaring_site() {
    check(
        "constexpr_names",
        r###"<?php
function g($a, $b) { return $a . $b; }
function name(Closure $f): string { return str_replace(__FILE__, 'FILE', (new ReflectionFunction($f))->getName()); }
const K = g(?, 'k');
class C {
    const X = g(?, 'x');
    public static function m($f = g(?, 'm')) { return $f; }
}
function f($f = g(?, 'f')) { return $f; }

foreach ([K, C::X, C::m(), f()] as $pfa) {
    echo name($pfa), ' => ', $pfa('1'), "\n";
}
"###,
        r###"{closure:pfa:FILE:4} => 1k
{closure:pfa:FILE:6} => 1x
{closure:pfa:C::m():7} => 1m
{closure:pfa:f():9} => 1f
"###,
    );
}

/// The generated closure is a frame of its own. `zp_compile()` compiles
/// every node at the line that created it (733-734), in the creating file
/// (`zend_accel_compile_pfa()`, ZendAccelerator.c 2248). So the target's
/// frame shows the creating line. The closure's frame shows its name and
/// the class of its scope (`zend_partial_create()` 1175-1180), with `->`
/// when it has `$this`.
#[test]
fn stack_traces_show_the_generated_closure() {
    check(
        "traces",
        r###"<?php
namespace NS;

function target($a, $b) { throw new \Exception('boom'); }
function maker() { return target(?, 2); }
class Thrower {
    function boom($a, $b) { throw new \Exception('m'); }
    function pfa() { return $this->boom(?, 'b'); }
}

function trace(\Closure $f, $arg): void {
    try {
        $f($arg);
    } catch (\Exception $e) {
        echo str_replace(__FILE__, 'FILE', $e->getTraceAsString()), "\n";
    }
}
trace(maker(), 1);
trace((new Thrower)->pfa(), 'a');
"###,
        r###"#0 FILE(5): NS\target(1, 2)
#1 FILE(13): {closure:pfa:NS\maker():5}(1)
#2 FILE(18): NS\trace(Object(Closure), 1)
#3 {main}
#0 FILE(8): NS\Thrower->boom('a', 'b')
#1 FILE(13): NS\Thrower->{closure:pfa:NS\Thrower::pfa():8}('a')
#2 FILE(19): NS\trace(Object(Closure), 'a')
#3 {main}
"###,
    );
}

/// `zp_compile_forwarding_call()` (zend_partial.c 517-680) passes every
/// argument up to the last one given or added, as variables. A parameter
/// skipped by a named argument gets its default, passed explicitly
/// (541-563). With `...` and a non-variadic target, the body is
/// `if (func_num_args() <= n) f(...) else f(..., ...array_slice(func_get_args(), n))`
/// (`zp_compile()` 933-972), where n counts the closure's parameters. So
/// the extra arguments follow every bound one, wherever it was bound.
#[test]
fn variadic_placeholder_forwards_defaults_and_extra_arguments() {
    check(
        "forwarding",
        r###"<?php
function f($a, $b = 'B', $c = 'C') { return implode(',', func_get_args()); }

echo f(?)('x'), "\n";
echo f(1, c: ?)('x'), "\n";
echo f(?, ...)('x'), "\n";
echo f(1, ?, ...)('x', 'y', 'z', 'w'), "\n";
$k = f(c: 'K', ...);
echo $k('x'), "\n";
echo $k('x', 'y', 'z'), "\n";
"###,
        r###"x
1,B,x
x,B,C
1,x,y,z,w
x,B,K
x,y,K,z
"###,
    );
}

/// `zend_partial_create()` (zend_partial.c 1159-1186). The scope is the
/// declaring class of the method, so a private method stays callable from
/// outside. The called scope is the object's class or the class named in
/// the static call. `$this` is kept unless the target is static. The
/// closure is static when there is no `$this` and the target is not a
/// non-static closure (`zp_compile()` 1003-1005).
#[test]
fn this_scope_and_static_follow_the_target() {
    check(
        "this_scope",
        r###"<?php
class P {
    public function im($x) { return static::class . ":$x"; }
    public static function sm($x) { return static::class . ":$x"; }
    private function priv($x) { return "priv:$x"; }
    public function privPfa() { return $this->priv(?); }
    public function closure() { return function ($x) { return get_class($this) . ":$x"; }; }
}
class C extends P {}
function plain($x) { return "plain:$x"; }

function describe(string $label, Closure $f): void {
    $r = new ReflectionFunction($f);
    $bound = $r->getClosureThis();
    $scope = $r->getClosureScopeClass();
    $called = $r->getClosureCalledClass();
    echo $label, ': ', $r->isStatic() ? 'static' : 'non-static',
        ', this=', $bound ? $bound::class : 'none',
        ', scope=', $scope ? $scope->name : 'none',
        ', called=', $called ? $called->name : 'none',
        ' -> ', $f(1), "\n";
}

$c = new C;
describe('instance method', $c->im(?));
describe('static method', C::sm(?));
describe('function', plain(?));
describe('private method, created inside the class', $c->privPfa());
describe('bound closure', $c->closure()(?));
describe('static closure', (static fn ($x) => "static:$x")(?));
var_dump((new ReflectionFunction($c->im(?)))->getClosureThis() === $c);
"###,
        r###"instance method: non-static, this=C, scope=P, called=C -> C:1
static method: static, this=none, scope=P, called=C -> C:1
function: static, this=none, scope=none, called=none -> plain:1
private method, created inside the class: non-static, this=C, scope=P, called=C -> priv:1
bound closure: non-static, this=C, scope=P, called=C -> C:1
static closure: static, this=none, scope=none, called=none -> static:1
bool(true)
"###,
    );
}

/// `zp_type_to_ast()` (zend_partial.c 360-425) rebuilds each type as source
/// syntax, and the closure compiles it again: unions, nullable class types,
/// intersections, DNF types, `bool`, `false`, `callable`. The rebuilt type
/// prints as the original does. A `void` target is called without
/// `return` (666-672).
#[test]
fn parameter_and_return_types_are_copied() {
    check(
        "types",
        r###"<?php
interface I1 {}
interface I2 {}
function typed(int|string $a, ?Countable $b, I1&I2 $c, (I1&I2)|null $d, bool $e, ?int $f, int|false $g, callable $h, float|array|null $i): ?array { return null; }
function vv(int $x): void {}

$r = new ReflectionFunction(typed(?, ?, ?, ?, ?, ?, ?, ?, ?));
foreach ($r->getParameters() as $p) {
    echo $p->getName(), ': ', $p->getType(), "\n";
}
echo 'return: ', $r->getReturnType(), "\n";
$v = vv(?);
echo 'void: ', (new ReflectionFunction($v))->getReturnType(), "\n";
var_dump($v(1));
"###,
        r###"a: string|int
b: ?Countable
c: I1&I2
d: (I1&I2)|null
e: bool
f: ?int
g: int|false
h: callable
i: array|float|null
return: ?array
void: void
NULL
"###,
    );
}
