<?php
namespace A;
function used($what, \Closure $c) { echo $what, ': ', json_encode((new \ReflectionFunction($c))->getClosureUsedVariables()), "\n"; }
function f($a, $b) {}
class C { static function s($a, $b) {} }
used('own function', f(1, ?)); used('later function', after(1, ?)); used('own qualified', \A\f(1, ?)); used('global by fallback', strrpos('a', ?)); used('global', \strrpos('a', ?)); used('own class', C::s(1, ?)); used('namespace\f', namespace\f(1, ?));
function after($a, $b) {}
