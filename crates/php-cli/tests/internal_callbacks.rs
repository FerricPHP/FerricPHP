// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The frames of internal functions that are callbacks themselves
//! (`zend_call_function` gives each one), what a failed compound assignment
//! leaves in a typed reference or property (`zend_binary_assign_op_typed_ref`),
//! paths `include` cannot open, and strings longer than any allocation.
//! Expected output: PHP 8.5.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(limit: &str, script: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", limit, "-d", "zend.exception_ignore_args=1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run php");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(script.as_bytes()).expect("send the script");
    drop(stdin);
    child.wait_with_output().expect("wait for php")
}

fn check(script: &str, expected: &str) {
    let out = run("memory_limit=1G", script);
    assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
}

#[test]
fn a_string_too_long_for_any_allocation_is_refused() {
    let script = "<?php $s = 'a'; $s[PHP_INT_MAX] = 'x';";
    let out = run("memory_limit=1G", script);
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "Hard memory limit of 2147483648 bytes exhausted (tried to allocate \
         9223372036854779904 bytes) in Standard input code on line 1\n"
    );
    assert_eq!(out.status.code(), Some(137));
    let out = run("memory_limit=-1", script);
    assert_eq!(String::from_utf8_lossy(&out.stderr), "Out of memory\n");
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn a_builtin_called_as_a_callback_is_in_backtraces() {
    check(
        r##"<?php
function bt() { foreach (debug_backtrace() as $f) echo ($f['class'] ?? ''), ($f['type'] ?? ''), $f['function'], '(', count($f['args'] ?? []), ') ', $f['line'] ?? '-', "|"; echo "\n"; return 1; }
class A { public $v = 1; function m() { bt(); } function __invoke($x) { bt(); } }
$c = function (...$a) { bt(); return 2; };
$o = new A;
array_map([$c, 'call'], [$o]);
call_user_func([$c, 'call'], $o, 1);
call_user_func_array([$c, 'call'], [$o, 1, 2]);
$c->call($o, 3);
$f = [$c, 'call']; $f($o);
$g = $c->call(...); $g($o); array_map($g, [$o]);
array_map('array_map', ['bt'], [[1]]);
array_map('call_user_func', ['bt']);
array_map('Closure::fromCallable', ['bt']);
$r = new ReflectionMethod('Closure', 'call'); $r->invoke($c, $o);
$b = (new ReflectionFunction($c)); $b->invoke(1);
$z=[1,2]; usort($z, $c); array_walk($z, [$c, "__invoke"]); iterator_apply(new ArrayIterator([1]), [$c, "call"], [$o]);
"##,
        r##"bt(0) 4|A->{closure:Standard input code:4}(0) -|Closure->call(1) -|array_map(2) 6|
bt(0) 4|A->{closure:Standard input code:4}(1) -|Closure->call(2) 7|
bt(0) 4|A->{closure:Standard input code:4}(2) -|Closure->call(3) 8|
bt(0) 4|A->{closure:Standard input code:4}(1) -|Closure->call(2) 9|
bt(0) 4|A->{closure:Standard input code:4}(0) -|Closure->call(1) 10|
bt(0) 4|A->{closure:Standard input code:4}(0) -|Closure->call(1) 11|
bt(0) 4|A->{closure:Standard input code:4}(0) -|Closure->call(1) -|array_map(2) 11|
bt(1) -|array_map(2) -|array_map(3) 12|
bt(0) -|call_user_func(1) -|array_map(2) 13|
bt(0) 4|A->{closure:Standard input code:4}(0) -|Closure->call(1) -|ReflectionMethod->invoke(2) 15|
bt(0) 4|{closure:Standard input code:4}(1) -|ReflectionFunction->invoke(1) 16|
bt(0) 4|{closure:Standard input code:4}(2) -|usort(2) 17|
bt(0) 4|{closure:Standard input code:4}(2) -|Closure->__invoke(2) -|array_walk(2) 17|
bt(0) 4|{closure:Standard input code:4}(2) -|Closure->__invoke(2) -|array_walk(2) 17|
bt(0) 4|A->{closure:Standard input code:4}(0) -|Closure->call(1) -|iterator_apply(3) 17|
"##,
    );
}

