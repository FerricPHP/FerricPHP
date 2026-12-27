<?php
class D { public function __construct(public string $n, public bool $throws = false) {}
    public function __destruct() { echo "~$this->n "; if ($this->throws) { throw new Exception("thrown by $this->n"); } } }
function made(string ...$names) { return array_map(fn($n) => new D($n), $names); }
function ints(int $n) { return $n ? range(1, $n) : []; }
foreach (made('a', 'b') as $o) { echo $o->n, ' '; } echo "after\n"; unset($o); echo "\n";
foreach (made('c', 'd') as $k => $o) { if ($k === 0) { break; } } echo "broken off\n"; $o = null; echo "\n";
function found() { foreach (made('e', 'f', 'g') as $o) { if ($o->n === 'f') { return $o; } } }
$r = found(); echo "returned $r->n\n"; $r = null; echo "\n";
function thrown() { foreach (made('h', 'i') as $o) { throw new Exception("in the loop at $o->n"); } }
try { thrown(); } catch (Exception $e) { echo $e->getMessage(), "\n"; $e = null; } echo "\n";
try { foreach ([new D('j', true), 1] as $v) { $v = null; echo "step\n"; } echo "not reached\n"; } catch (Exception $e) { echo $e->getMessage(), ' on line ', $e->getLine(), "\n"; }
$n = 0;
foreach (ints(3) as $i) { foreach (ints($i) as $j) { foreach (array_keys(['x' => 1, 'y' => 2]) as $k) { if ($j === 2) { continue 2; } if ($i === 3) { continue 3; } $n += $i * $j; } } }
echo $n, "\n";
foreach (ints(0) as $i) { echo "never\n"; }
foreach ([[1, [2]], [3, [4]]] as [$p, [$q]]) { echo $p, $q, ' '; }
$kept = ints(3); foreach ($kept as $i) { $kept[] = $i; } echo count($kept), "\n";
$held = null; foreach (($held = ints(2)) as $i) { $held = null; echo $i, ' '; } var_dump($held);
foreach (ints(2) as &$ref) { $ref *= 2; echo $ref, ' '; } unset($ref);
foreach (new ArrayIterator(made('k')) as $o) { echo $o->n, ' '; } $o = null; echo "\n";
function gen() { try { foreach (made('l', 'm') as $o) { yield $o->n; } } finally { echo 'finally '; } }
foreach (gen() as $v) { echo $v, ' '; break; } echo "generator gone\n";
$g = gen(); echo $g->current(), ' '; $g = null; echo "\n";
$self = []; $self[0] = &$self; $c = fn() => [$self, new D('n')]; foreach ($c() as $v) { echo is_array($v) ? 'array ' : 'object '; } $v = null; echo "end\n";
$m = memory_get_usage(); for ($i = 0; $i < 200; $i++) { foreach (ints(50) as $v) { if ($v === 20) { break; } } } var_dump(memory_get_usage() - $m < 5000);
