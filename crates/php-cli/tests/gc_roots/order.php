<?php // the order in which a collection frees objects, shown by the handles of the next ones: a result nobody uses is released before the object whose method returned it, and what a generator holds is come to with its value first
class P { public $a; public $b; } class D { function __destruct() { echo '~'; } } function g($x) { yield $x; yield 2; }
function next_ids(string $t): void { $n = gc_collect_cycles(); $a = [];
  for ($i = 0; $i < 4; $i++) $a[] = new stdClass; echo $t, ' ', $n, ' ', gc_status()['runs'], ':'; foreach ($a as $o) echo ' ', spl_object_id($o); echo "\n"; }
$c = [
'current' => function ($o) { $g = g($o); $g->current(); $o->a = $g; },
'send' => function ($o) { $g = (function ($x) { yield 1; yield $x; })($o); $g->send(1); $o->a = $g; },
'offsetGet' => function ($o) { $g = new ArrayObject([$o]); $g->offsetGet(0); $o->a = $g; },
'pop' => function ($o) { $g = new SplStack; $g->push($o); $g->push($o); $g->pop(); $o->a = $g; },
'top' => function ($o) { $g = new SplStack; $g->push($o); $g->top(); $o->a = $g; },
'start' => function ($o) { $g = new Fiber(function ($x) { Fiber::suspend($x); }); $g->start($o); $o->a = $g; },
'destructor' => function ($o) { $o->b = new D; $o->a = $o; $x = $o->b; $x = null; },
'no destructor' => function ($o) { $g = (function () { yield 1; })(); $g->current(); $o->a = $g; $o->b = $o; },
];
foreach ($c as $t => $f) { $f(new P); next_ids($t); }