#[test]
fn a_failed_compound_assignment_stores_the_weak_value_of_nothing() {
    check(
        r##"<?php
$types = ['int', 'float', 'array', 'int|string', 'stdClass', 'false|int', 'float|bool'];
$vals = ['int' => 5, 'float' => 1.5, 'string' => 'abc', 'bool' => true, 'array' => [1], 'int|string' => 'x', 'int|float' => 5, 'iterable' => [1], 'mixed' => 'm', 'stdClass' => null, 'false|int' => 5, 'float|bool' => 1.5, 'string|bool' => 's', 'Stringable|int' => 5];
foreach ($types as $i => $t) foreach (['', '?'] as $q) { if ($q && (str_contains($t, '|') || $t == 'mixed')) $tt = $t == 'mixed' ? 'mixed' : "$t|null"; else $tt = $q . $t; if ($t == 'stdClass' && !$q) $tt = 'stdClass|int';
 $v = var_export($t == 'stdClass' ? ($q ? null : 5) : $vals[$t], true); $c = "C$i" . ($q ? 'n' : '');
 eval("class $c { public $tt \$p = $v; public static $tt \$s = $v; }");
 foreach (['+= []', '-= "zz"', '/= 0', '.= []', '.= new stdClass', '+= 1'] as $op) foreach (['$r', '$o->p', "$c::\$s", '$o2->p'] as $k => $l) {
  $o = new $c; $o2 = new $c; $c::$s = eval("return $v;"); $r = &$o->p; if ($k == 1) unset($r);
  try { @eval("$l $op;"); $m = 'ok'; } catch (Throwable $e) { $m = ''; do $m .= '[' . get_class($e) . ': ' . $e->getMessage() . ']'; while ($e = $e->getPrevious()); }
  echo "$tt $l $op => $m ", json_encode([$o->p, $c::$s, $o2->p]), "\n"; unset($r); } }
"##,
        r##"int $r += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
int $o->p += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
int C0::$s += [] => [TypeError: Unsupported operand types: int + array] [5,0,5]
int $o2->p += [] => [TypeError: Unsupported operand types: int + array] [5,5,0]
int $r -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
int $o->p -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
int C0::$s -= "zz" => [TypeError: Unsupported operand types: int - string] [5,0,5]
int $o2->p -= "zz" => [TypeError: Unsupported operand types: int - string] [5,5,0]
int $r /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
int $o->p /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
int C0::$s /= 0 => [DivisionByZeroError: Division by zero] [5,0,5]
int $o2->p /= 0 => [DivisionByZeroError: Division by zero] [5,5,0]
int $r .= [] => [TypeError: Cannot assign string to reference held by property C0::$p of type int] [5,5,5]
int $o->p .= [] => [TypeError: Cannot assign string to reference held by property C0::$p of type int] [5,5,5]
int C0::$s .= [] => [TypeError: Cannot assign string to property C0::$s of type int] [5,5,5]
int $o2->p .= [] => [TypeError: Cannot assign string to property C0::$p of type int] [5,5,5]
int $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
int $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
int C0::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,0,5]
int $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,5,0]
int $r += 1 => ok [6,5,5]
int $o->p += 1 => ok [6,5,5]
int C0::$s += 1 => ok [5,6,5]
int $o2->p += 1 => ok [5,5,6]
?int $r += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
?int $o->p += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
?int C0n::$s += [] => [TypeError: Unsupported operand types: int + array] [5,0,5]
?int $o2->p += [] => [TypeError: Unsupported operand types: int + array] [5,5,0]
?int $r -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
?int $o->p -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
?int C0n::$s -= "zz" => [TypeError: Unsupported operand types: int - string] [5,0,5]
?int $o2->p -= "zz" => [TypeError: Unsupported operand types: int - string] [5,5,0]
?int $r /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
?int $o->p /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
?int C0n::$s /= 0 => [DivisionByZeroError: Division by zero] [5,0,5]
?int $o2->p /= 0 => [DivisionByZeroError: Division by zero] [5,5,0]
?int $r .= [] => [TypeError: Cannot assign string to reference held by property C0n::$p of type ?int] [5,5,5]
?int $o->p .= [] => [TypeError: Cannot assign string to reference held by property C0n::$p of type ?int] [5,5,5]
?int C0n::$s .= [] => [TypeError: Cannot assign string to property C0n::$s of type ?int] [5,5,5]
?int $o2->p .= [] => [TypeError: Cannot assign string to property C0n::$p of type ?int] [5,5,5]
?int $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
?int $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
?int C0n::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,0,5]
?int $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,5,0]
?int $r += 1 => ok [6,5,5]
?int $o->p += 1 => ok [6,5,5]
?int C0n::$s += 1 => ok [5,6,5]
?int $o2->p += 1 => ok [5,5,6]
float $r += [] => [TypeError: Unsupported operand types: float + array] [0,1.5,1.5]
float $o->p += [] => [TypeError: Unsupported operand types: float + array] [0,1.5,1.5]
float C1::$s += [] => [TypeError: Unsupported operand types: float + array] [1.5,0,1.5]
float $o2->p += [] => [TypeError: Unsupported operand types: float + array] [1.5,1.5,0]
float $r -= "zz" => [TypeError: Unsupported operand types: float - string] [0,1.5,1.5]
float $o->p -= "zz" => [TypeError: Unsupported operand types: float - string] [0,1.5,1.5]
float C1::$s -= "zz" => [TypeError: Unsupported operand types: float - string] [1.5,0,1.5]
float $o2->p -= "zz" => [TypeError: Unsupported operand types: float - string] [1.5,1.5,0]
float $r /= 0 => [DivisionByZeroError: Division by zero] [0,1.5,1.5]
float $o->p /= 0 => [DivisionByZeroError: Division by zero] [0,1.5,1.5]
float C1::$s /= 0 => [DivisionByZeroError: Division by zero] [1.5,0,1.5]
float $o2->p /= 0 => [DivisionByZeroError: Division by zero] [1.5,1.5,0]
float $r .= [] => [TypeError: Cannot assign string to reference held by property C1::$p of type float] [1.5,1.5,1.5]
float $o->p .= [] => [TypeError: Cannot assign string to reference held by property C1::$p of type float] [1.5,1.5,1.5]
float C1::$s .= [] => [TypeError: Cannot assign string to property C1::$s of type float] [1.5,1.5,1.5]
float $o2->p .= [] => [TypeError: Cannot assign string to property C1::$p of type float] [1.5,1.5,1.5]
float $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,1.5,1.5]
float $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,1.5,1.5]
float C1::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [1.5,0,1.5]
float $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [1.5,1.5,0]
float $r += 1 => ok [2.5,1.5,1.5]
float $o->p += 1 => ok [2.5,1.5,1.5]
float C1::$s += 1 => ok [1.5,2.5,1.5]
float $o2->p += 1 => ok [1.5,1.5,2.5]
?float $r += [] => [TypeError: Unsupported operand types: float + array] [0,1.5,1.5]
?float $o->p += [] => [TypeError: Unsupported operand types: float + array] [0,1.5,1.5]
?float C1n::$s += [] => [TypeError: Unsupported operand types: float + array] [1.5,0,1.5]
?float $o2->p += [] => [TypeError: Unsupported operand types: float + array] [1.5,1.5,0]
?float $r -= "zz" => [TypeError: Unsupported operand types: float - string] [0,1.5,1.5]
?float $o->p -= "zz" => [TypeError: Unsupported operand types: float - string] [0,1.5,1.5]
?float C1n::$s -= "zz" => [TypeError: Unsupported operand types: float - string] [1.5,0,1.5]
?float $o2->p -= "zz" => [TypeError: Unsupported operand types: float - string] [1.5,1.5,0]
?float $r /= 0 => [DivisionByZeroError: Division by zero] [0,1.5,1.5]
?float $o->p /= 0 => [DivisionByZeroError: Division by zero] [0,1.5,1.5]
?float C1n::$s /= 0 => [DivisionByZeroError: Division by zero] [1.5,0,1.5]
?float $o2->p /= 0 => [DivisionByZeroError: Division by zero] [1.5,1.5,0]
?float $r .= [] => [TypeError: Cannot assign string to reference held by property C1n::$p of type ?float] [1.5,1.5,1.5]
?float $o->p .= [] => [TypeError: Cannot assign string to reference held by property C1n::$p of type ?float] [1.5,1.5,1.5]
?float C1n::$s .= [] => [TypeError: Cannot assign string to property C1n::$s of type ?float] [1.5,1.5,1.5]
?float $o2->p .= [] => [TypeError: Cannot assign string to property C1n::$p of type ?float] [1.5,1.5,1.5]
?float $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,1.5,1.5]
?float $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,1.5,1.5]
?float C1n::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [1.5,0,1.5]
?float $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [1.5,1.5,0]
?float $r += 1 => ok [2.5,1.5,1.5]
?float $o->p += 1 => ok [2.5,1.5,1.5]
?float C1n::$s += 1 => ok [1.5,2.5,1.5]
?float $o2->p += 1 => ok [1.5,1.5,2.5]
array $r += [] => ok [[1],[1],[1]]
array $o->p += [] => ok [[1],[1],[1]]
array C2::$s += [] => ok [[1],[1],[1]]
array $o2->p += [] => ok [[1],[1],[1]]
array $r -= "zz" => [TypeError: Cannot assign null to reference held by property C2::$p of type array][TypeError: Unsupported operand types: array - string] [[1],[1],[1]]
array $o->p -= "zz" => [TypeError: Cannot assign null to reference held by property C2::$p of type array][TypeError: Unsupported operand types: array - string] [[1],[1],[1]]
array C2::$s -= "zz" => [TypeError: Unsupported operand types: array - string] [[1],[1],[1]]
array $o2->p -= "zz" => [TypeError: Unsupported operand types: array - string] [[1],[1],[1]]
array $r /= 0 => [TypeError: Cannot assign null to reference held by property C2::$p of type array][TypeError: Unsupported operand types: array / int] [[1],[1],[1]]
array $o->p /= 0 => [TypeError: Cannot assign null to reference held by property C2::$p of type array][TypeError: Unsupported operand types: array / int] [[1],[1],[1]]
array C2::$s /= 0 => [TypeError: Unsupported operand types: array / int] [[1],[1],[1]]
array $o2->p /= 0 => [TypeError: Unsupported operand types: array / int] [[1],[1],[1]]
array $r .= [] => [TypeError: Cannot assign string to reference held by property C2::$p of type array] [[1],[1],[1]]
array $o->p .= [] => [TypeError: Cannot assign string to reference held by property C2::$p of type array] [[1],[1],[1]]
array C2::$s .= [] => [TypeError: Cannot assign string to property C2::$s of type array] [[1],[1],[1]]
array $o2->p .= [] => [TypeError: Cannot assign string to property C2::$p of type array] [[1],[1],[1]]
array $r .= new stdClass => [TypeError: Cannot assign null to reference held by property C2::$p of type array][Error: Object of class stdClass could not be converted to string] [[1],[1],[1]]
array $o->p .= new stdClass => [TypeError: Cannot assign null to reference held by property C2::$p of type array][Error: Object of class stdClass could not be converted to string] [[1],[1],[1]]
array C2::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [[1],[1],[1]]
array $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [[1],[1],[1]]
array $r += 1 => [TypeError: Cannot assign null to reference held by property C2::$p of type array][TypeError: Unsupported operand types: array + int] [[1],[1],[1]]
array $o->p += 1 => [TypeError: Cannot assign null to reference held by property C2::$p of type array][TypeError: Unsupported operand types: array + int] [[1],[1],[1]]
array C2::$s += 1 => [TypeError: Unsupported operand types: array + int] [[1],[1],[1]]
array $o2->p += 1 => [TypeError: Unsupported operand types: array + int] [[1],[1],[1]]
?array $r += [] => ok [[1],[1],[1]]
?array $o->p += [] => ok [[1],[1],[1]]
?array C2n::$s += [] => ok [[1],[1],[1]]
?array $o2->p += [] => ok [[1],[1],[1]]
?array $r -= "zz" => [TypeError: Cannot assign null to reference held by property C2n::$p of type ?array][TypeError: Unsupported operand types: array - string] [[1],[1],[1]]
?array $o->p -= "zz" => [TypeError: Cannot assign null to reference held by property C2n::$p of type ?array][TypeError: Unsupported operand types: array - string] [[1],[1],[1]]
?array C2n::$s -= "zz" => [TypeError: Unsupported operand types: array - string] [[1],[1],[1]]
?array $o2->p -= "zz" => [TypeError: Unsupported operand types: array - string] [[1],[1],[1]]
?array $r /= 0 => [TypeError: Cannot assign null to reference held by property C2n::$p of type ?array][TypeError: Unsupported operand types: array / int] [[1],[1],[1]]
?array $o->p /= 0 => [TypeError: Cannot assign null to reference held by property C2n::$p of type ?array][TypeError: Unsupported operand types: array / int] [[1],[1],[1]]
?array C2n::$s /= 0 => [TypeError: Unsupported operand types: array / int] [[1],[1],[1]]
?array $o2->p /= 0 => [TypeError: Unsupported operand types: array / int] [[1],[1],[1]]
?array $r .= [] => [TypeError: Cannot assign string to reference held by property C2n::$p of type ?array] [[1],[1],[1]]
?array $o->p .= [] => [TypeError: Cannot assign string to reference held by property C2n::$p of type ?array] [[1],[1],[1]]
?array C2n::$s .= [] => [TypeError: Cannot assign string to property C2n::$s of type ?array] [[1],[1],[1]]
?array $o2->p .= [] => [TypeError: Cannot assign string to property C2n::$p of type ?array] [[1],[1],[1]]
?array $r .= new stdClass => [TypeError: Cannot assign null to reference held by property C2n::$p of type ?array][Error: Object of class stdClass could not be converted to string] [[1],[1],[1]]
?array $o->p .= new stdClass => [TypeError: Cannot assign null to reference held by property C2n::$p of type ?array][Error: Object of class stdClass could not be converted to string] [[1],[1],[1]]
?array C2n::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [[1],[1],[1]]
?array $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [[1],[1],[1]]
?array $r += 1 => [TypeError: Cannot assign null to reference held by property C2n::$p of type ?array][TypeError: Unsupported operand types: array + int] [[1],[1],[1]]
?array $o->p += 1 => [TypeError: Cannot assign null to reference held by property C2n::$p of type ?array][TypeError: Unsupported operand types: array + int] [[1],[1],[1]]
?array C2n::$s += 1 => [TypeError: Unsupported operand types: array + int] [[1],[1],[1]]
?array $o2->p += 1 => [TypeError: Unsupported operand types: array + int] [[1],[1],[1]]
int|string $r += [] => [TypeError: Unsupported operand types: string + array] [0,"x","x"]
int|string $o->p += [] => [TypeError: Unsupported operand types: string + array] [0,"x","x"]
int|string C3::$s += [] => [TypeError: Unsupported operand types: string + array] ["x",0,"x"]
int|string $o2->p += [] => [TypeError: Unsupported operand types: string + array] ["x","x",0]
int|string $r -= "zz" => [TypeError: Unsupported operand types: string - string] [0,"x","x"]
int|string $o->p -= "zz" => [TypeError: Unsupported operand types: string - string] [0,"x","x"]
int|string C3::$s -= "zz" => [TypeError: Unsupported operand types: string - string] ["x",0,"x"]
int|string $o2->p -= "zz" => [TypeError: Unsupported operand types: string - string] ["x","x",0]
int|string $r /= 0 => [TypeError: Unsupported operand types: string / int] [0,"x","x"]
int|string $o->p /= 0 => [TypeError: Unsupported operand types: string / int] [0,"x","x"]
int|string C3::$s /= 0 => [TypeError: Unsupported operand types: string / int] ["x",0,"x"]
int|string $o2->p /= 0 => [TypeError: Unsupported operand types: string / int] ["x","x",0]
int|string $r .= [] => ok ["xArray","x","x"]
int|string $o->p .= [] => ok ["xArray","x","x"]
int|string C3::$s .= [] => ok ["x","xArray","x"]
int|string $o2->p .= [] => ok ["x","x","xArray"]
int|string $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] ["x","x","x"]
int|string $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] ["x","x","x"]
int|string C3::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] ["x","x","x"]
int|string $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] ["x","x","x"]
int|string $r += 1 => [TypeError: Unsupported operand types: string + int] [0,"x","x"]
int|string $o->p += 1 => [TypeError: Unsupported operand types: string + int] [0,"x","x"]
int|string C3::$s += 1 => [TypeError: Unsupported operand types: string + int] ["x",0,"x"]
int|string $o2->p += 1 => [TypeError: Unsupported operand types: string + int] ["x","x",0]
int|string|null $r += [] => [TypeError: Unsupported operand types: string + array] [0,"x","x"]
int|string|null $o->p += [] => [TypeError: Unsupported operand types: string + array] [0,"x","x"]
int|string|null C3n::$s += [] => [TypeError: Unsupported operand types: string + array] ["x",0,"x"]
int|string|null $o2->p += [] => [TypeError: Unsupported operand types: string + array] ["x","x",0]
int|string|null $r -= "zz" => [TypeError: Unsupported operand types: string - string] [0,"x","x"]
int|string|null $o->p -= "zz" => [TypeError: Unsupported operand types: string - string] [0,"x","x"]
int|string|null C3n::$s -= "zz" => [TypeError: Unsupported operand types: string - string] ["x",0,"x"]
int|string|null $o2->p -= "zz" => [TypeError: Unsupported operand types: string - string] ["x","x",0]
int|string|null $r /= 0 => [TypeError: Unsupported operand types: string / int] [0,"x","x"]
int|string|null $o->p /= 0 => [TypeError: Unsupported operand types: string / int] [0,"x","x"]
int|string|null C3n::$s /= 0 => [TypeError: Unsupported operand types: string / int] ["x",0,"x"]
int|string|null $o2->p /= 0 => [TypeError: Unsupported operand types: string / int] ["x","x",0]
int|string|null $r .= [] => ok ["xArray","x","x"]
int|string|null $o->p .= [] => ok ["xArray","x","x"]
int|string|null C3n::$s .= [] => ok ["x","xArray","x"]
int|string|null $o2->p .= [] => ok ["x","x","xArray"]
int|string|null $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] ["x","x","x"]
int|string|null $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] ["x","x","x"]
int|string|null C3n::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] ["x","x","x"]
int|string|null $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] ["x","x","x"]
int|string|null $r += 1 => [TypeError: Unsupported operand types: string + int] [0,"x","x"]
int|string|null $o->p += 1 => [TypeError: Unsupported operand types: string + int] [0,"x","x"]
int|string|null C3n::$s += 1 => [TypeError: Unsupported operand types: string + int] ["x",0,"x"]
int|string|null $o2->p += 1 => [TypeError: Unsupported operand types: string + int] ["x","x",0]
stdClass|int $r += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
stdClass|int $o->p += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
stdClass|int C4::$s += [] => [TypeError: Unsupported operand types: int + array] [5,0,5]
stdClass|int $o2->p += [] => [TypeError: Unsupported operand types: int + array] [5,5,0]
stdClass|int $r -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
stdClass|int $o->p -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
stdClass|int C4::$s -= "zz" => [TypeError: Unsupported operand types: int - string] [5,0,5]
stdClass|int $o2->p -= "zz" => [TypeError: Unsupported operand types: int - string] [5,5,0]
stdClass|int $r /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
stdClass|int $o->p /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
stdClass|int C4::$s /= 0 => [DivisionByZeroError: Division by zero] [5,0,5]
stdClass|int $o2->p /= 0 => [DivisionByZeroError: Division by zero] [5,5,0]
stdClass|int $r .= [] => [TypeError: Cannot assign string to reference held by property C4::$p of type stdClass|int] [5,5,5]
stdClass|int $o->p .= [] => [TypeError: Cannot assign string to reference held by property C4::$p of type stdClass|int] [5,5,5]
stdClass|int C4::$s .= [] => [TypeError: Cannot assign string to property C4::$s of type stdClass|int] [5,5,5]
stdClass|int $o2->p .= [] => [TypeError: Cannot assign string to property C4::$p of type stdClass|int] [5,5,5]
stdClass|int $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
stdClass|int $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
stdClass|int C4::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,0,5]
stdClass|int $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,5,0]
stdClass|int $r += 1 => ok [6,5,5]
stdClass|int $o->p += 1 => ok [6,5,5]
stdClass|int C4::$s += 1 => ok [5,6,5]
stdClass|int $o2->p += 1 => ok [5,5,6]
?stdClass $r += [] => [TypeError: Cannot assign null to reference held by property C4n::$p of type ?stdClass][TypeError: Unsupported operand types: null + array] [null,null,null]
?stdClass $o->p += [] => [TypeError: Cannot assign null to reference held by property C4n::$p of type ?stdClass][TypeError: Unsupported operand types: null + array] [null,null,null]
?stdClass C4n::$s += [] => [TypeError: Unsupported operand types: null + array] [null,null,null]
?stdClass $o2->p += [] => [TypeError: Unsupported operand types: null + array] [null,null,null]
?stdClass $r -= "zz" => [TypeError: Cannot assign null to reference held by property C4n::$p of type ?stdClass][TypeError: Unsupported operand types: null - string] [null,null,null]
?stdClass $o->p -= "zz" => [TypeError: Cannot assign null to reference held by property C4n::$p of type ?stdClass][TypeError: Unsupported operand types: null - string] [null,null,null]
?stdClass C4n::$s -= "zz" => [TypeError: Unsupported operand types: null - string] [null,null,null]
?stdClass $o2->p -= "zz" => [TypeError: Unsupported operand types: null - string] [null,null,null]
?stdClass $r /= 0 => [TypeError: Cannot assign null to reference held by property C4n::$p of type ?stdClass][DivisionByZeroError: Division by zero] [null,null,null]
?stdClass $o->p /= 0 => [TypeError: Cannot assign null to reference held by property C4n::$p of type ?stdClass][DivisionByZeroError: Division by zero] [null,null,null]
?stdClass C4n::$s /= 0 => [DivisionByZeroError: Division by zero] [null,null,null]
?stdClass $o2->p /= 0 => [DivisionByZeroError: Division by zero] [null,null,null]
?stdClass $r .= [] => [TypeError: Cannot assign string to reference held by property C4n::$p of type ?stdClass] [null,null,null]
?stdClass $o->p .= [] => [TypeError: Cannot assign string to reference held by property C4n::$p of type ?stdClass] [null,null,null]
?stdClass C4n::$s .= [] => [TypeError: Cannot assign string to property C4n::$s of type ?stdClass] [null,null,null]
?stdClass $o2->p .= [] => [TypeError: Cannot assign string to property C4n::$p of type ?stdClass] [null,null,null]
?stdClass $r .= new stdClass => [TypeError: Cannot assign null to reference held by property C4n::$p of type ?stdClass][Error: Object of class stdClass could not be converted to string] [null,null,null]
?stdClass $o->p .= new stdClass => [TypeError: Cannot assign null to reference held by property C4n::$p of type ?stdClass][Error: Object of class stdClass could not be converted to string] [null,null,null]
?stdClass C4n::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [null,null,null]
?stdClass $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [null,null,null]
?stdClass $r += 1 => [TypeError: Cannot assign int to reference held by property C4n::$p of type ?stdClass] [null,null,null]
?stdClass $o->p += 1 => [TypeError: Cannot assign int to reference held by property C4n::$p of type ?stdClass] [null,null,null]
?stdClass C4n::$s += 1 => [TypeError: Cannot assign int to property C4n::$s of type ?stdClass] [null,null,null]
?stdClass $o2->p += 1 => [TypeError: Cannot assign int to property C4n::$p of type ?stdClass] [null,null,null]
false|int $r += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
false|int $o->p += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
false|int C5::$s += [] => [TypeError: Unsupported operand types: int + array] [5,0,5]
false|int $o2->p += [] => [TypeError: Unsupported operand types: int + array] [5,5,0]
false|int $r -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
false|int $o->p -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
false|int C5::$s -= "zz" => [TypeError: Unsupported operand types: int - string] [5,0,5]
false|int $o2->p -= "zz" => [TypeError: Unsupported operand types: int - string] [5,5,0]
false|int $r /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
false|int $o->p /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
false|int C5::$s /= 0 => [DivisionByZeroError: Division by zero] [5,0,5]
false|int $o2->p /= 0 => [DivisionByZeroError: Division by zero] [5,5,0]
false|int $r .= [] => [TypeError: Cannot assign string to reference held by property C5::$p of type int|false] [5,5,5]
false|int $o->p .= [] => [TypeError: Cannot assign string to reference held by property C5::$p of type int|false] [5,5,5]
false|int C5::$s .= [] => [TypeError: Cannot assign string to property C5::$s of type int|false] [5,5,5]
false|int $o2->p .= [] => [TypeError: Cannot assign string to property C5::$p of type int|false] [5,5,5]
false|int $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
false|int $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
false|int C5::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,0,5]
false|int $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,5,0]
false|int $r += 1 => ok [6,5,5]
false|int $o->p += 1 => ok [6,5,5]
false|int C5::$s += 1 => ok [5,6,5]
false|int $o2->p += 1 => ok [5,5,6]
false|int|null $r += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
false|int|null $o->p += [] => [TypeError: Unsupported operand types: int + array] [0,5,5]
false|int|null C5n::$s += [] => [TypeError: Unsupported operand types: int + array] [5,0,5]
false|int|null $o2->p += [] => [TypeError: Unsupported operand types: int + array] [5,5,0]
false|int|null $r -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
false|int|null $o->p -= "zz" => [TypeError: Unsupported operand types: int - string] [0,5,5]
false|int|null C5n::$s -= "zz" => [TypeError: Unsupported operand types: int - string] [5,0,5]
false|int|null $o2->p -= "zz" => [TypeError: Unsupported operand types: int - string] [5,5,0]
false|int|null $r /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
false|int|null $o->p /= 0 => [DivisionByZeroError: Division by zero] [0,5,5]
false|int|null C5n::$s /= 0 => [DivisionByZeroError: Division by zero] [5,0,5]
false|int|null $o2->p /= 0 => [DivisionByZeroError: Division by zero] [5,5,0]
false|int|null $r .= [] => [TypeError: Cannot assign string to reference held by property C5n::$p of type int|false|null] [5,5,5]
false|int|null $o->p .= [] => [TypeError: Cannot assign string to reference held by property C5n::$p of type int|false|null] [5,5,5]
false|int|null C5n::$s .= [] => [TypeError: Cannot assign string to property C5n::$s of type int|false|null] [5,5,5]
false|int|null $o2->p .= [] => [TypeError: Cannot assign string to property C5n::$p of type int|false|null] [5,5,5]
false|int|null $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
false|int|null $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,5,5]
false|int|null C5n::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,0,5]
false|int|null $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [5,5,0]
false|int|null $r += 1 => ok [6,5,5]
false|int|null $o->p += 1 => ok [6,5,5]
false|int|null C5n::$s += 1 => ok [5,6,5]
false|int|null $o2->p += 1 => ok [5,5,6]
float|bool $r += [] => [TypeError: Unsupported operand types: float + array] [0,1.5,1.5]
float|bool $o->p += [] => [TypeError: Unsupported operand types: float + array] [0,1.5,1.5]
float|bool C6::$s += [] => [TypeError: Unsupported operand types: float + array] [1.5,0,1.5]
float|bool $o2->p += [] => [TypeError: Unsupported operand types: float + array] [1.5,1.5,0]
float|bool $r -= "zz" => [TypeError: Unsupported operand types: float - string] [0,1.5,1.5]
float|bool $o->p -= "zz" => [TypeError: Unsupported operand types: float - string] [0,1.5,1.5]
float|bool C6::$s -= "zz" => [TypeError: Unsupported operand types: float - string] [1.5,0,1.5]
float|bool $o2->p -= "zz" => [TypeError: Unsupported operand types: float - string] [1.5,1.5,0]
float|bool $r /= 0 => [DivisionByZeroError: Division by zero] [0,1.5,1.5]
float|bool $o->p /= 0 => [DivisionByZeroError: Division by zero] [0,1.5,1.5]
float|bool C6::$s /= 0 => [DivisionByZeroError: Division by zero] [1.5,0,1.5]
float|bool $o2->p /= 0 => [DivisionByZeroError: Division by zero] [1.5,1.5,0]
float|bool $r .= [] => ok [true,1.5,1.5]
float|bool $o->p .= [] => ok [true,1.5,1.5]
float|bool C6::$s .= [] => ok [1.5,true,1.5]
float|bool $o2->p .= [] => ok [1.5,1.5,true]
float|bool $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,1.5,1.5]
float|bool $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,1.5,1.5]
float|bool C6::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [1.5,0,1.5]
float|bool $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [1.5,1.5,0]
float|bool $r += 1 => ok [2.5,1.5,1.5]
float|bool $o->p += 1 => ok [2.5,1.5,1.5]
float|bool C6::$s += 1 => ok [1.5,2.5,1.5]
float|bool $o2->p += 1 => ok [1.5,1.5,2.5]
float|bool|null $r += [] => [TypeError: Unsupported operand types: float + array] [0,1.5,1.5]
float|bool|null $o->p += [] => [TypeError: Unsupported operand types: float + array] [0,1.5,1.5]
float|bool|null C6n::$s += [] => [TypeError: Unsupported operand types: float + array] [1.5,0,1.5]
float|bool|null $o2->p += [] => [TypeError: Unsupported operand types: float + array] [1.5,1.5,0]
float|bool|null $r -= "zz" => [TypeError: Unsupported operand types: float - string] [0,1.5,1.5]
float|bool|null $o->p -= "zz" => [TypeError: Unsupported operand types: float - string] [0,1.5,1.5]
float|bool|null C6n::$s -= "zz" => [TypeError: Unsupported operand types: float - string] [1.5,0,1.5]
float|bool|null $o2->p -= "zz" => [TypeError: Unsupported operand types: float - string] [1.5,1.5,0]
float|bool|null $r /= 0 => [DivisionByZeroError: Division by zero] [0,1.5,1.5]
float|bool|null $o->p /= 0 => [DivisionByZeroError: Division by zero] [0,1.5,1.5]
float|bool|null C6n::$s /= 0 => [DivisionByZeroError: Division by zero] [1.5,0,1.5]
float|bool|null $o2->p /= 0 => [DivisionByZeroError: Division by zero] [1.5,1.5,0]
float|bool|null $r .= [] => ok [true,1.5,1.5]
float|bool|null $o->p .= [] => ok [true,1.5,1.5]
float|bool|null C6n::$s .= [] => ok [1.5,true,1.5]
float|bool|null $o2->p .= [] => ok [1.5,1.5,true]
float|bool|null $r .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,1.5,1.5]
float|bool|null $o->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [0,1.5,1.5]
float|bool|null C6n::$s .= new stdClass => [Error: Object of class stdClass could not be converted to string] [1.5,0,1.5]
float|bool|null $o2->p .= new stdClass => [Error: Object of class stdClass could not be converted to string] [1.5,1.5,0]
float|bool|null $r += 1 => ok [2.5,1.5,1.5]
float|bool|null $o->p += 1 => ok [2.5,1.5,1.5]
float|bool|null C6n::$s += 1 => ok [1.5,2.5,1.5]
float|bool|null $o2->p += 1 => ok [1.5,1.5,2.5]
"##,
    );
}

