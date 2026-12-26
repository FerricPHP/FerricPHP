<?php
// Builtin functions as callbacks, named by a string: the argument check's
// resolution is the one the array function calls.
function show($l, $v) { echo $l, ': ', json_encode($v), "\n"; }
$strs = [' apple ', 'Banana ', 'k' => ' cherry', 'date'];
$ints = [5, 3, 8, 1, 9, 2];
for ($i = 0; $i < 3; $i++) {
    show('trim', array_map('trim', $strs));
    show('TRIM', array_map('TRIM', $strs));
    show('\\trim', array_map('\\trim', $strs));
    show('intval', array_map('intval', ['1', '22x', 3.7, true, null]));
    show('strlen', array_filter($strs, 'strlen'));
    show('is_int', array_filter([1, 'a', 2.0, 3, null], 'is_int'));
    show('both', array_filter($strs, 'is_string', ARRAY_FILTER_USE_KEY));
    show('max', array_reduce($ints, 'max', 0));
    show('two', array_map('str_repeat', ['a', 'b'], [2, '3']));
    show('coerce', array_map('strtoupper', [1, 2.5, true, 'x']));
    $t = $strs; usort($t, 'strcmp'); show('usort', $t);
    $t = $ints; uasort($t, 'max'); show('uasort', $t);
    $t = $strs; uksort($t, 'strnatcmp'); show('uksort', $t);
    $t = $strs; var_dump(array_walk($t, 'trim')); show('walk', $t);
    show('nested', array_map('ucfirst', array_map('trim', $strs)));
    show('udiff', array_udiff([1, 5, 3], [3, 4], 'strcmp'));
    show('uintersect', array_uintersect_uassoc(['a' => 'x', 'b' => 'y'], ['A' => 'X', 'b' => 'y'], 'strcasecmp', 'strcmp'));
    show('cuf', call_user_func('trim', ' z ') . call_user_func_array('str_repeat', ['a', 2]));
}
// A reference element reaches a by-value parameter as its value.
$r = ' ref '; $v = [&$r, ' two '];
show('ref', array_map('trim', $v));
show('ref filter', array_filter($v, 'is_string'));
// A by-reference parameter.
$w = [[3, 1], [2, 0]];
array_walk($w, 'sort'); show('walk sort', $w);
show('map sort', @array_map('sort', $w));
array_map('sort', $w);
// Errors come from the callback, with the array function in the trace.
foreach (['strlen' => [[1]], 'str_repeat' => ['a'], 'nosuch' => ['a'], 'intdiv' => [1]] as $f => $a) {
    try {
        show($f, array_map($f, $a));
    } catch (Throwable $e) {
        echo get_class($e), ': ', $e->getMessage(), "\n";
    }
}
try { array_walk($strs, 'strlen'); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { array_map('strlen', [[]]); } catch (Throwable $e) { echo $e->getTraceAsString(), "\n"; }
// A function declared after the first use of its name, and strict types of
// the caller do not apply to a callback.
if (!function_exists('later')) { function later($x) { return "later $x"; } }
show('later', array_map('later', [1, 2]));
show('strict', array_map('strrev', [12, 345]));
// Deprecated builtin by name.
show('deprecated', array_map('utf8_encode', ['a']));
// The same name for two callback parameters, and a callback that calls back.
show('filter map', array_filter(array_map('abs', [-1, 0, 2]), 'boolval'));
show('inner', array_map(fn($a) => array_sum(array_map('abs', $a)), [[-1, 2], [-3]]));
