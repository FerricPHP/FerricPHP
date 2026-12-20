// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Constructs WordPress and MediaWiki use, compiled whole to C's ops
//! (ALIGNING_DATA.md, Faster, item 3): each script compiles whole (no
//! refusal, no op without a handler) and prints what C 8.5 prints.
use super::common;
use php_vm::VmOptions;
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs `source` as `t.php` (the array, string and preg functions
/// registered), asserting it compiled whole to C's ops, and returns its
/// output.
fn run_on_zend_ops(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let _ = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    assert_eq!(
        php_vm::zend_compile::unsupported_site(),
        0,
        "not compiled whole to C's ops: line {}, {}",
        php_vm::zend_compile::unsupported_line(),
        php_vm::zend_compile::unsupported_what()
    );
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

/// Runs `source` as `t.php` and returns its output (the files it includes
/// may run on the old ops: one using `$this` at file scope does).
fn run_script(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = common::vm_with_stdlib(&VmOptions::default(), Box::new(sink.clone()));
    let _ = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

/// `$GLOBALS[name]` and the auto globals written, incremented, unset, passed by
/// reference and assigned by reference (`ZEND_FETCH_W` and its kin with
/// `ZEND_FETCH_GLOBAL`, `ZEND_UNSET_VAR`, `ZEND_ISSET_ISEMPTY_VAR`), in the
/// main script and in functions, and `??=` on them.
#[test]
fn globals_written_by_name() {
    let out = run_on_zend_ops(
        r#"<?php
$a = 1;
$GLOBALS['a'] = 2;
echo $a, "\n";
$GLOBALS['b'] = 3;
echo $b, "\n";
$GLOBALS['c']['x'] = 4;
var_dump($c);
$GLOBALS['a'] .= 'z';
echo $a, "\n";
$n = 5;
$GLOBALS['n']++;
++$GLOBALS['n'];
$GLOBALS['n'] += 10;
echo $n, "\n";
unset($GLOBALS['n']);
var_dump(isset($n));
var_dump(isset($GLOBALS['a']), empty($GLOBALS['zz']), isset($GLOBALS['zz']), empty($GLOBALS['a']));
$_SERVER['FOO'] = 'bar';
echo $_SERVER['FOO'], "\n";
unset($_SERVER['FOO']);
var_dump(isset($_SERVER['FOO']));
$_GET = ['q' => 1];
var_dump($_GET);
$p = &$_GET;
$p['r'] = 2;
var_dump($_GET);
$_GET['q'] .= 'x';
$_GET['cnt'] = 0;
$_GET['cnt']++;
var_dump($_GET);
function f() {
    $GLOBALS['g'] = 'in f';
    $GLOBALS['a'] = 'a from f';
    unset($GLOBALS['b']);
    $_POST['k'] = 'v';
    return isset($GLOBALS['g']);
}
var_dump(f());
echo $g, "\n", $a, "\n";
var_dump(isset($b));
var_dump($_POST);
function byref(&$x) { $x = 'set by ref'; }
byref($_POST['k']);
byref($GLOBALS['h']);
var_dump($_POST, $h);
$arr = ['k' => [3, 1, 2]];
sort($arr['k']);
var_dump($arr);
echo reset($arr['k']), "\n";
echo end($arr['k']), "\n";
later($_SERVER['FOO2'] ?? 'x');
later2($_GET['q']);
later2($_ENV);
function later2(&$v) { $v = 'later2'; }
var_dump($_GET['q'], $_ENV);
function later($v) { echo "later: $v\n"; }
$name = 'dyn';
$GLOBALS[$name] = 5;
echo $dyn, "\n";
$o = new stdClass;
$GLOBALS['o']->p = 1;
$GLOBALS['o']->q['z'] = 2;
var_dump($o);
$GLOBALS['arr2'][] = 1;
$GLOBALS['arr2'][] = 2;
var_dump($arr2);
$x = 10;
$GLOBALS['rx'] = &$x;
$rx = 11;
echo $x, "\n";
$_SERVER = array_merge(['DEF' => 'd'], ['A' => 1]);
var_dump($_SERVER);
$GLOBALS[7] = 'seven';
var_dump($GLOBALS['7']);
unset($_ENV);
var_dump(isset($_ENV));
function g2() { $GLOBALS['zzz'] ??= 'dflt'; return $GLOBALS['zzz']; }
echo g2(), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"2
3
array(1) {
  ["x"]=>
  int(4)
}
2z
17
bool(false)
bool(true)
bool(true)
bool(false)
bool(false)
bar
bool(false)
array(1) {
  ["q"]=>
  int(1)
}
array(2) {
  ["q"]=>
  int(1)
  ["r"]=>
  int(2)
}
array(3) {
  ["q"]=>
  string(2) "1x"
  ["r"]=>
  int(2)
  ["cnt"]=>
  int(1)
}
bool(true)
in f
a from f
bool(false)
array(1) {
  ["k"]=>
  string(1) "v"
}
array(1) {
  ["k"]=>
  string(10) "set by ref"
}
string(10) "set by ref"
array(1) {
  ["k"]=>
  array(3) {
    [0]=>
    int(1)
    [1]=>
    int(2)
    [2]=>
    int(3)
  }
}
1
3
later: x
string(6) "later2"
string(6) "later2"
5
object(stdClass)#1 (2) {
  ["p"]=>
  int(1)
  ["q"]=>
  array(1) {
    ["z"]=>
    int(2)
  }
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
11
array(2) {
  ["DEF"]=>
  string(1) "d"
  ["A"]=>
  int(1)
}
string(5) "seven"
bool(false)
dflt
"#
    );
}

/// Functions declared inside a block or a function (`ZEND_DECLARE_FUNCTION`),
/// called by name once bound; `array_slice(func_get_args(), n)`
/// (`ZEND_FUNC_GET_ARGS` from `n`).
#[test]
fn functions_declared_at_run_time() {
    let out = run_on_zend_ops(
        r#"<?php
if (!function_exists('my_polyfill')) {
    function my_polyfill($x) { return "poly $x"; }
}
echo my_polyfill(1), "\n";
var_dump(function_exists('later_fn'));
function outer() {
    if (!function_exists('inner')) {
        function inner(...$a) { return array_slice(func_get_args(), 1); }
    }
    return inner(1, 2, 3);
}
var_dump(outer());
var_dump(outer());
function slicer($a, $b = 2) {
    var_dump(array_slice(func_get_args(), 0));
    var_dump(array_slice(func_get_args(), 1));
    var_dump(array_slice(func_get_args(), 5));
    var_dump(array_slice(func_get_args(), 1, 1));
    $n = 1;
    var_dump(array_slice(func_get_args(), $n));
}
slicer(1);
slicer(1, 2, 3, 4);
if (true) {
    function later_fn() { return __FUNCTION__; }
}
echo later_fn(), "\n";
$GLOBALS['zz'] ??= 'dflt';
echo $zz, "\n";
$_GET['k'] ??= 'kdef';
var_dump($_GET);
function g2() { $GLOBALS['zzz'] ??= 'dflt2'; return $GLOBALS['zzz']; }
echo g2(), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"poly 1
bool(false)
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(3)
}
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(3)
}
array(1) {
  [0]=>
  int(1)
}
array(0) {
}
array(0) {
}
array(0) {
}
array(0) {
}
array(4) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
  [3]=>
  int(4)
}
array(3) {
  [0]=>
  int(2)
  [1]=>
  int(3)
  [2]=>
  int(4)
}
array(0) {
}
array(1) {
  [0]=>
  int(2)
}
array(3) {
  [0]=>
  int(2)
  [1]=>
  int(3)
  [2]=>
  int(4)
}
later_fn
dflt
array(1) {
  ["k"]=>
  string(4) "kdef"
}
dflt2
"#
    );
}

/// `global $$name` at file scope (`ZEND_FETCH_W` with
/// `ZEND_FETCH_GLOBAL_LOCK`, then the local fetch and `ZEND_ASSIGN_REF`).
#[test]
fn global_variable_variables_at_file_scope() {
    let out = run_on_zend_ops(
        r#"<?php
$wgA = 1;
$keys = ['A', 'B', 'C'];
function show() { global $wgA, $wgB, $wgC; var_dump($wgA, $wgB, $wgC); }
foreach ($keys as $key) {
    $var = "wg$key";
    global $$var;
}
unset($key, $var);
var_dump(array_key_exists('wgB', $GLOBALS), $wgA);
$wgB = 2;
show();
$n = 'wgC';
global $$n;
$wgC = 3;
show();
global ${'wg' . 'D'};
var_dump(isset($wgD), array_key_exists('wgD', $GLOBALS));
"#,
    );
    assert_eq!(
        out,
        r#"bool(true)
int(1)
int(1)
int(2)
NULL
int(1)
int(2)
int(3)
bool(false)
bool(true)
"#
    );
}

/// `global` naming an auto global (`global $GLOBALS;`, as WordPress's
/// `Tests_Link_GetAdjacentPostLink::set_up()` has it, `global $_SERVER;`),
/// which `zend_try_compile_cv` makes no compiled variable: the global
/// fetched by name (`ZEND_FETCH_W` with `ZEND_FETCH_GLOBAL_LOCK`, then with
/// `ZEND_FETCH_GLOBAL`) and made a reference to itself, in functions, a
/// method and at file scope, by literal and by computed name. `$GLOBALS`,
/// no variable of the global table, gets a `null` entry there. Expected
/// output from C 8.5.
#[test]
fn global_auto_globals() {
    let out = run_on_zend_ops(
        r#"<?php
$gx = 'top';
function f() {
    global $GLOBALS;
    var_dump(get_defined_vars(), $GLOBALS['gx']);
}
var_dump(array_key_exists('GLOBALS', $GLOBALS));
f();
var_dump(array_key_exists('GLOBALS', $GLOBALS), $GLOBALS['GLOBALS']);
function g() {
    global $_SERVER, $_GET, $x;
    $_SERVER['FOO'] = 'bar';
    $_GET['k'] = 'v';
    $x = 5;
    var_dump(array_keys(get_defined_vars()));
}
g();
var_dump($_SERVER['FOO'], $_GET['k'], $x);
class T {
    function set_up() {
        global $GLOBALS, $_ENV;
        $GLOBALS['y'] = 'from method';
    }
}
(new T)->set_up();
var_dump($y);
function k() {
    global ${'_SER' . 'VER'}, ${'GLO' . 'BALS'};
    var_dump(array_keys(get_defined_vars()));
}
k();
global $GLOBALS, $_COOKIE;
var_dump(array_key_exists('GLOBALS', get_defined_vars()));
"#,
    );
    assert_eq!(
        out,
        r#"bool(false)
array(0) {
}
string(3) "top"
bool(true)
NULL
array(1) {
  [0]=>
  string(1) "x"
}
string(3) "bar"
string(1) "v"
int(5)
string(11) "from method"
array(0) {
}
bool(true)
"#
    );
}

/// `$cls::method()` (`ZEND_FETCH_CLASS`, `ZEND_INIT_STATIC_METHOD_CALL` on
/// its `VAR`, cached per class) with its errors; `$GLOBALS` read whole
/// (`ZEND_FETCH_GLOBALS`) in the table's order, a shared reference kept.
#[test]
fn static_calls_on_a_fetched_class() {
    let out = run_on_zend_ops(
        r#"<?php
class A {
    public static function make($x) { return static::class . ":$x"; }
    public static function hello() { return "hello from " . static::class; }
    public function inst() { return "inst " . get_class($this); }
    public function callViaVar() { $c = 'A'; return $c::inst2(); }
    public function inst2() { return "inst2 this=" . get_class($this); }
}
class B extends A {}
foreach (['A', 'B'] as $cls) {
    echo $cls::make(1), "\n";
    echo $cls::hello(), "\n";
}
$o = new B;
echo $o::hello(), "\n";
$name = 'B';
echo $name::make(2), "\n";
echo (new A)->callViaVar(), "\n";
try {
    $missing = 'NoSuchClass';
    $missing::foo();
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
try {
    $n = 'A';
    $n::nope();
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
try {
    $n = 'A';
    $n::inst();
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
for ($i = 0; $i < 3; $i++) {
    $c = $i % 2 ? 'A' : 'B';
    echo $c::make($i), "\n";
}
var_dump(array_key_exists('name', $GLOBALS), count($GLOBALS) > 5);
$keys = array_keys($GLOBALS);
echo implode(',', array_slice($keys, array_search('cls', $keys), 5)), "\n";
function inner() { return isset($GLOBALS['o']) ? get_class($GLOBALS['o']) : 'none'; }
echo inner(), "\n";
$ref = 1;
$r2 = &$ref;
$g = $GLOBALS;
$g['ref'] = 99;
echo $ref, "\n";
"#,
    );
    assert_eq!(
        out,
        r#"A:1
hello from A
B:1
hello from B
hello from B
B:2
inst2 this=A
Error: Class "NoSuchClass" not found
Error: Call to undefined method A::nope()
Error: Non-static method A::inst() cannot be called statically
B:0
A:1
B:2
bool(true)
bool(true)
cls,o,name,missing,e
B
99
"#
    );
}

/// `goto` (`ZEND_GOTO` made a jump by `zend_resolve_goto_label`): out of
/// nested `foreach` loops and a `switch` (their frees kept), within a
/// loop body (the loop's free dropped), backwards, at file scope.
#[test]
fn goto_out_of_and_within_loops() {
    let out = run_on_zend_ops(
        r#"<?php
function scan($s) {
    $i = 0;
    $n = strlen($s);
    $out = [];
    while ($i < $n) {
        $c = ord($s[$i]);
        if ($c >= 0x80) {
            goto invalid;
        }
        $out[] = $s[$i];
        $i++;
        continue;
        invalid:
        $out[] = '?';
        $i++;
    }
    return implode('', $out);
}
echo scan("ab\xffc"), "\n";
function nested($arr) {
    foreach ($arr as $k => $v) {
        foreach ($v as $w) {
            if ($w === 'stop') {
                goto done;
            }
            echo "$k:$w ";
        }
    }
    done:
    echo "\n";
    return 'ok';
}
echo nested(['a' => [1, 2], 'b' => [3, 'stop', 4]]), "\n";
function sw($x) {
    switch ($x) {
        case 1:
            goto one;
        default:
            echo "default\n";
    }
    return 'none';
    one:
    return 'one';
}
echo sw(1), sw(2), "\n";
function loopback() {
    $i = 0;
    again:
    $i++;
    if ($i < 3) goto again;
    return $i;
}
echo loopback(), "\n";
function within($a) {
    foreach ($a as $v) {
        if ($v > 1) goto skip;
        echo $v;
        skip:
        echo ",";
    }
    echo "\n";
}
within([1, 2, 3]);
$x = 0;
top:
$x++;
if ($x < 2) goto top;
echo "x=$x\n";
"#,
    );
    assert_eq!(
        out,
        r#"ab?c
a:1 a:2 b:3 
ok
onedefault
none
3
1,,,
x=2
"#
    );
}

/// A namespaced call to a function with a frameless form
/// (`ZEND_JMP_FRAMELESS`): the global one's frameless call when the
/// namespaced one does not exist, else the namespaced one; a dynamic
/// property name on a fetched container.
#[test]
fn namespaced_frameless_calls() {
    let out = run_on_zend_ops(
        r#"<?php
namespace WpOrg\Requests;
if (class_exists('WpOrg\Requests\Autoload') === false) {
    echo "no Autoload class\n";
}
var_dump(strlen('abc'), in_array(2, [1, 2, 3]), str_replace('a', 'b', 'aaa'), is_array([]));
var_dump(dirname('/a/b/c'), implode(',', [1, 2]), min(3, 1, 2));
function strlen($s) { return 'ns strlen ' . \strlen($s); }
var_dump(strlen('xyz'));
for ($i = 0; $i < 2; $i++) {
    var_dump(in_array($i, [1]));
}
function check($x) { return is_int($x) ? 'int' : 'other'; }
echo check(5), "\n";
$o = new \stdClass;
$items = [$o, new \stdClass];
$args = ['output_key' => 'db_id'];
$i = 7;
foreach ($items as $k => $item) {
    $items[$k]->{$args['output_key']} = $i++;
}
var_dump($items);
$arr = [['x' => new \stdClass]];
$arr[0]['x']->{'dyn' . 'name'} = 'v';
var_dump($arr);
"#,
    );
    assert_eq!(
        out,
        r#"no Autoload class
string(11) "ns strlen 3"
bool(true)
string(3) "bbb"
bool(true)
string(4) "/a/b"
string(3) "1,2"
int(1)
string(11) "ns strlen 3"
bool(false)
bool(true)
int
array(2) {
  [0]=>
  object(stdClass)#1 (1) {
    ["db_id"]=>
    int(7)
  }
  [1]=>
  object(stdClass)#2 (1) {
    ["db_id"]=>
    int(8)
  }
}
array(1) {
  [0]=>
  array(1) {
    ["x"]=>
    object(stdClass)#3 (1) {
      ["dynname"]=>
      string(1) "v"
    }
  }
}
"#
    );
}

