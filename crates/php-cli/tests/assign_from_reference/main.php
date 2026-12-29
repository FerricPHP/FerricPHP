<?php
// A variable that is a reference assigned to elements, variables and
// properties, and values assigned to elements that are references.
class D {
    function __construct(public string $n) {}
    function __destruct() { echo '~', $this->n, ' '; }
}
class P { public $p = 0; public int $i = 0; public ?array $t = null; public string $s = ''; public static $z; }
function show($v) {
    if (is_array($v)) {
        return '[' . implode(', ', array_map(fn($k, $x) => $k . '=>' . (is_array($x) ? 'array(' . implode(' ', array_keys($x)) . ')' : show($x)), array_keys($v), $v)) . ']';
    }
    return is_object($v) ? $v::class : var_export($v, true);
}

$values = ['null' => null, 'false' => false, 'true' => true, 'int' => 5, 'float' => 2.0, 'string' => str_repeat('s', 3), 'array' => [1, 2], 'object' => new ArrayObject];
foreach ($values as $name => $value) {
    $r = &$value;
    $list = [1, 2];
    $map = ['k' => 1];
    $key = 'k';
    $seven = '7';
    $new = null;
    $list[1] = $r;
    $list[] = $r;
    $list[9] = $r;
    $map['k'] = $r;
    $map[$key] = $r;
    $map['new'] = $r;
    $map[$seven] = $r;
    $new[] = $r;
    $unset['a'] = $r;
    $result = $list[0] = $r;
    $x = $r;
    $x = $r;
    $o = new P;
    $o->p = $r;
    $o->p = $r;
    P::$z = $r;
    try {
        $o->t = $r;
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
    try {
        $o->i = $r;
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
    $before = [$list, $map, $new, $unset, $result, $x, $o->p, $o->t, $o->i, P::$z];
    $r = 'changed';
    foreach ($before as $i => $was) {
        $now = [$list, $map, $new, $unset, $result, $x, $o->p, $o->t, $o->i, P::$z][$i];
        echo $name, ' ', $i, ': ', show($now), $now === $was ? '' : ' changed', "\n";
    }
    unset($r, $value, $unset);
}

// The container, a copy of it, and what holds it.
$a = [1, 2]; $r = &$a; $a[] = $r; $a[] = 'after';
echo show($a), show($a[2]), "\n";
$a = [1, 2]; $r = &$a; $r[0] = $a; echo show($a), "\n";
$a = [1, 2]; $b = $a; $r = &$b; $a[0] = $r; $a[1] = 'only here'; echo show($a), show($b), "\n";
$a = ['q' => [1]]; $r = &$a; $a['q'][] = $r; echo show($a), show($a['q'][1]), "\n";
$a = null; $r = &$a; $a[] = $r; echo show($a), "\n";
$a = null; $n = null; $r = &$n; $a[] = $r; $a['k'] = $r; echo show($a), "\n";
unset($a, $r, $b);

// Elements that are references.
$e = 'e'; $a = [0, &$e, 'k' => &$e, '7' => &$e]; $r = &$a;
$k = 'k'; $s = '7'; $v = 'by reference'; $w = &$v;
$a[1] = 1; echo $e, ' ';
$a['k'] = 2; echo $e, ' ';
$a[$k] = 3; echo $e, ' ';
$a[$s] = 4; echo $e, ' ';
$a[1] = $w; echo $e, ' ';
$v = 'later'; echo $e, ' ', $x = $a[1] = 'result', $x, ' ', $r['k'] = $w, $e, "\n";
foreach ([[1], [2], [3]] as $i => $row) { $rows[] = $row; }
foreach ($rows as $i => &$row) { $rows[$i] = [$i]; $row[] = 'x'; $rows[$i] = $row; }
unset($row);
echo show($rows), "\n";
$d = new D('first'); $a = [&$d];
$a[0] = new D('second'); echo $d->n, ' '; $a[0] = [$d]; echo 'kept '; $a[0] = 5; echo "end\n";
$a = [new D('inside')]; $a['me'] = &$a; $a['me'] = 'gone'; echo show($a), "\n";
$a = [new D('inside')]; $a['me'] = &$a; $b = [1]; $r = &$b; $a['me'] = $r; echo show($a), "\n";
unset($a, $r, $b);
$o = new P; $a = [&$o->i, &$o->s];
$a[0] = '12'; $a[1] = 7; $w = [1]; $r = &$w;
foreach ([0, 1] as $i) {
    try {
        $a[$i] = $r;
    } catch (TypeError $t) {
        echo $t->getMessage(), "\n";
    }
}
var_dump($o->i, $o->s);
