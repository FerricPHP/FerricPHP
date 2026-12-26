<?php
// preg_replace_callback(): every kind of callback.
function up(array $m): string { return strtoupper($m[0]); }
function tracer($m) { debug_print_backtrace(); return (new Exception)->getTraceAsString() === '' ? '' : 'T'; }
function thrower($m) { throw new RuntimeException("at {$m[0]}"); }
function nonstr($m) { return $m[0] === 'a' ? 42 : ($m[0] === 'b' ? null : 1.5); }
function byref(array &$m) { $m[0] = 'changed'; return 'R'; }
function nested($m) { return preg_replace_callback('/./', fn($x) => "<{$x[0]}>", $m[0]); }
class K { public $n = 0; private $p = '!';
    function m($m) { $this->n++; return $m[0] . $this->p; }
    static function s($m) { return static::class . $m[0]; }
    function closure() { return function ($m) { return $m[0] . $this->p; }; }
    function fcc() { return $this->m(...); }
    function __invoke($m) { return "[{$m[0]}]"; } }
class L extends K {}
function show(callable $f) {
    try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
$s = 'a1 b22 c333';
for ($n = 0; $n < 3; $n++) {
    $k = new K; $count = 0; $acc = [];
    show(fn() => preg_replace_callback('/[a-z]/', 'up', $s));
    show(fn() => preg_replace_callback('/\d+/', fn($m) => strlen($m[0]), $s, -1, $count) . " ($count)");
    show(fn() => preg_replace_callback('/\d+/', static function ($m) use (&$acc) { $acc[] = $m[0]; return ''; }, $s) . implode(',', $acc));
    show(fn() => preg_replace_callback('/(?<l>[a-z])(?<d>\d)/', fn($m) => $m['d'] . $m['l'] . count($m), $s, 2));
    show(fn() => preg_replace_callback('/[a-z]/', [$k, 'm'], $s) . $k->n);
    show(fn() => preg_replace_callback('/[a-z]/', 'L::s', $s));
    show(fn() => preg_replace_callback('/[a-z]/', [L::class, 's'], $s));
    show(fn() => preg_replace_callback('/[a-z]/', $k->closure(), $s));
    show(fn() => preg_replace_callback('/[a-z]/', $k->fcc(), $s));
    show(fn() => preg_replace_callback('/[a-z]/', $k, $s));
    show(fn() => preg_replace_callback('/[a-z]/', up(...), $s));
    show(fn() => preg_replace_callback('/[a-z]/', 'nonstr', $s));
    show(fn() => preg_replace_callback('/b/', 'thrower', $s));
    show(fn() => preg_replace_callback('/b/', 'tracer', $s));
    show(fn() => preg_replace_callback('/b/', 'byref', $s));
    show(fn() => preg_replace_callback('/\w+/', 'nested', $s, 1));
    show(fn() => preg_replace_callback(['/a/', '/\d/'], fn($m) => "<{$m[0]}>", [$s, 'x' => 'a9']));
    show(fn() => preg_replace_callback('/(a)|(z)?(\d)/', fn($m) => json_encode($m), $s, 2, $c, PREG_UNMATCHED_AS_NULL | PREG_OFFSET_CAPTURE));
    show(fn() => preg_replace_callback_array(['/[a-z]/' => 'up', '/\d+/' => fn($m) => $m[0] * 2], $s));
    show(fn() => preg_replace_callback('/[a-z]/', fn(int $m) => 'x', $s));
    show(fn() => preg_replace_callback('/[a-z]/', fn() => 'noargs', $s));
    show(fn() => preg_replace_callback('/[a-z]/', fn($m, $extra) => 'two', $s));
    show(fn() => preg_replace_callback('/[a-z]/', 'nope', $s));
    show(fn() => preg_replace_callback('/zzz/', 'thrower', $s));
    show(fn() => preg_replace_callback('/[a-z/', 'up', $s));
    show(function () use ($s) { $g = (function () use ($s) { yield preg_replace_callback('/a/', fn($m) => 'G', $s); })(); return $g->current(); });
}
