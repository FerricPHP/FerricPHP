<?php
// fibers that wait inside a generator another one delegates to, ended in every order, with the same going on outside of them
function leaf($n, $k) { for ($i = 0; $i < $k; $i++) { $r = Fiber::getCurrent() ? Fiber::suspend("$n$i") : "main$i"; yield "$n$i" => $r; } return "end $n"; }
function mid($n, $k) { $r = yield from leaf($n, $k); yield 'mid' => $r; return $r; }
function top($n, $k) { $r = yield from mid($n, $k); yield 'top' => $r; }
function each_($n, $k, $f = 'top') { $o = []; foreach ($f($n, $k) as $key => $v) $o[] = "$key=$v"; return implode(' ', $o); }
class It implements IteratorAggregate { function __construct(private $n, private $k) {} function getIterator(): Iterator { yield from $this->inner(); } private function inner() { foreach (top($this->n, $this->k) as $k => $v) yield $k => $v; } }
$runs = 0;
$orders = function ($a) use (&$orders) { if (count($a) < 2) { yield $a; return; } foreach ($a as $i => $x) { $rest = $a; unset($rest[$i]); foreach ($orders(array_values($rest)) as $o) yield [$x, ...$o]; } };
foreach ([1, 2, 3] as $k) {
    foreach ($orders([0, 1, 2]) as $order) {
        $f = [];
        foreach (['a', 'b', 'c'] as $j => $n) { $f[$j] = new Fiber($j === 2 ? fn() => iterator_to_array(new It($n, $k), true) : fn() => each_($n, $k)); echo $f[$j]->start(), ' '; }
        echo '[', each_('m', 1), '] ';
        for ($s = 1; $s <= $k; $s++) foreach ($order as $j) if (!$f[$j]->isTerminated()) { echo $f[$j]->resume("r$s"), ' '; $x = each_('m', 1, 'mid'); if ($x !== 'm0=main0 mid=end m') echo "WRONG $x "; }
        foreach ($order as $j) echo json_encode($f[$j]->getReturn()), ' ';
        echo "\n";
    }
}
// one that is never ended, one that throws, one inside another, and a trace from within
$f = new Fiber(fn() => each_('x', 2)); echo $f->start(), "\n"; echo each_('m', 2), "\n"; unset($f); gc_collect_cycles(); echo each_('m', 2), "\n";
$f = new Fiber(fn() => each_('t', 2)); $f->start(); $g = new Fiber(fn() => each_('u', 2)); $g->start();
try { $f->throw(new Exception('thrown in')); } catch (Exception $e) { echo $e->getMessage(), ' ', preg_replace('/ .*php/', ' ', $e->getTraceAsString()), "\n"; }
echo $g->resume('r'), ' '; $g->resume('r'); echo $g->getReturn(), "\n";
$f = new Fiber(function () { $o = []; foreach (top('o', 1) as $k => $v) { $o[] = "$k=$v"; $i = new Fiber(fn() => each_('i', 2)); $i->start(); $o[] = Fiber::suspend('outer'); $i->resume('1'); $i->resume('2'); $o[] = $i->getReturn(); } return $o; });
$v = $f->start(); while (!$f->isTerminated()) { echo $v, ' '; $v = $f->resume(each_('m', 1)); } echo json_encode($f->getReturn()), "\n";
function traced() { yield 1; Fiber::suspend(array_map(fn($t) => preg_replace('~^{closure.*~', '{closure}', $t['function']), debug_backtrace())); yield 2; } function t2() { yield from traced(); } function t3() { yield from t2(); }
$f = new Fiber(function () { foreach (t3() as $_); return 'done'; }); $h = new Fiber(function () { foreach (t3() as $_); return 'done'; });
echo implode(',', $f->start()), ' ', implode(',', $h->start()), "\n"; $f->resume(); echo implode(',', array_map(fn($t) => preg_replace('~^{closure.*~', '{closure}', $t['function']), (new ReflectionFiber($h))->getTrace())), "\n"; $h->resume(); echo $f->getReturn(), $h->getReturn(), "\n";
