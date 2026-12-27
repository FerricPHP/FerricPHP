<?php
namespace App;
function add($a, $b = 10, ...$rest) { return $a + $b + \count($rest); }
function byref(&$x, $y) { $x .= $y; return \strlen($x); }
function none() { return \func_num_args(); }
function typed(int $a, string $s = "d"): string { return $s . $a; }
function loc($a) { $b = $a * 2; $c = [$b, $a]; $d = "s" . $b; return $c[0] + \strlen($d); }
$t = 0; $s = "";
for ($i = 0; $i < 3000; $i++) {
    $t += add(1, $i + 1);            // const, tmp
    $t += add($i * 2);               // tmp, default
    $t += add(1, 2, 3, "x", $i + 0, [1]); // extra args
    $t += none(1, 2, $i . "a");      // more than declared
    $t += strlen("abc" . $i);        // ns fallback to builtin, tmp
    $t += count([1, 2, $i]);         // builtin, tmp array
    $t += loc($i + 1);
    $s = typed($i + 1, "k" . $i);
    $t += max(1, $i, 7) + intdiv(100, 7);
    $q = "a"; $t += byref($q, "b" . $i);
    $t += \strlen(str_repeat("ab", 3)) + abs(-5) ;
    $f = 'App\add'; $t += $f(2, 3);
    $t += \call_user_func('App\add', 4, $i + 1);
    $t += array_sum(array_map(fn($v) => $v + 1, [1, 2, 3]));
}
echo $t, " ", $s, "\n";
function r(&$a) { $a++; }
try { r(5); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$g = 'App\r';
try { $g(1 + 1); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$h = 'sort';
try { $h([3, 1]); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { typed("x" . "y"); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { nofn(1 + 2, "a"); } catch (\Error $e) { echo $e->getMessage(), "\n"; }
function deep($n) { return $n == 0 ? 0 : 1 + deep($n - 1); } echo deep(20000), "\n";
echo implode(",", array_filter([1, 0, 2, null, 3])), " ", sprintf("%05.1f|%s", 3.14159, "z" . 1), "\n";
