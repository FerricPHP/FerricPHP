<?php
class A { public $n='a'; }
class C { public $n='c'; }
$a=new A; $c=new C;
// Closure::getCurrent() hands the copy of a call out
$gc = function () { return Closure::getCurrent(); };
try {
  $e1 = $gc->call($a); $e2 = $gc->call($c); $e3 = $gc->call($a);
  var_dump($e1 === $e2, $e1 === $gc, (new ReflectionFunction($e1))->getClosureThis() === $a, (new ReflectionFunction($e3))->getClosureThis() === $a, $e1 === $e3, (new ReflectionFunction($e2))->getClosureThis() === $c);
} catch (Throwable $t) { echo get_class($t), ": ", $t->getMessage(), "\n"; }
var_dump($e1() === $e1, $e2() === $e2, $gc->call($a) === $e1);
echo "end\n";
