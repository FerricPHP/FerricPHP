<?php
// Which operations give a shared array a copy of its own also when they change
// nothing: `debug_zval_dump()` shows the count, and whether it is a list.
function rc($x) { ob_start(); debug_zval_dump($x); return strtok(ob_get_clean(), "\n"); }
$mk = [
 'empty' => function () { $a = [rand(1,1)]; unset($a[0]); return $a; },
 'lit0' => function () { return []; },
 'one' => function () { return [rand(1,1)]; },
 'hash1' => function () { return ['k' . rand(1,1) => 5]; },
 'two' => function () { return [rand(1,1), 2]; },
 'nested' => function () { return ['x' => ['y' => [rand(1,1)]]]; },
];
$ops = [
 'unset_miss' => function (&$a) { unset($a['zz']); },
 'unset_miss_int' => function (&$a) { unset($a[99]); },
 'unset_miss_empty' => function (&$a) { unset($a['']); },
 'unset_nested_miss' => function (&$a) { unset($a['x']['zz']); },
 'unset_nested_miss2' => function (&$a) { unset($a['q']['zz']); },
 'push0' => function (&$a) { array_push($a); },
 'unshift0' => function (&$a) { array_unshift($a); },
 'splice0' => function (&$a) { array_splice($a, 0, 0); },
 'pop' => function (&$a) { array_pop($a); },
 'shift' => function (&$a) { array_shift($a); },
 'sort' => function (&$a) { sort($a); },
 'rsort' => function (&$a) { rsort($a); },
 'asort' => function (&$a) { asort($a); },
 'arsort' => function (&$a) { arsort($a); },
 'ksort' => function (&$a) { ksort($a); },
 'krsort' => function (&$a) { krsort($a); },
 'natsort' => function (&$a) { natsort($a); },
 'natcasesort' => function (&$a) { natcasesort($a); },
 'usort' => function (&$a) { usort($a, fn($x, $y) => 0); },
 'uasort' => function (&$a) { uasort($a, fn($x, $y) => 0); },
 'uksort' => function (&$a) { uksort($a, fn($x, $y) => 0); },
 'shuffle' => function (&$a) { shuffle($a); },
 'walk' => function (&$a) { array_walk($a, function ($v) {}); },
 'walkr' => function (&$a) { array_walk_recursive($a, function ($v) {}); },
 'reset' => function (&$a) { reset($a); },
 'end' => function (&$a) { end($a); },
 'next' => function (&$a) { next($a); },
 'prev' => function (&$a) { prev($a); },
 'pluseq0' => function (&$a) { $a += []; },
 'pluseq1' => function (&$a) { $a += [0 => 1]; },
 'foreachref' => function (&$a) { foreach ($a as &$v) {} },
 'multisort' => function (&$a) { array_multisort($a); },
 'assign_same' => function (&$a) { $a[0] = $a[0] ?? 1; },
];
foreach ($ops as $on => $op) {
  foreach ($mk as $mn => $m) {
    // (php-src after 8.5 makes a hash of a list ksort() is given.)
    if (($on === 'ksort' || $on === 'krsort') && ($mn === 'one' || $mn === 'two')) continue;
    $a = $m(); $b = $a;
    try { $op($a); } catch (Error $e) { echo get_class($e), ' '; }
    echo "$on $mn: a ", rc($a), " | b ", rc($b), "\n";
    unset($a, $b);
  }
}
foreach ($mk as $mn => $m) {
  foreach ($mk as $nn => $n) {
    $a = $m(); $b = $n(); $c = $a + $b;
    echo "plus $mn $nn: ", rc($a), ' | ', rc($b), ' | ', rc($c), "\n";
  }
  $a = $m(); $b = $a; $c = $a + $b;
  echo "plus same $mn: ", rc($a), ' | ', rc($b), ' | ', rc($c), "\n";
  $c = $m() + $m();
  echo "plus tmp $mn: ", rc($c), "\n";
  $a = $m(); $a += $a;
  echo "pluseq same $mn: ", rc($a), "\n";
  $a = $m(); $b = $a; $a += $a;
  echo "pluseq same shared $mn: ", rc($a), "\n";
}
