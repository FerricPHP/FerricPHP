<?php
function many($a, $b = 2, $c = [3], ...$r) { $l1 = $a; $l2 = $b; return [$a, $b, $c, $r, isset($l3)]; }
function typed(int $a, ?string $b = null, int|float $c = 1.5) { return [$a, $b, $c]; }
function extra($a) { return func_get_args(); } function loc() { $a; $b = 1; return compact('b') + ['a' => isset($a)]; }
#[\Deprecated] function dep() { return 1; } function tick_() { static $n = 0; return ++$n; }
function thrower() { throw new RuntimeException('x'); } function deep($n) { return $n > 0 ? deep($n - 1) : debug_backtrace()[0]['function']; }
class V { function __call($n, $a) { return [$n, $a]; } static function __callStatic($n, $a) { return [$n, $a]; } function m($x = 1) { return $x; } private function p() { return 'p'; } function callp() { return $this->p(); }
  function gen() { yield 1; yield 2; } function __invoke($q) { return $q * 2; } }
var_dump(many(1), many(1, 'b'), many(1, 2, 3, 4, 5), typed(1), typed('2', 's', 3), extra(1, 2, 3), extra(0), loc());
try { typed(); } catch (Error $e) { echo $e->getMessage(), "\n"; } try { typed('x'); } catch (Error $e) { echo $e->getMessage(), "\n"; }
@dep(); try { thrower(); } catch (Exception $e) { echo get_class($e), ' ', $e->getLine(), ' ', $e->getTrace()[0]['function'], "\n"; }
$v = new V; var_dump($v->nope(1, 2), V::snope(3), $v->m(), $v->m(4), $v->callp(), iterator_to_array($v->gen()), $v(4), deep(50), tick_(), tick_());
$arr2 = [3, 1]; $fn = "many"; $cl = fn($a, $b = 9) => $a + $b; var_dump($fn(7), $cl(1), $cl(1, 2), array_map($cl, [1, 2]), usort($arr2, fn($a, $b) => $a <=> $b), (new ReflectionFunction('many'))->invoke(5));
function sig() { pcntl_signal(SIGUSR1, function () { echo "sig\n"; }); pcntl_async_signals(true); posix_kill(posix_getpid(), SIGUSR1); return many(0)[0]; } var_dump(sig());
function rec2($n) { if ($n == 0) return 0; $x = str_repeat('a', 10); return 1 + rec2($n - 1); } var_dump(rec2(3000));
function inf($n) { return inf($n + 1); } set_time_limit(0);
$t = 0; for ($i = 0; $i < 30000; $i++) { $t += many($i)[0] + typed($i)[0] + $v->m($i) + $cl($i) + count(extra($i, 1)) + tick_(); } echo $t, "\n";
ini_set('memory_limit', '8M'); function eat($n) { $a = []; for ($i = 0; $i < $n; $i++) { $a[] = str_repeat('x', 1000); } return count($a); } echo eat(100), "\n"; eat(1000000);
