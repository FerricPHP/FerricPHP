<?php
// The order of the free slots of the root buffer after what makes and frees
// roots: probe() roots six objects and collects them, and their destructors
// run in the order of their slots.
class W { public $n; public $in; function __construct($n) { $this->n = $n; $this->in = $this; } function __destruct() { echo $this->n, ' '; } }
class P { public $a; public $b; }
class U { public $n; public $in; function __wakeup() {} function __destruct() {} }
#[AllowDynamicProperties] class L { public $z; }
function probe() { $a = new W(1); $b = new W(2); $c = new W(3); $d = new W(4); $e = new W(5); $f = new W(6); unset($a); unset($b); unset($c); unset($d); unset($e); unset($f); echo gc_status()['roots'], ': '; gc_collect_cycles(); echo gc_status()['roots'], "\n"; }
function even() { $x = []; for ($i = 0; $i < 9; $i++) { $o = new stdClass; $x[spl_object_id($o)] = $o; } unset($o); krsort($x); foreach (array_keys($x) as $id) unset($x[$id]); }
$S = [
 'none' => function () {},
 'array' => function () { $v = [1, [2]]; $w = $v; unset($w); unset($v); },
 'arrays' => function () { $v = [1, [2]]; $w = $v; unset($w); $p = [1, [3]]; $q = $p; unset($p); unset($v); unset($q); },
 'objects' => function () { $a = new P; $b = $a; $c = new P; $d = $c; $e = new P; $f = $e; unset($a); unset($c); unset($e); unset($d); unset($b); unset($f); },
 'mixed' => function () { $a = new P; $b = $a; $c = [new P]; $d = $c; $e = new P; $f = $e; unset($a); unset($c); unset($e); unset($d); unset($b); unset($f); },
 'collected' => function () { $a = new P; $a->a = $a; $b = new P; $b->a = $b; $c = new P; $c->a = $c; unset($a); unset($b); unset($c); gc_collect_cycles(); },
 'collected dtor' => function () { $a = new U; $a->n = $a; $b = new U; $b->n = $b; $c = new U; $c->n = $c; unset($a); unset($b); unset($c); gc_collect_cycles(); },
 'collected chain' => function () { $a = new P; $a->a = $a; $b = new P; $b->a = $a; $b->b = $b; $c = new P; $c->a = $b; $c->b = [$c]; unset($a); unset($b); unset($c); gc_collect_cycles(); },
 'collected dtor chain' => function () { $a = new U; $a->n = $a; $b = new U; $b->n = $a; $b->in = $b; $c = new U; $c->n = $b; $c->in = [$c]; unset($a); unset($b); unset($c); gc_collect_cycles(); },
 'collected ref' => function () { $a = [1]; $a[1] = &$a; $b = new P; $b->a = &$b->b; $b->b = $b; $c = [2]; $c[1] = &$c; unset($a); unset($b); unset($c); gc_collect_cycles(); },
 'collected some' => function () { global $k; $k = new P; $a = new P; $a->a = $a; $m = $k; $c = new P; $c->a = $c; unset($a); unset($m); unset($c); gc_collect_cycles(); },
 'dynamic, collected' => function () { $v = [new L, new L]; $v[0]->q = $v[0]; $v[1]->q = $v[1]; $w = $v; unset($w); unset($v); gc_collect_cycles(); },
 'pairs, collected' => function () { $v = [new U, new U]; $v[0]->in = $v[0]; $v[1]->in = $v[1]; $v[1]->n = $v[0]; unset($v); gc_collect_cycles(); },
 'references, collected' => function () { $v = [new P, new P]; $v[0]->b = &$v[0]; $v[1]->b = &$v; unset($v); gc_collect_cycles(); },
 'load' => function () { class_exists('Nothing'); }, 'dumped' => function () { $a = new P; $a->a = &$a->b; ob_start(); var_dump($a); ob_end_clean(); },
 'exception' => function () { try { (function ($x) { throw new Exception; })([new P]); } catch (Exception $e) { } },
];
foreach ($S as $c => $f) { echo "-- $c\n"; $f(); probe(); $f(); probe(); even(); gc_collect_cycles(); }
