// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP code that runs in the middle of an operation (a callback, a stream
//! wrapper's method, `__toString()`, a class loader, an error handler), makes
//! another one of the same kind, or suspends its fiber there while others
//! begin and end theirs in any order. Each operation goes on with its own
//! state. The `.out` files are PHP 8.5's output, but for `links.out`,
//! `error_modes.out` and the filters in `streams.out` (see there).

use std::path::Path;
use std::process::Command;

fn compare(name: &str) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/calls_in_progress");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(here.join(format!("{name}.php")))
        .output()
        .expect("run the CLI");
    let expected = std::fs::read_to_string(here.join(format!("{name}.out"))).expect("C's output");
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{out:?}");
    assert!(out.status.success(), "{out:?}");
}

/// The callback of a function defined with `createFunction()` suspends: the
/// queries of the other fibers are not its call.
#[test]
fn sqlite_functions_suspend_their_query() {
    compare("sqlite");
}

/// Classes linked by several fibers at a time: each reports its methods'
/// missing return types. (C 8.5 loses these reports when more than one fiber
/// links a class; the test expects of each class what C reports of one.)
#[test]
fn classes_linked_at_a_time_report_their_own_errors() {
    compare("links");
}

/// The entity loader suspends a parse: each document's errors are reported
/// as its own, and those after the last parse too.
#[test]
fn xml_parsers_suspended_by_the_entity_loader() {
    compare("xml");
}

/// The arguments a backtrace shows are the converted ones, whatever the
/// conversion called.
#[test]
fn a_backtrace_shows_converted_arguments() {
    compare("arguments");
}

/// The line of an attribute is the call site of its constructor only.
#[test]
fn an_attribute_is_the_call_site_of_its_constructor() {
    compare("attributes");
}

/// Which streams and filters are busy while methods of several of them
/// are suspended. (A filter that runs is not removed: GH-22063, in php-src
/// master; 8.5 removes it.)
#[test]
fn a_stream_is_busy_during_its_own_methods() {
    compare("streams");
}

/// A wrapper's object is released when its operation ends, whatever other
/// operations are suspended.
#[test]
fn stream_operations_suspended_by_their_wrapper() {
    compare("operations");
}

/// `StreamErrorMode` of an operation's own context. (Master only: no output
/// of C to compare with.)
#[test]
fn stream_errors_go_by_the_context_of_their_operation() {
    compare("error_modes");
}

/// `print_r()` of an object in its own `__debugInfo()`.
#[test]
fn an_object_dumped_in_its_own_debug_info() {
    compare("dumps");
}

/// The function an output handler's deprecation names is the one that
/// printed.
#[test]
fn a_deprecation_names_the_function_that_printed() {
    compare("output");
}

/// The callbacks of several converters suspend: each converter goes on with
/// its own.
#[test]
fn converters_suspended_by_their_callbacks() {
    compare("converter");
}
