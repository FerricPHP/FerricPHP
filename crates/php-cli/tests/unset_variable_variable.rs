// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `unset($$name[$k])` and `unset($$name->p)`: the variable named at run time
//! is fetched for unset (ref: `zend_compile_unset`, `ZEND_FETCH_UNSET`).

use std::io::Write;
use std::process::{Command, Stdio};

/// Expected output: PHP 8.5.
#[test]
fn an_element_or_property_of_a_variable_named_at_run_time_is_unset() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(SCRIPT.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
    assert!(out.status.success(), "{out:?}");
}

const SCRIPT: &str = r#"<?php
#[AllowDynamicProperties]
class Box { public $a = 1; public $b = ['x' => 1, 'y' => 2]; public ?Box $inner = null; }
set_error_handler(function ($no, $message) { echo "($message)\n"; return true; });
function show($name, $run) { echo "$name: "; try { echo json_encode($run()), "\n"; } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; } }
show('element', function () { $n = 'v'; $v = [1, 2]; unset($$n[0]); return $v; });
show('element by an expression', function () { $v1 = ['x' => 1, 'y' => 2]; $i = 1; unset(${'v' . $i}['x']); return $v1; });
show('element by a literal', function () { $v = ['x' => 1, 'y' => 2]; unset(${'v'}['x']); return $v; });
show('nested element', function () { $n = 'v'; $v = ['a' => ['x' => 1, 'y' => 2]]; unset($$n['a']['x']); return $v; });
show('two names', function () { $m = 'n'; $n = 'v'; $v = [1, 2]; unset($$$m[1]); return $v; });
show('property', function () { $n = 'v'; $v = new Box; unset($$n->a); return $v; });
show('property by name', function () { $n = 'v'; $p = 'a'; $v = new Box; unset($$n->$p, ${'v'}->{'in' . 'ner'}); return $v; });
show('element of a property', function () { $n = 'v'; $v = new Box; unset($$n->b['x']); return $v->b; });
show('property of an element', function () { $n = 'v'; $v = [new Box]; unset($$n[0]->a); return $v; });
show('property of a property', function () { $n = 'v'; $v = new Box; $v->inner = new Box; unset($$n->inner->a); return $v; });
show('several', function () { $n = 'v'; $v = [1, 2, 3]; $w = [1, 2]; unset($$n[0], $w[0], $$n[2], $$n); return [isset($v), $w]; });
show('a shared array', function () { $n = 'v'; $v = [1, 2]; $w = $v; unset($$n[0]); return [$v, $w]; });
show('a reference', function () { $n = 'v'; $w = [1, 2]; $v = &$w; unset($$n[0]); return [$v, $w]; });
show('no such variable', function () { $n = 'v'; unset($$n[0]); return isset($$n); });
show('no such variable, property', function () { $n = 'v'; unset($$n->a); return isset($$n); });
show('null', function () { $n = 'v'; $v = null; unset($$n[0], $$n->a); return $v; });
show('false', function () { $n = 'v'; $v = false; unset($$n[0]); return $v; });
show('text', function () { $n = 'v'; $v = 'abc'; unset($$n[0]); return $v; });
show('number', function () { $n = 'v'; $v = 5; unset($$n->a); unset($$n[0]); return $v; });
show('ArrayAccess', function () { $n = 'v'; $v = new ArrayObject(['x' => 1, 'y' => 2]); unset($$n['x']); return $v; });
show('order', function () { $f = function ($x) { echo "$x "; return $x; }; $v = ['x' => 1, 'y' => 2]; unset(${$f('v')}[$f('x')]); return $v; });
show('undefined offset', function () { $n = 'v'; $v = ['' => 1, 'y' => 2]; unset($$n[$undefined]); return $v; });
show('undefined name', function () { unset($$undefined[0]); return 0; });
class Self_ { public $a = 1; public $l = [1, 2]; function f() { $n = 'this'; unset($$n->a); unset($$n->l[0]); return $this; } }
show('$this by name', function () { return (new Self_)->f(); });
show('a parameter', function () { return (function (array $v, $n) { unset($$n[0]); return [$v, func_get_args()[0]]; })([1, 2], 'v'); });
show('a static variable', function () { $f = function () { static $v = [1, 2, 3]; $n = 'v'; unset($$n[count($v) - 1]); return $v; }; $f(); return $f(); });
show('a generator', function () { return iterator_to_array((function () { $n = 'v'; $v = [1, 2, 3]; unset($$n[0]); yield $v; unset($$n[1]); yield $v; })()); });
$n = 'v'; $v = [1, 2]; $o = new Box; $m = 'o';
unset($$n[0], $$m->a); echo json_encode([$v, $o]), "\n";
${'late' . 1} = ['x' => 1, 'y' => 2]; unset(${'late' . 1}['x']); echo json_encode($late1), "\n";
eval('unset($$n[1], $$m->b);'); echo json_encode([$v, $o]), "\n";
$_GET = [1, 2]; $n = '_GET'; unset($$n[0]); echo json_encode($_GET), "\n";
(function () { $n = '_GET'; unset($$n[1]); unset(${'_GET'}[1]); echo json_encode($_GET), "\n"; })();
$_GET = new Box; unset($_GET->a, $GLOBALS->a, $GLOBALS->a->b, $GLOBALS->a[0]); echo json_encode($_GET), "\n";
"#;

const EXPECTED: &str = r#"element: {"1":2}
element by an expression: {"y":2}
element by a literal: {"y":2}
nested element: {"a":{"y":2}}
two names: [1]
property: {"b":{"x":1,"y":2},"inner":null}
property by name: {"b":{"x":1,"y":2}}
element of a property: {"y":2}
property of an element: [{"b":{"x":1,"y":2},"inner":null}]
property of a property: {"a":1,"b":{"x":1,"y":2},"inner":{"b":{"x":1,"y":2},"inner":null}}
several: [false,{"1":2}]
a shared array: [{"1":2},[1,2]]
a reference: [{"1":2},{"1":2}]
no such variable: false
no such variable, property: false
null: null
false: (Automatic conversion of false to array is deprecated)
false
text: Error Cannot unset string offsets
number: Error Cannot unset offset in a non-array variable
ArrayAccess: {"y":2}
order: v x {"y":2}
undefined offset: (Undefined variable $undefined)
{"y":2}
undefined name: (Undefined variable $undefined)
0
$this by name: Error Cannot unset $this
a parameter: [{"1":2},{"1":2}]
a static variable: [1]
a generator: [{"1":2,"2":3},{"2":3}]
[{"1":2},{"b":{"x":1,"y":2},"inner":null}]
{"y":2}
[[],{"inner":null}]
{"1":2}
[]
{"b":{"x":1,"y":2},"inner":null}
"#;
