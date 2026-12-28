<?php
function lines(array $t): string { return implode(' ', array_map(fn($f) => $f['function'] . ':' . ($f['line'] ?? '-'), $t)); }
// A backtrace shows every generator of a chain, however deep.
function deep($d) {
    if ($d) { yield from deep($d - 1); return; }
    yield 1;
    $t = debug_backtrace(); echo count($t), ' ', $t[0]['line'], ' ', $t[1]['line'], ' ', $t[count($t) - 1]['line'], ' ', $t[count($t) - 1]['args'][0], "\n";
    throw new Exception('x');
}
foreach ([1, 63, 64, 65, 300] as $n) { try { foreach (deep($n) as $v); } catch (Exception $e) { echo count($e->getTrace()), ' ', lines(array_slice($e->getTrace(), -2)), "\n"; } }
// The generator that ends the wait of another leaf: the trace of its exception.
function r() { yield 1; throw new Exception('r'); }
function m($r) { try { yield from $r; } catch (Exception $e) { echo get_class($e), ' ', lines($e->getTrace()), "\n"; yield 'm'; } }
function l($m) { yield from $m; }
function top($l) { yield from $l; }
foreach ([fn($m) => $m, fn($m) => l($m), fn($m) => top(l($m))] as $f) {
    $r = r(); $a = m($r); $b = $f(m($r)); $a->current(); $b->current(); $a->next(); echo $b->current(), "\n";
}
// What a frame held is released once it is left: a destructor sees the delegating generators.
class D { function __construct(public $n) {} function __destruct() { echo $this->n, ' ', lines((new Exception)->getTrace()), "\n"; } }
function held() { $d = new D('held'); yield 1; return 2; }
function mid() { $x = yield from held(); echo $x, "\n"; yield 3; }
foreach (top(l(mid())) as $v) echo $v, "\n";
// Calls in preparation at a yield, in a chain.
function f(...$a) { return implode(',', $a) . ' ' . lines(debug_backtrace()); }
function g1() { $x = yield 'g1'; return f($x, yield 'a', yield 'b'); }
function g2() { echo f(1, yield from g1(), yield 'c'), "\n"; }
$g = l(g2()); $g->current(); foreach ([10, 20, 30, 40] as $i) echo $g->send($i) ?? 'null', "\n";
// throw() into a chain, caught at one level or by none.
function inner() { try { yield 1; yield 2; } finally { echo 'finally ', lines(debug_backtrace()), "\n"; } }
function outer() { try { yield from inner(); } catch (LogicException $e) { echo 'caught ', lines($e->getTrace()), "\n"; yield 'after'; } }
$g = top(l(outer())); $g->current(); echo $g->throw(new LogicException('t')), "\n"; $g->next(); var_dump($g->valid());
$g = top(l(outer())); $g->current(); try { $g->throw(new RangeException('t')); } catch (RangeException $e) { echo 'out ', lines($e->getTrace()), "\n"; } var_dump($g->valid());
// Two that wait for the same one take turns; the one that runs can't be resumed, or delegated to by itself.
function shared() { for ($i = 1; $i < 7; $i++) yield $i; return 'end'; }
function w($s, $n) { $r = yield from $s; yield "$n $r"; }
$s = shared(); $a = l(w($s, 'a')); $b = top(l(w($s, 'b')));
$a->current(); $b->current(); for ($i = 0; $i < 4; $i++) { $a->next(); $b->next(); echo $a->current(), ' ', $b->current(), "\n"; }
function self() { global $me, $leaf; try { $leaf->next(); } catch (Error $e) { echo $e->getMessage(), ' ', lines($e->getTrace()), "\n"; } yield 1; try { yield from $leaf; } catch (Error $e) { echo $e->getMessage(), "\n"; } yield 2; }
$me = self(); $leaf = top(l($me)); foreach ($leaf as $v) echo $v, "\n";
// Destroyed in the middle of a run, from inside: nothing breaks.
function gone() { global $top; $top = null; gc_collect_cycles(); yield 1; echo lines(debug_backtrace()), "\n"; try { yield 2; } finally { echo "gone finally\n"; } }
$top = top(l(gone())); foreach ($top as $v) { echo $v, "\n"; if ($v == 2) break; } unset($v); echo "end\n";
// A fiber that waits inside a chain, and is let go there.
$fb = new Fiber(function () { foreach (top(l((function () { try { yield Fiber::suspend('s'); } finally { echo 'fiber ', lines(debug_backtrace()), "\n"; } })())) as $v) echo $v, "\n"; });
echo $fb->start(), "\n"; $fb->resume('r'); $fb = new Fiber(function () { foreach (top(l((function () { try { Fiber::suspend('s'); yield 1; } finally { echo 'fiber ', lines(debug_backtrace()), "\n"; } })())) as $v); });
$fb->start(); unset($fb); gc_collect_cycles(); echo "done\n";
