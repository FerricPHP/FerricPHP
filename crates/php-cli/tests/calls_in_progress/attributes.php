<?php
#[Attribute(Attribute::TARGET_ALL)]
class A {
    function __construct(public $x) {
        array_map(function ($y) { trigger_error("in a callback of the constructor $y"); }, [$x]);
        if (Fiber::getCurrent()) Fiber::suspend();
        trigger_error("in the constructor $x");
    }
}
#[A(1)] function f1() {}

#[A(2)]
function f2() {}
class T {
    function __toString() { trigger_error('in __toString()'); return 'x'; }
    function __get($n) { trigger_error("in __get($n)"); return 1; }
}
set_error_handler(function ($n, $m, $f, $l) {
    echo "$m, line $l\n";
    foreach (debug_backtrace() as $t) echo '  ', preg_replace('/\{closure.*/', '{closure}', $t['function']), ' ', $t['line'] ?? '-', "\n";
    return true;
});
echo "== without a fiber\n";
(new ReflectionFunction('f1'))->getAttributes()[0]->newInstance();
$mk = fn($n) => new Fiber(function () use ($n) { (new ReflectionFunction($n))->getAttributes()[0]->newInstance(); });
foreach ([[0, 1], [1, 0]] as $order) {
    echo "== fibers end ", implode($order), "\n";
    $fs = [$mk('f1'), $mk('f2')];
    foreach ($fs as $f) $f->start();
    trigger_error('main');
    array_map(function ($x) { trigger_error('in array_map()'); }, [1]);
    echo $undefined, (new T)->foo, new T, strlen(new T), "\n";
    foreach ($order as $k) $fs[$k]->resume();
    trigger_error('after');
}
