<?php
// Which possible roots calls of callbacks leave (`gc_status()['roots']`): the
// closure a function or the class lookup calls is one, and so is the object of
// it or of a method; a fake closure bound to no object never is.
function roots(string $what, callable $f): void {
    gc_collect_cycles();
    $before = gc_status()['roots'];
    $f();
    echo $what, ': ', gc_status()['roots'] - $before, "\n";
}
function compare($a, $b) { return $a <=> $b; }
function one($x = null) { return 1; }
class Bound { function m($a = 0, $b = 0) { return $a <=> $b; } function get() { return function ($a = 0, $b = 0) { return $a <=> $b; }; } }

$h = ['plain' => function ($a = 0, $b = 0) { return $a <=> $b; }, 'static' => static fn ($a = 0, $b = 0) => $a <=> $b, 'bound' => (new Bound)->get(), 'method' => [new Bound, 'm']];
foreach ($h as $name => $_) {
    $use = [
        'array_map' => function () use ($h, $name) { array_map($h[$name], [1, 2]); },
        'array_map, no element' => function () use ($h, $name) { array_map($h[$name], []); },
        'array_map, two arrays' => function () use ($h, $name) { array_map($h[$name], [1, 2], [3]); },
        'array_filter' => function () use ($h, $name) { array_filter([1, 2], $h[$name]); },
        'array_reduce' => function () use ($h, $name) { array_reduce([1, 2], $h[$name], 0); },
        'array_find' => function () use ($h, $name) { array_find([1, 2], $h[$name]); },
        'array_any' => function () use ($h, $name) { array_any([1, 2], $h[$name]); },
        'array_walk' => function () use ($h, $name) { $a = [one(), 2]; array_walk($a, $h[$name]); },
        'usort' => function () use ($h, $name) { $a = [one(), 2]; usort($a, $h[$name]); },
        'uasort' => function () use ($h, $name) { $a = [one(), 2]; uasort($a, $h[$name]); },
        'uksort' => function () use ($h, $name) { $a = [one(), 2]; uksort($a, $h[$name]); },
        'array_udiff' => function () use ($h, $name) { array_udiff([1, 2], [3], $h[$name]); },
        'call_user_func' => function () use ($h, $name) { call_user_func($h[$name], 1); },
        'call_user_func_array' => function () use ($h, $name) { call_user_func_array($h[$name], [1, 2]); },
        'called by its name' => function () use ($h, $name) { $f = 'call_user_func'; $f($h[$name], 1); },
        'autoloader' => function () use ($h, $name) { spl_autoload_register($h[$name]); class_exists('Nowhere'); spl_autoload_unregister($h[$name]); },
    ];
    foreach ($use as $what => $f) {
        roots("$name, $what", $f);
    }
}

// A closure of a function's name holds nothing.
roots('strlen(...)', function () { $f = strlen(...); $g = $f; });
roots('one(...)', function () { $f = one(...); $g = $f; $g(); });
roots('one(...) as a callback', function () { array_map(one(...), [1, 2]); });
roots('one(...), a copy', function () { $f = clone one(...); $GLOBALS['copy'] = $f; });
unset($copy);

// The array sorted is still held.
roots('usort of a shared array', function () { $a = $b = [one(), 2]; usort($a, 'compare'); $GLOBALS['kept'] = $b; });
roots('usort of a shared array, a builtin', function () { $a = $b = [one(), 2]; usort($a, 'strcmp'); $GLOBALS['kept'] = $b; });
unset($kept);
