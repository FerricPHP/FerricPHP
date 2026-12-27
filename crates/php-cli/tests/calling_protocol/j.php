<?php
// Jumps on a value, comparisons with a result, and plain assignments.
function truth($v) { $r = ''; if ($v) { $r .= 'T'; } else { $r .= 'F'; } if (!$v) { $r .= 'n'; } $r .= $v ? 'a' : 'b'; $r .= ($v && $r) ? 'c' : 'd'; $r .= ($v || 0) ? 'e' : 'f'; $i = 0; while ($v) { if (++$i > 2) break; } $r .= $i; do { $i++; } while ($v && $i < 6); return $r . $i; }
class S { function __toString() { return ''; } }
foreach ([null, false, true, 0, 1, -1, PHP_INT_MIN, 0.0, -0.0, 0.1, NAN, '', '0', '00', 'a', [], [0], new stdClass, new S, 1e-320] as $v) echo truth($v), "\n";
function undef() { if ($u) { echo "no\n"; } while ($w) { break; } $x = $u2 ? 1 : 2; return $x; }
var_dump(undef());
function cmp($a, $b) { return [$a < $b, $a <= $b, $a == $b, $a != $b, $a > $b, $a >= $b, ($a < $b) === ($b > $a), ($a == $b) + 1]; }
$vals = [0, 1, -1, PHP_INT_MAX, PHP_INT_MIN, 1.5, -0.0, NAN, INF, '1', 'a', null, true, [1], 9007199254740993, 9007199254740992.0];
foreach ($vals as $a) foreach ($vals as $b) echo json_encode(cmp($a, $b)), "\n";
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "d{$this->n} "; } }
function assign($v, $w) {
    $a = 1; $b = $a; $c = 'lit'; $d = $c; $e = $v; $f = $w; $a = $v; $a = 2.5; $a = $c; $a = null; $a = $w; $w = 5; $e = $e; $g = $v . 'x'; $g = 7; $g = $v . 'y'; $g = $g;
    $o = new D(1); $o = 3; echo "| "; $o = new D(2); $p = $o; $o = null; echo "| "; $p = 'str'; echo "| ";
    $r = &$a; $r = 9; $a = $b; $s = [1, 2]; $t = $s; $t = 4; $s = $c; $q = $nope; $q = $q;
    return [$a, $b, $c, $d, $e, $f, $g, $o, $p, $r, $s, $t, $w, $q];
}
class V { function __toString() { return 'V'; } }
var_dump(assign('v', [1]), assign(new V, 2));
function gl() { global $G; $G = 1; $G = 'two'; static $st = 0; $st = $st + 1; $l = $st; return $l; }
gl(); var_dump(gl(), $G);
function typed(int &$x, $v) { $x = 5; try { $x = $v; } catch (TypeError $e) { echo "TE\n"; } return $x; }
class H { public int $p = 1; } $h = new H; var_dump(typed($h->p, 'abc'), typed($h->p, '12'), $h->p);
function loop($n) { $i = 0; $s = 0; while (true) { if ($i >= $n) { break; } $j = $i; $s = $s + $j; $ok = $j < 10; if ($ok) { $s = $s - 1; } $i = $i + 1; } for (;;) { if (!$s) break; $s = 0; } return [$i, $s]; }
var_dump(loop(100000));