#[test]
fn a_string_length_that_overflows_is_fatal() {
    check(
        r##"<?php
register_shutdown_function(fn() => print("shutdown\n"));
echo str_repeat('ab', PHP_INT_MAX);
"##,
        r##"
Fatal error: Possible integer overflow in memory allocation (2 * 9223372036854775807 + 32) in Standard input code on line 3
Stack trace:
#0 Standard input code(3): str_repeat()
#1 {main}
shutdown
"##,
    );
}

#[test]
fn an_empty_or_cut_path_is_not_opened() {
    check(
        r##"<?php
set_include_path('.');
foreach (['', null, "nope\0x", "\0", false] as $f) foreach (['include', 'require', 'include_once', 'require_once'] as $k) {
    if ((string) $f === '' && str_ends_with($k, 'once')) continue;
    echo $k, " ", json_encode($f), "\n";
    try { eval("var_dump($k \$f);"); } catch (Throwable $e) { do echo get_class($e), ": ", $e->getMessage(), "\n"; while ($e = $e->getPrevious()); }
}
"##,
        r##"include ""
ValueError: Path must not be empty
require ""
ValueError: Path must not be empty
include null
ValueError: Path must not be empty
require null
ValueError: Path must not be empty
include "nope\u0000x"

Warning: include(): Failed opening 'nope' for inclusion (include_path='.') in Standard input code(6) : eval()'d code on line 1
bool(false)
require "nope\u0000x"
Error: Failed opening required 'nope' (include_path='.')
include_once "nope\u0000x"

Warning: include_once(): Failed opening 'nope' for inclusion (include_path='.') in Standard input code(6) : eval()'d code on line 1
bool(false)
require_once "nope\u0000x"
Error: Failed opening required 'nope' (include_path='.')
include "\u0000"

Warning: include(): Failed opening '' for inclusion (include_path='.') in Standard input code(6) : eval()'d code on line 1
bool(false)
require "\u0000"
Error: Failed opening required '' (include_path='.')
include_once "\u0000"

Warning: include_once(): Failed opening '' for inclusion (include_path='.') in Standard input code(6) : eval()'d code on line 1
bool(false)
require_once "\u0000"
Error: Failed opening required '' (include_path='.')
include false
ValueError: Path must not be empty
require false
ValueError: Path must not be empty
"##,
    );
}

