<?php
// Objects that hold each other, in an array that was passed by reference and
// is dropped: what the collector finds, in rounds that begin with a run, so
// that nothing is a possible root before the array goes.
class Node
{
    public $a;
    public $list = [];
}

class Told extends Node
{
    public function __destruct()
    {
        echo 'gone ';
    }
}

function pair(string $class = 'Node'): Node
{
    $x = new $class;
    $x->a = new Node;
    $x->a->a = $x;
    return $x;
}

function by_ref(&$v)
{
}

function by_ref_dropped_there(&$v)
{
    $v = null;
}

$cases = [
    'unset' => function () { $v = [pair(), pair()]; gc_collect_cycles(); by_ref($v); unset($v); },
    'null' => function () { $v = [pair(), pair()]; gc_collect_cycles(); by_ref($v); $v = null; },
    'another array' => function () { $v = [pair()]; gc_collect_cycles(); by_ref($v); $v = [1]; },
    'end of the function' => function () { $v = [pair()]; gc_collect_cycles(); by_ref($v); },
    'dropped by the function called' => function () { $v = [pair()]; gc_collect_cycles(); by_ref_dropped_there($v); },
    'shuffle' => function () { $v = [pair(), pair(), pair()]; gc_collect_cycles(); shuffle($v); unset($v); },
    'array_push' => function () { $v = [pair()]; gc_collect_cycles(); array_push($v, 1); unset($v); },
    'keys' => function () { $v = ['k' => pair(), 5 => pair()]; gc_collect_cycles(); by_ref($v); unset($v); },
    'nested' => function () { $v = [[pair()], ['x' => [pair()]]]; gc_collect_cycles(); by_ref($v); unset($v); },
    'the inner array too' => function () { $v = [[pair()]]; gc_collect_cycles(); by_ref($v[0]); by_ref($v); unset($v); },
    'foreach by reference' => function () { $v = [pair(), pair()]; gc_collect_cycles(); foreach ($v as &$x) { } unset($x); unset($v); },
    'two references' => function () { $v = [pair()]; gc_collect_cycles(); $w = &$v; unset($v); unset($w); },
    'a copy is left' => function () { $v = [pair()]; gc_collect_cycles(); by_ref($v); $w = $v; unset($v); echo gc_collect_cycles(), ' then '; unset($w); },
    'an object is left' => function () { $v = [pair()]; $x = $v[0]; gc_collect_cycles(); by_ref($v); unset($v); echo gc_collect_cycles(), ' then '; unset($x); },
    'property' => function () { $o = new Node; $o->list = [pair()]; gc_collect_cycles(); by_ref($o->list); unset($o); },
    'static property' => function () { static $s; $s = [pair()]; gc_collect_cycles(); by_ref($s); $s = null; },
    'closure' => function () { $v = [pair()]; gc_collect_cycles(); $f = function () use (&$v) { }; unset($v); unset($f); },
    'generator' => function () { $g = (function () { $v = [pair()]; by_ref($v); yield 1; })(); $g->current(); gc_collect_cycles(); unset($g); },
    'destructors' => function () { $v = [pair('Told'), pair('Told')]; gc_collect_cycles(); by_ref($v); unset($v); },
    'holds itself' => function () { $v = [new Node]; $v[0]->a = $v[0]; by_ref($v); unset($v); },
    'the array in a node' => function () { $v = [pair()]; $v[0]->list = [$v[0]]; gc_collect_cycles(); by_ref($v[0]->list); unset($v); },
    'scalars' => function () { $v = [1, 'a', 2.5, null]; gc_collect_cycles(); by_ref($v); unset($v); },
    'arrays only' => function () { $v = [[1], [[2]]]; gc_collect_cycles(); by_ref($v); unset($v); },
];
foreach ($cases as $name => $case) {
    gc_collect_cycles();
    echo $name, ': ';
    $case();
    echo gc_collect_cycles(), "\n";
}
