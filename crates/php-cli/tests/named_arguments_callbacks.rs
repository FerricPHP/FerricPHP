// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Named arguments that end at an internal function's variadic parameter or
//! at a callback (ref: `Z_PARAM_VARIADIC` in `Zend/zend_API.h`,
//! `zend_create_closure_from_callable`, `spl_iterator_apply`). Expected
//! output: PHP 8.5, with the message `zend_unexpected_extra_named_error` has
//! in php-src's master.

use std::process::Command;

fn run(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code.strip_prefix("<?php").expect("a script")])
        .output()
        .expect("run the CLI");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn shutdown_functions_take_no_named_arguments() {
    assert_eq!(run(SHUTDOWN), SHUTDOWN_EXPECTED);
}

#[test]
fn functions_with_a_variadic_parameter() {
    assert_eq!(run(OTHERS), OTHERS_EXPECTED);
}

/// The parameters before the variadic one are looked at before the names.
#[test]
fn the_first_mistake_is_reported() {
    assert_eq!(run(ORDER), ORDER_EXPECTED);
}

/// What each function reports of too few arguments, a name and a wrong type.
#[test]
fn counts_names_and_types_in_order() {
    assert_eq!(run(TABLE), TABLE_EXPECTED);
}

/// Reflection and a fiber bind names as a call does.
#[test]
fn names_are_bound_alike() {
    assert_eq!(run(BINDING), BINDING_EXPECTED);
}

const SHUTDOWN: &str = r#"<?php
function f(...$a) { echo json_encode($a), "\n"; }
$t = function (callable $f) { try { $f(); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } };
$t(fn() => register_shutdown_function('f', a: 1));
$t(fn() => register_shutdown_function('f', 1, b: 2));
$t(fn() => register_shutdown_function(callback: 'f', a: 1));
$t(fn() => register_shutdown_function(callback: 'f'));
$t(fn() => register_shutdown_function('f', ...['a' => 1]));
$t(fn() => call_user_func_array('register_shutdown_function', ['f', 'a' => 1]));
$t(fn() => register_shutdown_function('nofunction', a: 1));
$t(fn() => register_shutdown_function('f', 5));
echo "end\n";
"#;

const SHUTDOWN_EXPECTED: &str = r#"ArgumentCountError: Internal function register_shutdown_function() does not accept named variadic arguments
ArgumentCountError: Internal function register_shutdown_function() does not accept named variadic arguments
ArgumentCountError: Internal function register_shutdown_function() does not accept named variadic arguments
ArgumentCountError: Internal function register_shutdown_function() does not accept named variadic arguments
ArgumentCountError: Internal function register_shutdown_function() does not accept named variadic arguments
ArgumentCountError: Internal function register_shutdown_function() does not accept named variadic arguments
end
[]
[5]
"#;

const OTHERS: &str = r#"<?php
$t = function (string $n, callable $f) { echo $n, ': '; try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } };
function f(...$a) { return json_encode($a); }
$t('tick', fn() => register_tick_function('f', a: 1));
$t('forward', fn() => forward_static_call('f', a: 1));
$t('forward pos', fn() => forward_static_call('f', 1));
class A { static function s(...$a) { return static::class . json_encode($a); } static function t() { return forward_static_call('A::s', 1, b: 2); } static function u() { return forward_static_call('A::s', 1, 2); } static function v() { return forward_static_call_array('A::s', [1, 'b' => 2]); } } class B extends A { static function w() { return forward_static_call(['A', 's'], a: 1); } }
$t('scope named', fn() => A::t()); $t('scope', fn() => A::u()); $t('scope array', fn() => B::v()); $t('sub', fn() => B::w());
$t('sprintf', fn() => sprintf('%s', a: 1)); $t('printf', fn() => printf('%s', 1, a: 1)); $t('max', fn() => max(1, a: 2)); $t('compact', fn() => compact('a', b: 'c')); $t('pack', fn() => pack('C', x: 1));
$t('array_merge', fn() => array_merge([1], a: [2])); $t('array_push', function () { $a = []; return array_push($a, x: 1); }); $t('unshift', function () { $a = []; return array_unshift($a, x: 1); }); $t('array_map', fn() => array_map('f', [1], a: [2])); $t('multisort', function () { $a = [1]; return array_multisort($a, x: 1); });
$t('var_dump', fn() => var_dump(1, a: 2)); $t('debug_zval', fn() => debug_zval_refcount(a: 2)); $t('isset', fn() => array_diff([1], x: [1])); $t('intersect', fn() => array_intersect_key([1], x: [1])); $t('setlocale', fn() => setlocale(LC_ALL, 'C', x: 'C')); $t('stream_filter', fn() => min([1], x: 1)); $t('replace', fn() => array_replace([1], x: [1])); $t('udiff', fn() => array_udiff([1], [1], x: 'strcmp')); $t('fscanf', fn() => fprintf(STDOUT, '%d', x: 1));
"#;

