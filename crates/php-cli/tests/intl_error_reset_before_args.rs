// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The intl functions that reset the intl error before parsing their
//! arguments (master's `PHP_INTL_FUNCTION_WITH_ERROR_RESET`, and the
//! constructors and helpers that call `intl_error_reset()` ahead of
//! `zend_parse_parameters`) also reset it when parsing fails: an arity
//! error, a `TypeError`, or a deprecation whose handler reads the error.
//! Errors raised before the function is entered (an unknown named
//! parameter, "not passed") leave it. Expected: master's C source (8.5
//! lacks the reset in the grapheme and locale functions).

use std::process::Command;

fn run(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run the CLI");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

const STALE: &str = r#"function stale() { @grapheme_extract("", 1, GRAPHEME_EXTR_COUNT, 0); }
function check(string $k, Closure $f) {
    stale();
    try { $f(); } catch (Throwable $e) { echo get_class($e), " "; }
    echo "$k: ", intl_get_error_code(), "\n";
}
"#;

#[test]
fn argument_errors_after_the_reset_clear_the_error() {
    let out = run(&format!(
        "{STALE}{}",
        r#"
check('strlen type', fn() => grapheme_strlen([]));
check('strlen arity', fn() => grapheme_strlen());
check('accept arity', fn() => locale_accept_from_http());
check('accept type', fn() => locale_accept_from_http([]));
check('normalize type', fn() => normalizer_normalize([]));
check('Normalizer::normalize type', fn() => Normalizer::normalize([]));
check('tz type', fn() => intltz_get_region([]));
check('cal arity', fn() => intlcal_get_keyword_values_for_locale());
check('getDefault extra', fn() => locale_get_default(1));
check('Locale::getDefault extra', fn() => Locale::getDefault(1));
check('createWordInstance type', fn() => IntlBreakIterator::createWordInstance([]));
check('idn type', fn() => idn_to_ascii([]));
check('named type', fn() => normalizer_normalize(string: []));
"#
    ));
    assert_eq!(
        out,
        "TypeError strlen type: 0\n\
         ArgumentCountError strlen arity: 0\n\
         ArgumentCountError accept arity: 0\n\
         TypeError accept type: 0\n\
         TypeError normalize type: 0\n\
         TypeError Normalizer::normalize type: 0\n\
         TypeError tz type: 0\n\
         ArgumentCountError cal arity: 0\n\
         ArgumentCountError getDefault extra: 0\n\
         ArgumentCountError Locale::getDefault extra: 0\n\
         TypeError createWordInstance type: 0\n\
         TypeError idn type: 0\n\
         TypeError named type: 0\n"
    );
}

#[test]
fn errors_before_the_call_is_entered_leave_the_error() {
    let out = run(&format!(
        "{STALE}{}",
        r#"
check('named missing', fn() => normalizer_normalize(form: 1));
check('named unknown', fn() => normalizer_normalize("a", nope: 1));
check('named overwrite', fn() => normalizer_normalize("a", string: "b"));
check('no reset in levenshtein', fn() => grapheme_levenshtein("a", "b"));
check('no reset in strrev', fn() => grapheme_strrev("abc"));
check('levenshtein type', fn() => grapheme_levenshtein([], "b"));
"#
    ));
    assert_eq!(
        out,
        "ArgumentCountError named missing: 1\n\
         Error named unknown: 1\n\
         Error named overwrite: 1\n\
         no reset in levenshtein: 1\n\
         no reset in strrev: 1\n\
         TypeError levenshtein type: 1\n"
    );
}

#[test]
fn a_deprecation_handler_sees_the_reset() {
    let out = run(&format!(
        "{STALE}{}",
        r#"
set_error_handler(function ($no, $msg) { echo intl_get_error_code(), ": $msg\n"; return true; });
stale();
grapheme_strlen(null);
stale();
grapheme_levenshtein(null, "a");
"#
    ));
    assert_eq!(
        out,
        "0: grapheme_strlen(): Passing null to parameter #1 ($string) of type string is deprecated\n\
         1: grapheme_levenshtein(): Passing null to parameter #1 ($string1) of type string is deprecated\n"
    );
}
