// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Which empty array a function returns, as `debug_zval_dump()` shows it.
//! C has two: the one immutable empty array (`ZVAL_EMPTY_ARRAY`,
//! `RETURN_EMPTY_ARRAY`: "interned"), and a new array from `array_init()`
//! (a refcount, and "packed" once `zend_hash_real_init_packed()` gave it a
//! list block). Each function's C code chooses one.
//!
//! Expected: `/usr/bin/php8.5`, except the last two, where php-src master
//! returns the immutable empty array (`array_column()` of an empty array,
//! `array_map()` of several arrays that are all empty) and 8.5 a new list.

use std::process::Command;

const SCRIPT: &str = r#"<?php
class Plain {}
function none() { return func_get_args(); }
function mk(...$v) { return $v; }
$e = mk(); $l = mk(1, 2); $x = mk(1); unset($x[0]);
// "shared" is the one immutable empty array (`array(0) interned`); "new"
// a new array without its block, "packed" one with a list block.
function kind($r) { ob_start(); debug_zval_dump($r); $s = ob_get_clean();
    return str_contains($s, 'interned') ? 'shared' : (str_contains($s, 'packed') ? 'packed' : 'new'); }
$cases = [
 '(array)null' => fn() => (array)null,
 'array_fill(0, 0, 1)' => fn() => array_fill(0, 0, 1),
 'array_slice($l, 5)' => fn() => array_slice($l, 5),
 'array_keys($e)' => fn() => array_keys($e),
 'array_diff($e, $l)' => fn() => array_diff($e, $l),
 'array_filter($e)' => fn() => array_filter($e),
 'array_chunk($e, 1)' => fn() => array_chunk($e, 1),
 'array_combine($e, $e)' => fn() => array_combine($e, $e),
 'array_merge()' => fn() => array_merge(),
 'str_split("")' => fn() => str_split(''),
 'mb_str_split("")' => fn() => mb_str_split(''),
 'glob(no match)' => fn() => glob('/nonexistent-dir-xyz/*'),
 'SplFixedArray(0)->toArray()' => fn() => (new SplFixedArray(0))->toArray(),
 'func_get_args()' => fn() => none(),
 'getParameters()' => fn() => (new ReflectionFunction('none'))->getParameters(),
 'getInterfaceNames()' => fn() => (new ReflectionClass('Plain'))->getInterfaceNames(),
 'getTraitAliases()' => fn() => (new ReflectionClass('Plain'))->getTraitAliases(),
 'json_decode("[]", true)' => fn() => json_decode('[]', true),
 'unserialize("a:0:{}")' => fn() => unserialize('a:0:{}'),
 'get_object_vars(new Plain)' => fn() => get_object_vars(new Plain),
 'get_class_methods("Plain")' => fn() => get_class_methods('Plain'),
 'array_replace($x)' => fn() => array_replace($x),
 'array_flip($e)' => fn() => array_flip($e),
 'array_fill_keys($e, 1)' => fn() => array_fill_keys($e, 1),
 'array_reverse($e)' => fn() => array_reverse($e),
 'array_intersect($e, $l)' => fn() => array_intersect($e, $l),
 'array_diff_assoc($e, $l)' => fn() => array_diff_assoc($e, $l),
 'getopt("")' => fn() => getopt(''),
 'parse_str("")' => function () { parse_str('', $r); return $r; },
 'mb_parse_str("")' => function () { mb_parse_str('', $r); return $r; },
 'stream_context_get_options()' => fn() => stream_context_get_options(stream_context_create()),
 'date_parse()["errors"]' => fn() => date_parse('2020-01-01')['errors'],
 'ob_get_status()' => fn() => ob_get_status(),
 'headers_list()' => fn() => headers_list(),
 'ArrayObject([])->__serialize()[1]' => fn() => (new ArrayObject([]))->__serialize()[1],
 'array_merge($x)' => fn() => array_merge($x),
 'array_reverse($x)' => fn() => array_reverse($x),
 'array_column([[1]], 5)' => fn() => array_column([[1]], 5),
 'timezone_identifiers_list(XX)' => fn() => timezone_identifiers_list(DateTimeZone::PER_COUNTRY, 'XX'),
 'array_column($e, 0)' => fn() => array_column($e, 0),
 'array_map(null, $e, $e)' => fn() => array_map(null, $e, $e),
 '$_GET' => fn() => $_GET,
 '$_POST' => fn() => $_POST,
 '$_COOKIE' => fn() => $_COOKIE,
 '$_FILES' => fn() => $_FILES,
 '$_REQUEST' => fn() => $_REQUEST,
];
foreach ($cases as $k => $f) { echo $k, ': ', kind($f()), "\n"; }
"#;

const EXPECTED: &str = r#"(array)null: shared
array_fill(0, 0, 1): shared
array_slice($l, 5): shared
array_keys($e): shared
array_diff($e, $l): shared
array_filter($e): shared
array_chunk($e, 1): shared
array_combine($e, $e): shared
array_merge(): shared
str_split(""): shared
mb_str_split(""): shared
glob(no match): shared
SplFixedArray(0)->toArray(): shared
func_get_args(): shared
getParameters(): shared
getInterfaceNames(): shared
getTraitAliases(): shared
json_decode("[]", true): shared
unserialize("a:0:{}"): shared
get_object_vars(new Plain): new
get_class_methods("Plain"): new
array_replace($x): new
array_flip($e): new
array_fill_keys($e, 1): new
array_reverse($e): new
array_intersect($e, $l): new
array_diff_assoc($e, $l): new
getopt(""): new
parse_str(""): new
mb_parse_str(""): new
stream_context_get_options(): new
date_parse()["errors"]: new
ob_get_status(): new
headers_list(): new
ArrayObject([])->__serialize()[1]: new
array_merge($x): packed
array_reverse($x): packed
array_column([[1]], 5): packed
timezone_identifiers_list(XX): packed
array_column($e, 0): shared
array_map(null, $e, $e): shared
$_GET: new
$_POST: new
$_COOKIE: new
$_FILES: new
$_REQUEST: new
"#;

#[test]
fn functions_return_the_empty_array_c_returns() {
    let path = std::env::temp_dir().join(format!("empty-arrays-{}.php", std::process::id()));
    std::fs::write(&path, SCRIPT).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(&path)
        .output()
        .expect("run the script");
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        EXPECTED,
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
