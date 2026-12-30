<?php
// The code of a file that includes another is not optimized (its variables may be reached by name), nor one with a `try`.
function used($what, Closure $c) { echo $what, ': ', json_encode((new ReflectionFunction($c))->getClosureUsedVariables()), "\n"; }
function f($a, $b) {}
function own() { used('its function', f(1, ?)); }
used('a file that evaluates code', f(1, ?)); own(); eval('used("eval", f(1, ?));');
