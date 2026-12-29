// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Builtins with a way of their own for the usual call, and the calls that
//! must not take it: errors, references, scopes, lazy objects, callbacks of
//! every kind, `stat()`'s cache.
//! Expected: php-src master (8.7.0-dev) with `-n`; 8.5.4 differs in the
//! deprecation of an array without a seed (`hash`) and in the properties of
//! lazy objects (`reflection_props`).

use std::path::Path;
use std::process::Command;

fn check(name: &str, expected: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/builtin_edges");
    for jit in ["1", "0"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
            .arg(dir.join(name))
            .env("BUZZS_JIT", jit)
            .current_dir(&dir)
            .output()
            .expect("run php");
        let shown = String::from_utf8_lossy(&out.stdout);
        let shown = shown.replace(&format!("{}/", dir.display()), "");
        for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "{name}, BUZZS_JIT={jit}, line {}", n + 1);
        }
        assert_eq!(shown, expected, "{name}, BUZZS_JIT={jit}");
    }
}

/// `ReflectionProperty::isInitialized()` and
/// `setRawValueWithoutLazyInitialization()` of every kind of property on
/// objects of the class, of its children, of others and on lazy ones: what
/// is set, what is still lazy, which initializer runs. A reference in the
/// property is written through.
#[test]
fn reflection_of_properties() {
    check(
        "reflection_props.php",
        include_str!("builtin_edges/reflection_props.out"),
    );
}

/// `defined()` and `constant()`: the class ends at the last `::`, scopes,
/// autoloading, and a constant whose expression fails.
#[test]
fn defined_and_constant() {
    check("defined.php", include_str!("builtin_edges/defined.out"));
}

/// `hash()` in one step and in several, with and without a seed.
#[test]
fn hash_of_short_and_long_strings() {
    check("hash.php", include_str!("builtin_edges/hash.out"));
}

/// The functions that ask for a file's `stat()`: plain files, wrappers,
/// `open_basedir`, and what the cache keeps.
#[test]
#[cfg(unix)]
fn stat_functions() {
    check("stat.php", include_str!("builtin_edges/stat.out"));
}

/// Callbacks of the array functions that check them, and
/// `func_get_args()`.
#[test]
fn callbacks_of_array_functions() {
    check("callbacks.php", include_str!("builtin_edges/callbacks.out"));
}

/// `getRawValue()` and `setRawValue()` past the hooks of a property: a lazy
/// object is initialized first, and what an initializer throws comes out.
#[test]
fn raw_values_of_hooked_properties() {
    check("raw_value.php", include_str!("builtin_edges/raw_value.out"));
}

/// The deprecated forms of a callable (`['B', 'parent::m']`): once as the
/// function takes its arguments, also when the callback is never called, and
/// not at all when it doesn't resolve.
#[test]
fn relative_callbacks() {
    check(
        "relative_callbacks.php",
        include_str!("builtin_edges/relative_callbacks.out"),
    );
}
