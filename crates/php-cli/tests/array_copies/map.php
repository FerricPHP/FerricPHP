<?php
// array_map() of a list with holes keeps its size: it stays a list, which
// array_rand() shows for a seed, as it draws again when it hits a free place.
function at($a)
{
    mt_srand(5);
    for ($i = 0, $o = []; $i < 8; $i++) {
        $o[] = array_rand($a);
    }
    return implode(' ', $o);
}
$a = [];
foreach ([1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 14, 16, 17] as $k) {
    $a[$k] = $k;
}
unset($a[6], $a[7], $a[8], $a[9]);
$maps = [
    'the array' => $a,
    'a closure' => array_map(fn($x) => $x, $a),
    'a name' => array_map('abs', $a),
    'a method' => array_map([new ArrayObject([]), 'offsetExists'], $a),
    'a string callable' => array_map('strval', $a),
];
foreach ($maps as $name => $b) {
    echo $name, ': ', at($b), "\n";
}

// That of a hash is a hash, whatever its keys are.
$a = ['x' => 1, 0 => 0, 1 => 1, 2 => 2];
unset($a['x']);
foreach ([array_map(fn($x) => $x, $a), array_map('strval', $a), array_map([new ArrayObject([]), 'offsetExists'], $a)] as $b) {
    ob_start();
    debug_zval_dump($b);
    echo str_contains(ob_get_clean(), 'packed') ? "a list\n" : "a hash\n";
}
