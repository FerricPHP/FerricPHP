<?php
function ids() { $a = new stdClass; $b = new stdClass; $c = new stdClass; $d = new stdClass; return spl_object_id($a).spl_object_id($b).spl_object_id($c).spl_object_id($d); }
function t1() { $o = new stdClass; $o->f = function () use ($o) {}; }
function t2() { $o = new stdClass; $o->f = function () {}; $o->self = $o; }
function t3() { $o = new stdClass; $o->c = new ArrayObject([$o]); }
function t4() { $o = new stdClass; $o->c = new stdClass; $o->c->p = $o; }
function t5() { $o = new stdClass; $o->c = new stdClass; $o->self = $o; }
function t6() { $o = new stdClass; $o->c = [new stdClass, new stdClass]; $o->self = $o; }
function t7() { $o = new stdClass; $o->r = new ReflectionObject($o); }
function t8() { $o = new stdClass; $o->g = (function () use ($o) { yield 1; })(); }
foreach (['t1', 't2', 't3', 't4', 't5', 't6', 't7'] as $t) {
    $t();
    echo "$t one: ", gc_collect_cycles(), ' ', ids(), "\n";
    $t();
    $t();
    echo "$t two: ", gc_collect_cycles(), ' ', ids(), "\n";
}
t8();
echo "t8 one: ", gc_collect_cycles(), ' ', ids(), "\n";
// Mixed: a cycle whose objects hold each other through arrays and a
// reference, a live object in the middle, and handles reused in between.
function mix() {
    $a = new stdClass; $b = new stdClass; $c = new stdClass;
    $a->list = [$b, [$c]]; $b->back = $a; $c->ref = &$a->list; $c->self = $c;
    $a->dyn = new ArrayObject([$c, $b]);
    return new stdClass;
}
$keep = mix(); $keep2 = mix();
echo "mix: ", gc_collect_cycles(), ' ', ids(), ' ', spl_object_id($keep), spl_object_id($keep2), "\n";
unset($keep); mix();
echo "mix again: ", gc_collect_cycles(), ' ', ids(), "\n";
