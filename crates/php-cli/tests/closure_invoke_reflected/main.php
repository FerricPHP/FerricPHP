<?php
class P {
    function __call($n, $a) { return "$n(" . implode(',', array_map(fn ($k, $v) => is_int($k) ? $v : "$k=$v", array_keys($a), $a)) . ")"; }
    static function __callStatic($n, $a) { return "static $n(" . implode(',', $a) . ")"; }
    function bound() { $k = 'k'; return function ($x, $y = 2) use ($k) { static $calls = 0; return get_class($this) . $k . $x . $y . ++$calls; }; }
    private function hidden(int $i) { return static::class . $i; }
    function own() { return $this->hidden(...); }
    function trace() { return function () { return array_map(fn ($f) => ($f['class'] ?? '') . ($f['type'] ?? '') . preg_replace('/:\d+}$/', '}', $f['function']), debug_backtrace()); }; }
}
class R { public $v = 5; function &__call($n, $a) { return $this->v; } }
class Q extends P {}
$p = new P;
$plus = 10;
$fs = ['call' => $p->nothing(...), 'callstatic' => Q::other(...), 'bound' => $p->bound(), 'use' => fn ($a, $b = 2) => $a + $b + $plus, 'private' => (new Q)->own(),
    'builtin' => strlen(...), 'variadic' => function (...$v) { return count($v); }, 'ref' => (new R)->any(...)];
function attempt($what, $f) {
    try { $shown = json_encode($f(), JSON_UNESCAPED_SLASHES); } catch (\Throwable $e) { $shown = get_class($e) . ': ' . $e->getMessage(); }
    echo "  $what $shown\n";
}
foreach ($fs as $k => $f) {
    $ms = ['constructor' => new ReflectionMethod($f, '__invoke'), 'getMethod' => (new ReflectionObject($f))->getMethod('__INVOKE'), 'parameter' => (new ReflectionParameter([$f, '__invoke'], 0))->getDeclaringFunction()];
    foreach ((new ReflectionObject($f))->getMethods() as $m) { if ($m->name == '__invoke') { $ms['getMethods'] = $m; } }
    foreach ($ms as $how => $m) {
        echo "$k by $how: {$m->class}::{$m->name}(", implode('; ', $m->getParameters()), ") ", $m->getNumberOfParameters(), $m->getNumberOfRequiredParameters(), ' ',
            json_encode([$m->isVariadic(), $m->isUserDefined(), $m->isInternal(), $m->isDeprecated(), $m->isStatic(), $m->returnsReference(), $m->isClosure(), $m->hasReturnType(), $m->getDocComment(), $m->getModifiers(), $m->getFileName(), count($m->getAttributes())]), "\n";
        attempt('invoke', fn () => $m->invoke($f, 'a'));
        attempt('invokeArgs', fn () => $m->invokeArgs($f, ['b', 3]));
        attempt('no argument', fn () => $m->invoke($f));
        attempt('named', fn () => $m->invoke($f, x: 5));
        attempt('no closure', fn () => $m->invoke($p, 1));
        attempt('null', fn () => $m->invoke(null, 1));
        attempt('getClosure', fn () => [$m->getClosure($f) === $f, $m->getClosure($f)('c')]);
        if ($how != 'constructor') { attempt('another closure', fn () => $m->invoke(fn ($q) => "other $q", 7)); }
    }
    echo $ms['constructor'], $ms['getMethod'];
}
$t = $p->trace(); $m = (new ReflectionObject($t))->getMethod('__invoke'); attempt('trace', fn () => $m->invoke($t));
$m = (new ReflectionClass('Closure'))->getMethod('__invoke'); echo $m; attempt('of the class', fn () => $m->invoke($fs['bound'], 'z')); attempt('of the class', fn () => $m->invoke($fs['call'], 'z'));
