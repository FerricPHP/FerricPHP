<?php
// Copies of arrays: what the copy and the original look like after a write,
// for every form of table and kind of element.
class Node
{
    public $v;
}

function show(string $name, array $a): void
{
    echo $name, ': ';
    $out = [];
    foreach ($a as $k => $v) {
        $out[] = $k . '=>' . (is_object($v) ? get_class($v) : json_encode($v));
    }
    echo implode(', ', $out), "\n";
}

// Order, holes and the next free key.
$holes = range(0, 11);
unset($holes[0], $holes[3], $holes[4], $holes[11]);
$copy = $holes;
$copy[] = 'new';
show('list with holes', $copy);
show('  the original', $holes);
$named = [];
for ($i = 0; $i < 11; $i++) {
    $named["name $i of an element"] = $i % 3 ? "value $i of an element" : $i;
}
$named[7] = 'seven';
$named[-3] = 'negative';
unset($named['name 0 of an element'], $named['name 4 of an element'], $named['name 5 of an element'], $named['name 10 of an element']);
$copy = $named;
$copy['name 1 of an element'] = 'written';
$copy[] = 'new';
show('hash with holes', $copy);
show('  the original', $named);
foreach ([1, 2, 3, 6, 9] as $i) {
    echo $copy["name $i of an element"] ?? '-', ' ';
}
echo isset($copy['name 4 of an element']) ? 'found' : 'gone', "\n";
$empty = [5 => 1];
unset($empty[5]);
$copy = $empty;
$copy[] = 'new';
show('emptied', $copy);

// The internal pointer: on an element, on one that is gone, past the end.
foreach ([0, 1, 5, 7, 20] as $steps) {
    foreach ([$holes, $named, [1, 2, 3], ['a' => 1, 'b' => 2]] as $a) {
        for ($i = 0; $i < $steps; $i++) {
            next($a);
        }
        $b = $a;
        $b['added'] = 1;
        echo json_encode([key($a), key($b)]), ' ';
        $c = $a;
        if ($steps < 20 && key($c) !== null) {
            unset($c[key($c)]);
        }
        $d = $c;
        $d['added'] = 1;
        echo json_encode([key($c), key($d)]), ' ';
    }
    echo "\n";
}

// foreach by reference goes on in the copy that is written.
foreach (['list' => [1, 2, 3, 4, 5, 6], 'hash' => ['a' => 1, 'b' => 2, 'c' => 3, 'd' => 4, 'e' => 5], 'holes' => $holes] as $name => $a) {
    if ($name == 'holes') {
        $a = array_combine(array_map(fn($k) => "k$k", array_keys($a)), $a);
        unset($a['k2']);
    }
    $seen = [];
    foreach ($a as $k => &$v) {
        if (count($seen) == 1) {
            $kept = $a;
            unset($a[array_key_last($a)]);
        }
        $v = "$v!";
        $seen[] = $k;
        if (count($seen) == 3) {
            $a['more'] = 0;
        }
    }
    unset($v);
    echo $name, ': ', implode(' ', $seen), ' | ', json_encode($a), ' | ', json_encode($kept), "\n";
}

// A reference only the array holds is a value in the copy.
$x = 'shared';
$a = [1, 2, 3, 4, 5, 6];
foreach ($a as &$v) {
}
unset($v);
$a[2] = &$x;
$self = [1];
$self[1] = &$self;
$b = $a;
$b[0] = 'copy';
$b[1] = 'copy';
$b[2] = 'both';
echo json_encode($a), ' ', json_encode($b), ' ', $x, "\n";
$copy = $self;
$copy[0] = 2;
echo $self[1][0], ' ', $copy[1][0], ' ', @count($copy, COUNT_RECURSIVE), "\n";
var_dump($copy);
$self[1] = null;

// Every kind of element, at every place, copied and let go.
$node = new Node;
$inner = ['inner' => [1, 2]];
$text = str_repeat('text ', 8);
foreach ([1, 3, 4, 5, 8, 9] as $n) {
    foreach (['number' => 1.5, 'text' => $text, 'array' => $inner, 'object' => $node] as $name => $value) {
        for ($at = 0; $at < $n; $at++) {
            $a = array_fill(0, $n, null);
            $a[$at] = $value;
            $h = array_combine(array_map(fn($k) => "a key that is long enough $k", array_keys($a)), $a);
            $b = $a;
            $b['w'] = 1;
            $c = $h;
            $c['w'] = 1;
            unset($a, $h);
            if ($b[$at] !== $value || $c["a key that is long enough $at"] !== $value) {
                echo "wrong: $name at $at of $n\n";
            }
            unset($b, $c);
        }
    }
    echo $n, ' ', $text, json_encode($inner), "\n";
}
