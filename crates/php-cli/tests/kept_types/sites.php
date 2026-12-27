<?php
namespace Lib {
    function own(\T $x) { return get_class($x); }
    function other(T $x) { return get_class($x); }
}
namespace {
    function one(T $x) { return get_class($x); }
    function maybe(?T $x) { return $x === null ? 'null' : get_class($x); }
    function either(int|T $x) { return is_int($x) ? "int $x" : get_class($x); }
    function text(T|string $x) { return is_string($x) ? "string $x" : get_class($x); }
    function both(T&Countable $x) { return get_class($x); }
    function all(T ...$x) { return implode(',', array_map('get_class', $x)); }
    function some($n, ?T ...$x) { return $n . implode(',', array_map(fn ($y) => $y ? get_class($y) : 'null', $x)); }
    function byref(T &$x) { $r = get_class($x); $x = null; return $r; }
    function preset(T $x = new A) { return get_class($x); }
    function known(ArrayAccess $x, Closure $f, iterable $i) { return get_class($x) . $f(); }
    class Site {
        function m(T $x) { return get_class($x); }
        static function s(self $x, T $y) { return get_class($x) . get_class($y); }
        function __invoke(T $x) { return get_class($x); }
    }
    class SubSite extends Site {}
    trait Uses { function t(self $x, T $y) { return get_class($x) . get_class($y); } }
    class U1 { use Uses; }
    class U2 { use Uses; }
}