#[test]
fn array_object_sorts_run_the_sort_function() {
    check(
        r##"<?php
function h($n,$m){ echo $m,"\n"; debug_print_backtrace();} set_error_handler("h"); $a=new ArrayObject([[1],"x"]); $a->asort(SORT_STRING); $a->ksort(); $a->asort(); $a->natsort(); $a->natcasesort(); try{$a->uasort("nx");}catch(Error $e){echo $e, "\n";}
foreach (['uasort','uksort'] as $m) try{$a->$m(function($a, $b) { debug_print_backtrace(); throw new Exception('x'); });}catch(Exception $e){echo $e, "\n";}
$a->uasort(function($p, $q) use(&$a) { return 0; });
class X extends ArrayObject { function uasort(callable $callback): true { return parent::uasort($callback); } }
$x = new X([3,1,2]); $x->uasort(function($p, $q) use ($x) { $x[] = 1; return $p <=> $q; }); print_r($x);
"##,
        r##"Array to string conversion
#0 [internal function]: h(2, 'Array to string...', 'Standard input ...', 2)
#1 [internal function]: asort(Array, 2)
#2 Standard input code(2): ArrayObject->asort(2)
Array to string conversion
#0 [internal function]: h(2, 'Array to string...', 'Standard input ...', 2)
#1 [internal function]: natsort(Array)
#2 Standard input code(2): ArrayObject->natsort()
Array to string conversion
#0 [internal function]: h(2, 'Array to string...', 'Standard input ...', 2)
#1 [internal function]: natcasesort(Array)
#2 Standard input code(2): ArrayObject->natcasesort()
TypeError: uasort(): Argument #2 ($callback) must be a valid callback, function "nx" not found or invalid function name in Standard input code:2
Stack trace:
#0 [internal function]: uasort()
#1 Standard input code(2): ArrayObject->uasort()
#2 {main}
#0 [internal function]: {closure:Standard input code:3}(Array, 'x')
#1 [internal function]: uasort(Array, Object(Closure))
#2 Standard input code(3): ArrayObject->uasort(Object(Closure))
Exception: x in Standard input code:3
Stack trace:
#0 [internal function]: {closure:Standard input code:3}()
#1 [internal function]: uasort()
#2 Standard input code(3): ArrayObject->uasort()
#3 {main}
#0 [internal function]: {closure:Standard input code:3}(0, 1)
#1 [internal function]: uksort(Array, Object(Closure))
#2 Standard input code(3): ArrayObject->uksort(Object(Closure))
Exception: x in Standard input code:3
Stack trace:
#0 [internal function]: {closure:Standard input code:3}()
#1 [internal function]: uksort()
#2 Standard input code(3): ArrayObject->uksort()
#3 {main}

Fatal error: Uncaught Error: Modification of ArrayObject during sorting is prohibited in Standard input code:6
Stack trace:
#0 [internal function]: {closure:Standard input code:6}()
#1 [internal function]: uasort()
#2 Standard input code(5): ArrayObject->uasort()
#3 Standard input code(6): X->uasort()
#4 {main}
  thrown in Standard input code on line 6
"##,
    );
}

