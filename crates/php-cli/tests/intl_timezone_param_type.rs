// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! intl's `$timezone` parameters: Reflection shows the stub's
//! `IntlTimeZone|DateTimeZone|string|null`, while the functions parse with
//! `Z_PARAM_OBJ_OR_STR_OR_NULL`, so the `TypeError` names
//! `object|string|null` (the `@zpp-object` marker). Expected:
//! `/usr/bin/php8.5`.

use std::process::Command;

fn run(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-d", "date.timezone=UTC", "-r", code])
        .output()
        .expect("run the CLI");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn reflection_names_the_classes_the_check_names_object() {
    let out = run(r#"
$p = (new ReflectionMethod('IntlCalendar', 'setTimeZone'))->getParameters()[0];
echo $p->getType(), ' ', var_export($p->allowsNull(), true), "\n";
try { IntlCalendar::createInstance([]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo IntlCalendar::createInstance('UTC')->getTimeZone()->getID(), "\n";
"#);
    assert_eq!(
        out,
        "IntlTimeZone|DateTimeZone|string|null true\n\
         IntlCalendar::createInstance(): Argument #1 ($timezone) must be of type object|string|null, array given\n\
         UTC\n"
    );
}

#[test]
fn strict_mode_rejects_an_int_naming_object() {
    let out = run(r#"
declare(strict_types=1);
try { IntlCalendar::createInstance(5); } catch (TypeError $e) { echo $e->getMessage(); }
"#);
    assert_eq!(
        out,
        "IntlCalendar::createInstance(): Argument #1 ($timezone) must be of type object|string|null, int given"
    );
}
