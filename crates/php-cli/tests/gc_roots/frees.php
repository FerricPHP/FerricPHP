<?php
// The numbers the next objects get tell the order garbage was freed in.
class D { public $p; public $q; }
function ids(string $what): void {
    $n = gc_collect_cycles();
    $all = [];
    echo $what, ' ', $n, ':';
    for ($i = 0; $i < 7; $i++) { $all[] = $o = new stdClass; echo ' ', spl_object_id($o); }
    echo "\n";
    // The free numbers are in their order again.
    $o = null;
    usort($all, fn ($a, $b) => spl_object_id($b) <=> spl_object_id($a));
    while ($all) { array_shift($all); }
    // So is the root buffer: a run with a root in it leaves no holes.
    $o = new stdClass; $same = $o; unset($same);
    gc_collect_cycles();
}
$f = function ($g) { static $a; $a = [new D, new D, new D]; $a[1]->p = $g; }; $f($f); unset($f); ids('static, array');
$f = function ($g) { static $a, $b; $a = $g; $b = new D; }; $f($f); unset($f); ids('two statics');
$f = function ($g) { static $a; $a = [new D, $g]; }; $f($f); unset($f); ids('static, itself');
$x = new D; $f = function ($g) use ($x) { static $a; $a = new D; $a->p = $g; }; unset($x); $f($f); unset($f); ids('static and use');
$f = function () { static $a; $a ??= [new D, new Exception('x')]; }; (function ($f) { $f(); })($f); unset($f); ids('an exception with its trace');
$d = new D; $e = new D; $x = new D; $e->p = $d; $a = [&$e, &$x]; $d->p = $a; unset($e, $d, $x, $a); ids('references in an array');
$x = new D; $y = new D; $f = function () use (&$x, $y, &$f) {}; $x->p = $f; unset($f, $x, $y); ids('use by reference');
$d = new D; $e = new D; $e->p = $d; $d->p = &$e; unset($e, $d); ids('a property by reference');
// Cycles without any object, and what only they hold.
$a = [1]; $a[1] = &$a; $a[2] = new D; unset($a); ids('an array in itself');
$a = [1]; $a[1] = &$a; $d = new D; $d->p = &$a; $d->q = $d; unset($a, $d); ids('one an object holds');
$o = new D; $a = [&$o]; $a[1] = &$a; $o->p = [new D, &$a]; unset($a, $o); ids('an object between');
$m = memory_get_usage();
for ($i = 0; $i < 300; $i++) {
    $f = function ($g) { static $a, $b; $a = $g; $b = [str_repeat('x', 1000), &$a]; $b[2] = &$b; }; $f($f); unset($f);
    $a = [str_repeat('y', 1000)]; $a[1] = &$a; $r = &$a; unset($r, $a);
    gc_collect_cycles();
}
echo memory_get_usage() - $m < 2000 ? "nothing left\n" : 'left: ' . (memory_get_usage() - $m) . "\n";
