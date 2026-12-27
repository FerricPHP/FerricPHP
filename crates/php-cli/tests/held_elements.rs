// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! An operation on an element or a property that a fetch op found
//! (`$a[$k]++`, `$o->list[$k] .= $x`, `return $a[$k];` by reference), while an
//! error handler, a `__toString()` or a destructor changes the container (ref:
//! `zend_pre_inc_helper`, `ZEND_ASSIGN_DIM_OP`, `ZEND_VERIFY_RETURN_TYPE`).

use std::io::Write;
use std::process::{Command, Stdio};

/// The script's output, and whether it ended by itself. Debug builds fill
/// freed memory, so that a value read there ends the process.
fn run(source: &str) -> (String, bool) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .env("BUZZS_POISON_FREED", "1")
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
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status.success(),
    )
}

/// Expected output: PHP 8.5.
#[test]
fn an_operand_is_reported_before_the_variable_is_read() {
    let (out, ended) = run(OPERAND);
    assert_eq!(out, OPERAND_EXPECTED);
    assert!(ended);
}

/// Expected output: PHP 8.5.
#[test]
fn code_that_leaves_the_element_alone_changes_no_result() {
    let (out, ended) = run(BESIDE);
    assert_eq!(out, BESIDE_EXPECTED);
    assert!(ended);
}

