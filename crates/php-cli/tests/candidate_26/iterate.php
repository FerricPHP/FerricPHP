<?php
// foreach over arrays with and without holes, with every kind of variable to
// put the element in, and what the loop leaves behind.
class D { function __construct(public $n) {} function __destruct() { echo "~{$this->n} "; } }
function show(string $what, iterable $a) {
  echo $what, ':';
  foreach ($a as $v) echo ' ', is_object($v) ? $v->n : json_encode($v);
  echo ' |';
  foreach ($a as $k => $v) echo ' ', $k, '=', is_object($v) ? $v->n : json_encode($v);
  echo "\n";
}
$list = range(1, 9); $hash = ['a' => 1, 'b' => 'two', 'c' => 3.5, 'd' => [4], 5 => null, 'e' => true];
show('empty', []); show('list', $list); show('hash', $hash);
foreach ([[0], [8], [0, 1, 2], [4], [3, 4, 5, 8], range(0, 8)] as $holes) {
  $a = $list; foreach ($holes as $h) unset($a[$h]);
  show('list-' . implode(',', $holes), $a);
}
foreach ([['a'], ['e'], ['b', 'c'], ['a', 'c', 5, 'e'], array_keys($hash)] as $holes) {
  $a = $hash; foreach ($holes as $h) unset($a[$h]);
  show('hash-' . implode(',', $holes), $a);
}
// The array changed while it runs is not the one it runs over.
$a = $list; foreach ($a as $k => $v) { unset($a[$k + 1]); echo $v; } echo ' ', count($a), "\n";
$a = $hash; foreach ($a as $k => &$v) { if ($k === 'a') unset($a['b'], $a['d']); echo $k, ' '; } unset($v); echo count($a), "\n";
// What the variables held goes as the next element comes.
$v = new D('first'); $k = new D('key');
foreach ([1, new D('x'), 'str', new D('y'), [new D('z')]] as $k => $v) { echo $k, is_object($v) ? 'o' : gettype($v), ' '; }
echo '| '; unset($v); echo '| ';
$r = new D('ref'); $w = &$r; foreach ([1, 2] as $w) {} echo $r, "\n";
$gen = (function () { $a = [1, 2, 3, 4]; unset($a[1]); foreach ($a as $k => $v) { $x = yield $k => $v; if ($x) unset($a[3]); } })();
foreach ($gen as $k => $v) echo "$k=>$v "; echo "\n";
$n = 0; $big = array_fill(0, 1000, 'x'); for ($i = 0; $i < 1000; $i += 3) unset($big[$i]);
foreach ($big as $k => $v) $n += $k; echo $n, "\n";
foreach ($big as $v) $n++; echo $n, "\n";
// Values freed at the end of the loop's array.
(function () { foreach ([new D(1), new D(2)] as $o) { echo $o->n, ' '; } echo 'end '; })(); echo "\n";
(function () { $a = [new D(3), 7, new D(4)]; unset($a[1]); foreach ($a as $o) { echo $o->n, ' '; if ($o->n === 3) $a = null; } echo 'end '; })(); echo "\n";
