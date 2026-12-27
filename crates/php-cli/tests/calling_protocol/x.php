<?php
class Q { public $n = 2; function __destruct() { echo "dq "; } function mk() { return function ($x) { return $x * $this->n; }; } }
$f = function ($x) { return $x + 1; }; $g = fn($x) => $x * 2; $n = 5; $h = function ($x) use (&$n) { $n += $x; return $n; }; $s = static fn() => 7;
var_dump($f(1), $g(2), $h(3), $n, $s(), (function () { return 9; })(), (new Q)->mk()(4), array_map(function ($v) { return $v . '!'; }, ['a']));
$q = new Q; $m = $q->mk(); unset($q); var_dump($m(3)); unset($m); echo "\n";
function gen() { return function () { static $c = 0; return ++$c; }; } $c1 = gen(); $c1(); var_dump($c1(), gen()());
$bound = Closure::bind(function () { return $this->n; }, new Q, Q::class); var_dump($bound()); unset($bound); echo "\n";
$t = 0; for ($i = 0; $i < 30000; $i++) { $t += $f($i) + $g($i) + $s() + (function ($a) use ($i) { return $a + $i; })(1); $k = (new Q)->mk(); $t += $k(1); unset($k); if ($i == 3) ob_start(); } ob_end_clean();
$cyc = function () use (&$cyc) { return 1; }; $cyc(); unset($cyc); var_dump($t, gc_collect_cycles(), memory_get_usage() < 4000000);
