// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A `foreach` over a generator whose body runs a `foreach` of its own over
//! an object: each loop keeps its own iteration while the other's code runs
//! (in C each `zend_object_iterator` lives in its loop's variable). Laravel's
//! `LazyCollection::flatten()` (a `yield from` of a generator that walks
//! another collection) lost every second element of a nested list.
//! Expected: `/usr/bin/php8.5 -n` (8.5.13).

use std::process::Command;

#[test]
fn a_foreach_inside_a_generator_keeps_its_own_iteration() {
    let code = r#"
function inner() { yield 2; yield 3; }
function vals($it) { foreach ($it as $k => $v) yield $k => $v; }
function f() { yield 1; yield from vals(inner()); yield 4; }
foreach (f() as $v) echo $v, ' ';
echo "\n";
function g() { foreach (new ArrayIterator([5, 6]) as $v) { foreach (inner() as $w) yield "$v$w"; } }
foreach (g() as $k => $v) echo "$k:$v ";
echo "\n";
class It implements IteratorAggregate { function getIterator(): Iterator { foreach ([7, 8] as $x) yield $x; } }
function h() { foreach (new It as $a) { foreach (new It as $b) yield "$a$b"; } }
foreach (h() as $v) echo $v, ' ';
echo "\n";
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run the CLI");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "1 2 3 4 \n0:52 1:53 2:62 3:63 \n77 78 87 88 \n"
    );
}
