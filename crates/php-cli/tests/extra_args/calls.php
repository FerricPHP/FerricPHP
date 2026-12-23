<?php
namespace N;
class O { public $p = 'p'; public $a = [3,1,2]; public $n = null; private $m = []; function __call($n, $x) { return $n . json_encode($x); }
  function v(&...$r) { foreach ($r as &$x) $x = 'r'; return count($r); }
  function mix($a, &$b, ...$c) { $b = [$a, $b, $c]; return func_get_args(); }
  static function dflt($a = 1, ...$c) { $l1 = 1; $l2 = [$a]; $c[] = $l1; return [func_num_args(), $a, $c, $l2]; } }
function refs(&...$r) { foreach ($r as $k => &$x) $x = $k; }
function few($a) { $z = $a . 'z'; unset($a); return [func_get_args(), $z]; }
function none() { return func_get_args(); }
function typed(int $a, string ...$s) { return [$a, $s]; }
function late($a) { $a = 'changed'; $b = new \stdClass; return func_get_args(); }
$o = new O; $q = [new O, 'k' => ['z' => [5, 4]]];
echo json_encode([sort($o->a), $o->a, end($o->a), current($o->a), count($o->a), strtoupper($o->p), array_push($q['k']['z'], $o->p, $o->n), $q['k']['z']]), "\n";
echo json_encode([$o->mix($o->p, $o->a, $o->n, $q['k'], 7), $o->a, $o->v($o->fresh, $q['new']['deep'], $o->p), $o->p, $q]), "\n";
echo json_encode([$o->magic($o->p, $q['k']), few($o->p, $q, $o->p . 'x', [1]), none($o, 1.5, "s$o->p"), late($o->p, $q, 3)]), "\n";
echo json_encode([O::dflt(), O::dflt(1), O::dflt(1, 2, $o->p . 'c', [$o->n]), O::dflt(...[1, 2, 3]), O::dflt(5, x: $o->p, y: 2)]), "\n";
echo json_encode([typed(1), typed('2', 3, 'b')]), "\n"; try { typed(1, 'a', []); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
$s = 'abc'; echo json_encode([preg_match('/b/', $o->p . $s, $o->m2), $o->m2, preg_match('/(b)/', $s, $q['m']), $q['m']]), "\n";
$ms = [[3, 1, 2], [1, 2, 3]]; array_multisort($ms[0], $ms[1]); echo json_encode($ms), "\n";
$vars = []; $args = implode(', ', array_map(fn($i) => "\$v[$i]", range(0, 69))); $cvs = implode(', ', array_map(fn($i) => "\$w$i", range(0, 69)));
$v = []; eval("namespace N; late_refs($args); late_refs($cvs); \$o->v($args); echo json_encode([\$v, \$w0, \$w63, \$w64, \$w65, \$w69]), \"\\n\"; function late_refs(&...\$r) { foreach (\$r as \$k => &\$x) \$x = \$k; }");
eval("namespace N; if (1) { function cond(&...\$r) { foreach (\$r as \$k => &\$x) \$x = -\$k; } } cond($args); cond($cvs); echo json_encode([\$v, \$w0, \$w63, \$w64, \$w65, \$w69]), \"\\n\";");
class D { function __construct(public $n) {} function __destruct() { echo "~$this->n"; } }
function drop1() { echo '['; } drop1(new D(1), new D(2)); echo "]\n"; function keep($a) { return 1; } keep(new D(3), new D(4)); echo "\n";
function gen($a) { yield from func_get_args(); } foreach (gen(1, new D(5), 'x') as $x) echo is_object($x) ? 'o' : $x; unset($x); echo "\n";
function rec($n) { return $n ? rec($n - 1, $n, "a$n") + count(func_get_args()) : func_num_args(); } echo rec(500), "\n";
function thrower() { throw new \Exception('t'); } try { thrower(new D(6), [1]); } catch (\Exception $e) { echo count($e->getTrace()[0]['args'] ?? []), "\n"; } unset($e); echo "\n";
function vari(...$a) { return $a; } $r = 1; $rr = &$r; $t = [&$r]; $z = vari($r, $t[0], ...$t); $r = 2; echo json_encode($z), json_encode(vari()), "\n";
$c = function ($a) { return [$this::class, func_get_args()]; }; echo json_encode($c->call($o, 1, 2, "x$r")), json_encode((new class { function __invoke() { return func_get_args(); } })(1, "y$r")), "\n";
array_map('N\few', [1]); usort($o->a, fn() => 0); echo json_encode(array_map(function () { return func_get_args(); }, [1, 2], ['a', 'b'])), "\n";
