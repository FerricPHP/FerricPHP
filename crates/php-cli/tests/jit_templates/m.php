<?php
// Generator methods called on an object: the builtin method call's own path.
function counter($from) { $x = $from; while (true) { $got = yield $x => $x * 2; if ($got === 'stop') { return 'stopped'; } $x += $got ?? 1; } }
function tracer() { yield 1; echo (new Exception('in gen'))->getTraceAsString(), "\n"; debug_print_backtrace(); yield 2; }
function thrower() { try { yield 1; } catch (LogicException $e) { echo "caught ", $e->getMessage(), "\n"; yield 99; } throw new RuntimeException('from gen'); }
function inner() { $r = yield 'i1'; echo "inner got $r\n"; return 'inner-ret'; }
function outer() { $v = yield from inner(); echo "outer got $v\n"; yield 'o1'; }
function selfref() { global $sg; yield 1; try { $sg->next(); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } yield 2; }
class D { function __construct(public $n) {} function __destruct() { echo "D{$this->n} gone\n"; } }
function holder($d) { try { yield $d->n; yield 2; } finally { echo "finally {$d->n}\n"; } }
function show(callable $f) {
    try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
for ($n = 0; $n < 3; $n++) {
    $g = counter(10);
    var_dump($g->current(), $g->key(), $g->valid());
    var_dump($g->send(5), $g->key());
    $g->next();
    var_dump($g->current());
    show(fn() => $g->rewind());
    show(fn() => $g->getReturn());
    var_dump($g->send('stop'), $g->valid(), $g->getReturn(), $g->current(), $g->key());
    show(fn() => $g->send(1));
    $t = tracer();
    $t->current(); $t->next(); var_dump($t->current());
    $th = thrower();
    $th->current();
    show(fn() => $th->throw(new LogicException('L')));
    show(fn() => $th->next());
    show(fn() => $th->valid());
    show(fn() => $th->throw(new LogicException('late')));
    $o = outer();
    var_dump($o->current(), $o->send('S'), $o->valid());
    $o->next(); var_dump($o->valid(), $o->current());
    $sg = selfref(); $sg->current(); $sg->next(); var_dump($sg->current());
    $h = holder(new D($n));
    var_dump($h->current());
    $h->next();
    unset($h);
    echo "after unset\n";
    var_dump(holder(new D(100 + $n))->current());
    $h2 = holder(new D(200 + $n)); $h2->current(); $h2 = null;
    show(fn() => (fn() => yield 1)()->send(...)(3));
    $m = 'current'; show(fn() => counter(7)->$m());
    show(fn() => call_user_func([counter(8), 'key']));
    show(fn() => counter(1)->send());
    show(fn() => counter(1)->throw('x'));
}
$fiber = new Fiber(function () { $g = (function () { $x = yield 1; Fiber::suspend('sus'); yield $x; })(); $g->current(); return $g->send('v'); });
var_dump($fiber->start()); gc_collect_cycles(); $fiber->resume(); var_dump($fiber->getReturn());
echo "done\n";
