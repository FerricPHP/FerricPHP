// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Writes to an array's element in place leave the array's hash chains
//! whole, and so the elements beside it findable: a function with a return
//! type that returns the element by reference (ref:
//! `ZEND_VERIFY_RETURN_TYPE`), an undefined value appended to an element
//! that is null or false (ref: `ZEND_ASSIGN_DIM`), named arguments collected
//! by a variadic parameter (ref: `zend_handle_named_arg`).

use std::io::Write;
use std::process::{Command, Stdio};

fn run(source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(source.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Expected output: PHP 8.5.
#[test]
fn elements_returned_by_reference_stay_on_their_chains() {
    assert_eq!(run(SOURCE), EXPECTED);
}

/// `$a[$k][] = $undefined;` where `$a[$k]` is null or false (ref:
/// `ZEND_ASSIGN_DIM`'s new array, `ZVAL_ARR` into the element).
/// Expected output: PHP 8.5.
#[test]
fn elements_made_arrays_stay_on_their_chains() {
    assert_eq!(run(APPENDED), APPENDED_EXPECTED);
}

/// Named arguments go into the variadic parameter's array one by one, each
/// looked up first; `a`, `j` and `s` share a chain.
/// Expected output: PHP 8.5.
#[test]
fn named_arguments_of_a_variadic_stay_on_their_chains() {
    assert_eq!(run(NAMED), NAMED_EXPECTED);
}

/// The same with named placeholders, which a variadic parameter doesn't
/// take. The message: `zp_args_check`, Zend/zend_partial.c.
#[test]
fn named_placeholders_of_a_variadic_are_an_error() {
    let source = r#"<?php
set_time_limit(10);
function v(...$n) {}
try { v(a: ?, j: ?, s: ?); } catch (Error $e) { echo $e->getMessage(); }
"#;
    let expected = "Cannot use named placeholder for unknown or variadic parameter $a";
    assert_eq!(run(source), expected);
}

const SOURCE: &str = r#"<?php
// 3, 11 and 19 share a hash chain of an array of eight; 16, the first element, is on another.
function show(array $a): void {
    foreach ([16, 3, 11, 19, 27] as $k) echo isset($a[$k]) ? '1' : '0';
    echo ' ', json_encode($a), "\n";
}
const KEYS = [16 => '1', 3 => '2', 11 => '3', 19 => '4'];

function &element(array &$a, int $k): string { return $a[$k]; }
$a = KEYS; $r = &element($a, 11); $r .= 'x'; unset($r); show($a);
$a[3] = '5'; show($a);

function &nullable(array &$a, int $k): ?string { return $a[$k]; }
$a = KEYS; $r = nullable($a, 11); show($a);

function &coerced(array &$a, int $k): int { return $a[$k]; }
$a = KEYS; coerced($a, 11); show($a);

class Sets {
    public static array $all = KEYS;
    private array $own = KEYS;
    public static function &of(int $k): string { return self::$all[$k]; }
    public function &__get(string $k): string { return $this->own[(int) $k]; }
    public function show(): void { show($this->own); }
}
$r = &Sets::of(11); unset($r); show(Sets::$all);
$s = new Sets; $r = &$s->{'11'}; $r .= 'y'; unset($r); $s->show();

// The last element is unlinked from its chain, which must hold it.
$a = [16 => 'a', 3 => 'b', 11 => 'c']; $r = &element($a, 11); unset($r, $a[11]);
var_dump(array_pop($a)); show($a);
"#;

const EXPECTED: &str = r#"11110 {"16":"1","3":"2","11":"3x","19":"4"}
11110 {"16":"1","3":"5","11":"3x","19":"4"}
11110 {"16":"1","3":"2","11":"3","19":"4"}
11110 {"16":"1","3":"2","11":3,"19":"4"}
11110 {"16":"1","3":"2","11":"3","19":"4"}
11110 {"16":"1","3":"2","11":"3y","19":"4"}
string(1) "b"
10000 {"16":"a"}
"#;

const APPENDED: &str = r#"<?php
// An undefined value appended to a null or false element makes it an array in place.
// 3, 11 and 19 share a hash chain; 16, the first element, is on another.
function show(array $a): void {
    foreach ([16, 3, 11, 19, 27] as $k) echo array_key_exists($k, $a) ? '1' : '0';
    echo ' ', json_encode($a), "\n";
}
error_reporting(0);
foreach ([null, false] as $empty) {
    $a = [16 => $empty, 3 => $empty, 11 => $empty, 19 => $empty];
    foreach ([3, 11, 19] as $k) $a[$k][] = $undefined;
    show($a);
    $a = [16 => $empty, 3 => $empty, 11 => $empty, 19 => $empty];
    foreach ([3, 11, 19] as $k) $a[$k][$undefined] = 1;
    show($a);
}
$o = (object) ['a' => [16 => null, 3 => null, 11 => null, 19 => null]];
foreach ([3, 11, 19] as $k) $o->a[$k][] = $undefined;
show($o->a);
class Kept { public static $all = [16 => null, 3 => null, 11 => null, 19 => null]; }
foreach ([3, 11, 19] as $k) Kept::$all[$k][] = $undefined;
show(Kept::$all);
set_error_handler(function () { throw new Exception; });
error_reporting(-1);
$a = [16 => null, 3 => null, 11 => null, 19 => null];
foreach ([3, 11, 19] as $k) { try { $a[$k][] = $undefined; } catch (Exception) { } }
show($a);
"#;

const APPENDED_EXPECTED: &str = r#"11110 {"16":null,"3":[null],"11":[null],"19":[null]}
11110 {"16":null,"3":{"":1},"11":{"":1},"19":{"":1}}
11110 {"16":false,"3":[null],"11":[null],"19":[null]}
11110 {"16":false,"3":{"":1},"11":{"":1},"19":{"":1}}
11110 {"16":null,"3":[null],"11":[null],"19":[null]}
11110 {"16":null,"3":[null],"11":[null],"19":[null]}
11110 {"16":null,"3":[null],"11":[null],"19":[null]}
"#;

const NAMED: &str = r#"<?php
function v(...$n) { echo json_encode($n), "\n"; }
function r(&...$n) { echo json_encode($n), "\n"; }
function five() { return 5; }
#[Attribute]
class C {
    public function __construct(...$n) { v(...$n); }
    public function m(...$n) { v(...$n); }
}
#[C(a: 1, j: 2, s: 3)]
class U {}
set_time_limit(10);
$s = ['a' => 1, 'j' => 2, 's' => 3];
call_user_func('v', a: 1, j: 2, s: 3);
(new ReflectionClass('C'))->newInstance(a: 1, j: 2, s: 3);
(new ReflectionClass('C'))->newInstanceArgs($s);
(new ReflectionClass('U'))->getAttributes()[0]->newInstance();
(new ReflectionMethod('C', 'm'))->invoke(new C, a: 1, j: 2, s: 3);
(new ReflectionFunction('v'))->invokeArgs($s);
(new Fiber('v'))->start(a: 1, j: 2, s: 3);
error_reporting(E_ALL & ~E_NOTICE);
r(a: five(), j: five(), s: five());
if (true) { function late(&...$n) { echo json_encode($n), "\n"; } }
late(a: five(), j: five(), s: five());
"#;

const NAMED_EXPECTED: &str = r#"{"a":1,"j":2,"s":3}
{"a":1,"j":2,"s":3}
{"a":1,"j":2,"s":3}
{"a":1,"j":2,"s":3}
[]
{"a":1,"j":2,"s":3}
{"a":1,"j":2,"s":3}
{"a":1,"j":2,"s":3}
{"a":5,"j":5,"s":5}
{"a":5,"j":5,"s":5}
"#;

/// An error handler that frees, replaces, writes to or holds on to the
/// array while an offset of it converts: C lets go of the table it held and
/// writes nothing unless it is the only one left with it (ref:
/// `slow_index_convert_w`, `GC_DELREF(ht) != 1`). Expected output: PHP 8.5.
#[test]
fn an_error_handler_changes_the_array_its_offset_is_for() {
    assert_eq!(run(CHANGED), CHANGED_EXPECTED);
}

const CHANGED: &str = r#"<?php
function on($do) { set_error_handler(function ($n, $m) use ($do) { echo "[$n] "; $do(); }); }
$null = function () { global $a; $a = null; };
on($null);
$a = [1]; $a[$u] = 'x'; echo json_encode($a), "\n";
$a = [1]; $a[1.5] = 'x'; echo json_encode($a), "\n";
$a = [1, 2]; unset($a[1.5]); echo json_encode($a), "\n";
$a = [[1, 2]]; $a[0][1.5] = 3; echo json_encode($a), "\n";
$a = [[1, 2]]; $a[0][1.5] .= 3; echo json_encode($a), "\n";
$a = [[1, 2]]; unset($a[0][1.5]); echo json_encode($a), "\n";
on(function () { global $a; $a = [7]; });
$a = [1]; $a[1.5] = 'x'; echo json_encode($a), "\n";
on(function () { global $a, $b; $b = $a; });
$a = [1]; $a[1.5] = 'x'; echo json_encode([$a, $b]), "\n";
on(function () { global $a; $a[] = 3; });
$a = [1]; $a[1.5] = 'x'; echo json_encode($a), "\n";
"#;

const CHANGED_EXPECTED: &str = r"[2] null
[8192] null
[8192] null
[8192] null
[8192] null
[8192] null
[8192] [7]
[8192] [[1],[1]]
[8192] [1,3]
";

/// `unset()` by an offset that warns, with a handler that changes the
/// array: the element goes from the table the op had when it warned, and
/// not at all when the handler freed that table or, for a float, threw
/// (ref: `ZEND_UNSET_DIM`, `slow_index_convert`). Expected output: PHP 8.5.
#[test]
fn an_error_handler_changes_the_array_an_offset_is_unset_of() {
    assert_eq!(run(UNSET), UNSET_EXPECTED);
}

const UNSET: &str = r#"<?php
function on($do) { global $k; $k = null; set_error_handler(function ($n, $m) use ($do) { echo "[$n] "; $do(); }); }
function out() { global $a, $k; echo json_encode([$a, $k]), "\n"; }
class D { function __destruct() { echo "gone "; } }
echo "append\n";
on(function () { global $a; $a[] = 3; });
$a = [1, 2]; unset($a[1.5]); out();
$a = [1, 2]; $b = $a; unset($a[1.5]); out();
$a = [1, [5, 6]]; unset($a[1.5][0]); out();
on(function () { global $a; $a[0][] = 3; });
$a = [[1, 2]]; unset($a[0][1.5]); out();
$a = [[1, [5, 6]]]; unset($a[0][1.5][0]); out();
$a = [['' => [5, 6]]]; unset($a[0][$u][0]); out();
$a = [['' => [5, 6]]]; unset($a[0][null][0]); out();
echo "free\n";
on(function () { global $a; $a = null; });
$a = [1, 2]; unset($a[1.5]); out();
$a = [['' => [5, 6]]]; unset($a[0][$u][0]); out();
$a = [[1, [5, 6]]]; unset($a[0][1.5][0]); out();
echo "keep\n";
on(function () { global $a, $k; $k = $a; });
$a = [1, 2]; unset($a[1.5]); out();
$a = ['' => 1, 2]; unset($a[$u]); out();
$a = [1, [5, 6]]; unset($a[1.5][0]); out();
echo "throw\n";
on(function () { throw new Exception('x'); });
$a = [1, new D]; try { unset($a[1.5]); } catch (Exception $e) { echo $e->getMessage(), ' '; } out();
$a = ['' => 1, 2]; try { unset($a[$u]); } catch (Exception $e) { echo $e->getMessage(), ' '; } out();
$a = [1, [5, 6]]; try { unset($a[1.5][0]); } catch (Exception $e) { echo $e->getMessage(), ' '; } out();
echo "nothing\n";
on(function () {});
$a = [1, new D]; unset($a[1.5]); out();
$a = ['' => new D, 2]; unset($a[$u]); out();
$a = [1, [5, new D]]; unset($a[1.5][1.5]); out();
$o = new stdClass; $o->p = [1, 2]; unset($o->p[1.5], $o->p[NAN]); echo json_encode($o), "\n";
"#;

const UNSET_EXPECTED: &str = r#"append
[8192] [[1,2,3],null]
[8192] [[1,2,3],null]
[8192] [[1,[5,6],3],null]
[8192] [[[1,2,3]],null]
[8192] [[[1,[5,6],3]],null]
[2] [[{"":[5,6],"0":3}],null]
[8192] [[{"":[5,6],"0":3}],null]
free
[8192] [null,null]
[2] [null,null]
[8192] [null,null]
keep
[8192] [[1],[1]]
[2] [[2],[2]]
[8192] [[1,{"1":6}],[1,{"1":6}]]
throw
[8192] x [[1,{}],null]
gone [2] x [[2],null]
[8192] x [[1,[5,6]],null]
nothing
[8192] gone [[1],null]
[2] gone [[2],null]
[8192] [8192] gone [[1,[5]],null]
[8192] [2] [8192] {"p":[]}
"#;
