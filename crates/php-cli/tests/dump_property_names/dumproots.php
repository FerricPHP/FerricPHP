<?php
// A dump reads the tables of what it shows: nothing in them becomes a possible root of a cycle.
#[AllowDynamicProperties] class P { public $a; protected $b; private ?P $c = null; }
class D extends P { public $own; function __debugInfo() { return ['own' => $this->own]; } }
enum Suit: string { case Hearts = 'h'; }
$p = new P; $p->a = [new P, [1, new P]]; $p->dyn = new P; $p->ref = &$p->dyn; $p->suit = Suit::Hearts;
$d = new D; $d->own = new P; $all = ['p' => $p, 'd' => $d, 'list' => [[$p], new ArrayObject([$p])]];
$hold = [$p->a, $p->a[1], $p->dyn, $d->own, $all['list']];
foreach ($all as $name => $v) {
    unset($v);
    foreach (['var_dump', 'print_r', 'var_export', 'debug_zval_refcount'] as $f) {
        gc_collect_cycles(); $before = gc_status()['roots'];
        ob_start(); if ($f === 'var_dump') var_dump($all[$name]); elseif ($f === 'print_r') print_r($all[$name]); elseif ($f === 'var_export') var_export($all[$name]); else debug_zval_refcount($all[$name]); $n = strlen(ob_get_clean());
        echo "$name, $f: ", gc_status()['roots'] - $before, "\n";
    }
}