#[test]
fn every_builtin_that_calls_back_is_in_backtraces() {
    check(
        r##"<?php
function bt() { foreach (debug_backtrace() as $f) echo ($f['class'] ?? ''), ($f['type'] ?? ''), $f['function'], '(', count($f['args'] ?? []), ') ', $f['line'] ?? '-', "|"; echo "\n"; return 1; }
function cmp($a,$b) { bt(); return 0; }
class I implements IteratorAggregate { function getIterator(): Iterator { bt(); return new ArrayIterator([1]); } }
class S { function __toString() { bt(); return 's'; } function __destruct() { bt(); } }
class J implements JsonSerializable { function jsonSerialize(): mixed { bt(); return 1; } }
$ao = new ArrayObject([2,1]);
echo 1; array_map('usort', [[1,2]], ['cmp']);
echo 2; array_map([$ao, 'uasort'], ['cmp']);
echo 3; array_map('iterator_to_array', [new I]);
echo 4; array_map('call_user_func_array', ['bt'], [[1]]);
echo 5; array_map('json_encode', [new J]);
echo 6; array_map('strval', [new S]);
echo 7; array_map('array_filter', [[1]], ['bt']);
echo 8; array_map('array_walk', [[1]], ['bt']);
echo 9; array_map('preg_replace_callback', ['/a/'], ['bt'], ['a']);
echo 10; array_map([new ReflectionFunction('bt'), 'invoke'], [1]);
echo 11; array_map([new ReflectionFunction('bt'), 'invokeArgs'], [[1]]);
echo 13; call_user_func('call_user_func', 'bt');
echo 14; call_user_func('array_map', 'bt', [1]);
echo 15; (new ReflectionFunction('array_map'))->invoke('bt', [1]);
echo 16; array_map('implode', [[new S]]);
echo 17; array_map('spl_autoload_register', [fn($c) => bt()]); class_exists('Nope');
echo 18; array_map('class_exists', ['Nope2']);
echo 19; array_map('ob_start', [function($b) { return $b; }]); ob_end_flush();
echo 20; array_map(['Closure', 'fromCallable'], ['bt']);
echo 21; foreach (new CallbackFilterIterator(new ArrayIterator([1]), 'bt') as $x);
echo 22; array_map([new CallbackFilterIterator(new ArrayIterator([1]), 'bt'), 'rewind'], []); 
echo 23; array_map(fn($m) => $m->rewind(), [new CallbackFilterIterator(new ArrayIterator([1]), 'bt')]);
echo 24; $it = new CallbackFilterIterator(new ArrayIterator([1]), 'bt'); call_user_func([$it, 'rewind']);
echo 25; $g = (function() { yield bt(); })(); call_user_func([$g, 'current']);
echo 26; $f = new Fiber('bt'); call_user_func([$f, 'start']);
echo 27; call_user_func('var_export', new J);
echo 28; call_user_func('unserialize', serialize(new S)); 
echo 29; $e = fn() => throw new Exception('q'); try { array_map('call_user_func', [$e]); } catch (Exception $x) { echo $x->getTraceAsString(), "\n"; }
"##,
        r##"1
Warning: usort(): Argument #1 ($array) must be passed by reference, value given in Standard input code on line 8
bt(0) 3|cmp(2) -|usort(2) -|array_map(3) 8|
2bt(0) 3|cmp(2) -|uasort(2) -|ArrayObject->uasort(1) -|array_map(2) 9|
3bt(0) 4|I->getIterator(0) -|iterator_to_array(1) -|array_map(2) 10|
4bt(1) -|call_user_func_array(2) -|array_map(3) 11|
5bt(0) 6|J->jsonSerialize(0) -|json_encode(1) -|array_map(2) 12|
6bt(0) 5|S->__toString(0) -|strval(1) -|array_map(2) 13|
bt(0) 5|S->__destruct(0) 13|
7bt(1) -|array_filter(2) -|array_map(3) 14|
8
Warning: array_walk(): Argument #1 ($array) must be passed by reference, value given in Standard input code on line 15
bt(2) -|array_walk(2) -|array_map(3) 15|
9bt(1) -|preg_replace_callback(3) -|array_map(4) 16|
10bt(1) -|ReflectionFunction->invoke(1) -|array_map(2) 17|
11bt(1) -|ReflectionFunction->invokeArgs(1) -|array_map(2) 18|
13bt(0) -|call_user_func(1) 19|
14bt(1) -|array_map(2) 20|
15bt(1) -|array_map(2) -|ReflectionFunction->invoke(2) 21|
16bt(0) 5|S->__toString(0) -|implode(1) -|array_map(2) 22|
bt(0) 5|S->__destruct(0) 22|
17bt(0) 23|{closure:Standard input code:23}(1) -|class_exists(1) 23|
18bt(0) 23|{closure:Standard input code:23}(1) -|class_exists(1) -|array_map(2) 24|
192021bt(3) -|CallbackFilterIterator->accept(0) -|FilterIterator->rewind(0) 27|
2223bt(3) -|CallbackFilterIterator->accept(0) -|FilterIterator->rewind(0) 29|{closure:Standard input code:29}(1) -|array_map(2) 29|
24bt(3) -|CallbackFilterIterator->accept(0) -|FilterIterator->rewind(0) 30|
25bt(0) 31|{closure:Standard input code:31}(0) -|Generator->current(0) 31|
26bt(0) -|Fiber->start(0) 32|
27\J::__set_state(array(
))28bt(0) 5|S->__destruct(0) 34|
bt(0) 5|S->__destruct(0) 34|
29#0 [internal function]: {closure:Standard input code:35}()
#1 [internal function]: call_user_func()
#2 Standard input code(35): array_map()
#3 {main}
"##,
    );
}

