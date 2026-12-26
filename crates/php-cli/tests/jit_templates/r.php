<?php
function k1() { return 1; } function k2() { return "lit"; } function k3() { return [1, 2]; } function k4() { return null; }
function v1($a) { return $a; } function v2($a, $b) { $c = $a . $b; return $c; } function v3($a) { $x = [$a]; $y = new stdClass; $y->a = $x; return $a; }
function v4($a) { return $b; } function v5(&$a) { return $a; } function v6($a) { $r = &$a; return $a; } function v7($a) { return $a; }
function t1($a, $b) { return $a + $b; } function t2($a) { return $a . "x"; } function t3($a) { return [$a, $a]; } function t4($a) { return new ArrayObject([$a]); }
function many($a, $b, $c, $d, $e, $f, $g, $h, $i, $j, $k, $l, $m, $n, $o, $p, $q, $r) { $z = $a . $r; return $z; }
function &rr(array &$a) { return $a[0]; }
class D { public $v = 3; function __destruct() { echo "dtor {$this->v}\n"; } function get() { return $this->v; } function me() { return $this; } static function st($x) { return $x * 2; }
  function hold($o) { $tmp = $o; return 5; } }
function drop() { $d = new D; $d->v = 9; return 7; }
function dropstr($n) { $s = str_repeat('a', $n); $t = $s; $u = [$s]; return strlen($s); }
function g() { yield 1; return 2; }
function ex($a) { try { return $a; } finally { echo "fin\n"; } }
function noret($a) { $a++; }
var_dump(k1(), k2(), k3(), k4(), v1(5), v1("s"), v1([1]), v1(new stdClass), v2("a", "b"), v3("q"));
var_dump(@v4(1)); $q = 4; var_dump(v5($q), v6(8), v7(1.5), t1(1, 2), t2("y"), t3(2), t4(3)->count());
var_dump(many(1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18));
$arr = [1]; $ref = &rr($arr); $ref = 5; var_dump($arr);
$d = new D; var_dump($d->get(), $d->me() === $d, D::st(4), (new D)->get(), $d->hold(new D));
var_dump(drop(), dropstr(10)); k1(); v1("unused"); t2("unused"); drop(); noret(1); var_dump(noret(2));
$c = function ($x) use ($d) { return $x + $d->v; }; var_dump($c(1), array_map(fn($x) => $x * 2, [1, 2]), array_map('v1', ['a']));
$gen = g(); foreach ($gen as $v) {} var_dump($gen->getReturn(), ex(4));
var_dump(call_user_func('t1', 1, 2), (function () { return func_get_args(); })(1, 2, 3), v1(...[1, 2, 3]));
function rec($n) { return $n ? rec($n - 1) + 1 : 0; } var_dump(rec(500));
function thr($a) { $o = new D; $o->v = 'thr'; throw new Exception("e"); return $a; } try { thr(1); } catch (Exception $e) { echo "caught\n"; }
$s = 0; $str = ''; for ($i = 0; $i < 30000; $i++) { $s += t1($i, 1) + v1($i) + k1() + strlen(v2('a', 'b')) + $d->get() + dropstr(3); $str = v1($str . 'x'); } echo $s, ' ', strlen($str), "\n";
echo memory_get_usage() < 4000000 ? "mem ok\n" : "mem high\n";