/// Namespaced calls that fall back to builtins taking references
/// (`preg_match`, `str_replace`, `sort`): each send asks the callee; a
/// literal sent to one is the error.
#[test]
fn namespaced_calls_to_by_reference_builtins() {
    let out = run_on_zend_ops(
        r#"<?php
namespace A;
function f($s) {
    if (preg_match("/(a)/", $s, $m)) {
        return $m;
    }
    $r = str_replace("a", "b", $s, $count);
    return [$r, $count];
}
var_dump(f("xa"), f("y"));
$arr = [3, 1, 2];
sort($arr);
var_dump($arr, end($arr), reset($arr), key($arr));
$s = ['k' => [5, 4]];
rsort($s['k']);
var_dump($s);
function g(array $a) { return array_shift($a) . '|' . count($a); }
echo g([1, 2, 3]), "\n";
$q = [1, 2];
array_push($q, 3);
array_unshift($q, 0);
var_dump($q, array_pop($q));
preg_match_all('/\d/', 'a1b2', $mm);
var_dump($mm);
$out = []; str_replace(['a', 'b'], ['1', '2'], 'ab', $out['count']);
var_dump($out);
$str = 'hello';
var_dump(settype($str, 'array'), $str);
function sortit() { $x = [2, 1]; usort($x, fn($a, $b) => $a <=> $b); return $x; }
var_dump(sortit());
try { sort([3, 2]); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"array(2) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "a"
}
array(2) {
  [0]=>
  string(1) "y"
  [1]=>
  int(0)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
int(3)
int(1)
int(0)
array(1) {
  ["k"]=>
  array(2) {
    [0]=>
    int(5)
    [1]=>
    int(4)
  }
}
1|2
array(4) {
  [0]=>
  int(0)
  [1]=>
  int(1)
  [2]=>
  int(2)
  [3]=>
  int(3)
}
int(3)
array(1) {
  [0]=>
  array(2) {
    [0]=>
    string(1) "1"
    [1]=>
    string(1) "2"
  }
}
array(1) {
  ["count"]=>
  int(2)
}
bool(true)
array(1) {
  [0]=>
  string(5) "hello"
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
Error: sort(): Argument #1 ($array) could not be passed by reference
"#
    );
}

/// A call's result sent to a parameter a known callee takes by reference
/// (`ZEND_SEND_VAR_NO_REF`): the notice "Only variables should be passed by
/// reference", none for a function returning by reference; `$GLOBALS` sent
/// to one is the error.
#[test]
fn call_results_sent_by_reference() {
    let out = run_on_zend_ops(
        r#"<?php
set_error_handler(function ($no, $str) { echo "[$no] $str\n"; return true; });
function parts() { return ['a', 'b', 'c']; }
function &refparts() { static $p = ['x', 'y']; return $p; }
echo end(explode(',', 'p,q,r')), "\n";
echo reset(parts()), "\n";
echo array_pop(refparts()), "\n";
var_dump(refparts());
function takesref(&$a) { $a[] = 'added'; return count($a); }
echo takesref(parts()), "\n";
echo takesref(refparts()), "\n";
var_dump(refparts());
$o = new class { function m() { return [1, 2]; } static function s() { return [3]; } };
echo end($o->m()), "\n";
echo end($o::s()), "\n";
try { echo end($GLOBALS), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { echo end(parts()), "\n"; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"[8] Only variables should be passed by reference
r
[8] Only variables should be passed by reference
a
y
array(1) {
  [0]=>
  string(1) "x"
}
[8] Only variables should be passed by reference
4
2
array(2) {
  [0]=>
  string(1) "x"
  [1]=>
  string(5) "added"
}
[8] Only variables should be passed by reference
2
[8] Only variables should be passed by reference
3
end(): Argument #1 ($array) could not be passed by reference
[8] Only variables should be passed by reference
c
"#
    );
}

/// `foreach` by reference over an auto global and `$GLOBALS[name]`.
#[test]
fn foreach_by_reference_over_globals() {
    let out = run_on_zend_ops(
        r#"<?php
$_POST = ['a' => ' x ', 'b' => ' y '];
foreach ($_POST as $k => &$v) {
    $v = trim($v);
}
unset($v);
var_dump($_POST);
$GLOBALS['cfg'] = [1, 2, 3];
foreach ($GLOBALS['cfg'] as &$n) {
    $n *= 10;
}
unset($n);
var_dump($cfg);
function f() {
    foreach ($GLOBALS['cfg'] as $i => &$n) {
        $n += $i;
    }
    unset($n);
    return $GLOBALS['cfg'];
}
var_dump(f());
"#,
    );
    assert_eq!(
        out,
        r#"array(2) {
  ["a"]=>
  string(1) "x"
  ["b"]=>
  string(1) "y"
}
array(3) {
  [0]=>
  int(10)
  [1]=>
  int(20)
  [2]=>
  int(30)
}
array(3) {
  [0]=>
  int(10)
  [1]=>
  int(21)
  [2]=>
  int(32)
}
"#
    );
}

/// `$this->m()` of a private or final method declared so far (known: its
/// sends and `ZEND_DO_UCALL`), `self::m()`; `self::`, `static::`,
/// `parent::` constants (one declared before, folded; a deprecated one
/// fetched); `parent::__construct()` (the method operand unused: "Cannot call
/// constructor", the private one's error); enum cases through `self::`;
/// `call_user_func_array($f, array_slice($a, n, $len))` (`ZEND_SEND_ARRAY`
/// with the slice) and its errors.
#[test]
fn class_members_bound_at_compile_time() {
    let out = run_on_zend_ops(
        r#"<?php
class Base {
    const GREETING = 'hi';
    public $log = [];
    public function __construct($x) { $this->log[] = "Base::__construct($x)"; }
    protected function prot() { return 'prot'; }
}
class Child extends Base {
    const A = 1;
    const B = self::A + 1;
    const LIST = ['x', 'y'];
    #[\Deprecated]
    const OLD = 'old';
    private function priv($a, &$b) { $b = $a * 2; return "priv:$a"; }
    final public function fin() { return 'fin' . self::A; }
    public function __construct($x) {
        parent::__construct($x + 1);
        $this->log[] = 'Child::__construct';
    }
    public function run() {
        $out = [];
        $out[] = $this->priv(3, $r);
        $out[] = $r;
        $out[] = $this->fin();
        $out[] = $this->later();
        $out[] = self::A . self::B . static::A . parent::GREETING;
        $out[] = implode(',', self::LIST);
        $out[] = self::LATE;
        $out[] = self::stat(2);
        $out[] = Child::stat(3);
        $out[] = $this->prot();
        return implode('|', $out);
    }
    public static function stat($n) { return "stat$n"; }
    private function later() { return 'later'; }
    const LATE = 'late';
    public function old() { return self::OLD; }
}
class GrandChild extends Child {
    const A = 10;
    public function run2() { return static::A . '/' . self::A . '/' . parent::A; }
}
$c = new Child(1);
echo implode(';', $c->log), "\n";
echo $c->run(), "\n";
set_error_handler(function ($no, $str) { echo "[$no] $str\n"; return true; });
echo $c->old(), "\n";
$g = new GrandChild(5);
echo $g->run2(), "\n";
echo $g->run(), "\n";
class NoCtor {}
class Sub extends NoCtor {
    public function __construct() {
        try { parent::__construct(); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    }
}
new Sub;
class PrivCtor { private function __construct() {} public static function make() { return new static; } }
class PrivSub extends PrivCtor {
    public function __construct() {
        try { parent::__construct(); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    }
}
new PrivSub;
enum Suit: string {
    case Hearts = 'H';
    case Spades = 'S';
    const Wild = self::Spades;
    public function label() { return self::Hearts === $this ? 'red' : 'black'; }
    public static function wild() { return self::Wild->value; }
}
echo Suit::Hearts->label(), Suit::Spades->label(), Suit::wild(), "\n";
class Hooks {
    public $cbs = [];
    public function apply($value, ...$args) {
        array_unshift($args, $value);
        $out = [];
        foreach ($this->cbs as [$f, $n]) {
            $out[] = call_user_func_array($f, array_slice($args, 0, $n));
        }
        return $out;
    }
}
$h = new Hooks;
$h->cbs[] = [fn(...$a) => count($a) . ':' . implode(',', $a), 2];
$h->cbs[] = [fn(...$a) => count($a), 0];
$h->cbs[] = [fn(...$a) => implode(',', $a), 10];
$h->cbs[] = [fn(...$a) => implode(',', $a), -1];
var_dump($h->apply('v', 'a', 'b', 'c'));
function byref(&$x) { $x = 'changed'; }
$arr = ['orig'];
call_user_func_array('byref', array_slice($arr, 0, 1));
try { call_user_func_array('strlen', array_slice('notarray', 0, 1)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { call_user_func_array('strlen', array_slice(['abc'], 0, 'x')); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(call_user_func_array('max', array_slice([1, 5, 3, 9], 1, null)));
var_dump(call_user_func_array('max', array_slice([1, 5, 3, 9], 1, "2")));
"#,
    );
    assert_eq!(
        out,
        r#"Base::__construct(2);Child::__construct
priv:3|6|fin1|later|121hi|x,y|late|stat2|stat3|prot
[16384] Constant Child::OLD is deprecated
old
10/10/1
priv:3|6|fin1|later|1210hi|x,y|late|stat2|stat3|prot
Error: Cannot call constructor
Error: Cannot call private PrivCtor::__construct()
redblackS
array(4) {
  [0]=>
  string(5) "2:v,a"
  [1]=>
  int(0)
  [2]=>
  string(7) "v,a,b,c"
  [3]=>
  string(5) "v,a,b"
}
[2] byref(): Argument #1 ($x) must be passed by reference, value given
call_user_func_array(): Argument #2 ($args) must be of type array, string given
array_slice(): Argument #3 ($length) must be of type ?int, string given
int(9)
int(5)
"#
    );
}

/// `func_num_args()`, `func_get_args()` called by name in a namespace (the
/// caller's frame on C's ops, the errors at file scope and when called
/// dynamically); `$obj::CONST`; a call's result as a container written
/// through (`ZEND_SEPARATE`) or passed on; `array(&$this)`.
#[test]
fn namespaced_argument_functions_and_fetched_classes() {
    let out = run_on_zend_ops(
        r#"<?php
namespace MW\Msg;
class Message {
    const KIND = 'msg';
    public static function seq(...$keys) {
        if (func_num_args() == 1) {
            return 'one:' . implode(',', func_get_args());
        }
        return func_num_args() . ':' . implode(',', func_get_args()) . ':' . func_get_arg(1);
    }
    public function kind() { return $this::KIND . '/' . static::class; }
    public $labels;
    public function __construct() { $this->labels = new \stdClass; $this->labels->edit_item = 'Edit'; }
}
echo Message::seq('a'), "\n";
echo Message::seq('a', 'b', 'c'), "\n";
$m = new Message;
echo $m->kind(), "\n";
$cls = $m;
echo $cls::KIND, "\n";
function make() { return new Message; }
function esc($s) { return "<$s>"; }
echo esc(make()->labels->edit_item), "\n";
function setit(&$x) { $x = 'set'; }
$arr = ['k' => ['v' => 1]];
function &getarr() { static $a = ['x' => []]; return $a; }
getarr()['x'][] = 1;
getarr()['x'][] = 2;
var_dump(getarr());
class Q {
    public $vars = [];
    public function run() {
        $ret = $this->hook(array(&$this));
        return $ret === $this ? 'same' : 'other';
    }
    public function hook($args) { $args[0]->vars[] = 'hooked'; return $args[0]; }
}
$q = new Q;
echo $q->run(), " ", count($q->vars), "\n";
try { echo func_num_args(); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
function g() { return \func_num_args(); }
echo g(1, 2, 3), "\n";
$f = 'func_num_args';
function h() { global $f; try { return $f(); } catch (\Error $e) { return $e->getMessage(); } }
echo h(), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"one:a
3:a,b,c:b
msg/MW\Msg\Message
msg
<Edit>
array(1) {
  ["x"]=>
  array(2) {
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
}
same 1
Error: func_num_args() must be called from a function context
3
Cannot call func_num_args() dynamically
"#
    );
}

/// `$o->$name` passed to an unknown callee, `isset($this->$name)`,
/// `unset($this->$name)` (`__isset`, `__unset`); `instanceof` a class
/// expression (no autoload, a missing class no instance's) and `self`,
/// `static`; a static property passed by reference
/// (`ZEND_FETCH_STATIC_PROP_W` taking a reference).
#[test]
fn computed_property_names_and_instanceof() {
    let out = run_on_zend_ops(
        r#"<?php
class P { public $a = 1; public $b = ['x' => 2]; public static $sp = 'static'; }
function show(...$v) { return implode(',', array_map(fn($x) => is_array($x) ? 'arr' : (string)$x, $v)); }
class W {
    public $p;
    public $data = ['k' => 'v'];
    public function __construct() { $this->p = new P; }
    public function __isset($n) { return isset($this->data[$n]); }
    public function __unset($n) { unset($this->data[$n]); }
    public function test($name) {
        $out = [];
        $out[] = show($this->p->$name);
        $f = 'b';
        $out[] = show($this->p->$f['x']);
        $out[] = isset($this->$name) ? 'set' : 'unset';
        $out[] = isset($this->k) ? 'kset' : 'kunset';
        unset($this->k);
        $out[] = isset($this->k) ? 'kset' : 'kunset';
        $prop = 'p';
        unset($this->$prop->a);
        $out[] = isset($this->p->a) ? 'aset' : 'aunset';
        return implode('|', $out);
    }
    public function check($o) {
        return [$o instanceof self, $o instanceof static, $o instanceof P];
    }
}
$w = new W;
echo $w->test('a'), "\n";
$cls = 'P';
$missing = 'Nope';
$p = new P;
var_dump($p instanceof $cls, $p instanceof $missing, $p instanceof $w, $w instanceof $p);
var_dump($w->check($w), $w->check($p));
function byref(&$x) { $x = 'byref'; }
byref(P::$sp);
echo P::$sp, "\n";
echo show(P::$sp), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"1|2|unset|kset|kunset|aunset
bool(true)
bool(false)
bool(false)
bool(false)
array(3) {
  [0]=>
  bool(true)
  [1]=>
  bool(true)
  [2]=>
  bool(false)
}
array(3) {
  [0]=>
  bool(false)
  [1]=>
  bool(false)
  [2]=>
  bool(true)
}
byref
byref
"#
    );
}

/// A static property as the container of an element or property write
/// (`ZEND_FETCH_STATIC_PROP_W` and its kin giving its slot, `IS_INDIRECT`):
/// typed ones' auto-initialization check, an uninitialized one's null,
/// `private(set)`, `??=`, `.=`, `unset`, `&`, `++`, and an unknown callee's
/// by-reference argument.
#[test]
fn static_properties_as_containers() {
    let out = run_on_zend_ops(
        r#"<?php
class A { public static ?A $obj; public static int $i; public static ?array $arr; public static $plain; public static array $a2 = [];
  static function t() {
    try { self::$obj->p = 1; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { self::$i[] = 1; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    self::$arr[] = 1; var_dump(self::$arr);
    self::$plain['x']['y'] = 2; var_dump(self::$plain);
    self::$a2['k'] ??= 5; self::$a2['k'] .= 'z'; var_dump(self::$a2);
    unset(self::$a2['k'], self::$plain['x']['y']); var_dump(self::$a2, self::$plain);
    $r = &self::$a2['q']; $r = 9; var_dump(self::$a2);
    self::$a2['n'][] = 1; self::$a2['n'][0]++; var_dump(self::$a2['n']);
    try { $x = self::$i['a']; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
  }
}
A::t();
class B { public $x; public private(set) static array $p = []; public private(set) static ?B $o = null; static function init() { self::$o = new B; } }
B::init();
try { B::$p[] = 1; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
B::$o->x = 1; var_dump(B::$o);
function takes(&$r) { $r[] = 'taken'; }
namespace\takes(A::$a2['m']); var_dump(A::$a2['m']);
"#,
    );
    assert_eq!(
        out,
        r#"Error: Attempt to assign property "p" on null
TypeError: Cannot auto-initialize an array inside property A::$i of type int
array(1) {
  [0]=>
  int(1)
}
array(1) {
  ["x"]=>
  array(1) {
    ["y"]=>
    int(2)
  }
}
array(1) {
  ["k"]=>
  string(2) "5z"
}
array(0) {
}
array(1) {
  ["x"]=>
  array(0) {
  }
}
array(1) {
  ["q"]=>
  &int(9)
}
array(1) {
  [0]=>
  int(2)
}
Error: Typed static property A::$i must not be accessed before initialization
Error: Cannot indirectly modify private(set) property B::$p from global scope
object(B)#1 (1) {
  ["x"]=>
  int(1)
}
array(1) {
  [0]=>
  string(5) "taken"
}
"#
    );
}

/// `$this[...]` read, tested, written, appended, unset and compound-assigned
/// (`ZEND_FETCH_THIS` into a `VAR` for writing) on an `ArrayAccess` object.
#[test]
fn this_as_an_element_container() {
    let out = run_on_zend_ops(
        r#"<?php
class PA implements ArrayAccess {
  public $d = [];
  function offsetExists($o): bool { echo "exists($o) "; return isset($this->d[$o]); }
  function offsetGet($o): mixed { echo "get($o) "; return $this->d[$o] ?? null; }
  function offsetSet($o, $v): void { echo "set(" . var_export($o, true) . ") "; if ($o === null) { $this->d[] = $v; } else { $this->d[$o] = $v; } }
  function offsetUnset($o): void { echo "unset($o) "; unset($this->d[$o]); }
  public function merge($other) {
    foreach ($other as $name => $value) { if (!isset($this[$name])) { $this[$name] = $value; } }
    var_dump($this['x'] ?? null, empty($this['x']), $this['y']);
    unset($this['x']);
    $this[] = 'appended';
    $this['s'] = 'a'; $this['s'] .= 'b';
    var_dump($this->d);
  }
}
(new PA)->merge(['x' => 1, 'y' => 2]);
"#,
    );
    assert_eq!(
        out,
        r#"exists(x) set('x') exists(y) set('y') exists(x) get(x) exists(x) get(x) get(y) int(1)
bool(false)
int(2)
unset(x) set(NULL) set('s') get(s) set('s') array(3) {
  ["y"]=>
  int(2)
  [0]=>
  string(8) "appended"
  ["s"]=>
  string(2) "ab"
}
"#
    );
}

/// Functions returning by reference with a return type
/// (`ZEND_VERIFY_RETURN_TYPE` on the variable's slot, a coercion written
/// there), a static call's reference returned, and `&__get` returning a
/// computed property.
#[test]
fn by_reference_returns_with_types() {
    let out = run_on_zend_ops(
        r#"<?php
class O { public $mExternalLinks = []; public $s = "5";
  public function &getExternalLinks(): array { return $this->mExternalLinks; }
  public function &num(): int { return $this->s; }
  public static function &st(): ?array { static $a = null; return $a; }
  public function &viaStatic(): ?array { return self::st(); }
}
$o = new O; $l = &$o->getExternalLinks(); $l[] = 1; var_dump($o->mExternalLinks);
$n = &$o->num(); var_dump($n, $o->s); $n = 7; var_dump($o->s);
$s = &O::st(); $s = [1]; var_dump(O::st());
$v = &$o->viaStatic(); var_dump($v);
function &bad(): int { static $x = "abc"; return $x; }
try { bad(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
class U { public function &__get($name) { if (!property_exists($this, $name)) { $this->$name = null; return $this->$name; } return $this->$name; } }
$u = new U; var_dump($u->foo); $f = &$u->bar; $f = 3; var_dump($u->bar);
"#,
    );
    assert_eq!(
        out,
        r#"array(1) {
  [0]=>
  int(1)
}
int(5)
int(5)
int(7)
array(1) {
  [0]=>
  int(1)
}
array(1) {
  [0]=>
  int(1)
}
bad(): Return value must be of type int, string returned

Deprecated: Creation of dynamic property U::$foo is deprecated in t.php on line 14
NULL

Deprecated: Creation of dynamic property U::$bar is deprecated in t.php on line 14
int(3)
"#
    );
}

/// `assert()` called in a namespace (`ZEND_ASSERT_CHECK`, then the call by
/// name with the assertion's source as its message), named arguments too.
#[test]
fn assert_in_a_namespace() {
    let out = run_on_zend_ops(
        r#"<?php
namespace NS;
class Q { public $open = "\n"; function f($piece) { assert( $piece->open === "\n" ); return 1; } }
var_dump((new Q)->f(new Q));
try { assert(1 === 2); } catch (\AssertionError $e) { echo $e->getMessage(), "\n"; }
try { assert(false, "custom"); } catch (\AssertionError $e) { echo $e->getMessage(), "\n"; }
try { assert(description: "named", assertion: false); } catch (\AssertionError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"int(1)
assert(1 === 2)
custom
named
"#
    );
}

/// `Cls::$name()` (`ZEND_INIT_STATIC_METHOD_CALL` with the name an operand):
/// `__callStatic`, `self::`, a fetched class, and the errors of a name that
/// is not a string or is undefined.
#[test]
fn static_calls_by_a_computed_method_name() {
    let out = run_on_zend_ops(
        r#"<?php
class CPF { static function foo($p, $n) { return "foo $p"; } public function inst() { return "inst"; } public static function __callStatic($n, $a) { return "magic $n"; } }
class CM { static function expand($id) { return CPF::$id(1, null); } static function viaSelf($m) { return self::$m(); } static function bar() { return 'bar'; } }
var_dump(CM::expand('foo'), CM::expand('nope'), CM::viaSelf('bar'));
$cls = 'CPF'; $m = 'foo'; var_dump($cls::$m(2, 3));
try { $m = 5; CPF::$m(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
function undef() { return CPF::$nothing(); }
try { undef(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"string(5) "foo 1"
string(10) "magic nope"
string(3) "bar"
string(5) "foo 2"
Method name must be a string

Warning: Undefined variable $nothing in t.php on line 7
Method name must be a string
"#
    );
}

/// List assignments taking elements by reference
/// (`zend_propagate_list_refs`, `ZEND_FETCH_LIST_W`, `ZEND_MAKE_REF`): in
/// `foreach` (by reference then), nested, from a variable and from a call
/// (the notice), and a string offset's error.
#[test]
fn list_elements_by_reference() {
    let out = run_on_zend_ops(
        r#"<?php
function f($errors, $arr) {
  foreach ($errors as ['type' => &$type, 'message' => $key, 'params' => [$p, &$q]]) { $type = $type . '!'; $q = $q * 10; }
  var_dump($errors);
  [$a, [&$b, $c]] = $arr; $b = 'B'; var_dump($arr);
  [&$d] = $arr; $d = 'D'; var_dump($arr[0]);
  return $errors;
}
f([['type' => 'a', 'message' => 'm', 'params' => [1, 2]], ['type' => 'b', 'message' => 'n', 'params' => [3, 4]]], [0, [1, 2]]);
class E { public $errors = [['type' => 'a', 'message' => 'm']]; function g() { foreach ($this->errors as ['type' => &$t]) { $t = 'z'; } var_dump($this->errors); } }
(new E)->g();
function r() { return [1, 2]; }
[&$x, $y] = r(); var_dump($x, $y);
try { $a = [0]; $v = 'b'; $i = 0; [&$a[$i++]] = $v; } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"array(2) {
  [0]=>
  array(3) {
    ["type"]=>
    string(2) "a!"
    ["message"]=>
    string(1) "m"
    ["params"]=>
    array(2) {
      [0]=>
      int(1)
      [1]=>
      int(20)
    }
  }
  [1]=>
  array(3) {
    ["type"]=>
    &string(2) "b!"
    ["message"]=>
    string(1) "n"
    ["params"]=>
    array(2) {
      [0]=>
      int(3)
      [1]=>
      &int(40)
    }
  }
}
array(2) {
  [0]=>
  int(0)
  [1]=>
  array(2) {
    [0]=>
    &string(1) "B"
    [1]=>
    int(2)
  }
}
string(1) "D"
array(1) {
  [0]=>
  array(2) {
    ["type"]=>
    &string(1) "z"
    ["message"]=>
    string(1) "m"
  }
}

Notice: Attempting to set reference to non referenceable value in t.php on line 13
int(1)
int(2)
Cannot create references to/from string offsets
"#
    );
}

/// An element of a class constant passed to a callee unknown at compile
/// time (`ZEND_FETCH_DIM_FUNC_ARG` of a temporary): read for a by-value
/// parameter, "Cannot use temporary expression in write context" for a
/// by-reference one.
#[test]
fn temporary_elements_passed_to_unknown_callees() {
    let out = run_on_zend_ops(
        r#"<?php
namespace NS;
class K { const STAGES = [10, 20]; const MAP = ['a' => ['b' => 'c']]; }
var_dump(range(K::STAGES[0], 12), strtoupper(K::MAP['a']['b']));
function byref(&$r) { $r = 1; }
try { byref(K::STAGES[1]); } catch (\Error $e) { echo $e->getMessage(), "\n"; }
class W { static function show($v) { return "shown $v"; } static function g() { return static::show(K::STAGES[1]); } }
var_dump(W::g());
"#,
    );
    assert_eq!(
        out,
        r#"array(3) {
  [0]=>
  int(10)
  [1]=>
  int(11)
  [2]=>
  int(12)
}
string(1) "C"
Cannot use temporary expression in write context
string(8) "shown 20"
"#
    );
}

/// Trait methods on C's ops (compiled with the scope unknown, each using
/// class running its own copy, `zend_add_trait_method`): `__CLASS__`,
/// `self::class`, `static::`, `__TRAIT__`, `__METHOD__`, static variables
/// and properties per class, aliases, private methods, closures,
/// `parent::`, a trait using a trait, and a typed static property's error.
#[test]
fn traits_on_c_ops() {
    let out = run_on_zend_ops(
        r#"<?php
trait Counter {
    private static $instances = 0;
    public $tag = 'T';
    const KIND = 'trait-const';
    public function hello() {
        static $calls = 0;
        $calls++;
        return __CLASS__ . ' ' . self::class . ' ' . static::class . ' ' . __TRAIT__ . ' ' . __METHOD__ . ' ' . __FUNCTION__ . " calls=$calls";
    }
    public static function make() { self::$instances++; return new static; }
    public static function count() { return self::$instances; }
    private function secret() { return 'secret of ' . get_class($this); }
    public function reveal() { return $this->secret() . ' ' . self::KIND . ' ' . static::KIND; }
    public function closure() { return function () { return __CLASS__ . '/' . get_class($this) . '/' . self::class; }; }
    abstract public function name(): string;
    public function viaParent() { return parent::who(); }
}
class Base { public function who() { return 'Base::who'; } }
class A extends Base { use Counter; public function name(): string { return 'A'; } }
class B extends Base { use Counter { hello as protected; hello as greet; } public function name(): string { return 'B'; } public function callHello() { return $this->hello(); } }
trait Outer { use Counter; public function outer() { return 'outer ' . __CLASS__ . ' ' . $this->hello(); } }
class C extends Base { use Outer; public function name(): string { return 'C'; } }
$a = A::make(); $a2 = A::make(); $b = B::make();
echo $a->hello(), "\n", $a->hello(), "\n", $b->greet(), "\n", $b->callHello(), "\n";
echo A::count(), ' ', B::count(), "\n";
echo $a->reveal(), "\n", $b->reveal(), "\n";
echo ($a->closure())(), "\n", ($b->closure())(), "\n";
echo $a->viaParent(), "\n";
$c = new C; echo $c->outer(), "\n", $c->hello(), "\n";
try { $b->hello(); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
trait TB { public function aliased() { return debug_backtrace()[0]['function']; } }
class D { use TB { aliased as renamed; } }
echo (new D)->renamed(), "\n", (new D)->aliased(), "\n";
trait T { public static ?T2 $obj; public function f() { try { self::$obj->p = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; } } }
class T2 { use T; }
(new T2)->f();
trait Memo {
    private array $cache = [];
    public function get(string $k, callable $f) { return $this->cache[$k] ??= $f($k); }
    public static function st() { return static::class . '|' . self::class; }
}
class M1 { use Memo; }
class M2 extends M1 {}
$m = new M2;
echo $m->get('x', fn($k) => strtoupper($k)), $m->get('x', fn($k) => 'no'), "\n";
echo M2::st(), ' ', M1::st(), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"A A A Counter Counter::hello hello calls=1
A A A Counter Counter::hello hello calls=2
B B B Counter Counter::hello hello calls=1
B B B Counter Counter::hello hello calls=1
2 1
secret of A trait-const trait-const
secret of B trait-const trait-const
A/A/A
B/B/B
Base::who
outer C C C C Counter Counter::hello hello calls=1
C C C Counter Counter::hello hello calls=2
Error: Call to protected method B::hello() from global scope
renamed
aliased
Attempt to assign property "p" on null
XX
M2|M1 M1|M1
"#
    );
}

/// `$$name` in functions (`ZEND_FETCH_*` with `ZEND_FETCH_LOCAL` on the
/// function's symbol table, made by `zend_rebuild_symbol_table`): read,
/// written, compound-assigned, incremented, as a container, by reference,
/// `isset`/`unset`, `global $$name`, `$$name` naming `this`, a `foreach`
/// target; `get_defined_vars()` after.
#[test]
fn variable_variables_in_functions() {
    let out = run_on_zend_ops(
        r#"<?php
function f($a) {
    $n = 'a'; $m = 'dyn';
    echo $$n, "\n";
    $$m = 'made';
    echo $dyn ?? 'unset', " ", $$m, "\n";
    $$m .= '+'; $$n++;
    var_dump($a, $$m, isset($$m), empty($$m), isset($$x));
    $k = 'arr'; $$k['x'] = 1; $$k['y'][] = 2; var_dump($arr);
    $r = &$$m; $r = 'via ref'; var_dump($dyn);
    unset($$m); var_dump(isset($dyn));
    $u = 'undefined_one'; var_dump($$u);
    $t = 'this'; var_dump(isset($$t));
    try { $$t = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
    $g = 'gv'; global $$g; var_dump($gv); $gv = 'changed in f';
    foreach ([1, 2] as $$k) {} var_dump($arr);
    return get_defined_vars();
}
$gv = 'global value';
var_dump(f(5));
var_dump($gv);
class C { public $p = 1; function m() { $n = 'this'; return $$n->p; } }
var_dump((new C)->m());
$fn = function () { $v = 'w'; $$v = 3; return $w; }; var_dump($fn());
"#,
    );
    assert_eq!(
        out,
        r#"5
made made
int(6)
string(5) "made+"
bool(true)
bool(false)
bool(false)
array(2) {
  ["x"]=>
  int(1)
  ["y"]=>
  array(1) {
    [0]=>
    int(2)
  }
}
string(7) "via ref"
bool(false)

Warning: Undefined variable $undefined_one in t.php on line 12
NULL
bool(false)
Cannot re-assign $this
string(12) "global value"
int(2)
array(11) {
  ["a"]=>
  int(6)
  ["n"]=>
  string(1) "a"
  ["m"]=>
  string(3) "dyn"
  ["k"]=>
  string(3) "arr"
  ["arr"]=>
  int(2)
  ["r"]=>
  string(7) "via ref"
  ["u"]=>
  string(13) "undefined_one"
  ["t"]=>
  string(4) "this"
  ["e"]=>
  object(Error)#1 (7) {
    ["message":protected]=>
    string(22) "Cannot re-assign $this"
    ["string":"Error":private]=>
    string(0) ""
    ["code":protected]=>
    int(0)
    ["file":protected]=>
    string(5) "t.php"
    ["line":protected]=>
    int(14)
    ["trace":"Error":private]=>
    array(1) {
      [0]=>
      array(4) {
        ["file"]=>
        string(5) "t.php"
        ["line"]=>
        int(20)
        ["function"]=>
        string(1) "f"
        ["args"]=>
        array(1) {
          [0]=>
          int(6)
        }
      }
    }
    ["previous":"Error":private]=>
    NULL
  }
  ["g"]=>
  string(2) "gv"
  ["gv"]=>
  &string(12) "changed in f"
}
string(12) "changed in f"
int(1)
int(3)
"#
    );
}

/// `compact()`, `extract()` and `get_defined_vars()` called from C's ops:
/// the caller's symbol table, its compiled variables read and written in
/// place (a backtrace shows the arguments as changed), `compact('this')`,
/// the dynamic call's error, at file scope too.
#[test]
fn compact_and_extract_on_c_ops() {
    let out = run_on_zend_ops(
        r#"<?php
function g($x, $y = 2) {
    $z = [1];
    var_dump(compact('x', ['y', ['z', 'nope']]));
    $n = extract(['x' => 10, 'new1' => 'n1', 'bad name' => 3, 'this' => 4, 'GLOBALS' => 5]);
    var_dump($n, $x, $new1);
    $a = ['p' => 1, 'q' => 2];
    extract($a, EXTR_PREFIX_ALL, 'pre'); var_dump($pre_p, $pre_q);
    extract(['x' => 99], EXTR_SKIP); var_dump($x);
    extract(['x' => 77, 'w' => 1], EXTR_IF_EXISTS); var_dump($x, isset($w));
    $src = ['ref' => 1]; extract($src, EXTR_REFS); $ref = 2; var_dump($src);
    var_dump(array_keys(get_defined_vars()));
    return compact('n');
}
var_dump(g(1));
class K { function m() { return compact('this'); } }
var_dump(array_keys((new K)->m()));
$top = 't'; var_dump(compact('top'));
extract(['topx' => 'tx']); var_dump($topx);
function dyn() { $f = 'compact'; try { $f('a'); } catch (Error $e) { echo $e->getMessage(), "\n"; } }
dyn();
function h() { $vv = 1; return array_keys(get_defined_vars()); } var_dump(h());
"#,
    );
    assert_eq!(
        out,
        r#"
Warning: compact(): Undefined variable $nope in t.php on line 4
array(3) {
  ["x"]=>
  int(1)
  ["y"]=>
  int(2)
  ["z"]=>
  array(1) {
    [0]=>
    int(1)
  }
}

Fatal error: Uncaught Error: Cannot re-assign $this in t.php:5
Stack trace:
#0 t.php(5): extract(Array)
#1 t.php(15): g(10)
#2 {main}
  thrown in t.php on line 5
"#
    );
}

/// A function's symbol table with references (`get_defined_vars()` unwraps a
/// reference only it holds), `extract(EXTR_REFS)`, `eval()` in a method and
/// a function, a closure's and a generator's own table.
#[test]
fn symbol_tables_of_functions_methods_and_generators() {
    let out = run_on_zend_ops(
        r#"<?php
function params($a, $b = 2) { $n = 'a'; $$n = 'changed'; return [func_get_args(), $a, compact('a', 'b')]; }
var_dump(params(1));
function refs() {
    $arr = ['k' => 1]; $r = &$arr; $x = 5; $y = &$x;
    $vars = get_defined_vars(); $vars['x'] = 99; var_dump($x);
    unset($y);
    var_dump(array_keys(get_defined_vars()));
    extract(['x' => 7], EXTR_REFS); var_dump($x);
    $src = ['s' => 1]; extract($src, EXTR_REFS); $s = 2; var_dump($src['s']);
}
refs();
class P { public $p = 'pp'; function viaEval() { return eval('return $this->p . " eval";'); } static function st() { $q = 'qq'; return eval('return $q;'); } }
$o = new P; var_dump($o->viaEval(), P::st());
function evals() { $e = 'E'; $code = '$made = $e . "!"; return $e;'; $r = eval($code); return [$r, $made]; }
var_dump(evals());
$c = function ($u) { $w = 'v'; $$w = $u; return compact('v', 'u'); }; var_dump($c(3));
$top1 = 1; $vn = 'top1'; $$vn++; var_dump($top1, compact('top1'));
var_dump(array_values(array_intersect(array_keys(get_defined_vars()), ["o", "c", "top1", "vn"])));
function gen() { $g = 'gg'; $n = 'g'; yield $$n; $$n = 'changed'; yield $g; extract(['h' => 'hh']); yield $h; }
foreach (gen() as $v) { var_dump($v); }
"#,
    );
    assert_eq!(
        out,
        r#"array(3) {
  [0]=>
  array(1) {
    [0]=>
    string(7) "changed"
  }
  [1]=>
  string(7) "changed"
  [2]=>
  array(2) {
    ["a"]=>
    string(7) "changed"
    ["b"]=>
    int(2)
  }
}
int(99)
array(4) {
  [0]=>
  string(3) "arr"
  [1]=>
  string(1) "r"
  [2]=>
  string(1) "x"
  [3]=>
  string(4) "vars"
}
int(7)
int(2)
string(7) "pp eval"
string(2) "qq"
array(2) {
  [0]=>
  string(1) "E"
  [1]=>
  string(2) "E!"
}
array(2) {
  ["v"]=>
  int(3)
  ["u"]=>
  int(3)
}
int(2)
array(1) {
  ["top1"]=>
  int(2)
}
array(4) {
  [0]=>
  string(1) "o"
  [1]=>
  string(1) "c"
  [2]=>
  string(4) "top1"
  [3]=>
  string(2) "vn"
}
string(2) "gg"
string(7) "changed"
string(2) "hh"
"#
    );
}

/// A reference as an assignment's value (`$a = ($b = &$c)`: `ZEND_ASSIGN` of a
/// `VAR` holding one copies its value), into an element, a property, an
/// array literal; a by-reference function's result assigned; writes through
/// an element that references its own container (`$a[] = &$a; $a[1] = null`),
/// nested, compound, in a method on `$this->p`, at file scope.
#[test]
fn assignments_through_references_to_the_container() {
    let out = run_on_zend_ops(
        r#"<?php
class A {
    public $p = ['x'];
    function m() {
        $this->p[] = &$this->p;
        $this->p[1] = null;
        var_dump($this->p);
    }
}
(new A)->m();
function &r() { static $x = 5; return $x; }
function f() {
    $chain = 9; $a = [0]; $o = new stdClass;
    $res = ($z = &$chain); $res = 0;
    $a[0] = ($y = &$chain); $a[0] = 1;
    $o->p = ($w = &$chain); $o->p = 2;
    $s = [($v = &$chain)]; $s[0] = 3;
    var_dump($chain, $a, $o, $s);
    $q = r(); $q = 6; var_dump(r());
    $b = ['x', 'y'];
    $b[] = &$b;
    $b[2] = 'z';
    var_dump($b);
    $c = ['k' => ['x']];
    $c['k'][] = &$c;
    $c['k'][1] = 4;
    var_dump($c);
    $d = ['x'];
    $d[] = &$d;
    $d[1] .= 'q';
    var_dump($d);
    $e = ['x'];
    $e[] = &$e;
    $e[1][0] = 'y';
    echo $e[0], "\n";
}
f();
$a = ['k1' => 'v1', 'k2' => 'v2'];
$a[] = &$a['k1']; $a[] = &$a;
$mapped = array_map(fn($v) => [$v], $a);
$same = array_map(null, $a);
$a[0] = null;
echo gettype($a), "\n";
$a[1] = null;
echo count($mapped), ',', count($same), '|', (int) is_null($a), "|done\n";
"#,
    );
    assert_eq!(
        out,
        r#"NULL
int(9)
array(1) {
  [0]=>
  int(1)
}
object(stdClass)#1 (1) {
  ["p"]=>
  int(2)
}
array(1) {
  [0]=>
  int(3)
}
int(5)
string(1) "z"
int(4)

Warning: Array to string conversion in t.php on line 30
string(6) "Arrayq"
y
array
4,4|1|done
"#
    );
}

/// Calls a builtin makes with more arguments than the function declares
/// (`zend_call_function`: the extra ones after its temporaries,
/// `zend_copy_extra_args`): `func_get_args()`, a variadic, `array_walk`'s
/// key and extra argument, an error handler's four, objects released after
/// the call, a generator; methods of a class declared inside `if` and
/// inside a function; a callback given one argument it does not declare.
#[test]
fn calls_from_builtins_with_more_arguments_than_parameters() {
    let out = run_on_zend_ops(
        r#"<?php
function cb0() { return func_get_args(); }
function cb1($a) { return [$a, func_num_args(), func_get_args()]; }
function cbv($a, ...$rest) { return [$a, $rest]; }
function cbr(&$v, $k) { $v = "$k:$v"; }
var_dump(call_user_func('cb0', 1, 2, 3));
var_dump(call_user_func_array('cb1', [1, 2, 3]));
var_dump(call_user_func('cbv', 1, 2, 3));
$a = ['x' => 1, 'y' => 2];
array_walk($a, 'cbr');
var_dump($a);
$b = [[1, 2], [3]];
array_walk_recursive($b, static function (&$v) { $v *= 10; });
var_dump($b);
array_walk($a, function (&$v) { $v .= '!'; var_dump(func_get_args()); }, 'extra');
var_dump($a);
set_error_handler(function ($no, $str) { echo "handler: ", func_num_args(), " $str\n"; return true; });
echo $undefined;
restore_error_handler();
class D { function __destruct() { echo "D gone\n"; } }
function one($x) { echo "one\n"; }
call_user_func('one', 1, new D, [new D]);
echo "after\n";
function gen($a) { yield $a; yield func_get_args(); }
foreach (call_user_func('gen', 1, 2, 3) as $v) { var_dump($v); }
if (!class_exists('N', false)) {
    class N {
        private function p($x) { return $x * 2; }
        function t($x) { return $this->p($x) + 1; }
        static function s(...$a) { return count($a); }
    }
}
$n = new N;
var_dump($n->t(5), N::s(1, 2, 3), call_user_func([$n, 't'], 1, 'extra'));
function f() { class InF { function m() { return __METHOD__; } } }
f();
var_dump((new InF)->m());
function hook() { return func_num_args(); }
var_dump(call_user_func_array('hook', ['']));
var_dump(array_map(fn($x) => $x, [1, 2], [3, 4]));
$o = new class { function __invoke($x) { return func_get_args(); } };
var_dump(array_map($o, [1], [2]));
"#,
    );
    assert_eq!(
        out,
        r#"array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(3)
  [2]=>
  array(3) {
    [0]=>
    int(1)
    [1]=>
    int(2)
    [2]=>
    int(3)
  }
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  array(2) {
    [0]=>
    int(2)
    [1]=>
    int(3)
  }
}
array(2) {
  ["x"]=>
  string(3) "x:1"
  ["y"]=>
  string(3) "y:2"
}
array(2) {
  [0]=>
  array(2) {
    [0]=>
    int(10)
    [1]=>
    int(20)
  }
  [1]=>
  array(1) {
    [0]=>
    int(30)
  }
}
array(3) {
  [0]=>
  string(4) "x:1!"
  [1]=>
  string(1) "x"
  [2]=>
  string(5) "extra"
}
array(3) {
  [0]=>
  string(4) "y:2!"
  [1]=>
  string(1) "y"
  [2]=>
  string(5) "extra"
}
array(2) {
  ["x"]=>
  string(4) "x:1!"
  ["y"]=>
  string(4) "y:2!"
}
handler: 4 Undefined variable $undefined
one
D gone
D gone
after
int(1)
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
int(11)
int(3)
int(3)
string(6) "InF::m"
int(1)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(1) {
  [0]=>
  array(2) {
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
}
"#
    );
}

/// `eval()` on C's ops (`zend_compile_string`'s op array: a final return of
/// null, the caller's symbol table, scope and `$this`): values, declarations,
/// a closure returned (a template's shape), magic constants, a warning,
/// an exception and a parse error inside, nested, in a function and a
/// method; `__call`/`__callStatic` (`ZEND_CALL_TRAMPOLINE`: the name and
/// the arguments packed, named ones by name), a stub forwarding to its
/// object, with the backtraces.
#[test]
fn eval_and_call_trampolines() {
    let out = run_on_zend_ops(
        r#"<?php
var_dump(eval('return 1 + 2;'));
var_dump(eval('$x = 5;'));
var_dump($x);
var_dump(eval('function ef($a) { return $a * 2; } return ef(4);'), ef(5));
eval('class EC { const K = 3; function m() { return self::K + 1; } }');
var_dump((new EC)->m());
$r = eval('use Foo\Bar as Baz; return function ($in = null, $options = null) use ($x) { return [$in, $x, __FUNCTION__, basename(__FILE__), __LINE__]; };');
var_dump($r('in'));
var_dump(basename(eval('return __FILE__;')), eval('return __LINE__;'), basename(eval('return __DIR__;')) === basename(__DIR__));
eval('echo $undefinedInEval;');
try { eval('throw new Exception("boom");'); } catch (Exception $e) { echo $e->getMessage(), ' ', basename($e->getFile()), ' ', $e->getLine(), "\n"; }
try { eval('this is not php'); } catch (ParseError $e) { echo get_class($e), ': ', $e->getMessage(), ' ', $e->getLine(), "\n"; }
var_dump(eval('return eval("return 7;");'));
function inf($a) {
    $local = 'L';
    $v = eval('return [$a, $local, __FUNCTION__];');
    eval('$made = "made in eval";');
    var_dump($v, $made);
    try { eval('func_get_args();'); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    return eval('return get_defined_vars();');
}
var_dump(array_keys(inf(9)));
class Host {
    private $secret = 's';
    const C = 'c';
    private function priv() { return 'priv'; }
    function go() {
        $f = eval('return function () { return [self::C, static::class, __CLASS__]; };');
        return [$f(), eval('return self::C;'), eval('return static::class;')];
    }
    static function sgo() { return eval('return [self::C, static::class];'); }
}
class Sub extends Host {}
var_dump((new Sub)->go(), Sub::sgo());
function tr() { throw new RuntimeException('in eval call'); }
try { eval('tr();'); } catch (RuntimeException $e) {
    foreach ($e->getTrace() as $t) { echo $t['function'], ' ', isset($t['file']) ? basename($t['file']) : '-', "\n"; }
}
class Magic {
    function __call($n, $a) { return [$n, $a, debug_backtrace()[0]['function']]; }
    static function __callStatic($n, $a) { return [$n, $a]; }
}
$m = new Magic;
var_dump($m->foo(1, 2), Magic::bar(3), call_user_func([$m, 'baz'], 4), $m->named(a: 1, b: 2));
class Stub {
    private $real;
    function __construct() { $this->real = new Real; }
    function __call($n, $a) { return $this->real->$n(...$a); }
}
class Real {
    function hello($who) { return "hello $who"; }
    function boom() { throw new LogicException('boom'); }
}
$s = new Stub;
var_dump($s->hello('w'));
try { $s->boom(); } catch (LogicException $e) {
    foreach ($e->getTrace() as $t) { echo $t['function'], ' ', $t['class'] ?? '-', "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        r#"int(3)
NULL
int(5)
int(8)
int(10)
int(4)
array(5) {
  [0]=>
  string(2) "in"
  [1]=>
  int(5)
  [2]=>
  string(36) "{closure:t.php(8) : eval()'d code:1}"
  [3]=>
  string(24) "t.php(8) : eval()'d code"
  [4]=>
  int(1)
}
string(25) "t.php(10) : eval()'d code"
int(1)
bool(true)

Warning: Undefined variable $undefinedInEval in t.php(11) : eval()'d code on line 1
boom t.php(12) : eval()'d code 1
ParseError: syntax error, unexpected identifier "is" 1
int(7)
array(3) {
  [0]=>
  int(9)
  [1]=>
  string(1) "L"
  [2]=>
  string(0) ""
}
string(12) "made in eval"
func_get_args() cannot be called from the global scope
array(5) {
  [0]=>
  string(1) "a"
  [1]=>
  string(5) "local"
  [2]=>
  string(1) "v"
  [3]=>
  string(4) "made"
  [4]=>
  string(1) "e"
}
array(3) {
  [0]=>
  array(3) {
    [0]=>
    string(1) "c"
    [1]=>
    string(3) "Sub"
    [2]=>
    string(0) ""
  }
  [1]=>
  string(1) "c"
  [2]=>
  string(3) "Sub"
}
array(2) {
  [0]=>
  string(1) "c"
  [1]=>
  string(3) "Sub"
}
tr t.php(37) : eval()'d code
eval t.php
array(3) {
  [0]=>
  string(3) "foo"
  [1]=>
  array(2) {
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
  [2]=>
  string(6) "__call"
}
array(2) {
  [0]=>
  string(3) "bar"
  [1]=>
  array(1) {
    [0]=>
    int(3)
  }
}
array(3) {
  [0]=>
  string(3) "baz"
  [1]=>
  array(1) {
    [0]=>
    int(4)
  }
  [2]=>
  string(6) "__call"
}
array(3) {
  [0]=>
  string(5) "named"
  [1]=>
  array(2) {
    ["a"]=>
    int(1)
    ["b"]=>
    int(2)
  }
  [2]=>
  string(6) "__call"
}
string(7) "hello w"
boom Real
__call Stub
"#
    );
}

/// Anonymous classes' methods (`ZEND_DECLARE_ANON_CLASS`, each compiled
/// where its expression is): extending a class, implementing an
/// interface, private and protected calls, a static variadic, one inside a
/// method, a closure and an arrow function, in a namespace.
#[test]
fn anonymous_classes() {
    let out = run_on_zend_ops(
        r#"<?php
namespace App\Ns;
use ArrayObject as AO;
class Base {
    protected $v = 1;
    public function __construct(public string $s = 'base') {}
    protected function prot() { return 'prot'; }
}
interface I { function m(); }
function make() {
    return new class('made') extends Base implements I {
        private function p() { return 'p' . $this->v; }
        public function m() { return [$this->p(), $this->prot(), $this->s, self::class === static::class, __NAMESPACE__]; }
        public static function st(...$a) { return count($a) . (new AO([1, 2]))->count(); }
        public function inner() {
            return new class { public function who() { return str_contains(static::class, 'class@anonymous'); } };
        }
    };
}
$o = make();
var_dump($o->m(), $o::st(1, 2), $o->inner()->who(), $o instanceof I, $o instanceof Base);
$fn = function () { return new class { public $x = 5; function get() { return $this->x; } }; };
var_dump($fn()->get());
$list = array_map(fn($i) => new class($i) { function __construct(public $i) {} function dbl() { return $this->i * 2; } }, [1, 2]);
var_dump(array_map(fn($o) => $o->dbl(), $list));
"#,
    );
    assert_eq!(
        out,
        r#"array(5) {
  [0]=>
  string(2) "p1"
  [1]=>
  string(4) "prot"
  [2]=>
  string(4) "made"
  [3]=>
  bool(true)
  [4]=>
  string(6) "App\Ns"
}
string(2) "22"
bool(true)
bool(true)
bool(true)
int(5)
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(4)
}
"#
    );
}

/// `include` inside functions on C's ops (`ZEND_INCLUDE_OR_EVAL`'s frame on
/// the function's symbol table): the included file reads and sets the
/// function's variables, `include_once`, a missing file, an include nested
/// in an included file, `eval()`, an exception from the included file, a
/// method's include (its `$this` and scope), a closure's and a generator's.
#[test]
fn includes_in_functions_share_the_function_symbol_table() {
    let dir = std::env::temp_dir().join(format!("php-vm-zend-includes-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("inc")).expect("temp dir");
    for (name, body) in [
        (
            "a.php",
            r#"<?php
$seen = $inner ?? 'no inner';
$inner = 'set by include';
$counter = ($counter ?? 0) + 1;
return "ret:$seen";
"#,
        ),
        (
            "b.php",
            r#"<?php
$nested = 'nested ' . ($inner ?? '?');
$vn = 'byname'; $$vn = 'dynamic in include';
include __DIR__ . '/a.php';
return get_defined_vars();
"#,
        ),
        (
            "c.php",
            r#"<?php
echo "in c: ", isset($this) ? get_class($this) : 'no this', " ", self::class ?? '', "\n";
$fromC = $this->prop ?? null;
"#,
        ),
        (
            "d.php",
            r#"<?php
throw new RuntimeException("from d with $local");
"#,
        ),
    ] {
        std::fs::write(dir.join("inc").join(name), body).expect("write");
    }
    let main = r#"<?php
function inc1() {
    $inner = 'outer value';
    $r = include 'DIR/inc/a.php';
    var_dump($r, $inner, $seen, $counter);
    $r2 = include 'DIR/inc/a.php';
    var_dump($r2, $counter);
    var_dump(include_once 'DIR/inc/a.php', include_once 'DIR/inc/a.php');
    $vars = include 'DIR/inc/b.php';
    var_dump(array_keys($vars), $byname, $nested);
    var_dump(@include 'DIR/inc/missing.php');
    $code = 'return $inner . " via eval";';
    var_dump(eval($code));
    $local = 'L';
    try { include 'DIR/inc/d.php'; } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
    var_dump(array_keys(get_defined_vars()));
}
inc1();
class M { public $prop = 'P'; function m() { include 'DIR/inc/c.php'; return $fromC; } }
var_dump((new M)->m());
$cl = function () { $inner = 'cl'; return include 'DIR/inc/a.php'; }; var_dump($cl());
function gen() { $inner = 'gen'; $x = include 'DIR/inc/a.php'; yield $x; yield $counter; }
foreach (gen() as $v) var_dump($v);
"#
    .replace("DIR", &dir.display().to_string());
    let out = run_script(&main);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        out,
        r#"string(15) "ret:outer value"
string(14) "set by include"
string(11) "outer value"
int(1)
string(18) "ret:set by include"
int(2)
bool(true)
bool(true)
array(8) {
  [0]=>
  string(5) "inner"
  [1]=>
  string(1) "r"
  [2]=>
  string(4) "seen"
  [3]=>
  string(7) "counter"
  [4]=>
  string(2) "r2"
  [5]=>
  string(6) "byname"
  [6]=>
  string(6) "nested"
  [7]=>
  string(2) "vn"
}
string(18) "dynamic in include"
string(21) "nested set by include"
bool(false)
string(23) "set by include via eval"
from d with L
array(12) {
  [0]=>
  string(5) "inner"
  [1]=>
  string(1) "r"
  [2]=>
  string(4) "seen"
  [3]=>
  string(7) "counter"
  [4]=>
  string(2) "r2"
  [5]=>
  string(4) "vars"
  [6]=>
  string(6) "byname"
  [7]=>
  string(6) "nested"
  [8]=>
  string(4) "code"
  [9]=>
  string(5) "local"
  [10]=>
  string(1) "e"
  [11]=>
  string(2) "vn"
}
in c: M M
string(1) "P"
string(6) "ret:cl"
string(7) "ret:gen"
int(1)
"#
    );
}

/// The includer's frame stays attached to the symbol table while an
/// included file or `eval()`'d code runs (`ZEND_INCLUDE_OR_EVAL` does not
/// detach it): its variables keep their places, those not yet set too,
/// and the variables the code adds come after them, at file scope and in
/// a function.
#[test]
fn variables_an_include_adds_follow_the_includers() {
    let dir =
        std::env::temp_dir().join(format!("php-vm-zend-include-order-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("x.php"), "<?php\n$b = 2;\nreturn 1;\n").expect("write");
    let main = r#"<?php
$a = include 'DIR/x.php';
$e = eval('$f = 5; return 3;');
$c = 1;
echo implode(',', array_slice(array_keys(get_defined_vars()), -5)), "\n";
function g() {
    $a = eval('$f = 5; return 3;');
    $i = include 'DIR/x.php';
    $c = 1;
    echo implode(',', array_keys(get_defined_vars())), "\n";
}
g();
"#
    .replace("DIR", &dir.display().to_string());
    let out = run_script(&main);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out, "a,e,c,b,f\na,i,c,f,b\n");
}

/// An include from a method on C's ops: the included file's frame has its
/// includer's scope (`new_op_array->scope = EX(func)->op_array.scope`: a
/// private static method of the class reached, `static::` in a closure)
/// and `$this` or called scope; from file scope, the private method's
/// error.
#[test]
fn includes_from_methods_have_the_includers_scope() {
    let dir = std::env::temp_dir().join(format!(
        "php-vm-zend-scoped-includes-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(dir.join("inc")).expect("temp dir");
    std::fs::write(
        dir.join("inc").join("k.php"),
        r#"<?php
$got = Q2::hidden();
$cl = function () { return static::class . '/' . get_called_class(); };
return [$got, $cl(), $mine ?? 'no mine'];
"#,
    )
    .expect("write");
    let main = r#"<?php
class Q2 {
    private static function hidden() { return 'private reached'; }
    public static function viaStatic() { $mine = 'static m'; return include 'DIR/inc/k.php'; }
    public function viaObject() { $mine = 'obj m'; return include 'DIR/inc/k.php'; }
}
class Q3 extends Q2 {}
try { var_dump(include 'DIR/inc/k.php'); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
var_dump(Q2::viaStatic(), Q3::viaStatic(), (new Q3)->viaObject());
"#.replace("DIR", &dir.display().to_string());
    let out = run_script(&main);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        out,
        r#"Error: Call to private method Q2::hidden() from global scope
array(3) {
  [0]=>
  string(15) "private reached"
  [1]=>
  string(5) "Q2/Q2"
  [2]=>
  string(8) "static m"
}
array(3) {
  [0]=>
  string(15) "private reached"
  [1]=>
  string(5) "Q3/Q3"
  [2]=>
  string(8) "static m"
}
array(3) {
  [0]=>
  string(15) "private reached"
  [1]=>
  string(5) "Q3/Q3"
  [2]=>
  string(5) "obj m"
}
"#
    );
}

/// A cached write of a dynamic property (the ZEND_ASSIGN_OBJ hit on a
/// dynamic-property cache word) stores the value and keeps the bucket
/// collision chain link, so every other property stays readable: what
/// WordPress register_post_status() does to its (object) array.
#[test]
fn dynamic_property_writes_keep_the_hash_chain() {
    let out = run_on_zend_ops(
        r#"<?php
// A cached write of a dynamic property keeps the bucket's chain link:
// every other property stays readable (WordPress's register_post_status).
$o = (object) ['exclude_from_search' => null, 'public' => true, 'internal' => null, 'show_in_admin_status_list' => null, 'label' => 'x'];
$o->show_in_admin_status_list = false;
var_dump($o->public, $o->label, $o->internal, $o->exclude_from_search, $o->show_in_admin_status_list);
$p = (object) ['exclude_from_search' => null, 'public' => true, 'internal' => null, 'show_in_admin_status_list' => null, 'label' => 'x'];
$p->label = false;
var_dump($p->public, $p->show_in_admin_status_list, isset($p->public), property_exists($p, 'public'));
function reg($s, $args) {
    $d = ['label' => false, 'label_count' => false, 'exclude_from_search' => null, '_builtin' => false, 'public' => null, 'internal' => null, 'protected' => null, 'private' => null, 'publicly_queryable' => null, 'show_in_admin_status_list' => null, 'show_in_admin_all_list' => null, 'date_floating' => null];
    $args = (object) array_merge($d, $args);
    $args->name = $s;
    if (null === $args->public && null === $args->internal && null === $args->protected && null === $args->private) { $args->internal = true; }
    if (null === $args->public) { $args->public = false; }
    if (null === $args->private) { $args->private = false; }
    if (null === $args->protected) { $args->protected = false; }
    if (null === $args->internal) { $args->internal = false; }
    if (null === $args->publicly_queryable) { $args->publicly_queryable = $args->public; }
    if (null === $args->exclude_from_search) { $args->exclude_from_search = $args->internal; }
    if (null === $args->show_in_admin_all_list) { $args->show_in_admin_all_list = !$args->internal; }
    if (null === $args->show_in_admin_status_list) { $args->show_in_admin_status_list = !$args->internal; }
    if (null === $args->date_floating) { $args->date_floating = false; }
    if (false === $args->label) { $args->label = $s; }
    if (false === $args->label_count) { $args->label_count = [$args->label]; }
    return $args;
}
foreach ([reg('publish', ['label' => 'Published', 'public' => true, '_builtin' => true, 'label_count' => ['P']]), reg('inherit', ['label' => 'inherit', 'internal' => true, 'exclude_from_search' => false]), reg('draft', [])] as $s) {
    echo $s->name, ": ", implode(",", array_keys(get_object_vars($s))), "\n";
    var_dump($s->public, $s->label_count, $s->date_floating);
}
"#,
    );
    assert_eq!(
        out,
        r#"bool(true)
string(1) "x"
NULL
NULL
bool(false)
bool(true)
NULL
bool(true)
bool(true)
publish: label,label_count,exclude_from_search,_builtin,public,internal,protected,private,publicly_queryable,show_in_admin_status_list,show_in_admin_all_list,date_floating,name
bool(true)
array(1) {
  [0]=>
  string(1) "P"
}
bool(false)
inherit: label,label_count,exclude_from_search,_builtin,public,internal,protected,private,publicly_queryable,show_in_admin_status_list,show_in_admin_all_list,date_floating,name
bool(false)
array(1) {
  [0]=>
  string(7) "inherit"
}
bool(false)
draft: label,label_count,exclude_from_search,_builtin,public,internal,protected,private,publicly_queryable,show_in_admin_status_list,show_in_admin_all_list,date_floating,name
bool(false)
array(1) {
  [0]=>
  string(5) "draft"
}
bool(false)
"#
    );
}

/// A function called by name ($f(), call_user_func()) with fewer arguments
/// than it declares gets a frame with every parameter variable
/// (zend_vm_calc_used_stack subtracts MIN(num_args, passed)): the result of
/// a call it makes is not written over the next frame. WordPress calls its
/// conditional tags (is_tax and its kin) this way.
#[test]
fn dynamic_calls_with_fewer_arguments_than_declared() {
    let out = run_on_zend_ops(
        r#"<?php
// A function called by name with fewer arguments than it declares has a
// frame with every parameter's variable (zend_vm_calc_used_stack): the
// result of a call it makes is not written over the callee's frame.
class Q { function is_tax($a = '', $b = '') { return false; } function is_x($a = 1, $b = 2, $c = 3) { return "$a$b$c"; } }
function is_tax($taxonomy = '', $term = '') { global $q; if (!isset($q)) { return null; } return $q->is_tax($taxonomy, $term); }
function is_x($a = 1, $b = 2, $c = 3) { global $q; $r = $q->is_x($a, $b, $c); return $r . strlen($r); }
function none() { global $q; return $q->is_x(); }
$q = new Q;
$f = 'is_tax';
var_dump($f(), call_user_func('is_tax'), call_user_func($f, 'x'), $f('x', 'y'));
foreach (['is_tax' => 0, 'is_x' => 1, 'none' => 0] as $tag => $n) { var_dump(call_user_func($tag), $tag(), call_user_func_array($tag, array_fill(0, $n, 7))); }
$g = 'is_x'; var_dump($g(9), $g(9, 8), $g(9, 8, 7), $g(9, 8, 7, 6));
echo "done\n";
"#,
    );
    assert_eq!(
        out,
        r#"bool(false)
bool(false)
bool(false)
bool(false)
bool(false)
bool(false)
bool(false)
string(4) "1233"
string(4) "1233"
string(4) "7233"
string(3) "123"
string(3) "123"
string(3) "123"
string(4) "9233"
string(4) "9833"
string(4) "9873"
string(4) "9873"
done
"#
    );
}

/// const X = expr (ZEND_DECLARE_CONST of a value that is a constant
/// expression): arithmetic, other constants, arrays, enum cases, new, in a
/// namespace; a redeclaration warns on the name line, and an error of the
/// evaluation is reported on the line of the node that raised it.
#[test]
fn const_declarations_with_expression_values() {
    let out = run_on_zend_ops(
        r#"<?php
namespace App;
enum E: string { case A = 'a'; }
class K { const X = 2; function __construct(public int $n = 0) {} }
const A = 1 + 2;
const B = A * 2, C = B . 'x';
const ARR = [A, B, 'k' => K::X];
const EN = E::A;
const OBJ = new K(7);
const NEG = -A;
const S = 'v=' . K::X;
const T = A > 2 ? 'big' : 'small';
const U = ARR['k'] ?? 9;
var_dump(A, B, C, ARR, EN, OBJ->n, NEG, S, T, U, \App\A, \defined('App\A'), \constant('App\B'));
const A = 99;
var_dump(A);
try { echo UNDEF_CONST; } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), ' line ', $e->getLine(), "\n"; }
const
   LATE =
   K::X +
   MISSING;
"#,
    );
    assert_eq!(
        out,
        r#"int(3)
int(6)
string(2) "6x"
array(3) {
  [0]=>
  int(3)
  [1]=>
  int(6)
  ["k"]=>
  int(2)
}
enum(App\E::A)
int(7)
int(-3)
string(3) "v=2"
string(3) "big"
int(2)
int(3)
bool(true)
int(6)

Warning: Constant app\A already defined, this will be an error in PHP 9 in t.php on line 15
int(3)
Error: Undefined constant "App\UNDEF_CONST" line 17

Fatal error: Uncaught Error: Undefined constant "App\MISSING" in t.php:21
Stack trace:
#0 {main}
  thrown in t.php on line 21
"#
    );
}

/// declare(ticks=N): ZEND_TICKS after each statement (each item of an echo
/// list too), in functions, methods and closures declared under it;
/// register_tick_function with arguments, unregister, the block form
/// restoring the outer N.
#[test]
fn declare_ticks_runs_tick_functions() {
    let out = run_on_zend_ops(
        r#"<?php
declare(ticks=1);
function tk($tag = 'tick') { echo "$tag\n"; }
register_tick_function('tk');
$a = 1;
$b = 2;
function f() { $x = 1; $y = 2; return $x + $y; }
echo f(), "\n";
if ($a) { echo "in if\n"; }
for ($i = 0; $i < 2; $i++) { echo "loop $i\n"; }
class K { function m() { echo "m\n"; return 1; } static function s() { $z = 1; } }
(new K)->m(); K::s();
$c = function() { echo "closure\n"; }; $c();
unregister_tick_function('tk');
echo "no more\n";
register_tick_function('tk', 'with-arg');
echo "again\n";
unregister_tick_function('tk');
declare(ticks=2) { echo "t2a\n"; echo "t2b\n"; echo "t2c\n"; }
echo "end\n";
"#,
    );
    assert_eq!(
        out,
        r#"tick
tick
tick
tick
tick
3tick

tick
in if
tick
loop 0
tick
loop 1
tick
tick
m
tick
tick
tick
tick
tick
closure
tick
tick
no more
with-arg
again
with-arg
t2a
t2b
t2c
end
"#
    );
}

/// A tick function registered by a tick function runs in the same pass; one
/// that throws ends the tick and the exception is caught where the
/// statement is.
#[test]
fn tick_functions_registered_from_a_tick_and_throwing() {
    let out = run_on_zend_ops(
        r#"<?php
function t() { static $n = 0; $n++; echo "[t$n]"; if ($n == 3) { register_tick_function(function() { echo "[u]"; }); } }
register_tick_function('t');
echo "before\n";
declare(ticks=3);
$a = 1; $b = 2; $c = 3; $d = 4; $e = 5; $f = 6; $g = 7; $h = 8; $i = 9;
echo "\n";
namespace_like();
function namespace_like() { echo "fn\n"; }
try { declare(ticks=1) { register_tick_function(function() { throw new Exception("from tick"); }); $x = 1; echo "not reached\n"; } } catch (Exception $e) { echo "\ncaught ", $e->getMessage(), " line ", $e->getLine(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"before
[t1][t2][t3][u]
fn
[t4][u][t5][u]
caught from tick line [t6][u]
Fatal error: Uncaught Exception: from tick in t.php:10
Stack trace:
#0 t.php(10): {closure:t.php:10}()
#1 {main}
  thrown in t.php on line 10
"#
    );
}

/// A call of a user function, method or closure with #[Deprecated] or
/// #[NoDiscard] raises its notice (zend_deprecated_function,
/// zend_nodiscard_function) before the call, by ZEND_DO_FCALL and
/// ZEND_DO_FCALL_BY_NAME and from builtins; a (void) cast or a used result
/// quiets NoDiscard; an error handler that throws stops the call.
#[test]
fn deprecated_and_nodiscard_notices() {
    let out = run_on_zend_ops(
        r#"<?php
#[\Deprecated]
function old1() { return 1; }
#[\Deprecated("use new2()", since: "2.0")]
function old2($a) { return $a; }
#[\NoDiscard]
function keep() { return 5; }
#[\NoDiscard("it matters")]
function keep2() { return 6; }
class K {
    #[\Deprecated(message: "gone")]
    function m() { return 'm'; }
    #[\Deprecated]
    static function s() { return 's'; }
    #[\NoDiscard]
    function nd() { return 'nd'; }
    function plain() { return $this->m() . self::s(); }
    #[\Deprecated]
    private function p() { return 'p'; }
    function callp() { return $this->p(); }
}
echo old1(), "\n";
echo old2(3), "\n";
keep();
$x = keep();
keep2();
(void) keep2();
$k = new K;
echo $k->m(), K::s(), $k->plain(), $k->callp(), "\n";
$k->nd();
$v = $k->nd();
$f = 'old1'; echo $f(), "\n";
echo call_user_func('old2', 4), "\n";
echo array_sum(array_map('old2', [1, 2])), "\n";
$c = #[\Deprecated] function() { return 'c'; };
echo $c(), "\n";
set_error_handler(function($no, $msg, $file, $line) { throw new ErrorException($msg, 0, $no, $file, $line); });
try { old2(old1()); } catch (ErrorException $e) { echo "thrown: ", $e->getMessage(), " @", $e->getLine(), "\n"; }
try { keep(); } catch (ErrorException $e) { echo "thrown: ", $e->getMessage(), "\n"; }
restore_error_handler();
function gen() { yield 1; }
echo "done\n";
"#,
    );
    assert_eq!(
        out,
        r#"
Deprecated: Function old1() is deprecated in t.php on line 22
1

Deprecated: Function old2() is deprecated since 2.0, use new2() in t.php on line 23
3

Warning: The return value of function keep() should either be used or intentionally ignored by casting it as (void) in t.php on line 24

Warning: The return value of function keep2() should either be used or intentionally ignored by casting it as (void), it matters in t.php on line 26

Deprecated: Method K::m() is deprecated, gone in t.php on line 29
m
Deprecated: Method K::s() is deprecated in t.php on line 29
s
Deprecated: Method K::m() is deprecated, gone in t.php on line 17

Deprecated: Method K::s() is deprecated in t.php on line 17
ms
Deprecated: Method K::p() is deprecated in t.php on line 20
p

Warning: The return value of method K::nd() should either be used or intentionally ignored by casting it as (void) in t.php on line 30

Deprecated: Function old1() is deprecated in t.php on line 32
1

Deprecated: Function old2() is deprecated since 2.0, use new2() in t.php on line 33
4

Deprecated: Function old2() is deprecated since 2.0, use new2() in t.php on line 34

Deprecated: Function old2() is deprecated since 2.0, use new2() in t.php on line 34
3

Deprecated: Function {closure:t.php:35}() is deprecated in t.php on line 36
c
thrown: Function old1() is deprecated @38
thrown: The return value of function keep() should either be used or intentionally ignored by casting it as (void)
done
"#
    );
}

/// A generator declared by reference yields its variables by reference
/// (ZEND_YIELD with ZEND_ACC_RETURN_REFERENCE): foreach by reference writes
/// through, a literal, temporary or by-value call result is yielded by
/// value with a notice, its return is by value.
#[test]
fn generators_declared_by_reference_yield_references() {
    let out = run_on_zend_ops(
        r#"<?php
function &gen(array &$a) { foreach ($a as $k => &$v) { yield $k => $v; } }
$arr = [1, 2, 3];
foreach (gen($arr) as $k => &$v) { $v *= 10; }
unset($v);
var_dump($arr);
function &counter() { $n = 0; while ($n < 3) { yield $n; } return 'done'; }
foreach (counter() as &$c) { $c++; echo $c, " "; }
echo "\n";
class Box { public $items = ['a' => 1, 'b' => 2]; public static $s = 5;
  function &each() { foreach ($this->items as $k => $_) { yield $k => $this->items[$k]; } }
  function &stat() { yield self::$s; } }
$b = new Box;
foreach ($b->each() as $k => &$it) { $it = "$k!"; }
unset($it);
var_dump($b->items);
foreach ($b->stat() as &$sv) { $sv = 50; }
unset($sv);
var_dump(Box::$s);
function val() { return 7; }
function &refret() { static $x = 1; return $x; }
function &mixed() { yield 5; yield val(); yield refret(); $l = 1; yield $l + 1; yield; }
foreach (mixed() as $m) { var_dump($m); }
$g = mixed(); var_dump($g->current()); $g->next(); var_dump($g->current());
function &byval_iter() { $x = 1; yield $x; var_dump($x); }
foreach (byval_iter() as $q) { $q = 99; }
function plain() { yield 1; }
try { foreach (plain() as &$p) {} } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
function &withret() { $x = 3; yield $x; return $x; }
$w = withret(); foreach ($w as &$r) { $r = 9; } var_dump($w->getReturn());
$cl = function &() use (&$arr) { foreach ($arr as &$e) { yield $e; } };
foreach ($cl() as &$e2) { $e2 += 1; }
unset($e2);
var_dump($arr);
function &sender() { $x = 1; $got = yield $x; echo "got $got, x=$x\n"; }
$s = sender(); $cur = &$s->current(); $s->send('hi');
"#,
    );
    assert_eq!(
        out,
        r#"array(3) {
  [0]=>
  int(10)
  [1]=>
  int(20)
  [2]=>
  int(30)
}
1 2 3 
array(2) {
  ["a"]=>
  string(2) "a!"
  ["b"]=>
  string(2) "b!"
}
int(50)

Notice: Only variable references should be yielded by reference in t.php on line 22
int(5)

Notice: Only variable references should be yielded by reference in t.php on line 22
int(7)
int(1)

Notice: Only variable references should be yielded by reference in t.php on line 22
int(2)
NULL

Notice: Only variable references should be yielded by reference in t.php on line 22
int(5)

Notice: Only variable references should be yielded by reference in t.php on line 22
int(7)
int(1)
Exception: You can only iterate a generator by-reference if it declared that it yields by-reference
int(9)
array(3) {
  [0]=>
  int(11)
  [1]=>
  int(21)
  [2]=>
  int(31)
}

Notice: Only variables should be assigned by reference in t.php on line 36
got hi, x=1
"#
    );
}

/// First-class callable syntax (ZEND_CALLABLE_CONVERT): a function by name
/// (in a namespace, its global fallback, fully qualified, internal; the
/// functions with a special compile keep their meaning), a dynamic callee
/// (a name, an array, "C::m", a closure: itself), instance and static
/// methods (private and protected from inside, parent::, self::, static::,
/// a trait method, __call and __callStatic trampolines), what reflection
/// says of the closure, the errors, the object released with the closure,
/// statics shared with the function, by-reference parameters.
#[test]
fn first_class_callables() {
    let out = run_on_zend_ops(
        r#"<?php
namespace N {
    function nsf($a, $b = 2) { return "nsf($a,$b)"; }
    function strrev($s) { return "N\\strrev($s)"; }
    class K {
        public $v = 5;
        private function priv($x) { return "priv $x {$this->v}"; }
        protected static function prot($x) { return "prot $x " . static::class; }
        public function m($x) { return "m $x {$this->v}"; }
        public static function sm($x) { return "sm $x " . static::class; }
        public function __call($n, $a) { return "__call $n(" . implode(',', $a) . ") {$this->v}"; }
        public static function __callStatic($n, $a) { return "__callStatic $n(" . implode(',', $a) . ") " . static::class; }
        public function getPriv() { return $this->priv(...); }
        public function getProt() { return static::prot(...); }
        public function getSelf() { return self::sm(...); }
        public function getThisM() { return $this->m(...); }
        public function __invoke($x) { return "invoke $x"; }
    }
    class L extends K {
        public function par() { return parent::m(...); }
    }
    trait T { public function tm() { return 'tm ' . self::class . ' ' . static::class; } public static function ts() { return 'ts ' . static::class; } }
    class U { use T; }

    // functions by name: namespaced, global fallback, fully qualified, internal
    $f = nsf(...);
    var_dump($f instanceof \Closure, $f(1), $f(1, 3));
    $g = strlen(...);
    var_dump($g('abcd'));
    $g = strrev(...);
    var_dump($g('abc'));
    $g = \strrev(...);
    var_dump($g('abc'));
    $g = \N\nsf(...);
    var_dump($g(7));
    // special functions keep their meaning as callables
    $c = count(...); var_dump($c([1, 2, 3]));
    $c = \is_int(...); var_dump($c(3), $c('3'));
    $c = \in_array(...); var_dump($c(2, [1, 2]));
    $c = \call_user_func(...); var_dump($c('strtoupper', 'x'));
    $c = \func_get_args(...);
    try { var_dump($c()); } catch (\Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    $c = \array_map(...); var_dump($c(fn($x) => $x * 2, [1, 2]));
    $c = \assert(...); var_dump($c(true));
    // dynamic callees
    $name = 'strtoupper';
    $d = $name(...); var_dump($d('dyn'));
    $d = 'N\nsf'(...); var_dump($d(9));
    $arr = [new K, 'm'];
    $d = $arr(...); var_dump($d('arr'));
    $d = 'N\K::sm'(...); var_dump($d('str'));
    $cl = function ($x) { return "closure $x"; };
    $d = $cl(...); var_dump($d === $cl, $d('c'));
    $fake = $f(...); var_dump($fake === $f, $fake(4));
    $inv = new K;
    $d = $inv(...); var_dump($d('i'));
    // methods
    $o = new K;
    $m = $o->m(...); var_dump($m('a'));
    $o->v = 6; var_dump($m('b'));
    $m = $o->getPriv(); var_dump($m('p'));
    $m = $o->getProt(); var_dump($m('q'));
    $m = (new L)->getProt(); var_dump($m('q'));
    $m = $o->getSelf(); var_dump($m('s'));
    $m = (new L)->getSelf(); var_dump($m('s'));
    $m = $o->getThisM(); var_dump($m('t'));
    $m = (new L)->par(); var_dump($m('par'));
    $m = $o->undefined(...); var_dump($m(1, 2));
    $m = K::sm(...); var_dump($m('k'));
    $m = L::sm(...); var_dump($m('l'));
    $m = K::undefinedStatic(...); var_dump($m(3));
    $cls = 'N\L'; $m = $cls::sm(...); var_dump($m('dyncls'));
    $meth = 'sm'; $m = K::$meth(...); var_dump($m('dynname'));
    $meth = 'm'; $m = $o->$meth(...); var_dump($m('dynm'));
    $m = (new U)->tm(...); var_dump($m());
    $m = U::ts(...); var_dump($m());
    // reflection of the closures
    $r = new \ReflectionFunction($o->m(...));
    var_dump($r->getName(), $r->getClosureThis() === $o, $r->getClosureScopeClass()->name);
    $r = new \ReflectionFunction(K::sm(...));
    var_dump($r->getName(), $r->getClosureThis(), $r->getClosureScopeClass()->name, $r->getClosureCalledClass()->name);
    $r = new \ReflectionFunction(strlen(...));
    var_dump($r->getName(), $r->isInternal(), $r->getClosureScopeClass());
    $r = new \ReflectionFunction($o->undefined(...));
    var_dump($r->getName());
    var_dump((new \ReflectionFunction(nsf(...)))->getName());
    // errors
    try { $x = undefined_function(...); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { $x = \undefined_function(...); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { $x = Nope::m(...); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { $x = $o->priv(...); var_dump($x('via __call')); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { $n = null; $x = $n->m(...); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { $x = K::m(...); var_dump($x); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { $s = 'nope'; $x = $s(...); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    // refcounts: the object is released with the closure
    class D { function __destruct() { echo "destruct\n"; } function m() { return 1; } }
    $c = (new D)->m(...);
    echo "before\n"; $c = null; echo "after\n";
    // in a function, in a loop, nested calls as callee
    function pick($w) { return $w ? strtoupper(...) : strtolower(...); }
    foreach ([true, false, true] as $w) { echo pick($w)('MiXed'), "\n"; }
    function gen() { yield from array_map(strrev(...), ['ab', 'cd']); }
    foreach (gen() as $v) echo $v, "\n";
    echo implode(',', array_map(\strrev(...), ['ab', 'cd'])), "\n";
    echo implode(',', array_filter([1, 0, 2, null], \boolval(...))), "\n";
    $arr2 = ['b', 'c', 'a']; usort($arr2, \strcmp(...)); echo implode($arr2), "\n";
    // statics shared with the function
    function counter() { static $n = 0; return ++$n; }
    $c1 = counter(...); $c1(); $c1(); var_dump(counter());
    // by-reference parameters
    function inc(&$x) { $x++; }
    $i = 1; $incr = inc(...); $incr($i); var_dump($i);
    $srt = \sort(...); $a3 = [3, 1, 2]; $srt($a3); echo implode($a3), "\n";
    // func_get_args()/func_num_args() through a closure, in a function
    function viaClosure() { $c = \func_get_args(...); try { return $c(); } catch (\Error $e) { return $e->getMessage(); } }
    var_dump(viaClosure(1, 2));
    function viaClosure2() { $c = \func_num_args(...); try { return $c(); } catch (\Error $e) { return $e->getMessage(); } }
    var_dump(viaClosure2(1, 2));
    function viaClosure3() { $c = \func_get_arg(...); try { return $c(0); } catch (\Error $e) { return $e->getMessage(); } }
    var_dump(viaClosure3(1, 2));
    $c = \func_num_args(...); try { var_dump($c()); } catch (\Error $e) { echo $e->getMessage(), "\n"; }
    $c = \func_get_arg(...); try { var_dump($c(0)); } catch (\Error $e) { echo $e->getMessage(), "\n"; }
    // a closure of a closure of a method, bound and rebound
    $m = $o->m(...);
    $m2 = $m(...);
    var_dump($m2 === $m, $m2('again'));
    $b = \Closure::bind($m, new K, K::class);
    var_dump($b('bound'));
    // the callable strings and arrays of a closure
    var_dump(is_callable($m), (new \ReflectionFunction($m))->isStatic(), (new \ReflectionFunction(K::sm(...)))->isStatic());
    // an exception while a first-class callable's call is pending
    function thrower() { throw new \Exception('thrown'); }
    try { $x = $o->m(...)(thrower()); } catch (\Exception $e) { echo $e->getMessage(), "\n"; }
    try { $x = [thrower(), strlen(...)]; } catch (\Exception $e) { echo $e->getMessage(), "\n"; }
    try { $x = strlen(...)(thrower()); } catch (\Exception $e) { echo $e->getMessage(), "\n"; }
    echo "done\n";
}
"#,
    );
    assert_eq!(
        out,
        r#"bool(true)
string(8) "nsf(1,2)"
string(8) "nsf(1,3)"
int(4)
string(13) "N\strrev(abc)"
string(3) "cba"
string(8) "nsf(7,2)"
int(3)
bool(true)
bool(false)
bool(true)
string(1) "X"
Error: func_get_args() cannot be called from the global scope
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(4)
}
bool(true)
string(3) "DYN"
string(8) "nsf(9,2)"
string(7) "m arr 5"
string(10) "sm str N\K"
bool(true)
string(9) "closure c"
bool(true)
string(8) "nsf(4,2)"
string(8) "invoke i"
string(5) "m a 5"
string(5) "m b 6"
string(8) "priv p 6"
string(10) "prot q N\K"
string(10) "prot q N\L"
string(8) "sm s N\K"
string(8) "sm s N\L"
string(5) "m t 6"
string(7) "m par 5"
string(23) "__call undefined(1,2) 6"
string(8) "sm k N\K"
string(8) "sm l N\L"
string(35) "__callStatic undefinedStatic(3) N\K"
string(13) "sm dyncls N\L"
string(14) "sm dynname N\K"
string(8) "m dynm 6"
string(10) "tm N\U N\U"
string(6) "ts N\U"
string(1) "m"
bool(true)
string(3) "N\K"
string(2) "sm"
NULL
string(3) "N\K"
string(3) "N\K"
string(6) "strlen"
bool(true)
NULL
string(9) "undefined"
string(5) "N\nsf"
Error: Call to undefined function N\undefined_function()
Error: Call to undefined function undefined_function()
Error: Class "N\Nope" not found
string(25) "__call priv(via __call) 6"
Error: Call to a member function m() on null
Error: Non-static method N\K::m() cannot be called statically
Error: Call to undefined function nope()
before
destruct
after
MIXED
mixed
MIXED
N\strrev(ab)
N\strrev(cd)
ba,dc
1,2
abc
int(3)
int(2)
123
string(39) "Cannot call func_get_args() dynamically"
string(39) "Cannot call func_num_args() dynamically"
string(38) "Cannot call func_get_arg() dynamically"
func_num_args() must be called from a function context
func_get_arg() cannot be called from the global scope
bool(true)
string(9) "m again 6"
string(9) "m bound 5"
bool(true)
bool(false)
bool(true)
thrown
thrown
thrown
done
"#
    );
}

/// A generator destroyed before it ends runs the finally around the yield
/// it is suspended at, then the enclosing ones, and nothing else
/// (zend_generator_dtor_storage): nested, in a catch, in the finally
/// itself, with a call being prepared, through yield from, at shutdown; a
/// yield in the finally throws, an exception of the finally is the
/// destroy's (chained to one in flight).
#[test]
fn generators_destroyed_early_run_their_finally() {
    let out = run_on_zend_ops(
        r#"<?php
function g1() { try { echo "start\n"; yield 1; yield 2; } finally { echo "finally g1\n"; } echo "after finally (not reached on destroy)\n"; }
$g = g1(); $g->current(); unset($g); echo "after unset\n";

// nested: the inner finally, then the outer, nothing between
function g2() { try { try { yield 1; } finally { echo "inner\n"; } echo "between (not reached)\n"; } finally { echo "outer\n"; } }
$g = g2(); $g->current(); $g = null; echo "after g2\n";

// destroyed before it started: no finally
function g3() { try { yield 1; } finally { echo "g3 finally\n"; } }
$g = g3(); unset($g); echo "after g3\n";

// destroyed after it finished: the finally ran once
$g = g3(); foreach ($g as $v) {} unset($g); echo "after g3b\n";

// a yield inside the finally of a force-closed generator
function g4() { try { yield 1; } finally { echo "f4\n"; try { yield 2; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } echo "f4 end\n"; } }
$g = g4(); $g->current(); unset($g); echo "after g4\n";

// an exception thrown from the finally during the destroy
function g6() { try { yield 1; } finally { echo "f6\n"; throw new Exception("from finally"); } }
try { $g = g6(); $g->current(); unset($g); echo "not reached\n"; } catch (Exception $e) { echo "caught: ", $e->getMessage(), "\n"; }

// suspended inside the finally block itself
function g7() { try { echo "t7\n"; } finally { echo "f7 a\n"; yield 1; echo "f7 b (not reached)\n"; } }
$g = g7(); $g->current(); unset($g); echo "after g7\n";

// with a catch
function g8() { try { yield 1; } catch (Exception $e) { echo "catch (no)\n"; } finally { echo "f8\n"; } }
$g = g8(); $g->current(); unset($g); echo "after g8\n";

// suspended inside a catch block
function g8b() { try { throw new Exception('e'); } catch (Exception $e) { echo "in catch\n"; yield 1; echo "rest of catch (no)\n"; } finally { echo "f8b\n"; } }
$g = g8b(); $g->current(); unset($g); echo "after g8b\n";

// a loop variable and a call being prepared live at the yield
function g9() { foreach ([1, 2, 3] as $x) { try { echo strlen(str_repeat('a', yield $x)), "\n"; } finally { echo "f9 $x\n"; } } }
$g = g9(); $g->current(); unset($g); echo "after g9\n";

// yield from inside a try with a finally
function inner() { try { yield 1; yield 2; } finally { echo "inner fin\n"; } }
function outer() { try { yield from inner(); } finally { echo "outer fin\n"; } }
$g = outer(); $g->current(); unset($g); echo "after yield from\n";

// an object of the frame is destructed after the finally ran
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "D{$this->n} destruct\n"; } }
function g11() { $d = new D(11); try { yield 1; } finally { echo "f11\n"; } }
$g = g11(); $g->current(); unset($g); echo "after g11\n";

// a generator going out of scope with its function
function scope() { $g = g1(); $g->current(); echo "leaving scope\n"; }
scope(); echo "after scope\n";

// destroyed while an exception is in flight
function g12() { try { yield 1; } finally { echo "f12\n"; } }
function thrower() { $g = g12(); $g->current(); throw new Exception("x"); }
try { thrower(); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; }

// the finally throws while another exception is in flight: chained
function g13() { try { yield 1; } finally { throw new Exception("fin13"); } }
function thrower13() { $g = g13(); $g->current(); throw new Exception("orig13"); }
try { thrower13(); } catch (Exception $e) { echo "caught ", $e->getMessage(), " previous: ", $e->getPrevious()?->getMessage(), "\n"; }

// a method generator and a closure generator
class G { function gen() { try { yield $this; } finally { echo "method fin\n"; } } }
$g = (new G)->gen(); $g->current(); unset($g); echo "after method\n";
$c = function () { try { yield 1; } finally { echo "closure fin\n"; } };
$g = $c(); $g->current(); unset($g); echo "after closure\n";

// a finally whose try was left: not run again
function g14() { try { yield 1; } finally { echo "f14\n"; } yield 2; echo "tail (no)\n"; }
$g = g14(); $g->current(); $g->next(); unset($g); echo "after g14\n";

// send() and the return value untouched by a forced close
function g15() { try { $x = yield 1; echo "got $x\n"; yield 2; } finally { echo "f15\n"; } }
$g = g15(); $g->current(); $g->send('s'); unset($g); echo "after g15\n";

// destroyed at the end of the script
function g10() { try { yield 1; } finally { echo "f10 at shutdown\n"; } }
$keep = g10(); $keep->current();
echo "end of script\n";
"#,
    );
    assert_eq!(
        out,
        r#"start
finally g1
after unset
inner
outer
after g2
after g3
g3 finally
after g3b
f4
Error: Cannot yield from finally in a force-closed generator
f4 end
after g4
f6
caught: from finally
t7
f7 a
after g7
f8
after g8
in catch
f8b
after g8b
f9 1
after g9
inner fin
outer fin
after yield from
f11
D11 destruct
after g11
start
leaving scope
finally g1
after scope
f12
caught x
caught fin13 previous: orig13
method fin
after method
closure fin
after closure
f14
after g14
got s
f15
after g15
end of script
f10 at shutdown
"#
    );
}

/// func_get_args(), func_get_arg() and func_num_args() called dynamically:
/// from the global scope the error for the global scope (checked first, as
/// in C), in a function "Cannot call ... dynamically".
#[test]
fn func_get_args_called_dynamically() {
    let out = run_on_zend_ops(
        r#"<?php
$c = func_get_args(...);
try { var_dump($c()); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$n = 'func_get_args';
try { var_dump($n()); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { var_dump(call_user_func('func_get_args')); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { var_dump(array_map('func_get_args', [1])); } catch (Error $e) { echo $e->getMessage(), "\n"; }
function f() {
    $c = func_get_args(...);
    try { var_dump($c()); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    $n = 'func_get_args';
    try { var_dump($n()); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    try { var_dump(call_user_func('func_get_args')); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    try { var_dump(array_map('func_get_args', [1])); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    $n = 'func_num_args';
    try { var_dump($n()); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    $n = 'func_get_arg';
    try { var_dump($n(0)); } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
f(1, 2);
"#,
    );
    assert_eq!(
        out,
        r#"func_get_args() cannot be called from the global scope
func_get_args() cannot be called from the global scope
func_get_args() cannot be called from the global scope
func_get_args() expects exactly 0 arguments, 1 given
Cannot call func_get_args() dynamically
Cannot call func_get_args() dynamically
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
func_get_args() expects exactly 0 arguments, 1 given
Cannot call func_num_args() dynamically
Cannot call func_get_arg() dynamically
"#
    );
}

/// A literal string callee is the function by name, fully qualified
/// (zend_compile_call), not a dynamic call: compact() and func_get_args()
/// may be called this way, a leading backslash is dropped, and "C::m" is
/// the static method.
#[test]
fn literal_string_callees() {
    let out = run_on_zend_ops(
        r#"<?php
namespace N;
function f($x) { return "N\\f($x)"; }
class K { static function s($x) { return "K::s($x)"; } function m($x) { return "m($x)"; } }
var_dump('strlen'('abc'));
var_dump('N\f'(1));
var_dump('n\F'(2));
try { var_dump('\strlen'('abc')); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('\N\f'(3)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
var_dump('N\K::s'(4));
try { var_dump('\N\K::s'(5)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('nope'(5)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('Nope::x'(5)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('N\K::nope'(5)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('N\K::m'(6)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('f'(7)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump(''(7)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('::'(7)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('a::'(7)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('::b'(7)); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
try { var_dump('compact'('x')); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; }
function g() { try { var_dump('func_get_args'()); } catch (\Error $e) { echo \get_class($e), ': ', $e->getMessage(), "\n"; } }
g(1, 2);
var_dump(['N\K', 's'](8), [new K, 'm'](9));
function byref(&$a) { $a++; }
$v = 1; 'N\byref'($v); var_dump($v);
var_dump('strtoupper'(...)('x'), 'N\K::s'(...)(10));
"#,
    );
    assert_eq!(
        out,
        r#"int(3)
string(6) "N\f(1)"
string(6) "N\f(2)"
int(3)
string(6) "N\f(3)"
string(7) "K::s(4)"
string(7) "K::s(5)"
Error: Call to undefined function nope()
Error: Class "Nope" not found
Error: Call to undefined method N\K::nope()
Error: Non-static method N\K::m() cannot be called statically
Error: Call to undefined function f()
Error: Call to undefined function ()
Error: Class "" not found
Error: Class "a" not found
Error: Class "" not found

Warning: compact(): Undefined variable $x in t.php on line 21
array(0) {
}
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
string(7) "K::s(8)"
string(4) "m(9)"
int(2)
string(1) "X"
string(8) "K::s(10)"
"#
    );
}

/// php-src master (`EG(callable_convert_cache)`, which C 8.5 does not have):
/// `f(...)` of a function called by name (`ZEND_CALLABLE_CONVERT` with a
/// cache slot) is one closure a request; a dynamic callee, a method and
/// `ReflectionFunction::getClosure()` make a new one each time. The
/// expected values are read from `Zend/zend_vm_def.h` and
/// `ext/reflection/php_reflection.c`, not printed by C 8.5.
#[test]
fn first_class_callables_of_a_named_function_are_one_closure() {
    let out = run_on_zend_ops(
        r#"<?php
// php-src master only (EG(callable_convert_cache)): a function called by
// name has one closure a request; any other callee a new one each time.
function f() {}
$a = strlen(...); $b = strlen(...);
var_dump($a === $b);
var_dump(f(...) === f(...));
for ($i = 0, $seen = []; $i < 3; $i++) { $seen[] = f(...); }
var_dump($seen[0] === $seen[2]);
$n = 'strlen';
var_dump($n(...) === $n(...));
class A { static function s() {} function m() {} }
var_dump(A::s(...) === A::s(...));
$o = new A;
var_dump($o->m(...) === $o->m(...));
var_dump((new ReflectionFunction('f'))->getClosure() === (new ReflectionFunction('f'))->getClosure());
var_dump((new ReflectionFunction('f'))->getClosure() === f(...));
"#,
    );
    assert_eq!(
        out,
        r#"bool(true)
bool(true)
bool(true)
bool(false)
bool(false)
bool(false)
bool(false)
bool(false)
"#
    );
}