const OTHERS_EXPECTED: &str = r#"tick: ArgumentCountError: Internal function register_tick_function() does not accept named variadic arguments
forward: ArgumentCountError: Internal function forward_static_call() does not accept named variadic arguments
forward pos: Error: Cannot call forward_static_call() when no class scope is active
scope named: ArgumentCountError: Internal function forward_static_call() does not accept named variadic arguments
scope: string(6) "A[1,2]"
scope array: string(14) "B{"0":1,"b":2}"
sub: ArgumentCountError: Internal function forward_static_call() does not accept named variadic arguments
sprintf: ArgumentCountError: Internal function sprintf() does not accept named variadic arguments
printf: ArgumentCountError: Internal function printf() does not accept named variadic arguments
max: ArgumentCountError: Internal function max() does not accept named variadic arguments
compact: ArgumentCountError: Internal function compact() does not accept named variadic arguments
pack: ArgumentCountError: Internal function pack() does not accept named variadic arguments
array_merge: ArgumentCountError: Internal function array_merge() does not accept named variadic arguments
array_push: ArgumentCountError: Internal function array_push() does not accept named variadic arguments
unshift: ArgumentCountError: Internal function array_unshift() does not accept named variadic arguments
array_map: ArgumentCountError: Internal function array_map() does not accept named variadic arguments
multisort: ArgumentCountError: Internal function array_multisort() does not accept named variadic arguments
var_dump: ArgumentCountError: Internal function var_dump() does not accept named variadic arguments
debug_zval: Error: Call to undefined function debug_zval_refcount()
isset: ArgumentCountError: Internal function array_diff() does not accept named variadic arguments
intersect: ArgumentCountError: Internal function array_intersect_key() does not accept named variadic arguments
setlocale: ArgumentCountError: Internal function setlocale() does not accept named variadic arguments
stream_filter: ArgumentCountError: Internal function min() does not accept named variadic arguments
replace: ArgumentCountError: Internal function array_replace() does not accept named variadic arguments
udiff: ArgumentCountError: Internal function array_udiff() does not accept named variadic arguments
fscanf: ArgumentCountError: Internal function fprintf() does not accept named variadic arguments
"#;

const ORDER: &str = r#"<?php
// Which of two mistakes is reported: the parameters before the variadic one are looked at first, or the names.
$t = function (string $n, callable $f) { echo $n, ': '; try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } };
$t('max', fn() => max('a', a: 2)); $t('push', function () { $a = 5; return array_push($a, x: 1); }); $t('unshift', function () { $a = null; return array_unshift($a, x: 1); });
$t('diff', fn() => array_diff(1, x: [1])); $t('diff none', fn() => array_diff(x: [1])); $t('merge', fn() => array_merge(1, x: 2)); $t('map', fn() => array_map('missing', [1], x: 1)); $t('map array', fn() => array_map(null, 1, x: 1));
$t('sprintf', fn() => sprintf([], x: 1)); $t('sprintf none', fn() => sprintf(x: 1)); $t('fprintf', fn() => fprintf(1, '%s', x: 1)); $t('fprintf format', fn() => fprintf(STDOUT, [], x: 1)); $t('printf int', fn() => printf(5, x: 1));
$t('sscanf', fn() => sscanf([], '%d', x: 1)); $t('pack', fn() => pack([], x: 1)); $t('compact', fn() => compact(x: 1)); $t('min', fn() => min(x: 1)); $t('setlocale', fn() => setlocale('a', 'C', x: 1));
$t('shutdown', fn() => register_shutdown_function('missing', x: 1)); $t('shutdown none', fn() => register_shutdown_function(x: 1)); $t('tick', fn() => register_tick_function(x: 1)); $t('forward', fn() => forward_static_call('missing', x: 1));
$t('call_user_func', fn() => call_user_func('missing', x: 1)); $t('named and skipped', fn() => sprintf(values: 1, format: '%s')); $t('dynamic', fn() => ('sprintf')('%s', x: 1)); $t('spread', fn() => sprintf('%s', ...['x' => 1])); $t('array_walk', fn() => call_user_func('sprintf', '%s', x: 1));
$t('through closure', fn() => sprintf(...)('%s', x: 1)); $t('through invoke', fn() => sprintf(...)->__invoke('%s', x: 1)); $t('through call', fn() => call_user_func_array('max', [1, 'x' => 2]));
"#;

