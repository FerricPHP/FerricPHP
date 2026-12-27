<?php
// Arrays compared with == === <=> < and by the functions that compare.
function show(callable $f) {
    try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
$pairs = [
    [[1, 2, 3], [1, 2, 3]], [[1, 2, 3], [1, 2, 4]], [[1, 2, 3], [1, 2]], [[1, 2], [2 => 1, 3 => 2]],
    [['a' => 1, 'b' => 2], ['b' => 2, 'a' => 1]], [['a' => 1], ['a' => '1']], [['a' => 'x'], ['a' => 'y']],
    [['1e1'], ['10']], [['abc'], ['ABC']], [['10'], [10]], [[1.0], [1]], [[null], [false]], [[0], ['a']], [['1'], ['01']],
    [[[1, [2, 3]]], [[1, [2, 3]]]], [[[1, [2, 3]]], [[1, [2, '3']]]], [[1, 'k' => [true]], [1, 'k' => [1]]],
    [[NAN], [NAN]], [[1, 2], [1 => 2, 0 => 1]], [[], []], [[[]], [[]]], [['x' => null], ['y' => null]],
    [[PHP_INT_MAX], [PHP_INT_MIN]], [['a', 'b'], ['a', 'c']], [[1, 'a'], [1, 'a']], [[new stdClass], [new stdClass]],
];
foreach ($pairs as $n => [$a, $b]) {
    echo $n, ': ', json_encode([$a == $b, $a === $b, $a != $b, $a !== $b, $a <=> $b, $a < $b, $a >= $b, $b <=> $a]), "\n";
}
$r1 = [1, 2]; $r1[] = &$r1;
$r2 = [1, 2]; $r2[] = &$r2;
show(fn() => $r1 == $r2);
show(fn() => $r1 === $r2);
show(fn() => $r1 == $r1);
show(fn() => [1, 2, 3] == $r1);
show(fn() => $r1 <=> [1, 2, [1, 2, [1]]]);
$x = 5; $withref = [1, &$x, 'k' => 's']; $plain = [1, 5, 'k' => 's'];
show(fn() => [$withref == $plain, $withref === $plain, $plain <=> $withref]);
$o1 = new stdClass; $o1->arr = [1, 2]; $o1->self = $o1; $o2 = new stdClass; $o2->arr = [1, 2]; $o2->self = $o2;
show(fn() => $o1 == $o2);
show(fn() => [$o1] == [$o2]);
show(fn() => [[1, 2], [3]] == [[1, 2], [3]] && [['a' => [1]]] === [['a' => [1]]]);
show(fn() => in_array([1, 2], [[1, 3], [1, 2]]) && in_array(['a'], [['a']], true) && !in_array([1], [['1']], true));
show(fn() => array_search(['x' => 1], [['x' => 2], 5 => ['x' => '1']]));
show(fn() => array_unique([[1], [1], [2]], SORT_REGULAR));
$s = [[3, 1], [1, 2], [1, 1], ['a' => 1]]; sort($s); show(fn() => $s);
show(fn() => max([1, 2], [1, 3], [0, 9, 9]) + min([[5]], [[4]]));
show(fn() => match (true) { [1, '2'] == [1, 2] => 'loose', default => 'none' });
set_error_handler(function ($no, $msg) { echo "handler: $msg\n"; return true; });
show(fn() => [1.5, 'k' => 'abc'] == [1.5, 'k' => 'abc']);
show(fn() => ['9999999999999999999'] == [1e19]);
