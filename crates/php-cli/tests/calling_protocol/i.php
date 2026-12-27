<?php
// Integer templates: ++/--, +=, -=, *=, +, -, *, and comparisons with the jump after them.
function loops($n) {
    $s = 0; $p = 1; $d = 0;
    for ($i = 0; $i < $n; $i++) { $s += $i; $d -= 2; $t = $i * 3 - $s + 1; if ($t == 7) { $p *= 2; } if ($i != 5) { $d += $t; } }
    for ($j = $n; $j >= 0; $j--) { if ($j <= 3) { $s -= $j; } }
    $k = 0; while ($k++ < 10) { $s = $s + $k; } $m = 10; do { $s = $s - $m--; } while ($m > 0);
    return [$s, $p, $d, $i, $j, $k, $m];
}
var_dump(loops(50000));
function edge($a, $b) {
    $r = [];
    $x = $a; $x++; $r[] = $x; $x = $a; $x--; $r[] = $x; $x = $a; ++$x; $r[] = $x; $x = $a; --$x; $r[] = $x;
    $x = $a; $r[] = $x++; $r[] = $x; $x = $a; $r[] = $x--; $r[] = $x;
    $x = $a; $x += $b; $r[] = $x; $x = $a; $x -= $b; $r[] = $x; $x = $a; $x *= $b; $r[] = $x;
    $r[] = $a + $b; $r[] = $a - $b; $r[] = $a * $b; $r[] = $a + 1; $r[] = 1 - $a; $r[] = $a * 3;
    if ($a < $b) { $r[] = 'lt'; } if ($a <= $b) { $r[] = 'le'; } if ($a == $b) { $r[] = 'eq'; } if ($a != $b) { $r[] = 'ne'; }
    if ($a > $b) { $r[] = 'gt'; } if ($a >= $b) { $r[] = 'ge'; } if ($a < 0) { $r[] = 'neg'; } if (0 == $a) { $r[] = 'zero'; }
    $r[] = $a < $b ? 'L' : 'G'; $r[] = !($a == $b);
    return $r;
}
$vals = [0, 1, -1, 7, PHP_INT_MAX, PHP_INT_MIN, PHP_INT_MAX - 1, 3037000500, 1.5, -0.0, '5', '5.5', ' 7', 'abc', '', null, true, false, [1], 1e100, NAN];
foreach ($vals as $a) {
    foreach ($vals as $b) {
        try { echo json_encode(edge($a, $b), JSON_PARTIAL_OUTPUT_ON_ERROR), "\n"; }
        catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    }
}
function refs(&$x, $n) { for ($i = 0; $i < $n; $i++) { $x++; $x += 2; $y = $x - 1; if ($x < $y) { return 'never'; } } return $x; }
$v = 1; var_dump(refs($v, 10), $v); $f = 1.5; var_dump(refs($f, 3)); $u = PHP_INT_MAX - 4; var_dump(refs($u, 3));
function undef() { $q++; $w += 1; var_dump($q, $w, $z + 1, $zz < 1); if ($z2 == 0) { echo "u0\n"; } }
undef();
class T { public int $n = PHP_INT_MAX; public static int $s = 0; }
function typed() { $t = new T; $r = &$t->n; try { $r++; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } $r = 5; $r += 2; $r--; var_dump($t->n);
    $g = static fn() => 1; $c = 0; for ($i = 0; $i < 3; ++$i) { $c += $g(); } var_dump($c); }
typed();
function gen($n) { for ($i = 0; $i < $n; $i++) { $x = yield $i * 2; if ($x == 1) { $i += 2; } } return $i; }
$g = gen(8); foreach ($g as $k => $v) { echo $v, ' '; if ($v == 4) { $g->send(1); } } echo $g->getReturn(), "\n";
function nest($n) { $c = 0; for ($i = 0; $i < $n; $i++) { for ($j = $i; $j < $n; $j++) { if ($i * $j <= $n) { $c++; } else { $c -= 1; } } } return $c; }
var_dump(nest(300));
