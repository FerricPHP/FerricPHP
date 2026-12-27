<?php
// A default or constant that is just the name of a constant is resolved where it is needed: errors and deprecations are at that line, without a frame.
namespace N;
class A { public $p = UNDEF; }
class B { const C = UNDEF; }
class S { static $s = [1,
   UNDEF]; }
class Q { static $s = \Other\UNDEF; const R = Deep\UNDEF; }
function f($x = UNDEF) {}
class T { static $s = Missing::X; }
#[\Attribute] class At { function __construct($a) {} }
#[At(UNDEF)] class W {}
#[\Deprecated] const OLD = 5;
class O { static $s = OLD; const C = OLD; public $p = OLD; }
const HERE = 'N'; define('THERE', 'global'); define('HERE', 'not this one');
class Ok { static $here = HERE; static $there = THERE; static $full = \HERE; const NS = namespace\HERE; }

set_error_handler(function ($n, $m, $f, $l) { echo "[$n] $m @$l\n"; return true; });
foreach ([
    fn() => new A,
    fn() => B::C,
    fn() => S::$s,
    fn() => Q::$s,
    fn() => Q::R,
    fn() => f(),
    fn() => T::$s,
    fn() => (new \ReflectionClass(W::class))->getAttributes()[0]->newInstance(),
    fn() => (new \ReflectionClass(A::class))->getDefaultProperties(),
    fn() => var_dump(O::$s),
    fn() => var_dump(new O),
    fn() => var_dump(Ok::$here, Ok::$there, Ok::$full, Ok::NS),
] as $i => $f) {
    try {
        $f();
    } catch (\Error $e) {
        echo $i, ' ', $e->getMessage(), ' @', $e->getLine(), "\n", str_replace(__DIR__, '', $e->getTraceAsString()), "\n";
    }
}