const ORDER_EXPECTED: &str = r#"max: ArgumentCountError: Internal function max() does not accept named variadic arguments
push: TypeError: array_push(): Argument #1 ($array) must be of type array, int given
unshift: TypeError: array_unshift(): Argument #1 ($array) must be of type array, null given
diff: ArgumentCountError: Internal function array_diff() does not accept named variadic arguments
diff none: ArgumentCountError: array_diff() expects at least 1 argument, 0 given
merge: ArgumentCountError: Internal function array_merge() does not accept named variadic arguments
map: TypeError: array_map(): Argument #1 ($callback) must be a valid callback or null, function "missing" not found or invalid function name
map array: ArgumentCountError: Internal function array_map() does not accept named variadic arguments
sprintf: TypeError: sprintf(): Argument #1 ($format) must be of type string, array given
sprintf none: ArgumentCountError: sprintf() expects at least 1 argument, 0 given
fprintf: TypeError: fprintf(): Argument #1 ($stream) must be of type resource, int given
fprintf format: TypeError: fprintf(): Argument #2 ($format) must be of type string, array given
printf int: ArgumentCountError: Internal function printf() does not accept named variadic arguments
sscanf: Error: sscanf(): Argument #3 could not be passed by reference
pack: TypeError: pack(): Argument #1 ($format) must be of type string, array given
compact: ArgumentCountError: compact() expects at least 1 argument, 0 given
min: ArgumentCountError: min() expects at least 1 argument, 0 given
setlocale: TypeError: setlocale(): Argument #1 ($category) must be of type int, string given
shutdown: ArgumentCountError: Internal function register_shutdown_function() does not accept named variadic arguments
shutdown none: ArgumentCountError: Internal function register_shutdown_function() does not accept named variadic arguments
tick: ArgumentCountError: Internal function register_tick_function() does not accept named variadic arguments
forward: TypeError: forward_static_call(): Argument #1 ($callback) must be a valid callback, function "missing" not found or invalid function name
call_user_func: TypeError: call_user_func(): Argument #1 ($callback) must be a valid callback, function "missing" not found or invalid function name
named and skipped: ArgumentCountError: Internal function sprintf() does not accept named variadic arguments
dynamic: ArgumentCountError: Internal function sprintf() does not accept named variadic arguments
spread: ArgumentCountError: Internal function sprintf() does not accept named variadic arguments
array_walk: ArgumentCountError: Internal function sprintf() does not accept named variadic arguments
through closure: ArgumentCountError: Internal function sprintf() does not accept named variadic arguments
through invoke: ArgumentCountError: Internal function sprintf() does not accept named variadic arguments
through call: ArgumentCountError: Internal function max() does not accept named variadic arguments
"#;

const TABLE: &str = r#"<?php
$short = function (string $f, string $m) {
    $m = str_replace("$f()", 'F', $m);
    if (preg_match('/named (variadic arguments|parameters)$/', $m)) return 'names';
    if (preg_match('/expects at least/', $m)) return 'count';
    if (preg_match('/^F: Argument #(\d+) .* must be/', $m, $n)) return "type $n[1]";
    return $m;
};
foreach (['array_diff', 'array_diff_key', 'array_diff_assoc', 'array_intersect', 'array_intersect_key', 'array_intersect_assoc', 'array_udiff', 'array_udiff_assoc', 'array_udiff_uassoc', 'array_diff_ukey', 'array_diff_uassoc', 'array_uintersect', 'array_uintersect_assoc', 'array_uintersect_uassoc', 'array_intersect_ukey', 'array_intersect_uassoc', 'array_merge', 'array_merge_recursive', 'array_replace', 'array_replace_recursive', 'array_multisort', 'array_push', 'array_unshift', 'max', 'min', 'compact', 'pack', 'var_dump', 'setlocale', 'register_shutdown_function', 'register_tick_function', 'forward_static_call', 'sprintf', 'printf', 'fprintf', 'array_map'] as $f) {
    $r = [];
    foreach ([[], [1], [1, 2], [[1], [2]], [[1], [2], 'strcmp'], ['strcmp']] as $a) {
        $a['x'] = 1;
        try { @$f(...$a); $r[] = 'ran'; } catch (Error $e) { $r[] = $short($f, $e->getMessage()); }
    }
    echo $f, ': ', implode(', ', $r), "\n";
}
"#;

