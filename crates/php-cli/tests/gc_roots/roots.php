<?php
// How many possible roots there are after what holds, copies, prints and
// releases references to objects and arrays; then the order destructors run in
// when a cycle is collected.
class W { public $n; public $in; public $w2; function __construct($n = null) { $this->n = $n; } function __destruct() { global $quiet; if (!$quiet) echo '~W ', is_object($this->n) ? 'second' : 'first', "\n"; } }
class WW extends W { function __wakeup() {} }
class T { public ?T $n; public $w2; static $s; }
#[AllowDynamicProperties] class L {}
function count_after($w, $f) { global $quiet; $quiet = true; gc_collect_cycles(); $b = gc_status()['roots']; $keep = $f(); echo $w, ' ', gc_status()['roots'] - $b, "\n"; unset($keep); gc_collect_cycles(); $quiet = false; }
echo "-- bound\n";
$bound = [
    'element to its object' => function () { $v = [new W]; $v[0]->w2 = &$v[0]; return $v; },
    'element to a variable' => function () { $v = [new W]; $o = new W; $v[0]->w2 = &$o; return $v; },
    'variable to an element' => function () { $v = [new W]; $o = new W; $o->w2 = &$v[0]; return [$v, $o]; },
    'variables' => function () { $o = new W; $p = &$o; return $p; },
    'elements' => function () { $v = [new W, 1]; $v[1] = &$v[0]; return $v; },
    'properties' => function () { $o = new W; $o->n = new W; $o->w2 = &$o->n; return $o; },
    'typed property' => function () { $o = new T; $o->n = new T; $o->w2 = &$o->n; return $o; },
    'dynamic property' => function () { $o = new L; $o->a = new W; $o->b = &$o->a; return $o; },
    'static property' => function () { $v = [new W]; T::$s = &$v[0]; return $v; },
    'array of arrays' => function () { $v = [[1, 2]]; $v[1] = &$v[0]; return $v; },
    'property to an array' => function () { $o = new W; $v = [[1, 2]]; $o->n = &$v[0]; return [$o, $v]; },
    'foreach' => function () { $v = [new W, new W]; foreach ($v as &$x) {} return $v; },
    'argument' => function () { $v = [new W]; (function (&$x) {})($v[0]); return $v; },
    'use' => function () { $o = new W; $f = function () use (&$o) {}; return $f; },
];
foreach ($bound as $w => $f) count_after($w, $f);
echo "-- printed\n";
$made = function () { $v = [new W, new W]; $v[1]->w2 = &$v[1]; $v[1]->n = $v[0]; return $v; };
$printed = [
    'nothing' => fn($v) => 1, 'print_r' => fn($v) => print_r($v, true), 'print_r of an object' => fn($v) => print_r($v[1], true), 'serialize' => fn($v) => serialize($v),
    'var_dump' => function ($v) { ob_start(); var_dump($v); ob_end_clean(); }, 'json_encode' => fn($v) => json_encode($v[0]), 'count' => fn($v) => count($v, 1),
];
foreach ($printed as $w => $f) count_after($w, function () use ($made, $f) { $v = $made(); $f($v); return $v; });
echo "-- the order of destructors\n";
// Two objects, the second of which holds a reference to its own place and the first one.
foreach (['', 'v', 's', 'e', 'o', 'p', 'a', 'j', 'r', 'f'] as $does) {
    gc_collect_cycles(); $x = []; for ($i = 0; $i < 300; $i++) $x[] = new stdClass; while ($x) array_pop($x);
    echo "$does: "; $v = $made(); echo gc_status()['roots'], ' ';
    switch ($does) {
        case 'v': ob_start(); var_dump($v); ob_end_clean(); break;
        case 's': serialize($v); break;
        case 'e': $q = $v[0]; unset($q); break;
        case 'o': $q = $v[1]; unset($q); break;
        case 'p': print_r($v, true); break;
        case 'a': $q = $v; unset($q); break;
        case 'j': json_encode($v[0]); break;
        case 'r': $q = &$v[0]; unset($q); break;
        case 'f': foreach ($v as &$q); unset($q); break;
    }
    echo gc_status()['roots'], ' '; unset($v); echo gc_status()['roots'], "\n"; gc_collect_cycles(); echo gc_status()['roots'], "\n";
}
