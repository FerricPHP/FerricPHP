<?php
// Ways to get an array out of another one, $b, whose elements are references
// nobody else holds (a finished `foreach` by reference leaves them): what is
// written to the result must not show in $b. Where PHP itself hands out the
// references, the line says SOURCE. Then: the result, and how many references
// it and $b hold.
class P
{
    public $a = 1;
    public $b = 2;

    function __construct()
    {
        $r = &$this->a;
    }
}
$list = function () {
    $b = [3, 1, 2];
    foreach ($b as &$v) {
        $v += 0;
    }
    unset($v);
    return $b;
};
$hash = function () {
    $b = ['x' => 3, 'y' => 1, 'z' => 2];
    foreach ($b as &$v) {
        $v += 0;
    }
    unset($v);
    return $b;
};
$ways = [
    'plus' => fn(&$b) => ['q' => 0] + $b,
    'plus_left' => fn(&$b) => $b + ['q' => 0],
    'plus_assign' => function (&$b) { $a = ['q' => 0]; $a += $b; return $a; },
    'plus_empty' => fn(&$b) => [] + $b,
    'plus_prop' => function (&$b) { $o = new stdClass; $o->p = ['q' => 0]; $o->p += $b; return $o->p; },
    'plus_dim' => function (&$b) { $a = [['q' => 0]]; $a[0] += $b; return $a[0]; },
    'plus_static' => function (&$b) { static $s; $s = ['q' => 0]; $s += $b; return $s; },
    'spread' => fn(&$b) => [0, ...$b],
    'spread1' => fn(&$b) => [...$b],
    'copy' => fn(&$b) => $b,
    'cast' => fn(&$b) => (array)(object)$b,
    'slice' => fn(&$b) => array_slice($b, 0, 2),
    'slice_k' => fn(&$b) => array_slice($b, 1, 2, true),
    'values' => fn(&$b) => array_values($b),
    'merge' => fn(&$b) => array_merge([0], $b),
    'merge1' => fn(&$b) => array_merge($b),
    'merge_l' => fn(&$b) => array_merge($b, [0]),
    'merge_r' => fn(&$b) => array_merge_recursive(['x' => 5], $b),
    'replace' => fn(&$b) => array_replace(['x' => 5], $b),
    'replace_l' => fn(&$b) => array_replace($b, ['q' => 5]),
    'replace_r' => fn(&$b) => array_replace_recursive(['x' => 5], $b),
    'reverse' => fn(&$b) => array_reverse($b),
    'reverse_k' => fn(&$b) => array_reverse($b, true),
    'filter' => fn(&$b) => array_filter($b),
    'filter_cb' => fn(&$b) => array_filter($b, fn($x) => $x > 1),
    'map_null' => fn(&$b) => array_map(null, $b),
    'map_null2' => fn(&$b) => array_map(null, $b, $b)[0],
    'map' => fn(&$b) => array_map(fn($x) => $x, $b),
    'unique' => fn(&$b) => array_unique($b),
    'unique_reg' => fn(&$b) => array_unique($b, SORT_REGULAR),
    'diff' => fn(&$b) => array_diff($b, [9]),
    'diff_key' => fn(&$b) => array_diff_key($b, ['q' => 1]),
    'diff_assoc' => fn(&$b) => array_diff_assoc($b, [9]),
    'udiff' => fn(&$b) => array_udiff($b, [9], fn($x, $y) => $x <=> $y),
    'intersect' => fn(&$b) => array_intersect($b, [1, 2, 3]),
    'intersect_key' => fn(&$b) => array_intersect_key($b, $b),
    'intersect_assoc' => fn(&$b) => array_intersect_assoc($b, [3, 1, 2, 'x' => 3]),
    'uintersect' => fn(&$b) => array_uintersect($b, [1, 2, 3], fn($x, $y) => $x <=> $y),
    'chunk' => fn(&$b) => array_chunk($b, 2)[0],
    'chunk_k' => fn(&$b) => array_chunk($b, 2, true)[0],
    'column' => fn(&$b) => array_column([$b, $b], array_key_first($b)),
    'combine' => fn(&$b) => array_combine(['a', 'b', 'c'], $b),
    'change_key' => fn(&$b) => array_change_key_case($b, CASE_UPPER),
    'fill_keys' => fn(&$b) => array_fill_keys([1, 2], $b)[1],
    'splice_out' => fn(&$b) => (function ($c) { return array_splice($c, 0, 2); })($b),
    'splice_in' => function (&$b) { $c = [7, 8]; array_splice($c, 1, 0, $b); return $c; },
    'splice_rest' => function (&$b) { $c = $b; array_splice($c, 0, 1); return $c; },
    'unshift' => function (&$b) { $c = $b; array_unshift($c, 9); return $c; },
    'shift' => function (&$b) { $c = $b; array_shift($c); return $c; },
    'pop' => function (&$b) { $c = $b; array_pop($c); return $c; },
    'sort' => function (&$b) { $c = $b; sort($c); return $c; },
    'asort' => function (&$b) { $c = $b; asort($c); return $c; },
    'usort' => function (&$b) { $c = $b; usort($c, fn($x, $y) => $x <=> $y); return $c; },
    'ksort' => function (&$b) { $c = $b; krsort($c); return $c; },
    'multisort' => function (&$b) { $c = $b; array_multisort($c); return $c; },
    'shuffle' => function (&$b) { $c = $b; shuffle($c); return $c; },
    'rand' => fn(&$b) => array_intersect_key($b, array_flip(array_rand($b, 2))),
    'func_args' => fn(&$b) => (function () { return func_get_args(); })(...array_values($b)),
    'variadic' => fn(&$b) => (function (...$a) { return $a; })(...array_values($b)),
    'compact' => function (&$b) { extract($b, EXTR_PREFIX_ALL, 'p'); return get_defined_vars(); },
    'iter' => fn(&$b) => iterator_to_array(new ArrayIterator($b)),
    'iter2' => fn(&$b) => iterator_to_array($b),
    'ao' => fn(&$b) => (new ArrayObject($b))->getArrayCopy(),
    'ao_w' => function (&$b) { $o = new ArrayObject($b); foreach ($o as $k => $v) $o[$k] = 'W'; return []; },
    'fixed' => fn(&$b) => SplFixedArray::fromArray(array_values($b))->toArray(),
    'const' => function (&$b) { static $n = 0; define('K' . ++$n, $b); return constant('K' . $n); },
    'unser' => fn(&$b) => unserialize(serialize($b)),
    'export' => fn(&$b) => eval('return ' . var_export($b, true) . ';'),
    'walk' => function (&$b) { $c = $b; array_walk($c, function (&$x) { $x = 'W'; }); return $c; },
    'foreach_ref' => function (&$b) { $c = $b; foreach ($c as &$x) $x = 'W'; return $c; },
    'array_all' => fn(&$b) => [array_find($b, fn($x) => $x == 1)],
    'nested' => function (&$b) { $c = [$b]; $c[0][0] = 'W'; $c[0]['x'] = 'W'; return $c[0]; },
    'nested_plus' => function (&$b) { $c = ['q' => 0] + ['n' => $b]; $c['n'][0] = 'W'; $c['n']['x'] = 'W'; return $c['n']; },
    'min' => fn(&$b) => [min($b)],
    'array_flip' => fn(&$b) => array_flip($b),
    'count' => fn(&$b) => array_count_values($b),
    'list' => function (&$b) { [$p, $q] = array_values($b); $p = 'W'; return [$p, $q]; },
];
foreach ($ways as $name => $way) {
    foreach (['list' => $list, 'hash' => $hash] as $what => $make) {
        $b = $make();
        $before = json_encode($b);
        mt_srand(3);
        try {
            $c = $way($b);
        } catch (Throwable $e) {
            echo "$name $what: ", get_class($e), ' ', $e->getMessage(), "\n";
            continue;
        }
        $result = json_encode($c);
        $refs = 0;
        foreach ($c as $k => $_) {
            $refs += ReflectionReference::fromArrayElement($c, $k) !== null;
            $c[$k] = 'changed';
        }
        $after = json_encode($b);
        $kept = 0;
        foreach ($b as $k => $_) {
            $kept += ReflectionReference::fromArrayElement($b, $k) !== null;
        }
        echo "$name $what: ", $before === $after ? 'same' : "SOURCE $after", " $result $refs $kept\n";
    }
}

// Two arrays sorted together, one of them shared; a reference held elsewhere stays one.
$x = 5;
$b = [3, 1, 2];
foreach ($b as &$v) {
}
unset($v);
$b[] = &$x;
$c = $b;
$d = ['c', 'a', 'b', 'd'];
array_multisort($c, $d);
$c[0] = 'changed';
$c[3] = 'x is changed';
echo json_encode([$b, $c, $d, $x]), "\n";
$b = [3, 1, 2];
$held = &$b[0];
array_multisort($b);
$held = 'still the same element';
echo json_encode($b), "\n";

$x = 1;
$b = ['one' => &$x, 'more' => [1]];
$c = [] + $b + ['three' => 3];
$c['one'] = 'x is changed';
$c['more'][] = 2;
echo json_encode([$b, $x]), "\n";

$o = new P;
$p = clone $o;
$p->a = 'changed';
$v = get_object_vars($o);
$v['a'] = 'changed';
$w = (array) $o;
$w['a'] = 'changed';
echo $o->a, "\n";
