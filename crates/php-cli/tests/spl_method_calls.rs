// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! SPL method calls through the one handler of `php-ext-spl`: the
//! function name an argument error shows for every heap and priority
//! queue method, for `ArrayObject`, `ArrayIterator` and
//! `RecursiveArrayIterator` (the declaring class's) and for a sample of
//! the other classes; arguments handed on as they were passed (a copy is
//! the caller's no more) and collected when named arguments skip a
//! parameter; the methods the handler treats apart (the sort methods,
//! `SplFixedArray::offsetGet()`/`getIterator()`, the constructors of
//! `IteratorIterator` and the callback filters, `unserialize()`);
//! subclasses that override a method and call the parent's; one call site
//! calling different methods.
//! `quick.php`: the calls and array accesses the object's state answers
//! alone (`php_spl::QuickCall`, the state-only stores and `isset`/`empty`)
//! for every kind of key and value, next to each case that has to take
//! the handler: references, wrapped objects, subclasses with methods of
//! their own, stores during a sort, heaps whose keys are not integers or
//! whose `compare()` throws, what a replaced or popped object's
//! destructor prints and when.
//! `foreach.php`: `foreach` over the SPL containers, whose steps the
//! iterator's state answers alone (`php_spl::ObjectIterator::quick_fetch`,
//! `SplObjectStorage`'s walk without its method calls): by value, with
//! keys and by reference, writes and replaced storage during a loop,
//! nested loops, loops left early and walked again, subclasses with
//! iterator methods of their own, delete mode, heaps, what a destructor
//! prints and when, loop variables that are no plain variable.
//! Expected: `/usr/bin/php8.5 -n`.

use std::path::Path;
use std::process::Command;

fn run(script: &str, jit: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/spl_method_calls");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .arg(dir.join(script))
        .env("BUZZS_JIT", jit)
        .current_dir(&dir)
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

#[test]
fn spl_method_calls_answer_as_c_does() {
    let expected = include_str!("spl_method_calls/main.out");
    for jit in ["1", "0"] {
        let shown = run("main.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}

#[test]
fn spl_state_only_calls_answer_as_c_does() {
    let expected = include_str!("spl_method_calls/quick.out");
    for jit in ["1", "0"] {
        let shown = run("quick.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}

#[test]
fn spl_foreach_answers_as_c_does() {
    let expected = include_str!("spl_method_calls/foreach.out");
    for jit in ["1", "0"] {
        let shown = run("foreach.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}

/// `new ArrayObject($array)` / `new ArrayIterator($array)` (one array and
/// nothing else is done on the object's state alone) next to every other
/// way to construct one, and what a loop, `is_iterable()`, the spread and
/// `yield from` ask of a class: whether it is `Traversable`, an
/// `Iterator`, an `IteratorAggregate` (answered once per class).
#[test]
fn spl_array_construction_answers_as_c_does() {
    let expected = include_str!("spl_method_calls/construct.out");
    for jit in ["1", "0"] {
        let shown = run("construct.php", jit);
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "BUZZS_JIT={jit}");
    }
}
