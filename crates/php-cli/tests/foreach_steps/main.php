<?php
// What a step of foreach does with what its variables held before.
class D { public function __construct(public string $n) {} public function __destruct() { echo "~", $this->n, " "; } }
function s($x) { return is_object($x) ? get_class($x) . ':' . $x->n : json_encode($x); }

function values(array $a, $v) {
    foreach ($a as $v) { echo s($v), ' '; }
    echo '| ', s($v), "\n";
}
function both(array $a, $k, $v) {
    foreach ($a as $k => $v) { echo s($k), '=>', s($v), ' '; }
    echo '| ', s($k), ' ', s($v), "\n";
}
$str = str_repeat('ab', 3); $arr = [$str, [1]]; $list = [1, $str, 2.5, null, $arr, $arr, true];
$hash = ['k' . $str => $str, 7 => $arr, 'z' => new D('in'), -3 => null, 'k2' . $str => $str];
unset($list[3], $hash[7]);
foreach ([null, 5, $str, $arr, [], str_repeat('x', 2), [str_repeat('y', 2)], new D('old'), $hash['z']] as $old) {
    values($list, $old); values($hash, $old); values([], $old); both($list, $old, $old); both($hash, $old, $old); both([], 1, $old);
}
unset($old);
echo "-- last handles\n";
function last() {
    $v = new D('v'); $k = new D('k');
    foreach (['a' => 1, 'b' => 2] as $k => $v) { echo $k, $v, ' '; }
    $v = [new D('w')];
    foreach ([3, 4] as $v) { echo $v, ' '; }
    $k = [new D('x')]; $v = &$k;
    foreach (['c' => 5] as $k => $v) { echo s($k), s($v), ' '; }
    echo "\n";
}
last();
echo "-- the same value in both\n";
function same() {
    $x = str_repeat('q', 3); $k = $x; $v = $x; unset($x);
    foreach (['a' . strlen($k) => 1, 'b' => $k] as $k => $v) { echo $k, '=', $v, ' '; }
    foreach ([[$v, $v], [$k, $v]] as $k) { foreach ($k as $k => $v) { echo $k, '=', $v, ' '; } }
    echo "\n";
}
same();
echo "-- the array itself, references, a cycle\n";
function own(array $a) { foreach ($a as $a) { echo s($a), ' '; } echo s($a), "\n"; }
own([1, $arr, $str]);
$r = [1, 2]; foreach ($r as &$e) { $e *= 2; } foreach ($r as $e) { echo $e, ' '; } echo s($r), "\n"; unset($e);
$ref = 'before'; $w = &$ref; foreach ([1, $str] as $w) { echo $ref, ' '; } unset($w); echo "\n";
$c = []; $c[0] = &$c; $c[1] = 'one'; $n = 0; foreach ($c as $i => $x) { $n += is_array($x) ? 1 : 10; } echo $n, "\n"; unset($c, $x);
$h = ['a' => 1, 'b' => 2, 'c' => 3]; foreach ($h as $k => $v) { if ($k === 'a') { unset($h['b']); $h['d'] = 4; } echo $k, $v, ' '; } echo s($h), "\n";
foreach ([[1, [2, $str]], [3, [4, 'l']]] as [$p, [$q, $s]]) { echo $p, $q, $s, ' '; } echo "\n";
var_dump(gc_collect_cycles() >= 0);
