<?php
function byv($a, $b, $c) { return [$a, $b, $c]; } function byr(&$a, $b) { $a .= '!'; return $b; }
function mixed_($a, &$b, $c, &$d) { $b = $a; $d = $c; return 1; }
function arr(array $x, $o) { $y = $x; $p = $o; return count($y); }
function retarr($x) { $l = [$x, $x]; $m = $l; return $l; } function retobj($o) { $q = $o; return $q; }
class S { public $p = [1, 2]; function m($a, $b = 5, ...$r) { return $a . $b . count($r); } function r(&$x) { $x++; } function h($arr, $obj, $s) { return count($arr) + strlen($s); } }
$f = 'byv'; $g = 'byr'; $h = 'mixed_'; $s = new S; $u = 'u'; $n = 1; $z = [1, [2]]; $str = str_repeat('k', 5);
var_dump(byv(1, 'lit', [1, 2]), byv($u, $n, $z), $f($u, $n, $z), $f(1, 'x', null), $f($undef ?? 3, $u . 'x', $n + 1));
var_dump($g($u, $n), $u, byr($u, 2), $u, $h($n, $b1, $u, $d1), $b1, $d1);
try { $g('lit', 1); } catch (Error $e) { echo $e->getMessage(), "\n"; }
var_dump(@$f($nope, 1, 2), $s->m($u, $n, $z, $str), $s->m($u), $s->r($n), $n, $s->h($z, $s, $str), $s->h($s->p, new S, 'abc'));
$r = &$u; $ra = [&$n]; var_dump(byv($r, $ra, $ra[0]), $f($r, $ra, 1), arr($z, $s), arr([], new stdClass), retarr($str), retarr(1), retobj($s) === $s, retobj(new S)->p);
var_dump(byv(b: 2, a: 1, c: 3), $f(...['c' => 1, 'a' => 2, 'b' => 3]), $s->m(b: 1, a: 2), array_map($f, [1], [2], [3]), call_user_func_array([$s, 'm'], [$u, $n]));
$method = 'm'; var_dump($s->$method($str, $z[0]), [$s, 'h']($z, $s, $u), (fn($a, &$b) => $b = $a)($str, $out), $out);
$gcd = []; for ($i = 0; $i < 20000; $i++) { $o = new stdClass; $o->self = $o; $o->a = [$i]; $t = retobj($o); $tt = retarr($o->a); arr($o->a, $o); $s->h($o->a, $o, $str); $f($o, $o->a, $str); unset($o, $t, $tt); }
var_dump(gc_collect_cycles() >= 0, memory_get_usage() < 8000000, $str, $z, $s->p);