/// `ZEND_COUNT` has no frame, a call of `count()` has one.
#[test]
fn count_compiled_to_its_op_is_not_in_backtraces() {
    check(
        r##"<?php
class A implements Countable { function count(): int { debug_print_backtrace(); return 1; } }
class B implements Countable { function count(): int { throw new Exception('b'); } }
function f() { $a = new A; count($a); try { count(5); } catch (TypeError $e) { echo $e, "\n"; } try { count(new B); } catch (Exception $e) { echo $e, "\n"; } call_user_func('count', $a); $c = 'count'; $c($a); try { $c(5); } catch (TypeError $e) { echo $e, "\n"; } sizeof($a); iterator_count(new ArrayIterator([1])); }
f();
"##,
        r##"#0 Standard input code(4): A->count()
#1 Standard input code(5): f()
TypeError: count(): Argument #1 ($value) must be of type Countable|array, int given in Standard input code:4
Stack trace:
#0 Standard input code(5): f()
#1 {main}
Exception: b in Standard input code:3
Stack trace:
#0 Standard input code(4): B->count()
#1 Standard input code(5): f()
#2 {main}
#0 [internal function]: A->count()
#1 Standard input code(4): count(Object(A))
#2 Standard input code(5): f()
#0 [internal function]: A->count()
#1 Standard input code(4): count(Object(A))
#2 Standard input code(5): f()
TypeError: count(): Argument #1 ($value) must be of type Countable|array, int given in Standard input code:4
Stack trace:
#0 Standard input code(4): count()
#1 Standard input code(5): f()
#2 {main}
#0 Standard input code(4): A->count()
#1 Standard input code(5): f()
"##,
    );
}