const TABLE_EXPECTED: &str = r#"array_diff: count, names, names, names, names, names
array_diff_key: names, names, names, names, names, names
array_diff_assoc: names, names, names, names, names, names
array_intersect: names, names, names, names, names, names
array_intersect_key: names, names, names, names, names, names
array_intersect_assoc: names, names, names, names, names, names
array_udiff: names, names, names, names, names, names
array_udiff_assoc: names, names, names, names, names, names
array_udiff_uassoc: names, names, names, names, names, names
array_diff_ukey: names, names, names, names, names, names
array_diff_uassoc: names, names, names, names, names, names
array_uintersect: names, names, names, names, names, names
array_uintersect_assoc: names, names, names, names, names, names
array_uintersect_uassoc: names, names, names, names, names, names
array_intersect_ukey: names, names, names, names, names, names
array_intersect_uassoc: names, names, names, names, names, names
array_merge: names, names, names, names, names, names
array_merge_recursive: names, names, names, names, names, names
array_replace: count, names, names, names, names, names
array_replace_recursive: count, names, names, names, names, names
array_multisort: count, names, names, names, names, names
array_push: count, type 1, type 1, names, names, type 1
array_unshift: count, type 1, type 1, names, names, type 1
max: count, names, names, names, names, names
min: count, names, names, names, names, names
compact: count, names, names, names, names, names
pack: count, names, names, type 1, type 1, names
var_dump: count, names, names, names, names, names
setlocale: count, count, names, type 1, type 1, count
register_shutdown_function: names, names, names, names, names, names
register_tick_function: names, names, names, names, names, names
forward_static_call: count, type 1, type 1, type 1, type 1, names
sprintf: count, names, names, type 1, type 1, names
printf: count, names, names, type 1, type 1, names
fprintf: count, count, type 1, type 1, type 1, count
array_map: count, count, type 1, type 1, type 1, count
"#;

const BINDING: &str = r#"<?php
class C {
    public function __call($n, $a) { return $n . json_encode($a); }
    public static function __callStatic($n, $a) { return $n . json_encode($a); }
}
$o = new C;
foreach ([$o->x(...), C::y(...)] as $c) {
    $r = new ReflectionFunction($c);
    echo $r->invoke(a: 1), ' ', $r->invoke(1, b: 2), ' ', $r->invokeArgs(['a' => 1]), "\n";
}
foreach ([fn($a, $b = 5) => "$a $b", 'str_repeat'] as $c) {
    $r = new ReflectionFunction($c);
    foreach ([['b' => 2, 'a' => 1], [1, 'a' => 2], ['A' => 1], ['times' => 2, 'string' => 'x']] as $args) {
        foreach ([fn() => $r->invoke(...$args), fn() => $c(...$args), function () use ($c, $args) { $f = new Fiber($c); $f->start(...$args); return $f->getReturn(); }] as $call) {
            try { echo $call(), '; '; } catch (Error $e) { echo $e->getMessage(), '; '; }
        }
        echo "\n";
    }
}
"#;

const BINDING_EXPECTED: &str = r#"x{"a":1} x{"0":1,"b":2} x{"a":1}
y{"a":1} y{"0":1,"b":2} y{"a":1}
1 2; 1 2; 1 2; 
Named parameter $a overwrites previous argument; Named parameter $a overwrites previous argument; Named parameter $a overwrites previous argument; 
Unknown named parameter $A, the parameter $a differs only in case; Unknown named parameter $A, the parameter $a differs only in case; Unknown named parameter $A, the parameter $a differs only in case; 
Unknown named parameter $times; Unknown named parameter $times; Unknown named parameter $times; 
Unknown named parameter $b; Unknown named parameter $b; Unknown named parameter $b; 
Unknown named parameter $a; Unknown named parameter $a; Unknown named parameter $a; 
Unknown named parameter $A; Unknown named parameter $A; Unknown named parameter $A; 
xx; xx; xx; 
"#;
