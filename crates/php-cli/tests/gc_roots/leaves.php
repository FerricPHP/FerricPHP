<?php
// An object leaves the buffer of possible roots after its properties were released: the slots of
// its children are free before its own, and the next roots take them in that order. Collected
// together, their destructors run in the order of the slots.
class W { public $me; function __construct(public string $n) { $this->me = $this; } function __destruct() { echo $this->n, ' '; } }
#[AllowDynamicProperties] class P { public $a; public $b; }
function rooted($o) { $c = $o; unset($c); return $o; }
function next_roots() { foreach (['A', 'B', 'C', 'D'] as $n) { $o = new W($n); unset($o); } echo gc_status()['roots'], ': '; gc_collect_cycles(); echo "\n"; }
$cases = [
    'one child' => function () { $p = new P; $p->a = new P; $c = $p->a; $q = $p; unset($q); unset($c); unset($p); },
    'two children' => function () { $p = new P; $p->a = new P; $p->b = new P; $c = $p->a; $d = $p->b; $q = $p; unset($q); unset($c); unset($d); unset($p); },
    'the children first' => function () { $p = new P; $p->a = new P; $p->b = new P; $c = $p->a; $d = $p->b; unset($c); unset($d); $q = $p; unset($q); unset($p); },
    'a child of a child' => function () { $p = new P; $p->a = new P; $p->a->a = new P; $c = $p->a; $d = $c->a; $q = $p; unset($q); unset($c); unset($d); unset($p); },
    'an undeclared property' => function () { $p = new P; $p->x = new P; $p->a = new P; $c = $p->x; $d = $p->a; $q = $p; unset($q); unset($c); unset($d); unset($p); },
    'an array' => function () { $p = new P; $p->a = [new P, 1]; $c = $p->a; $q = $p; unset($q); unset($c); unset($p); },
    'a closure and what it uses' => function () { $u = new P; $f = function () use ($u) {}; $g = $f; unset($g); unset($u); unset($f); },
    'an ArrayObject' => function () { $u = new P; $f = new ArrayObject([$u]); $g = $f; unset($g); unset($u); unset($f); },
    'an SplObjectStorage' => function () { $u = new P; $f = new SplObjectStorage; $f[$u] = 1; $g = $f; unset($g); unset($u); unset($f); },
];
foreach ($cases as $what => $f) { gc_collect_cycles(); echo $what, "\n"; $f(); next_roots(); next_roots(); }