/// The element's container freed, unset, emptied or grown: nothing else is
/// written to, and the operation ends with its own result.
#[test]
fn code_that_takes_the_container_away_harms_nothing_else() {
    let (out, ended) = run(AWAY);
    assert!(ended, "{out}");
    assert!(out.ends_with("done\n"), "{out}");
    for line in out.lines() {
        assert!(
            !line.contains("OTHERS CHANGED") && !line.contains("nothing ran"),
            "{line}"
        );
    }
    // The new value (or for `$x++` the old one) is the result, whatever
    // became of the element.
    for (name, result) in [
        ("post", r#""a-b""#),
        ("pre", r#""a-c""#),
        ("list", r#""a-c""#),
        ("nested", r#""a-c""#),
        ("append", r#""abcts""#),
        ("return text", r#""ts""#),
        ("return whole", "5"),
        ("property", r#""a-b""#),
        ("property list", r#""a-c""#),
        ("property list append", r#""abcts""#),
        ("dynamic list append", r#""abcts""#),
        ("object inside", r#""a-c""#),
    ] {
        for way in ["freed", "unset", "emptied", "grown"] {
            let start = format!("{way} {name}: {result} |");
            assert!(out.contains(&start), "{start} in {out}");
        }
    }
    // An object that is gone takes what is written to it along. (`unset`
    // takes the global variable only: the operation's function has it still.)
    for (name, result) in [
        ("property undefined", "null"),
        ("property append undefined", r#""""#),
        ("property named", "5"),
        ("property named undefined", "5"),
        ("property named append", r#""x""#),
        ("property named up", "null"),
        ("property named inside", "5"),
        ("property named reference", "null"),
        ("object in a property", "null"),
    ] {
        for way in ["freed", "emptied"] {
            let start = format!("{way} {name}: {result} |");
            assert!(out.contains(&start), "{start} in {out}");
        }
    }
    // An element that only moved has the new value.
    for line in [
        r#"grown pre: "a-c" | {"k":"a-c","l":1,"m":2}"#,
        r#"grown list: "a-c" | ["a-c",1,2]"#,
        r#"grown proxy: "abd" | "#,
        r#"grown call by reference: 5 | {"k":{"k":5,"l":1,"m":2},"l":1,"m":2}"#,
        r#"grown property undefined: null | {"k":{"k":null,"l":1},"l":1,"m":2}"#,
        r#"grown property named: 5 | {"k":{"k":"abc","l":1,"ts":5},"l":1,"m":2}"#,
        r#"grown append: "abcts" | {"k":{"k":"abcts","l":1,"m":2},"l":1,"m":2}"#,
        r#"grown return text: "ts" | {"k":"ts","l":1,"m":2}"#,
    ] {
        assert!(out.contains(line), "{line} in {out}");
    }
}

const OPERAND: &str = r#"<?php
// The handler assigns the variable the operation is at work on, removes it,
// or throws: the operand is reported before the variable is read.
set_error_handler(function ($no, $message) {
    global $way;
    switch ($way) {
        case 'assigned': $GLOBALS['late'] = 7; break;
        case 'removed': unset($GLOBALS['late']); break;
        case 'thrown': throw new Exception($message);
    }
    return true;
});
$n = 'la' . 'te';
foreach (['left', 'assigned', 'removed', 'thrown'] as $way) {
    foreach ($way === 'removed' ? ['.='] : ['.=', '*=', '-=', '<<='] as $op) {
        $GLOBALS['late'] = 5;
        $r = 'none';
        try {
            switch ($op) {
                case '.=': $r = $$n .= $undefined; break;
                case '*=': $r = $$n *= $undefined; break;
                case '-=': $r = $$n -= $undefined; break;
                case '<<=': $r = $$n <<= $undefined; break;
            }
        } catch (Exception $e) {
            $r = $e->getMessage();
        }
        echo "$way $op ", json_encode([$r, $GLOBALS['late'] ?? 'gone']), "\n";
    }
}
"#;

const OPERAND_EXPECTED: &str = r#"left .= ["5","5"]
left *= [0,0]
left -= [5,5]
left <<= [5,5]
assigned .= ["7","7"]
assigned *= [0,0]
assigned -= [7,7]
assigned <<= [7,7]
removed .= ["","gone"]
thrown .= ["Undefined variable $undefined","5"]
thrown *= ["Undefined variable $undefined",0]
thrown -= ["Undefined variable $undefined",5]
thrown <<= ["Undefined variable $undefined",5]
"#;

const BESIDE: &str = r#"<?php
// The handler and __toString() look at the container, write beside the
// element and copy the container: the operation's own result stands.
set_time_limit(20);
$seen = [];
function look() {
    global $seen;
    $seen[] = json_encode($GLOBALS['a'] ?? $GLOBALS['o'] ?? null);
    if (is_array($GLOBALS['a'] ?? null)) {
        $GLOBALS['a']['beside'] = 1;
    }
}
set_error_handler(function ($no, $message) { look(); return true; });
class Text { function __toString() { look(); return 'ts'; } }
#[AllowDynamicProperties]
class Box { public $list; public $k = 'a-b'; public ?string $s = 'x'; public int $n = 5; static $all; }
function show($name, $result) {
    global $seen;
    echo $name, ': ', json_encode($result), ' ', json_encode($GLOBALS['a'] ?? $GLOBALS['o'] ?? null), ' ', implode(' ', $seen), "\n";
    $seen = [];
}
$a = ['k' => 'a-b', 'l' => 1]; show('post', $a['k']++);
$a = ['k' => 'a-b', 'l' => 1]; show('pre', ++$a['k']);
$a = ['k' => true, 'l' => 1]; show('true', $a['k']++);
$a = ['k' => null, 'l' => 1]; show('null', $a['k']--);
$a = ['k' => '', 'l' => 1]; show('empty', --$a['k']);
$a = ['k' => '', 'l' => 1]; show('empty up', ++$a['k']);
$a = ['k' => 'abc', 'l' => 1]; show('down', --$a['k']);
$a = ['k' => '7', 'l' => 1]; show('numeric', ++$a['k']);
$a = ['k' => PHP_INT_MAX, 'l' => 1]; show('overflow', $a['k']++);
$a = ['k' => ['k' => 'a-b'], 'l' => 1]; show('nested', ++$a['k']['k']);
$a = ['k' => ['k' => 'a-b'], 'l' => 1]; show('missing', $a['k']['z']--);
$a = ['k' => ['x', 'a-b'], 'l' => 1]; show('float key', ++$a['k'][1.5]);
$a = ['k' => 'a-b', 'l' => 1]; $ref = &$a['k']; show('reference', ++$a['k']); echo $ref, "\n"; unset($ref);
$a = ['k' => ['k' => 'abc'], 'l' => 1]; show('append', $a['k']['k'] .= new Text);
$a = ['k' => ['k' => 'abc'], 'l' => 1]; show('append array', $a['k']['k'] .= [1]);
$a = ['k' => ['k' => 5], 'l' => 1]; show('add undefined', $a['k']['k'] += $undefined);
$a = ['k' => ['k' => 5.5], 'l' => 1]; show('modulo', $a['k']['k'] %= 2);
$a = ['k' => ['k' => 5], 'l' => 1]; show('undefined key', $a['k'][$undefined] = 1);
$a = ['k' => ['k' => 5], 'l' => 1]; show('null key', $a['k'][null]['x'] = 1);
$a = ['k' => 'abcdef', 'l' => 1]; show('offset', $a['k'][1.5] = 'Z');
$a = ['k' => 'abcdef', 'l' => 1]; show('offset two', $a['k'][1] = 'ZZ');
$a = ['k' => false, 'l' => 1]; show('false', $a['k']['n'] = 1);
$a = ['k' => false, 'l' => 1]; show('false append', $a['k'][] = $undefined);
$a = ['k' => null, 'l' => 1]; show('append undefined', $a['k'][] = $undefined);
$a = ['k' => ['k' => 5, '' => 6], 'l' => 1]; unset($a['k'][$undefined]); show('unset undefined', 0);
$a = ['k' => new Box, 'l' => 1]; show('property undefined', $a['k']->k = $undefined);
$a = ['k' => new Box, 'l' => 1]; show('property named', $a['k']->{new Text} = 5);
$a = ['k' => new Box, 'l' => 1]; show('property named undefined', $a['k']->k .= $undefined);
$a = ['k' => new Box, 'l' => 1]; $a['k']->ts = 5; show('property named up', $a['k']->{new Text}++);
$a = ['k' => new Box, 'l' => 1]; show('property named inside', $a['k']->{new Text}['x'] = 5);
$a = ['k' => new Box, 'l' => 1]; $v = 5; $a['k']->{new Text} = &$v; $v = 6; show('property named reference', $v); unset($v);
$a = ['k' => new Box, 'l' => 1]; $a['k']->ts = [5, 6]; unset($a['k']->{new Text}[0]); show('property named unset', 0);
function value() { return 5; }
$a = ['k' => ['k' => 1], 'l' => 1]; show('call by reference', $a['k']['k'] = &value());

function &text(&$a): string { return $a['k']; }
function &whole(&$a): int { return $a['k']; }
$a = ['k' => new Text, 'l' => 1]; $r = &text($a); show('return text', $r); $r = 'new'; show('bound', $a['k']); unset($r);
$a = ['k' => 5.5, 'l' => 1]; $r = &whole($a); show('return whole', $r); $r = 6; show('bound', $a['k']); unset($r);
$a = ['k' => 5.5, 'l' => 1]; show('return value', whole($a));

unset($a);
$o = new Box;
$o->list = ['k' => 'a-b']; show('property', $o->list['k']++);
$o->list = ['k' => 'abc']; show('property append', $o->list['k'] .= new Text);
$o->k = 'a-b'; show('property itself', ++$o->k);
$o->s = null; show('null property', $o->s--);
$o->dynamic = ['k' => 'a-b']; show('dynamic', ++$o->dynamic['k']);
function box() { return $GLOBALS['o']; }
$o->list = ['k' => 'a-b']; show('call', ++box()->list['k']);
$o->list = ['k' => 'abc']; show('call append', box()->list['k'] .= new Text);
$o->list = [$o2 = new Box]; show('object in a property', ++$o->list[0]->k);
Box::$all = ['k' => 'a-b']; show('static', [++Box::$all['k'], Box::$all]);
Box::$all = ['k' => 'abc']; show('static append', [Box::$all['k'] .= new Text, Box::$all]);
class Text2 extends Box { function &item(): string { return $this->list['k']; } }
$o = new Text2; $o->list = ['k' => new Text]; $r = &$o->item(); show('return property', $r); $r = 'new'; show('bound', $o->list['k']); unset($r);

unset($o);
$name = 'late' . 1; $$name = 'a-b'; show('by name', [++$$name, $late1]);
$$name = 'abc'; show('by name append', [$$name .= new Text, $late1]);
$GLOBALS['late2'] = 'abc'; show('global', [$GLOBALS['late2'] .= new Text, $GLOBALS['late2']]);
$GLOBALS['late3'] = ['k' => 'a-b']; show('global element', [++$GLOBALS['late3']['k'], $GLOBALS['late3']]);
$GLOBALS['late4'] = 'abc'; show('global undefined', [$GLOBALS['late4'] .= $undefined, $GLOBALS['late4']]);
"#;

const BESIDE_EXPECTED: &str = r#"post: "a-b" {"k":"a-c","l":1,"beside":1} {"k":"a-b","l":1}
pre: "a-c" {"k":"a-c","l":1,"beside":1} {"k":"a-b","l":1}
true: true {"k":true,"l":1,"beside":1} {"k":true,"l":1}
null: null {"k":null,"l":1,"beside":1} {"k":null,"l":1}
empty: -1 {"k":-1,"l":1,"beside":1} {"k":"","l":1}
empty up: "1" {"k":"1","l":1,"beside":1} {"k":"","l":1}
down: "abc" {"k":"abc","l":1,"beside":1} {"k":"abc","l":1}
numeric: 8 {"k":8,"l":1} 
overflow: 9223372036854775807 {"k":9.223372036854776e+18,"l":1} 
nested: "a-c" {"k":{"k":"a-c"},"l":1,"beside":1} {"k":{"k":"a-b"},"l":1}
missing: null {"k":{"k":"a-b","z":null},"l":1,"beside":1} {"k":{"k":"a-b"},"l":1} {"k":{"k":"a-b","z":null},"l":1,"beside":1}
float key: "a-c" {"k":["x","a-c"],"l":1,"beside":1} {"k":["x","a-b"],"l":1} {"k":["x","a-b"],"l":1,"beside":1}
reference: "a-c" {"k":"a-c","l":1,"beside":1} {"k":"a-b","l":1}
a-c
append: "abcts" {"k":{"k":"abcts"},"l":1,"beside":1} {"k":{"k":"abc"},"l":1}
append array: "abcArray" {"k":{"k":"abcArray"},"l":1,"beside":1} {"k":{"k":"abc"},"l":1}
add undefined: 5 {"k":{"k":5},"l":1,"beside":1} {"k":{"k":5},"l":1}
modulo: 1 {"k":{"k":1},"l":1,"beside":1} {"k":{"k":5.5},"l":1}
undefined key: 1 {"k":{"k":5,"":1},"l":1,"beside":1} {"k":{"k":5},"l":1} {"k":{"k":5},"l":1,"beside":1}
null key: 1 {"k":{"k":5,"":{"x":1}},"l":1,"beside":1} {"k":{"k":5},"l":1}
offset: "Z" {"k":"aZcdef","l":1,"beside":1} {"k":"abcdef","l":1}
offset two: "Z" {"k":"aZcdef","l":1,"beside":1} {"k":"abcdef","l":1}
false: 1 {"k":{"n":1},"l":1,"beside":1} {"k":[],"l":1}
false append: null {"k":[null],"l":1,"beside":1} {"k":[],"l":1} {"k":[],"l":1,"beside":1}
append undefined: null {"k":[null],"l":1,"beside":1} {"k":[],"l":1}
unset undefined: 0 {"k":{"k":5},"l":1,"beside":1} {"k":{"k":5,"":6},"l":1}
property undefined: null {"k":{"list":null,"k":null,"s":"x","n":5},"l":1,"beside":1} {"k":{"list":null,"k":"a-b","s":"x","n":5},"l":1}
property named: 5 {"k":{"list":null,"k":"a-b","s":"x","n":5,"ts":5},"l":1,"beside":1} {"k":{"list":null,"k":"a-b","s":"x","n":5},"l":1}
property named undefined: "a-b" {"k":{"list":null,"k":"a-b","s":"x","n":5},"l":1,"beside":1} {"k":{"list":null,"k":"a-b","s":"x","n":5},"l":1}
property named up: 5 {"k":{"list":null,"k":"a-b","s":"x","n":5,"ts":6},"l":1,"beside":1} {"k":{"list":null,"k":"a-b","s":"x","n":5,"ts":5},"l":1}
property named inside: 5 {"k":{"list":null,"k":"a-b","s":"x","n":5,"ts":{"x":5}},"l":1,"beside":1} {"k":{"list":null,"k":"a-b","s":"x","n":5},"l":1}
property named reference: 6 {"k":{"list":null,"k":"a-b","s":"x","n":5,"ts":6},"l":1,"beside":1} {"k":{"list":null,"k":"a-b","s":"x","n":5},"l":1}
property named unset: 0 {"k":{"list":null,"k":"a-b","s":"x","n":5,"ts":{"1":6}},"l":1,"beside":1} {"k":{"list":null,"k":"a-b","s":"x","n":5,"ts":[5,6]},"l":1}
call by reference: 5 {"k":{"k":5},"l":1,"beside":1} {"k":{"k":1},"l":1}
return text: "ts" {"k":"ts","l":1,"beside":1} {"k":{},"l":1}
bound: "new" {"k":"new","l":1,"beside":1} 
return whole: 5 {"k":5,"l":1,"beside":1} {"k":5.5,"l":1}
bound: 6 {"k":6,"l":1,"beside":1} 
return value: 5 {"k":5,"l":1,"beside":1} {"k":5.5,"l":1}
property: "a-b" {"list":{"k":"a-c"},"k":"a-b","s":"x","n":5} {"list":{"k":"a-b"},"k":"a-b","s":"x","n":5}
property append: "abcts" {"list":{"k":"abcts"},"k":"a-b","s":"x","n":5} {"list":{"k":"abc"},"k":"a-b","s":"x","n":5}
property itself: "a-c" {"list":{"k":"abcts"},"k":"a-c","s":"x","n":5} {"list":{"k":"abcts"},"k":"a-b","s":"x","n":5}
null property: null {"list":{"k":"abcts"},"k":"a-c","s":null,"n":5} {"list":{"k":"abcts"},"k":"a-c","s":null,"n":5}
dynamic: "a-c" {"list":{"k":"abcts"},"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}} {"list":{"k":"abcts"},"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-b"}}
call: "a-c" {"list":{"k":"a-c"},"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}} {"list":{"k":"a-b"},"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}}
call append: "abcts" {"list":{"k":"abcts"},"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}} {"list":{"k":"abc"},"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}}
object in a property: "a-c" {"list":[{"list":null,"k":"a-c","s":"x","n":5}],"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}} {"list":[{"list":null,"k":"a-b","s":"x","n":5}],"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}}
static: ["a-c",{"k":"a-c"}] {"list":[{"list":null,"k":"a-c","s":"x","n":5}],"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}} {"list":[{"list":null,"k":"a-c","s":"x","n":5}],"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}}
static append: ["abcts",{"k":"abcts"}] {"list":[{"list":null,"k":"a-c","s":"x","n":5}],"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}} {"list":[{"list":null,"k":"a-c","s":"x","n":5}],"k":"a-c","s":null,"n":5,"dynamic":{"k":"a-c"}}
return property: "ts" {"list":{"k":"ts"},"k":"a-b","s":"x","n":5} {"list":{"k":{}},"k":"a-b","s":"x","n":5}
bound: "new" {"list":{"k":"new"},"k":"a-b","s":"x","n":5} 
by name: ["a-c","a-c"] null null
by name append: ["abcts","abcts"] null null
global: ["abcts","abcts"] null null
global element: ["a-c",{"k":"a-c"}] null null
global undefined: ["abc","abc"] null null
"#;

const AWAY: &str = r#"<?php
// The handler, __toString() or a destructor frees, empties or grows the
// container of the element an operation is at work on, and fills the freed
// memory with other arrays: those stay as they are, and the operation ends.
set_time_limit(60);
$others = [];
function away() {
    global $way, $done, $others;
    if ($done) {
        return;
    }
    $done = true;
    switch ($way) {
        case 'freed': $GLOBALS['a'] = 0; break;
        case 'unset': unset($GLOBALS['a']); break;
        case 'emptied':
            if (is_array($GLOBALS['a'])) {
                foreach (array_keys($GLOBALS['a']) as $k) { unset($GLOBALS['a'][$k]); }
            } else {
                foreach (get_object_vars($GLOBALS['a']) as $k => $v) { unset($GLOBALS['a']->$k); }
            }
            break;
        case 'grown':
            for ($i = 0; $i < 40; $i++) {
                if (is_array($GLOBALS['a'])) { $GLOBALS['a']["g$i"] = $i; } else { @$GLOBALS['a']->{"g$i"} = $i; }
            }
            break;
    }
    for ($i = 0; $i < 40; $i++) {
        $others[] = ['p' => $i, 'q' => 8000, 'r' => 9000];
        $others[] = [$i, 8000, 9000];
        $others[] = [16 => $i, 3 => 8000, 11 => 9000];
    }
}
set_error_handler(function () { away(); return true; });
class Text { function __toString() { away(); return 'ts'; } }
class Last { function __destruct() { away(); } }
#[AllowDynamicProperties]
class Box { public $k; public $l = 1; }
function named($v) { $x = []; $x['k'] = $v; $x['l'] = 1; $x['m'] = 2; return $x; }
function row($v) { $x = []; $x[] = $v; $x[] = 1; $x[] = 2; return $x; }
function box($v) { $x = new Box; $x->k = $v; return $x; }
function dynamic($v) { $x = new Box; $x->late = $v; return $x; }
function proxy($v) { return (new ReflectionClass('Box'))->newLazyProxy(function () use ($v) { return box($v); }); }
function value() { return 5; }
function &text(&$a): string { return $a['k']; }
function &whole(&$a): int { return $a[0]; }
function &prop($o): string { return $o->k; }
function show($name, $run) {
    global $way, $done, $others, $a;
    $done = false;
    $others = [];
    try {
        $r = json_encode($run());
    } catch (Error $e) {
        $r = get_class($e) . ' ' . $e->getMessage();
    }
    foreach ($others as $i => $x) {
        $n = intdiv($i, 3);
        if ($x !== [['p' => $n, 'q' => 8000, 'r' => 9000], [$n, 8000, 9000], [16 => $n, 3 => 8000, 11 => 9000]][$i % 3]) {
            $r .= ' OTHERS CHANGED';
            break;
        }
    }
    $left = $a ?? null;
    if ($way === 'grown') {
        $left = is_array($left) ? array_slice($left, 0, 3, true) : (is_object($left) ? array_slice(get_object_vars($left), 0, 3, true) : $left);
    }
    echo "$way $name: $r | ", json_encode($left), $done ? '' : ' (nothing ran)', "\n";
}
foreach (['freed', 'unset', 'emptied', 'grown'] as $way) {
    $a = named('a-b'); show('post', function () { global $a; return $a['k']++; });
    $a = named('a-b'); show('pre', function () { global $a; return ++$a['k']; });
    $a = named(true); show('true', function () { global $a; return $a['k']++; });
    $a = named(null); show('null', function () { global $a; return $a['k']--; });
    $a = named(''); show('empty', function () { global $a; return --$a['k']; });
    $a = row('a-b'); show('list', function () { global $a; return ++$a[0]; });
    $a = named(named('a-b')); show('nested', function () { global $a; return ++$a['k']['k']; });
    $a = named(named('a-b')); show('missing', function () { global $a; return $a['k']['z']--; });
    $a = named(row('a-b')); show('float key', function () { global $a; return ++$a['k'][0.5]; });
    $a = named('a-b'); $ref = &$a['k']; show('reference', function () { global $a; return ++$a['k']; }); echo $ref, "\n"; unset($ref);
    $a = named(named('abc')); show('append', function () { global $a; return $a['k']['k'] .= new Text; });
    $a = named(named(new Text)); show('append to', function () { global $a; return $a['k']['k'] .= 'x'; });
    $a = named(named(5.5)); show('modulo', function () { global $a; return $a['k']['k'] %= 2; });
    $a = named(named(5)); show('undefined', function () { global $a; return $a['k']['k'] += $undefined; });
    $a = named(named(5)); show('undefined key', function () { global $a; return $a['k'][$undefined] = 1; });
    $a = named(named(named(5))); show('undefined key inside', function () { global $a; return $a['k'][$undefined]['k'] = 1; });
    $a = named(row(named('a-b'))); show('two', function () { global $a; return ++$a['k'][0.5]['k']; });
    $a = named('abcdef'); show('offset', function () { global $a; return $a['k'][1.5] = 'Z'; });
    $a = named('abcdef'); show('offset two', function () { global $a; return $a['k'][1] = 'ZZ'; });
    $a = named(false); show('false', function () { global $a; return $a['k']['n'] = 1; });
    $a = named(false); show('false append', function () { global $a; return $a['k'][] = $undefined; });
    $a = named(null); show('append undefined', function () { global $a; return $a['k'][] = $undefined; });
    $a = named(new Last); show('old value', function () { global $a; return $a['k'] = 5; });
    $a = named(named(new Last)); show('old value inside', function () { global $a; return $a['k']['k'] = 5; });
    $a = named(new Text); show('return text', function () { global $a; $r = &text($a); return $r; });
    $a = row(5.5); show('return whole', function () { global $a; $r = &whole($a); return $r; });
    $a = row(5.5); show('return value', function () { global $a; return whole($a); });
    $a = box(new Text); show('return property', function () { global $a; $r = &prop($a); return $r; });
    $a = box('a-b'); show('property', function () { global $a; return $a->k++; });
    $a = box(named('a-b')); show('property list', function () { global $a; return ++$a->k['k']; });
    $a = box(named('abc')); show('property list append', function () { global $a; return $a->k['k'] .= new Text; });
    $a = dynamic(named('abc')); show('dynamic list append', function () { global $a; return $a->late['k'] .= new Text; });
    $a = dynamic(named(5)); show('unset undefined in a property', function () { global $a; unset($a->late[$undefined]); });
    $a = proxy(named('abc')); show('proxy', function () { global $a; return ++$a->k['k']; });
    $a = proxy(named('abc')); show('proxy undefined', function () { global $a; return $a->k['k'] = $undefined; });
    $a = dynamic('a-b'); show('dynamic', function () { global $a; return ++$a->late; });
    $a = named(box('a-b')); show('object inside', function () { global $a; return ++$a['k']->k; });
    $a = named(named(5)); show('unset undefined', function () { global $a; unset($a['k'][$undefined]); });
    $a = named(box('abc')); show('property undefined', function () { global $a; return $a['k']->k = $undefined; });
    $a = named(box('abc')); show('property append undefined', function () { global $a; return $a['k']->k .= $undefined; });
    $a = named(box('abc')); show('property named', function () { global $a; return $a['k']->{new Text} = 5; });
    $a = named(box('abc')); show('property named undefined', function () { global $a; return $a['k']->$undefined = 5; });
    $a = named(box('abc')); show('property named append', function () { global $a; return $a['k']->{new Text} .= 'x'; });
    $a = named(box('abc')); show('property named up', function () { global $a; return $a['k']->{new Text}++; });
    $a = named(box('abc')); show('property named inside', function () { global $a; return $a['k']->{new Text}['x'] = 5; });
    $a = named(box('abc')); $v = 5; show('property named reference', function () { global $a, $v; $a['k']->{new Text} = &$v; });
    $a = named(box(named(5))); show('property named unset', function () { global $a; unset($a['k']->{new Text}['x']); });
    $a = named(box(box('abc'))); show('object in a property', function () { global $a; return $a['k']->k->k = $undefined; });
    $a = named(named(5)); show('call by reference', function () { global $a; return $a['k']['k'] = &value(); });
    $a = 'a-b'; show('by name', function () { $n = 'a'; return [++$GLOBALS[$n]]; });
    $a = 'abc'; show('by name append', function () { $n = 'a'; return $GLOBALS[$n] .= new Text; });
}
echo "done\n";
"#;
