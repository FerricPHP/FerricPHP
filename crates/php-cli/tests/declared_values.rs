// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a program is told of its declarations: a class's static properties
//! as declared, whatever was assigned since, evaluated in the class asked
//! for; a first-class callable's static variables, its function's own; and
//! the byte difference `strcmp()` returns. Expected: `/usr/bin/php8.5`.

use std::process::Command;

fn run(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "display_errors=1", "-d", "error_reporting=-1"])
        .args(["-d", "log_errors=0", "-r", code])
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn static_properties_as_declared() {
    let code = r#"class Base {
    const K = NAME;
    static $a = self::K;
    static $arr = [self::K => 1];
    static int $unset;
    static ?array $n = null;
    static $none;
}
class Child extends Base { const K = 'child'; static $own = 1; }
trait T { static $t = self::class; static $c = 0; }
class UT { use T; }
class UT2 extends UT { static $c = 7; }
define('NAME', 'n');
function show() {
    foreach (['Child', 'Base', 'UT', 'UT2'] as $c) {
        echo json_encode((new ReflectionClass($c))->getDefaultProperties()), json_encode(get_class_vars($c)), "\n";
    }
}
show();
Child::$a = 'changed'; Child::$own++; Base::$arr[] = 2; Base::$unset = 3; Base::$n = [1]; Base::$none = 'x'; UT::$c = 5;
show();
"#;
    let expected = r#"{"own":1,"a":"child","arr":{"child":1},"n":null,"none":null}{"own":1,"a":"child","arr":{"child":1},"unset":null,"n":null,"none":null}
{"a":"n","arr":{"n":1},"n":null,"none":null}{"a":"n","arr":{"n":1},"unset":null,"n":null,"none":null}
{"t":"UT","c":0}{"t":"UT","c":0}
{"c":7,"t":"UT2"}{"c":7,"t":"UT2"}
{"own":1,"a":"child","arr":{"child":1},"n":null,"none":null}{"own":1,"a":"child","arr":{"child":1},"unset":null,"n":null,"none":null}
{"a":"n","arr":{"n":1},"n":null,"none":null}{"a":"n","arr":{"n":1},"unset":null,"n":null,"none":null}
{"t":"UT","c":0}{"t":"UT","c":0}
{"c":7,"t":"UT2"}{"c":7,"t":"UT2"}
"#;
    assert_eq!(run(code), expected);
}

#[test]
fn static_variables_of_a_first_class_callable() {
    let code = r#"function counts() { static $n = 5; return $n++; }
counts();
$f = counts(...);
$f();
echo json_encode((new ReflectionFunction($f))->getStaticVariables()), counts();
class S { function m() { static $n = 1; return ++$n; } }
$m = (new S)->m(...);
$m();
echo json_encode((new ReflectionFunction($m))->getStaticVariables()), "\n";
"#;
    let expected = r#"{"n":7}7{"n":2}
"#;
    assert_eq!(run(code), expected);
}

#[test]
fn strcmp_returns_the_difference() {
    let code = r#"foreach ([['-7', '12'], [-7, 12], ['a', 'ab'], ['b', 'a'], ['', ''], ["\xff", '']] as [$a, $b]) {
    echo strcmp($a, $b), ' ', strcmp($b, $a), ' ', strncmp($a, $b, 1), ' ', strcasecmp($a, $b), "\n";
}
"#;
    let expected = r#"-4 4 -4 -4
-4 4 -4 -4
-1 1 0 -1
1 -1 1 1
0 0 0 0
1 -1 1 1
"#;
    assert_eq!(run(code), expected);
}
