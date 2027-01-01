// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `unset($o->list[$k])`: the property is fetched for unset (ref:
//! `zend_fetch_property_address` with `BP_VAR_UNSET`), itself, not a copy or a
//! reference made of it.

use std::io::Write;
use std::process::{Command, Stdio};

/// Expected output: PHP 8.5.
#[test]
fn an_element_of_a_property_is_removed_from_the_property_itself() {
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
class Plain { public $list = ['x' => 1, 'y' => ['z' => 2]]; public ?array $typed = ['x' => 1, 'y' => 2]; public $text = 'abc'; public $number = 5; public $gone; }
class Guarded { public readonly array $once; public readonly object $box; private $own = ['x' => 1]; public private(set) array $kept;
    function __construct(bool $set) { if ($set) { $this->once = ['x' => 1]; $this->box = new ArrayObject(['x' => 1, 'y' => 2]); $this->kept = ['x' => 1]; } } }
class Magic { public $list; private $data = ['x' => 1, 'y' => ['z' => 2]]; function __construct() { unset($this->list); }
    function __get($name) { echo "get $name\n"; return $this->data; } }
class MagicRef { private $data = ['x' => 1, 'y' => ['z' => 2]]; function &__get($name) { echo "get $name\n"; return $this->data; } }
class Hooked { private $data = ['x' => 1, 'y' => 2]; public $list { &get { echo "hook\n"; return $this->data; } } }
class Late { public array $list; public $other; function __construct() { echo "made\n"; $this->list = ['x' => 1, 'y' => 2]; } }
set_error_handler(function ($no, $message) { echo "($message)\n"; return true; });
function show($name, $run) { echo "$name: "; try { echo json_encode($run()), "\n"; } catch (Error $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; } }
show('declared', function () { $o = new Plain; unset($o->list['x'], $o->list['y']['z'], $o->typed['x']); return $o; });
show('declared by name', function () { $o = new Plain; $n = 'list'; unset($o->$n['x'], $o->$n['y']['z']); return $o; });
show('dynamic', function () { $o = new Plain; $o->late = ['x' => 1, 'y' => ['z' => 2]]; unset($o->late['x'], $o->late['y']['z']); return $o->late; });
show('dynamic, reference', function () { $v = ['x' => 1, 'y' => 2]; $o = new Plain; $o->late = &$v; unset($o->late['x']); return [$o->late, $v]; });
show('dynamic, copied', function () { $o = new Plain; $o->late = ['x' => 1, 'y' => 2]; $c = clone $o; $a = (array) $o; unset($o->late['x']); return [$o->late, $c->late, $a['late']]; });
// The property is no reference afterwards.
show('copies stay apart', function () { $o = new Plain; $o->late = ['x' => 1, 'y' => 2]; unset($o->late['x']); $a = (array) $o; $v = get_object_vars($o); $c = clone $o; $a['late'][] = 'a'; $v['late'][] = 'v'; $c->late[] = 'c'; return [$o->late, $a['late'], $v['late'], $c->late]; });
show('serialized', function () { $o = new stdClass; $o->late = ['x' => 1]; unset($o->late['x']); return serialize([$o, get_object_vars($o)]); });
show('missing', function () { $o = new Plain; unset($o->late['x']); return array_key_exists('late', (array) $o) ? $o->late : 'none'; });
show('gone', function () { $o = new Plain; unset($o->gone); unset($o->gone['x']); return array_key_exists('gone', (array) $o) ? $o->gone : 'none'; });
show('gone, typed', function () { $o = new Plain; unset($o->typed); unset($o->typed['x']); return array_key_exists('typed', (array) $o); });
show('text', function () { $o = new Plain; unset($o->text['x']); return $o; });
show('text inside', function () { $o = new Plain; $o->late = 'abc'; unset($o->late['x']['y']); return $o; });
show('number', function () { $o = new Plain; unset($o->number['x']); return $o; });
show('false', function () { $o = new Plain; $o->late = false; unset($o->late['x']); return $o->late; });
show('object', function () { $o = new Plain; $o->late = new ArrayObject(['x' => 1, 'y' => 2]); unset($o->late['x']); return $o->late; });
show('object in an object', function () { $o = new Plain; $o->late = new Plain; $o->late->k = ['x' => 1]; unset($o->late->k['x'], $o->late->list); return $o->late; });
show('readonly', function () { $o = new Guarded(true); unset($o->once['x']); return $o; });
show('readonly object', function () { $o = new Guarded(true); unset($o->box['x']); return $o->box; });
show('readonly without a value', function () { $o = new Guarded(false); unset($o->once['x']); return $o; });
show('private(set)', function () { $o = new Guarded(true); unset($o->kept['x']); return $o; });
show('private(set) without a value', function () { $o = new Guarded(false); unset($o->kept['x']); return $o; });
show('private', function () { $o = new Guarded(true); unset($o->own['x']); return $o; });
show('__get', function () { $o = new Magic; unset($o->list['x']); unset($o->late['x']); return $o->late; });
show('&__get', function () { $o = new MagicRef; unset($o->late['x']); unset($o->late['y']['z']); return $o->late; });
show('&get hook', function () { $o = new Hooked; unset($o->list['x']); return $o->list; });
show('lazy ghost', function () { $o = (new ReflectionClass('Late'))->newLazyGhost(function ($o) { $o->__construct(); }); unset($o->list['x']); return $o->list; });
show('lazy proxy', function () { $o = (new ReflectionClass('Late'))->newLazyProxy(function ($o) { return new Late; }); unset($o->list['x']); return $o->list; });
show('no object', function () { $a = null; $b = 5; unset($a->k['x'], $b->k['x'], $c->k['x']); return [$a, $b]; });
"#;

const EXPECTED: &str = r#"declared: {"list":{"y":[]},"typed":{"y":2},"text":"abc","number":5,"gone":null}
declared by name: {"list":{"y":[]},"typed":{"x":1,"y":2},"text":"abc","number":5,"gone":null}
dynamic: {"y":[]}
dynamic, reference: [{"y":2},{"y":2}]
dynamic, copied: [{"y":2},{"x":1,"y":2},{"x":1,"y":2}]
copies stay apart: [{"y":2},{"y":2,"0":"a"},{"y":2,"0":"v"},{"y":2,"0":"c"}]
serialized: "a:2:{i:0;O:8:\"stdClass\":1:{s:4:\"late\";a:0:{}}i:1;a:1:{s:4:\"late\";a:0:{}}}"
missing: null
gone: null
gone, typed: false
text: Error Cannot unset string offsets
text inside: Error Cannot unset string offsets
number: Error Cannot unset offset in a non-array variable
false: (Automatic conversion of false to array is deprecated)
false
object: {"y":2}
object in an object: {"typed":{"x":1,"y":2},"text":"abc","number":5,"gone":null,"k":[]}
readonly: Error Cannot indirectly modify readonly property Guarded::$once
readonly object: {"y":2}
readonly without a value: {}
private(set): Error Cannot indirectly modify private(set) property Guarded::$kept from global scope
private(set) without a value: {}
private: Error Cannot access private property Guarded::$own
__get: get list
(Indirect modification of overloaded property Magic::$list has no effect)
get late
(Indirect modification of overloaded property Magic::$late has no effect)
get late
{"x":1,"y":{"z":2}}
&__get: get late
get late
get late
{"y":[]}
&get hook: hook
hook
{"y":2}
lazy ghost: made
{"y":2}
lazy proxy: made
{"y":2}
no object: (Undefined variable $c)
[null,5]
"#;

/// Reflection writes in the scope of its class (`EG(fake_scope)`), which the
/// error names.
#[test]
fn a_refused_write_names_the_scope_of_reflection() {
    let code = "class A { public private(set) int $x = 1; } class B extends A {} $b = new B;
        foreach (['A', 'B'] as $c) foreach (['setRawValue', 'setValue'] as $f) {
            try { (new ReflectionProperty($c, 'x'))->$f($b, 5); echo $b->x, \"\\n\"; }
            catch (Error $e) { echo $e->getMessage(), \"\\n\"; }
        }";
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run php");
    let refused = "Cannot modify private(set) property A::$x from scope B\n";
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("5\n5\n{refused}{refused}")
    );
}
