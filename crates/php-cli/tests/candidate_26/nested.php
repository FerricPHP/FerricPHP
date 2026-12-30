<?php
// Nested elements read and asked for: two reads in a row, all their failures.
set_error_handler(function ($n, $m, $f, $l) { echo "[$l: $m] "; return true; });
class AA implements ArrayAccess {
  function __construct(private $v) {}
  function offsetExists($o): bool { echo "has(", json_encode($o), ") "; return isset($this->v[$o]); }
  function offsetGet($o): mixed { echo "get(", json_encode($o), ") "; return $this->v[$o] ?? null; }
  function offsetSet($o, $v): void {}
  function offsetUnset($o): void {}
}
class P { public $d = ['x' => ['y' => 'prop', 1 => 'one']]; public $s = 'str'; static $t = ['x' => ['y' => 'static']];
  function f($k, $l) { return $this->d[$k][$l]; } function g($k, $l) { return $this->d[$k][$l] ?? 'none'; } }
function made() { return ['x' => ['y' => rand(5, 5), 'o' => new AA([1, 2])]]; }
$y = 'deep'; $ref = ['y' => 'by ref', 1 => 'one'];
$a = ['x' => ['y' => 1, 'z' => ['w' => ['v' => 'four']], 0 => 'zero', 7 => 'seven', '' => 'blank', 'n' => null],
  5 => ['y' => &$y, 3 => 'three'], 'r' => &$ref, 's' => 'string', 'e' => [], 'null' => null, 'i' => 12, 't' => true,
  'o' => new AA(['y' => ['q' => 'aa'], 0 => 'aa0']), 'f' => 1.5];
$keys = ['x', 5, 'r', 's', 'e', 'null', 'i', 't', 'o', 'f', '5', 'gone', 6];
$subs = ['y', 0, 7, '7', '', 'n', 'gone', 3, 1, -1, null, true, 1.0];
foreach ($keys as $k) foreach ($subs as $l) {
  echo json_encode([$k, $l]), ': ';
  try { echo json_encode($a[$k][$l]), ' '; } catch (Throwable $e) { echo get_class($e), ':', $e->getMessage(), ' '; }
  try { echo json_encode($a[$k][$l] ?? 'none'), ' '; } catch (Throwable $e) { echo get_class($e), ':', $e->getMessage(), ' '; }
  echo json_encode(isset($a[$k][$l])), "\n";
}
echo $a['x']['y'], $a['x'][0], $a['x']['z']['w']['v'], $a[5]['y'], $a['r']['y'], $a['r'][1], $a['s'][0], $a['s'][-1], "\n";
echo $a['x']['z']['gone']['v'] ?? 'none', $a['x']['z']['w']['v'] ?? 'none', $a['x']['gone']['w']['v'] ?? 'none', "\n";
echo $undef['x']['y'] ?? 'undef', ' ', $a[$undef]['y'] ?? 'undef', ' ', $a['x'][$undef] ?? 'undef', ' ', $a['gone'][$undef] ?? 'undef', "\n";
echo json_encode($undef['x']['y']), "\n"; echo json_encode($a[$undef]['y']), "\n"; echo json_encode($a['x'][$undef]), "\n";
echo json_encode($a['gone']['y']), json_encode($a['null']['y']), json_encode($a['i']['y']), "\n";
try { echo $a[[]]['y']; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo $a['x'][new P]; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo $a['s']['y']; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
// A temporary container: a call's array, a property, a static one, a literal.
echo made()['x']['y'], made()['x']['o'][1], made()['x']['gone'] ?? 'none', "\n";
$p = new P; $k = 'x'; $l = 'y';
echo $p->d['x']['y'], $p->d[$k][1], $p->f('x', 'y'), $p->g('q', 'y'), P::$t[$k][$l], $p->d['s']['y'] ?? 'none', "\n";
echo ['x' => ['y' => 'lit']][$k][$l], (true ? $a : [])['x']['y'], "\n";
echo $GLOBALS['a']['x']['y'], "\n";
// The array in between is nobody's: neither copied nor kept.
$inner = [rand(1, 1), 2]; $b = ['k' => $inner]; $v = $b['k'][1]; debug_zval_dump($inner); $w = $b['k']; debug_zval_dump($w);
$m = [[['q' => [1, 2, 3]]]]; $s = $m[0][0]['q']; $s[] = 4; echo json_encode([$m, $s]), "\n";
$n = [[1, 2], [3, 4]]; $sum = 0; for ($i = 0; $i < 2; $i++) for ($j = 0; $j < 2; $j++) $sum += $n[$i][$j] * $n[$j][$i]; echo $sum, "\n";
foreach ([0, 1, 2] as $i) { $n[$i][$i] = $n[$i][$i] ?? 9; } echo json_encode($n), "\n";
