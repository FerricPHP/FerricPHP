// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The locale a script starts with, as `setlocale(LC_ALL, 0)` names it, is
//! not one `collator_create()` takes. Startup sets `LC_CTYPE` alone to
//! "C.UTF-8" (`zend_reset_lc_ctype_locale()`), so the C library names the
//! mixed locale category by category, in 166 bytes, and intl refuses a
//! locale longer than ICU's 156 (`INTL_CHECK_LOCALE_LEN_OR_FAILURE`):
//! `collator_create()` gives null, and a callable made of it is no
//! callable. (Laravel's `testSortByMany` does exactly this on PHP 8.6 and
//! later, so it fails under master as here; PHP 8.5 takes another branch.)
//! Expected: `/usr/bin/php8.5 -n -d extension=intl`, as master's C source.

use std::process::Command;

#[test]
fn the_starting_locale_is_too_long_for_a_collator() {
    let code = r#"
$d = setlocale(LC_ALL, 0);
echo $d, "\n", setlocale(LC_CTYPE, 0), "\n";
var_dump(collator_create($d));
echo intl_get_error_message(), "\n";
$e = ['b', 'a'];
try { usort($e, [collator_create($d), 'compare']); } catch (TypeError $t) { echo $t->getMessage(), "\n"; }
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run the CLI");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "LC_CTYPE=C.UTF-8;LC_NUMERIC=C;LC_TIME=C;LC_COLLATE=C;LC_MONETARY=C;LC_MESSAGES=C;\
         LC_PAPER=C;LC_NAME=C;LC_ADDRESS=C;LC_TELEPHONE=C;LC_MEASUREMENT=C;LC_IDENTIFICATION=C\n\
         C.UTF-8\n\
         NULL\n\
         collator_create(): Locale string too long, should be no longer than 156 characters: \
         U_ILLEGAL_ARGUMENT_ERROR\n\
         usort(): Argument #2 ($callback) must be a valid callback, first array member is not \
         a valid class name or object\n"
    );
}
