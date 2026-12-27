<?php
// Long keys built at run time
$long = 'Illuminate\Contracts\Container\Container';
$a = [$long => 'c', $long . 'X' => 'x', substr($long, 0, 32) => 32, substr($long, 0, 33) => 33, substr($long, 0, 31) => 31];
foreach ([0, 31, 32, 33, 34, 40] as $n) { $k = implode('', str_split(substr($long, 0, $n ?: null) . ($n ? '' : 'X'), 5)); var_dump($a[$k] ?? null, isset($a[$k]), array_key_exists($k, $a)); }
$k = strrev(strrev('Illuminate\Contracts\Container\ContaineR')); var_dump(isset($a[$k]), $a[$k] ?? 'none');
function f() { return ['p' => [1, 'q' => [2, 3]], 'r' => null]; }
var_dump(f()['p']['q'][1], isset(f()['r']), isset(f()['p']['q']));
[$x, ['y' => $y, 'z' => $z]] = [1, ['y' => 2, 'z' => 'zz']]; ['m' => $m, 'n' => $n] = ['m' => &$x, 'n' => 5]; var_dump($x, $y, $z, $m, $n);
set_error_handler(function ($n, $m) { echo "[$m]\n"; });
[$p, $q] = [1]; var_dump($q); [$p] = null; var_dump($p); ['5' => $five] = [5 => 'five']; var_dump($five);
class D { public function __construct(public $n) {} public function __destruct() { echo "~{$this->n}\n"; } }
function mk($n) { return new D($n); }
$o = mk(1); if ($o = mk(2)) echo "two\n"; $r = &$o; if (($o = mk(3)) && $r->n === 3) echo "three\n"; unset($r); $s = ($t = mk(4)); $t = null; echo "kept\n"; $s = null; $o = null;
function s($v) { return $v; }
foreach (['', '0', '00', ' ', 'a', [], [0], '0.0', 1.5, 0.0, null] as $v) { echo s($v) ? 1 : 0, (function () use ($v) { if ($v) return 'T'; return 'F'; })(), !s($v) ? 'n' : 'y', ' '; if (s($v)) echo '+'; } echo "\n";
foreach ([['abc', ['x', 'abc']], ['abc', [0]], ['abc', [true]], ['abc', [false, null, [], 5]], ['INF', [INF]], ['created_at_col', ['created_at', 'created_at_col']], ['abc', ['ABC']], ['e', ['1', 'e']], ['1e1', ['10']], ['abc', [1.5, 'abc']], ['', [null]], ['a', []], ['Illuminate\Contracts\Container\A', ['Illuminate\Contracts\Container\B', 'Illuminate\Contracts\Container\A']]] as [$n, $h]) echo in_array($n, $h) ? 1 : 0;
$h = ['a' => 'one', 'b' => 'two', 'c' => 'three']; unset($h['a']); echo in_array('one', $h) ? 1 : 0, in_array('two', $h) ? 1 : 0; $ref = 'four'; $h[] = &$ref; echo in_array('four', $h) ? 1 : 0, "\n";
function none() {} #[Attribute] class A {} #[A] function one() {}
$f = new ReflectionFunction('none'); var_dump($f->getAttributes(), $f->getAttributes('Nope'), count((new ReflectionFunction('one'))->getAttributes()), count((new ReflectionFunction('one'))->getAttributes('B')));
foreach ([['Nope', 2], ['Nope', 4]] as $args) try { $f->getAttributes(...$args); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
$db = new PDO('sqlite::memory:'); $row = $db->query("SELECT 1 AS a, 'x' AS b, 2 AS a, 3 AS \"7\", NULL AS n")->fetch(PDO::FETCH_OBJ); var_dump($row, isset($row->n), $row->{'7'}, (array) $row);
