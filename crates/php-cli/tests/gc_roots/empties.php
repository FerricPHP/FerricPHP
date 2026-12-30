<?php
// Arrays without elements: which releases make a root of one.
function roots(string $what, callable $do): void {
    gc_collect_cycles();
    $before = gc_status()['roots'];
    $do();
    echo $what, ': ', gc_status()['roots'] - $before, "\n";
}
class Box { public $a = []; public array $b = []; }
$emptied = [1]; unset($emptied[0]);
$popped = [new Box]; array_pop($popped);
$held = [$emptied];
$box = new Box; $box->a[] = 1; unset($box->a[0]);
roots('[]', function () { $a = []; $b = $a; unset($b); });
roots('emptied', function () use ($emptied) { $b = $emptied; unset($b); });
roots('popped', function () use ($popped) { $b = $popped; unset($b); });
roots('in an array', function () use ($held) { $b = $held[0]; unset($b); $c = $held; $c[] = 1; unset($c); });
roots('in a property', function () use ($box) { $b = $box->a; unset($b); $c = $box->b; unset($c); });
roots('by reference', function () use (&$emptied) { $b = &$emptied; unset($b); });
roots('assigned over', function () use ($emptied) { $b = $emptied; $b = 1; });
roots('an argument', function () use ($emptied) { (function ($x) { return 1; })($emptied); });
roots('returned', function () use ($emptied) { $x = (function ($x) { return $x; })($emptied); $x = null; });
roots('foreach', function () use ($emptied) { foreach ([$emptied, []] as $x) { $y = $x; } });
roots('a copy written to', function () use ($emptied) { $b = $emptied; $b[] = 1; unset($b); });
roots('results', function () { foreach (['array_filter', 'array_values', 'array_reverse', 'array_unique', 'array_flip'] as $f) { $a = $f([]); $b = $a; unset($b, $a); } });
roots('slices', function () { $a = array_slice([1, 2], 5); $b = $a; unset($b); $c = array_diff([1], [1]); $d = $c; unset($d); $e = array_filter([0]); $f = $e; unset($f); });
roots('splice', function () { $a = [1, 2]; $r = array_splice($a, 0); $b = $a; unset($b); $c = $r; unset($c); });
roots('$GLOBALS', function () { $g = $GLOBALS; unset($g); });
// Its slot is one of those that come before later roots.
for ($i = 0; $i < 3; $i++) {
    $copy = $emptied; unset($copy);
    $o = new Box; $o->a = $o; unset($o);
}
gc_collect_cycles();
for ($i = 0; $i < 4; $i++) { $all[] = $n = new stdClass; echo spl_object_id($n), ' '; }
echo "\n";
