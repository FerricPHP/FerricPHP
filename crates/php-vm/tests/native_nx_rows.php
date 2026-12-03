<?php
function warm(callable $f, ...$args) { for ($i = 0; $i < 300; $i++) { try { $f(...$args); } catch (Throwable $e) {} } }
function show(callable $f, ...$args) {
    try { var_dump($f(...$args)); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
function run() {
    // float literal assignment, AssignC, AssignR
    $lit = function ($x) { $a = 1.5; $b = $a * $x; return $b + 0.25; };
    warm($lit, 2.0);
    show($lit, 2.0); show($lit, -0.0); show($lit, INF); show($lit, NAN); show($lit, 4); show($lit, "3");
    $cp = function ($x) { $y = $x; $y = $y * 2.0; return $y + $x; };
    warm($cp, 1.25);
    show($cp, 1.25); show($cp, 3); show($cp, NAN); show($cp, 1e308);
    $ar = function ($x) { $a = $b = $x * 1.5; return $a + $b; };
    warm($ar, 1.25);
    show($ar, 1.25); show($ar, 2); show($ar, -INF);
    $arl = function ($x) { $a = $b = 0.5; return $a + $b + $x; };
    warm($arl, 1.25);
    show($arl, 1.25); show($arl, 7);
    $arc = function ($x) { $a = $x; $b = $c = $a; return $b + $c; };
    warm($arc, 1.25);
    show($arc, 1.25); show($arc, 7);
    $bl = function ($x) { $b = true; if ($x > 1.0) { $b = false; } return $b; };
    warm($bl, 2.5);
    show($bl, 2.5); show($bl, 0.5); show($bl, NAN);
    $rt = function ($x) { if ($x > 1.0) { return true; } return false; };
    warm($rt, 2.5);
    show($rt, 2.5); show($rt, 0.5); show($rt, 7);
    $tr = function ($x) { return $x > 1.0 ? true : false; };
    warm($tr, 2.5);
    show($tr, 2.5); show($tr, 0.5);

    // division
    $dv = function ($a, $b) { return $a / $b; };
    warm($dv, 1.5, 2.5);
    show($dv, 1.5, 2.5); show($dv, 1.0, 0.0); show($dv, 1.0, -0.0); show($dv, 0.0, 0.0); show($dv, NAN, 1.0);
    show($dv, 1.0, NAN); show($dv, INF, INF); show($dv, 1.0, INF); show($dv, -1.0, INF); show($dv, 1e308, 1e-308);
    show($dv, 5, 2.5); show($dv, 5.0, 2); show($dv, 5.0, 0); show($dv, 6, 3); show($dv, 7, 2); show($dv, 1, 0);
    show($dv, PHP_INT_MIN, -1); show($dv, -6, 3); show($dv, 6, -3); show($dv, 0, 5); show($dv, PHP_INT_MAX, 1);
    $di = function ($a, $b) { return $a / $b; };
    warm($di, 6, 3);
    show($di, 6, 3); show($di, 7, 2); show($di, -7, 2); show($di, 1, 0); show($di, 0, 0); show($di, 6, -3);
    show($di, PHP_INT_MIN, -1); show($di, PHP_INT_MIN, 1); show($di, 5, -1); show($di, 6, 3.0); show($di, 6.0, 4);
    $total = 0;
    for ($i = 0; $i < 40; $i++) { $total += $di($i * 2, 2); }
    var_dump($total);
    $inexact = 0.0;
    for ($i = 1; $i < 40; $i++) { $inexact += $di($i, 7); }
    var_dump($inexact);
    $dc = function ($a, $b) { $c = $a / $b; return $c * 2.0; };
    warm($dc, 3.0, 2.0);
    show($dc, 3.0, 2.0); show($dc, 3.0, 0.0); show($dc, 3, 2.0); show($dc, 9.0, 4);
    $dt = function ($a, $b) { return $a / $b + 1.0; };
    warm($dt, 3.0, 2.0);
    show($dt, 3.0, 2.0); show($dt, 1.0, 0); show($dt, 1.0, 4);
    $da = function ($x) { $x /= 4.0; $x /= 2; return $x; };
    warm($da, 10.0);
    show($da, 10.0); show($da, 7); show($da, NAN); show($da, INF);
    $dz = function ($x) { $x /= 0.0; return $x; };
    warm($dz, 10.0);
    show($dz, 10.0); show($dz, 7);
    $dk = function ($x) { return $x / 3 + $x / 2.0; };
    warm($dk, 12.0);
    show($dk, 12.0); show($dk, 1.0);

    // compound assigns with floats
    $ca = function ($x, $n) { $s = 0.0; for ($i = 0; $i < $n; $i++) { $s += $x; $s -= 0.5; $s *= 1.01; $s += $i; } return $s; };
    warm($ca, 1.5, 10);
    show($ca, 1.5, 10); show($ca, 0.25, 100); show($ca, -2.0, 0); show($ca, INF, 3); show($ca, NAN, 3);
    show($ca, 2, 5);
    $cb = function ($x) { $x += 1; $x -= 2; $x *= 3; return $x; };
    warm($cb, 1.5);
    show($cb, 1.5); show($cb, 4); show($cb, PHP_INT_MAX); show($cb, -0.0);
    $ci = function ($n) { $s = 0; for ($i = 0; $i < $n; $i++) { $s += $i * 2; $s -= 1; } return $s; };
    warm($ci, 10);
    show($ci, 10); show($ci, 1000); show($ci, 0);

    // float truthiness
    $t1 = function ($f) { if ($f) { return 1; } return 2; };
    warm($t1, 1.5);
    foreach ([0.0, -0.0, NAN, INF, -INF, 1e-320, 0.5, -3.25] as $v) { show($t1, $v); }
    show($t1, 0); show($t1, 3);
    $t2 = function ($f) { $n = 0; while ($f) { $f = $f - 1.0; $n++; if ($n > 10) break; } return $n; };
    warm($t2, 3.0);
    show($t2, 3.0); show($t2, 0.0); show($t2, 2.5); show($t2, NAN); show($t2, -0.0);
    $t3 = function ($f) { return !$f; };
    warm($t3, 1.5);
    foreach ([0.0, -0.0, NAN, 2.0] as $v) { show($t3, $v); }
    $t4 = function ($f) { return (bool)$f; };
    warm($t4, 1.5);
    foreach ([0.0, -0.0, NAN, 2.0] as $v) { show($t4, $v); }
    $t5 = function ($f, $g) { return $f && $g; };
    warm($t5, 1.5, 2.5);
    show($t5, 1.5, 2.5); show($t5, 0.0, 2.5); show($t5, 1.5, -0.0); show($t5, NAN, NAN);
    $t6 = function ($f, $g) { return $f || $g; };
    warm($t6, 1.5, 2.5);
    show($t6, 0.0, 0.0); show($t6, -0.0, 2.5); show($t6, 0.0, NAN); show($t6, 1.5, 0.0);
    $t7 = function ($f) { return $f ? 10 : 20; };
    warm($t7, 1.5);
    show($t7, 0.0); show($t7, NAN); show($t7, -0.0); show($t7, 2.0);
    $t8 = function ($f, $i) { return $f && $i; };
    warm($t8, 1.5, 2);
    show($t8, 1.5, 0); show($t8, 0.0, 1); show($t8, 1.5, 3);

    // equality with literals
    $e1 = function ($x) { return $x === null; };
    warm($e1, 1.5);
    foreach ([0.0, NAN, 1.5] as $v) { show($e1, $v); }
    $e2 = function ($x) { return $x == null; };
    warm($e2, 1.5);
    foreach ([0.0, -0.0, NAN, 1.5, INF] as $v) { show($e2, $v); }
    $e2i = function ($x) { return $x == null; };
    warm($e2i, 5);
    foreach ([0, 5, -1] as $v) { show($e2i, $v); }
    $e3 = function ($x) { return $x != null; };
    warm($e3, 1.5);
    foreach ([0.0, NAN, 1.5] as $v) { show($e3, $v); }
    $e4 = function ($x) { return $x == true; };
    warm($e4, 1.5);
    foreach ([0.0, -0.0, NAN, 1.5] as $v) { show($e4, $v); }
    $e5 = function ($x) { return $x === true; };
    warm($e5, 1.5);
    foreach ([0.0, 1.5] as $v) { show($e5, $v); }
    $e6 = function ($x) { return $x != false; };
    warm($e6, 1.5);
    foreach ([0.0, -0.0, NAN, 1.5] as $v) { show($e6, $v); }
    $e7 = function ($x) { return $x !== false; };
    warm($e7, 1.5);
    foreach ([0.0, 1.5] as $v) { show($e7, $v); }
    $e8 = function ($x) { $b = $x > 1.0; return $b === true; };
    warm($e8, 1.5);
    foreach ([0.5, 1.5, NAN] as $v) { show($e8, $v); }
    $e9 = function ($x) { $b = $x > 1.0; return $b !== false; };
    warm($e9, 1.5);
    foreach ([0.5, 1.5, NAN] as $v) { show($e9, $v); }
    $e10 = function ($x) { $b = $x > 1.0; return $b == false; };
    warm($e10, 1.5);
    foreach ([0.5, 1.5, NAN] as $v) { show($e10, $v); }
    $e11 = function ($x) { $b = $x > 1.0; return $b == null; };
    warm($e11, 1.5);
    foreach ([0.5, 1.5] as $v) { show($e11, $v); }
    $e12 = function ($x) { if ($x == null) { return 1; } return 2; };
    warm($e12, 1.5);
    foreach ([0.0, -0.0, NAN, 1.5] as $v) { show($e12, $v); }
    $e13 = function ($x) { if ($x === null) { return 1; } return 2; };
    warm($e13, 1.5);
    foreach ([0.0, 1.5] as $v) { show($e13, $v); }
    $e14 = function ($x) { if ($x != false) { return 1; } return 2; };
    warm($e14, 1.5);
    foreach ([0.0, 1.5, NAN] as $v) { show($e14, $v); }
    $e15 = function ($x) { if ($x === false) { return 1; } return 2; };
    warm($e15, 1.5);
    foreach ([0.0, 1.5] as $v) { show($e15, $v); }
    $e16 = function ($x) { $b = $x > 1.0; if ($b === false) { return 1; } return 2; };
    warm($e16, 1.5);
    foreach ([0.5, 1.5, NAN] as $v) { show($e16, $v); }
    $e17 = function ($x) { $b = $x > 1.0; if ($b == true) { return 1; } return 2; };
    warm($e17, 1.5);
    foreach ([0.5, 1.5, NAN] as $v) { show($e17, $v); }
    $e18 = function ($x) { return $x === 'a'; };
    warm($e18, 1.5);
    foreach ([0.0, 1.5] as $v) { show($e18, $v); }
    $e19 = function ($x) { return $x !== []; };
    warm($e19, 1.5);
    foreach ([0.0, 1.5] as $v) { show($e19, $v); }
    $e20 = function ($x) { $c = $x === null; return $c; };
    warm($e20, 1.5);
    foreach ([0.0, 1.5] as $v) { show($e20, $v); }
    $e21 = function ($x) { $c = $x == null; return $c; };
    warm($e21, 1.5);
    foreach ([0.0, 1.5, NAN] as $v) { show($e21, $v); }

    // int / int whose quotient is inexact stays native (a version of the
    // rows per kind of the quotient); warmed with exact quotients first.
    $q1 = function ($a, $b) { return $a / $b; };
    warm($q1, 6, 3);
    foreach ([[6, 3], [7, 2], [-7, 2], [7, -2], [1, 3], [0, 5], [0, -5], [PHP_INT_MIN, -1], [PHP_INT_MIN, 1],
              [PHP_INT_MAX, -1], [PHP_INT_MAX, 2], [PHP_INT_MIN, 2], [PHP_INT_MIN, 3], [5, 0], [0, 0], [-1, -1]] as [$a, $b]) {
        show($q1, $a, $b);
    }
    $q2 = function ($a, $b) { $q = $a / $b; return $q * 2; };
    warm($q2, 6, 3);
    foreach ([[6, 3], [7, 2], [1, 3], [PHP_INT_MIN, -1], [9, 0]] as [$a, $b]) { show($q2, $a, $b); }
    $q3 = function ($a, $b) { $q = $a / $b; return $q + 1; };
    warm($q3, 7, 2);
    foreach ([[7, 2], [6, 3], [PHP_INT_MIN, -1], [-9, 4]] as [$a, $b]) { show($q3, $a, $b); }
    $q4 = function ($n) { $s = 0; for ($i = 1; $i <= $n; $i++) { $s += $i / 2; } return $s; };
    warm($q4, 10);
    foreach ([0, 1, 2, 3, 10, 11, 100] as $v) { show($q4, $v); }
    $q5 = function ($n) { $s = 0; for ($i = 1; $i <= $n; $i++) { $s += $i / 1; } return $s; };
    warm($q5, 10);
    foreach ([0, 1, 10, 11] as $v) { show($q5, $v); }
    $q6 = function ($n) { $x = $n; $x /= 2; return $x; };
    warm($q6, 8);
    foreach ([8, 7, -7, 0, PHP_INT_MIN, PHP_INT_MAX] as $v) { show($q6, $v); }
    $q7 = function ($n) { $x = $n; $x /= 0; return $x; };
    warm($q7, 8);
    foreach ([8, 0] as $v) { show($q7, $v); }
    $q8 = function ($n) { $x = $n; $x /= -1; return $x; };
    warm($q8, 8);
    foreach ([8, -8, 0, PHP_INT_MIN, PHP_INT_MAX] as $v) { show($q8, $v); }
    $q9 = function ($a, $b) { if ($a / $b > 1) { return 1; } return 0; };
    warm($q9, 8, 2);
    foreach ([[8, 2], [3, 2], [2, 3], [-3, 2], [1, 0]] as [$a, $b]) { show($q9, $a, $b); }
    $q10 = function ($a, $b) { if ($a / $b) { return 1; } return 0; };
    warm($q10, 8, 2);
    foreach ([[8, 2], [0, 2], [1, 3], [0, -3]] as [$a, $b]) { show($q10, $a, $b); }
    $q11 = function ($a, $b) { return ($a / $b) == 2; };
    warm($q11, 8, 4);
    foreach ([[8, 4], [5, 2], [4, 2], [9, 4]] as [$a, $b]) { show($q11, $a, $b); }
    $q12 = function ($a, $b) { return ($a / $b) <=> 2; };
    warm($q12, 8, 4);
    foreach ([[8, 4], [5, 2], [4, 2], [9, 4], [1, 4]] as [$a, $b]) { show($q12, $a, $b); }
    // the quotient feeds a self-call: the exact one stays native
    $fa = null;
    $fa = function ($n) use (&$fa) { if ($n <= 1) { return 1; } return $n + $fa($n / 2); };
    warm($fa, 16);
    foreach ([16, 15, 1, 0, 100, 1000] as $v) { show($fa, $v); }
    function halve($n) { if ($n <= 1) { return $n; } return halve($n / 2) + 1; }
    for ($i = 0; $i < 300; $i++) { halve(64); }
    foreach ([64, 63, 1, 0, 1000000] as $v) { show('halve', $v); }
    // an int result and a float result in one function
    $m1 = function ($a, $b) { if ($a > $b) { return $a / $b; } return $a - $b; };
    warm($m1, 8, 2);
    foreach ([[8, 2], [9, 2], [2, 9], [3, 0], [0, -1]] as [$a, $b]) { show($m1, $a, $b); }
    $m2 = function ($a, $b) { if ($a > $b) { return true; } return $a / $b; };
    warm($m2, 8, 2);
    foreach ([[8, 2], [1, 2], [0, 1], [2, 3]] as [$a, $b]) { show($m2, $a, $b); }
    $m3 = function ($a, $b) { $q = $a / $b; if ($q > 2) { return $q; } return $a; };
    warm($m3, 9, 3);
    foreach ([[9, 3], [10, 3], [1, 3], [3, 3], [7, 2]] as [$a, $b]) { show($m3, $a, $b); }
    // a quotient stored in a slot read after a join of both kinds
    $j1 = function ($a, $b, $c) { $x = $c; if ($a > 0) { $x = $a / $b; } return $x + 1; };
    warm($j1, 6, 3, 5);
    foreach ([[6, 3, 5], [7, 3, 5], [-1, 3, 5], [0, 3, 5], [1, 0, 5], [-1, 0, 5]] as [$a, $b, $c]) { show($j1, $a, $b, $c); }
    $j2 = function ($a, $b) { $x = 1; if ($a > 0) { $x = $a / $b; } return $x * $x; };
    warm($j2, 6, 3);
    foreach ([[6, 3], [7, 3], [-1, 3], [PHP_INT_MIN, -1]] as [$a, $b]) { show($j2, $a, $b); }
    // modulo and a quotient
    $r1 = function ($a, $b) { return $a % $b; };
    warm($r1, 7, 3);
    foreach ([[7, 3], [-7, 3], [7, -3], [7, 0], [7, -1], [PHP_INT_MIN, -1], [PHP_INT_MIN, 3], [0, 5]] as [$a, $b]) { show($r1, $a, $b); }
    $r2 = function ($a, $b) { return ($a / $b) % 3; };
    warm($r2, 12, 2);
    foreach ([[12, 2], [7, 2], [1, 3], [PHP_INT_MIN, -1]] as [$a, $b]) { show($r2, $a, $b); }
    // overflow of int arithmetic leaves the native code too
    $o1 = function ($a, $b) { return $a * $b + $a / $b; };
    warm($o1, 6, 3);
    foreach ([[6, 3], [7, 2], [PHP_INT_MAX, 2], [PHP_INT_MAX, 1], [PHP_INT_MIN, -1]] as [$a, $b]) { show($o1, $a, $b); }
    // float edge cases around a division
    $f1 = function ($x) { return -$x / 2.0; };
    warm($f1, 3.0);
    foreach ([3.0, 0.0, -0.0, INF, NAN] as $v) { show($f1, $v); }
    $f2 = function ($x) { return 0.0 * $x / 1.0; };
    warm($f2, 3.0);
    foreach ([3.0, -3.0, INF, NAN] as $v) { show($f2, $v); }
    $f3 = function ($x) { $z = 0.0; if ($x > 0.0) { $z = -0.0; } return $z; };
    warm($f3, 3.0);
    foreach ([3.0, -3.0, NAN] as $v) { show($f3, $v); }
    $f4 = function ($x, $y) { return $x < $y; };
    warm($f4, 1.0, 2.0);
    foreach ([[NAN, 1.0], [1.0, NAN], [NAN, NAN], [-0.0, 0.0], [INF, INF], [1, 1.0]] as [$a, $b]) { show($f4, $a, $b); }
    $f5 = function ($x, $y) { return $x <= $y; };
    warm($f5, 1.0, 2.0);
    foreach ([[NAN, 1.0], [1.0, NAN], [NAN, NAN], [-0.0, 0.0], [INF, INF]] as [$a, $b]) { show($f5, $a, $b); }
    $f6 = function ($x, $y) { return $x == $y; };
    warm($f6, 1.0, 2.0);
    foreach ([[NAN, NAN], [-0.0, 0.0], [INF, INF], [1.0, 1.0]] as [$a, $b]) { show($f6, $a, $b); }
    $f7 = function ($x, $y) { return $x != $y; };
    warm($f7, 1.0, 2.0);
    foreach ([[NAN, NAN], [-0.0, 0.0], [1.0, 2.0]] as [$a, $b]) { show($f7, $a, $b); }
    $f8 = function ($x, $y) { return $x <=> $y; };
    warm($f8, 1.0, 2.0);
    foreach ([[NAN, 1.0], [1.0, NAN], [NAN, NAN], [-0.0, 0.0], [1.0, 2.0], [2.0, 1.0]] as [$a, $b]) { show($f8, $a, $b); }
    $f9 = function ($x, $y) { return $x ** $y; };
    warm($f9, 2.0, 3.0);
    foreach ([[2.0, 3.0], [2, 3], [2, -1], [0, 0]] as [$a, $b]) { show($f9, $a, $b); }
    $f10 = function ($x) { return $x / 0.0; };
    warm($f10, 3.0);
    foreach ([3.0, 0.0, NAN] as $v) { show($f10, $v); }
    $f11 = function ($x) { return $x / -0.0; };
    warm($f11, 3.0);
    foreach ([3.0, NAN] as $v) { show($f11, $v); }
    // string-numeric and other operands are never native
    $s1 = function ($a, $b) { return $a / $b; };
    warm($s1, 7, 2);
    show($s1, "7", 2); show($s1, 7, "2"); show($s1, "abc", 2); show($s1, null, 2); show($s1, true, 2); show($s1, 7.5, "2");
    show($s1, "1e2", "4"); show($s1, [], 1);
    $s2 = function ($a) { $s = "x"; $s .= $a; return $s; };
    warm($s2, 7);
    show($s2, 7); show($s2, 7.5); show($s2, -0.0);
    $s3 = function ($a) { $b = "abc"; $c = $b; return $a / 2; };
    warm($s3, 7);
    foreach ([7, 8, "7"] as $v) { show($s3, $v); }
}
run();