#[test]
fn a_private_method_of_the_calling_class_is_the_callback() {
    check(
        r##"<?php
class P {
  private function cmp($a, $b) { return $b <=> $a; } private static function sc($a) { return "Psc$a"; } private function mp($a) { return "P$a"; }
  function run() {
    $a = [1, 3, 2]; usort($a, [$this, 'cmp']); echo json_encode($a);
    echo json_encode([array_map([$this, 'mp'], [1]), array_map([static::class, 'sc'], [1]), array_filter([1], [$this, 'mp']), array_reduce([1], [$this, 'cmp'], 5), preg_replace_callback('/a/', [$this, 'rc'], 'bab')]), "\n";
  }
  private function rc($m) { return 'priv'; }
}
class Q extends P { public function cmp($a, $b) { return $a <=> $b; } public static function sc($a) { return "Qsc$a"; } public function mp($a) { return "Q$a"; } public function rc($m) { return 'pub'; } }
class R extends Q { public function cmp($a, $b) { return 0; } }
(new P)->run(); (new Q)->run(); (new R)->run();
$a = [2, 1]; usort($a, [new Q, 'cmp']); echo json_encode($a), "\n";
"##,
        r##"[3,2,1][["P1"],["Psc1"],[1],-1,"bprivb"]
[3,2,1][["P1"],["Qsc1"],[1],-1,"bprivb"]
[3,2,1][["P1"],["Qsc1"],[1],-1,"bprivb"]
[1,2]
"##,
    );
}

