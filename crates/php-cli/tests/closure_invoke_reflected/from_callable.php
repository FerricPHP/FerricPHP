<?php
class P { function &__call($n, $a) { $r = $n . json_encode($a); return $r; } static function __callStatic($n, $a) { return "static $n" . json_encode($a); } function real(int $a, &...$b): int { return $a; } }
$p = new P;
$made = ['method' => Closure::fromCallable([$p, 'undefined']), 'static' => Closure::fromCallable('P::undefined'), 'class' => Closure::fromCallable(['P', 'other']),
    'syntax' => $p->undefined(...), 'declared' => Closure::fromCallable([$p, 'real']), 'function' => Closure::fromCallable('strlen')];
foreach ($made as $how => $f) {
    foreach (['itself' => $f, 'bound' => @Closure::bind($f, $p) ?? $f, 'clone' => clone $f] as $which => $c) {
        $r = new ReflectionFunction($c); $m = new ReflectionMethod($c, '__invoke');
        echo "$how $which: ", json_encode([$r->name, $r->getNumberOfParameters(), $r->isVariadic(), $r->returnsReference(), $r->isStatic(), $r->getExtensionName(), $m->getNumberOfParameters(), $m->isVariadic(), $m->returnsReference()]), "\n";
    }
    echo $r, $m;
    if ($how != 'declared' && $how != 'function') { echo json_encode([$c(1, 2), $r->invoke(1), $r->invoke(), $m->invoke($c, 3)]), "\n"; }
}
