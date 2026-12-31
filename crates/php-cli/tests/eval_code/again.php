<?php
// The same code at the same place again and again, while what it means changes.
namespace {
function run($code, $x = null, $times = 1) { $r = null; for ($i = 0; $i < $times; $i++) { $r = eval($code); } return $r; }
for ($i = 0; $i < 5; $i++) echo run('return $x * 2;', $i), ' '; echo "\n";
foreach ([1, 'a', 2.5, null, [1]] as $v) echo json_encode(run('return [$x, gettype($x), is_array($x) ? count($x) : 0];', $v)), "\n";
// Classes: the scope is the caller's.
class A { private $v = 'A'; const N = 1; static $s = 0; function e($c) { return eval($c); } }
class B extends A { private $v = 'B'; const N = 2; static function st($c) { return eval($c); } function e2($c) { return eval($c); } }
for ($i = 0; $i < 4; $i++) foreach ([new A, new B] as $o) echo $o->e('return $this->v . self::N . static::N . static::class . self::class . ++self::$s;'), ' '; echo "\n";
for ($i = 0; $i < 3; $i++) echo B::st('return static::class . self::N . isset($this);'), (new B)->e2('return $this->v . self::N;'), ' '; echo "\n";
// A function, a constant and a class that come later.
for ($i = 0; $i < 6; $i++) {
    if ($i == 3) { eval('function late($a = 1) { return "late$a"; } const LATE = "constant"; class Late { const X = [1]; static function m() { return __METHOD__; } }'); }
    foreach (['return late();', 'return LATE;', 'return Late::X[0];', 'return Late::m();', 'return defined("LATE") . function_exists("late") . class_exists("Late");'] as $c) {
        try { echo run($c), ' '; } catch (Error $e) { echo get_class($e), ':', $e->getMessage(), ' '; }
    }
    echo "\n";
}
// By reference, a new variable, unset, references kept.
function vars($code) { $a = [3, 1, 2]; $b = &$a; for ($i = 0; $i < 3; $i++) { eval($code); } ksort($GLOBALS['seen']); return [$a, $b, get_defined_vars()]; }
$seen = [];
echo json_encode(vars('sort($a); $n = ($n ?? 0) + 1; $GLOBALS["seen"][$n] = count($a); $a[] = $n; unset($code2);')), json_encode($seen), "\n";
// Literals changed by the script.
for ($i = 0; $i < 4; $i++) { $l = eval('return [1, [2, "x"], "k" => "v"];'); $l[] = $i; $l[1][] = $i; echo json_encode($l); $t = eval('return "text of a literal";'); $t[0] = $i; echo $t; } echo "\n";
for ($i = 0; $i < 3; $i++) { eval('$arr = [1, 2, 3]; $str = "a string literal"; $e = [];'); debug_zval_refcount($arr, $str, $e); }
function debug_zval_refcount(...$v) { ob_start(); foreach ($v as $x) debug_zval_dump($x); echo preg_replace('/\s+/', ' ', ob_get_clean()), "\n"; }
// Settings the compiler reads.
for ($i = 0; $i < 6; $i++) { ini_set('precision', $i < 3 ? '14' : '5'); echo run('return "pi " . 3.14159265358979;'), ' '; ini_set('zend.assertions', $i % 2 ? '1' : '0');
    try { echo var_export(run('return assert(false);'), true), ' '; } catch (AssertionError $e) { echo 'AE:', $e->getMessage(), ' '; } } echo "\n";
// Errors every time, with their lines, and recursion.
for ($i = 0; $i < 4; $i++) { try { run("\n\n throw new Exception('n' . \$x);", $i); } catch (Exception $e) { echo $e->getMessage(), $e->getLine(), basename($e->getFile()), ' '; } } echo "\n";
function rec($n) { return $n ? eval('return $n + rec($n - 1);') : 0; }
echo rec(5), ' ', rec(20), "\n";
set_error_handler(function ($n, $m) { echo "[$m]"; return true; });
for ($i = 0; $i < 3; $i++) { echo run('return $undefined . "a";'); } echo "\n";
restore_error_handler();
for ($i = 0; $i < 3; $i++) { eval('switch ($i) { case 0: echo "zero"; break; case 1: echo "one"; default: echo "more"; }'); foreach ([1, 2] as $q) { eval('if ($q == 2) echo "-"; else echo "+";'); } } echo "\n";
for ($i = 0; $i < 3; $i++) echo eval('return match(true) { $i > 1 => "big", $i > 0 => "mid", default => "small" };'); echo "\n";
for ($i = 0; $i < 3; $i++) echo eval('$g = (function () use ($i) { yield $i; yield from [7, 8]; })(); return implode(",", iterator_to_array($g, false));'), ' '; echo "\n";
}
namespace N {
function strlen($s) { return 'mine'; }
for ($i = 0; $i < 3; $i++) echo eval('return strlen("abc");'), eval('return \strlen("abc");'), eval('namespace N; return strlen("abc");'), ' '; echo "\n";
}
