<?php
class N { function __call($name, $args) { return $name . json_encode($args); } static function __callStatic($name, $args) { return $name . json_encode($args); } }
$f = (new N)->foo(...); $g = N::bar(...);
foreach ([$f, $g] as $c) {
    echo $c(name: 5, x: 6), "\n";
    foreach ([fn() => (new ReflectionFunction($c))->invoke(1, name: 5, x: 6), fn() => (new ReflectionFunction($c))->invokeArgs(['name' => 5, 'args' => 6]),
        fn() => (new ReflectionMethod($c, '__invoke'))->invokeArgs($c, [1, 'name' => 5, 'args' => 6])] as $t)
        try { echo $t(), "\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