#[test]
fn a_static_callback_from_an_instance_keeps_its_class() {
    check(
        r##"<?php
class P {
  static function who($x = 0) { return static::class; }
  function all() { $r = []; foreach (['P', 'Q', 'O'] as $c) array_push($r, ...array_map([$c, 'who'], [1]), ...array_map("$c::who", [1]), ...N\cuf([$c, 'who'], 2), ...[preg_replace_callback('/a/', [$c, 'who'], 'a')]); return implode(' ', $r); }
  static function none() { return implode(' ', array_map(['P', 'who'], [1])) . ' ' . preg_replace_callback('/a/', "P::who", 'a'); }
}
class Q extends P {} class O { static function who($x = 0) { return static::class; } }
eval('namespace N; function cuf($c, $a) { return [call_user_func($c, $a), call_user_func_array($c, [$a])]; }');
echo (new P)->all(), "\n", (new Q)->all(), "\n", P::none(), "\n", Q::none(), "\n", (new Q)->none(), "\n";
"##,
        r##"P P P P P Q Q Q Q Q O O O O O
Q Q P P Q Q Q Q Q Q O O O O O
P P
P P
P P
"##,
    );
}

#[test]
fn call_user_func_by_a_namespaced_name_runs_on_its_own_frame() {
    check(
        r##"<?php
namespace N;
class A { static function s(...$a) { debug_print_backtrace(); return count($a); } function m($a, $b = 2) { debug_print_backtrace(); return $a + $b; } protected static function p() {} static function __callStatic($n, $a) { return $n; } }
class D { function __construct(private $n) {} function __destruct() { echo "~{$this->n} "; } }
function f() { debug_print_backtrace(); return func_num_args(); } function r(&$x) { $x .= '!'; return $x; } function v($a, ...$r) { return count($r); } function t(int $i) { return $i; }
function &q() { static $q = 3; return $q; } function thr() { throw new \Exception('e'); } function drop($o) { $o = null; echo "in "; }
$x = 'r'; $a = new A;
$t = [fn() => call_user_func('N\f', 1, 2), fn() => call_user_func_array('N\f', range(1, 9)), fn() => call_user_func(['N\A', 's'], 1), fn() => call_user_func_array('N\A::s', [1, 2]), fn() => call_user_func([$a, 'm'], 1),
 fn() => call_user_func_array([$a, 'm'], ['b' => 1, 'a' => 5]), fn() => call_user_func(['N\A', 'p']), function () use (&$x) { return call_user_func('N\r', $x) . $x . call_user_func_array('N\r', [&$x]) . $x; }, fn() => call_user_func_array('N\v', [1, 2, 3]),
 fn() => call_user_func('N\t', '5'), fn() => call_user_func('N\t', 'z'), fn() => call_user_func('N\t'), fn() => call_user_func('N\q'), fn() => call_user_func('N\thr'), fn() => call_user_func('nofn'), fn() => call_user_func_array('N\f', 5), fn() => call_user_func(), fn() => call_user_func('N\drop', new D(1)),
 function () { call_user_func(fn() => new D(2)); echo 'after '; }, function () { $v = [1, 2]; $w = &$v[0]; call_user_func_array(function ($p) { $p = 9; }, $v); return $v[0]; }, fn() => call_user_func('compact', 'x'), fn() => call_user_func('call_user_func', 'N\f')];
foreach ($t as $i => $g) { echo "[$i] "; try { echo json_encode($g()), "\n"; } catch (\Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n", $e->getTraceAsString(), "\n"; } }
"##,
        r##"[0] #0 [internal function]: N\f(1, 2)
#1 Standard input code(8): call_user_func('N\\f', 1, 2)
#2 Standard input code(12): {closure:Standard input code:8}()
2
[1] #0 [internal function]: N\f(1, 2, 3, 4, 5, 6, 7, 8, 9)
#1 Standard input code(8): call_user_func_array('N\\f', Array)
#2 Standard input code(12): {closure:Standard input code:8}()
9
[2] #0 [internal function]: N\A::s(1)
#1 Standard input code(8): call_user_func(Array, 1)
#2 Standard input code(12): {closure:Standard input code:8}()
1
[3] #0 [internal function]: N\A::s(1, 2)
#1 Standard input code(8): call_user_func_array('N\\A::s', Array)
#2 Standard input code(12): {closure:Standard input code:8}()
2
[4] #0 [internal function]: N\A->m(1)
#1 Standard input code(8): call_user_func(Array, 1)
#2 Standard input code(12): {closure:Standard input code:8}()
3
[5] #0 [internal function]: N\A->m(5, 1)
#1 Standard input code(9): call_user_func_array(Array, Array)
#2 Standard input code(12): {closure:Standard input code:9}()
6
[6] "p"
[7] 
Warning: N\r(): Argument #1 ($x) must be passed by reference, value given in Standard input code on line 9
"r!rr!r!"
[8] 2
[9] 5
[10] TypeError: N\t(): Argument #1 ($i) must be of type int, string given
#0 [internal function]: N\t()
#1 Standard input code(10): call_user_func()
#2 Standard input code(12): {closure:Standard input code:10}()
#3 {main}
[11] ArgumentCountError: Too few arguments to function N\t(), 0 passed and exactly 1 expected
#0 [internal function]: N\t()
#1 Standard input code(10): call_user_func()
#2 Standard input code(12): {closure:Standard input code:10}()
#3 {main}
[12] 3
[13] Exception: e
#0 [internal function]: N\thr()
#1 Standard input code(10): call_user_func()
#2 Standard input code(12): {closure:Standard input code:10}()
#3 {main}
[14] TypeError: call_user_func(): Argument #1 ($callback) must be a valid callback, function "nofn" not found or invalid function name
#0 Standard input code(10): call_user_func()
#1 Standard input code(12): {closure:Standard input code:10}()
#2 {main}
[15] TypeError: call_user_func_array(): Argument #2 ($args) must be of type array, int given
#0 Standard input code(10): call_user_func_array()
#1 Standard input code(12): {closure:Standard input code:10}()
#2 {main}
[16] ArgumentCountError: call_user_func() expects at least 1 argument, 0 given
#0 Standard input code(10): call_user_func()
#1 Standard input code(12): {closure:Standard input code:10}()
#2 {main}
[17] in ~1 null
[18] ~2 after null
[19] 1
[20] Error: Cannot call compact() dynamically
#0 [internal function]: compact()
#1 Standard input code(11): call_user_func()
#2 Standard input code(12): {closure:Standard input code:11}()
#3 {main}
[21] #0 [internal function]: N\f()
#1 [internal function]: call_user_func('N\\f')
#2 Standard input code(11): call_user_func('call_user_func', 'N\\f')
#3 Standard input code(12): {closure:Standard input code:11}()
0
"##,
    );
}
