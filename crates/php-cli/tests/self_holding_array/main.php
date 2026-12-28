<?php
// `$e[] = $r` where `$r` is a reference to `$e`: the element is the array itself.
function append(&$x, &$y) { $x[] = $y; }
function index(&$x, &$y) { $x[0] = $y; }
function key_(&$x, &$y) { $x['k'] = $y; }
function coalesce(&$x, &$y) { $x['c'] ??= $y; }
function by_reference(&$x) { }
class P { public $p; public array $t = []; public static $s; }

function rounds(string $name, Closure $round): void {
    // (Once before measuring: the collector's buffers grow.)
    for ($i = 0; $i < 2000; $i++) {
        $round($i);
    }
    gc_collect_cycles();
    $collected = gc_status()['collected'];
    $memory = memory_get_usage();
    for ($i = 0; $i < 2000; $i++) {
        $round($i);
    }
    gc_collect_cycles();
    $left = memory_get_usage() - $memory;
    echo $name, ': ', gc_status()['collected'] - $collected, $left > 50000 ? " collected, $left bytes left" : ' freed', "\n";
}
rounds('append', function ($i) { $v = [$i]; append($v, $v); });
rounds('append through a variable', function ($i) { $v = [$i]; $w = &$v; $v[] = $w; });
rounds('index', function ($i) { $v = [$i]; index($v, $v); });
rounds('key', function ($i) { $v = [$i]; key_($v, $v); });
rounds('coalesce', function ($i) { $v = [$i]; coalesce($v, $v); });
rounds('of null', function ($i) { $v = null; append($v, $v); });
rounds('twenty elements', function ($i) { $v = range(0, 19); append($v, $v); });
rounds('element', function ($i) { $v = [[$i]]; append($v[0], $v[0]); });
rounds('element, set to null', function ($i) { $v = [[$i]]; append($v[0], $v[0]); $v = null; });
rounds('element, passed by reference', function ($i) { $v = [[$i]]; append($v[0], $v[0]); by_reference($v); });
rounds('property', function ($i) { $o = new P; $o->p = [$i]; $r = &$o->p; $o->p[] = $r; });
rounds('typed property', function ($i) { $o = new P; $o->t = [$i]; $r = &$o->t; $o->t['k'] = $r; });
rounds('static property', function ($i) { P::$s = [$i]; $r = &P::$s; P::$s[] = $r; unset($r); P::$s = null; });

// The value: read once the container is there, and the array itself.
$a = [1]; $r = &$a; $a[] = $r; $a[2] = 'x';
var_dump(count($a[1][1][1]));
$n = null; $r = &$n; $n['k'] = $r;
var_dump($n);
$b = [1]; $z = [2]; $r = &$z; $b[] = $r; $z[] = 3;
echo json_encode($b), "\n";
$b = [1]; $b['k'] = &$b; $r = &$b; var_dump(count($b['k'] = $r));
$b = [1]; $z = [2]; $b['k'] = &$z; $r = &$b; $b['k'] = $r; $b[] = 4;
echo count($b), count($z), "\n";

// A string: its own first byte.
$s = 'abc'; $r = &$s; $s[2] = $r;
var_dump($s);
$s = 'z'; $r = &$s; $s[3] = $r;
var_dump($s);
$s = ''; $r = &$s;
try { $s[0] = $r; } catch (Error $e) { echo $e->getMessage(), "\n"; }
$s = 'abc'; $q = 'xyz'; $r = &$q; $s[1] = $r;
var_dump($s);
