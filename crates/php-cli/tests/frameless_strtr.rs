// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `strtr($string, $replace_pairs)` as a frameless call: string pairs are
//! replaced without a call, everything else (warnings, conversions, errors)
//! goes through the function. Expected output from `/usr/bin/php8.5 -n`.

use std::process::Command;

const CODE: &str = r##"
function v(string $s, array $p): void { var_dump(strtr($s, $p)); }
class T { function __toString(): string { return 'obj'; } }
v('', ['a' => 'b']); v('abc', []); v('abc', ['x' => 'y']); v('aXbX', ['X' => '--']);
v('a1b12', [1 => 'one']); v('a1b12', [1 => 'one', 12 => 'twelve']);
v('hi all', ['hi' => 'hello', 'hello' => 'hi', 'h' => '-']);
v('abc', ['b' => 5]); v('abc', ['b' => 1.5, 'c' => null]); v('abc', ['b' => new T, 'a' => true]);
v('abc', ['' => 'x']); v('abc', ['' => 'x', 'a' => 'z']); v('abc', ['b' => [1]]);
$s = 'same'; $k = 'am'; $pairs = [$k => &$k]; var_dump(strtr($s, $pairs));
var_dump(strtr($undef, ['a' => 'b']));
try { var_dump(strtr($s, 'x')); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump(strtr([], ['a' => 'b'])); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
var_dump(strtr(12321, ['2' => 'two']));
"##;

const EXPECTED: &str = r##"string(0) ""
string(3) "abc"
string(3) "abc"
string(6) "a--b--"
string(9) "aonebone2"
string(11) "aonebtwelve"
string(9) "hello all"
string(3) "a5c"
string(4) "a1.5"
string(5) "1objc"

Warning: strtr(): Ignoring replacement of empty string in %FILE% on line 2
string(3) "abc"

Warning: strtr(): Ignoring replacement of empty string in %FILE% on line 2
string(3) "zbc"

Warning: Array to string conversion in %FILE% on line 2
string(7) "aArrayc"
string(4) "same"

Warning: Undefined variable $undef in %FILE% on line 10

Deprecated: strtr(): Passing null to parameter #1 ($string) of type string is deprecated in %FILE% on line 10
string(0) ""
TypeError: strtr(): Argument #2 ($from) must be of type array, string given
TypeError: strtr(): Argument #1 ($string) must be of type string, array given
string(9) "1two3two1"
"##;

#[test]
fn strtr_of_pairs_answers_as_the_function_does() {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", CODE])
        .output()
        .expect("run the CLI");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        EXPECTED.replace("%FILE%", "Command line code")
    );
}
