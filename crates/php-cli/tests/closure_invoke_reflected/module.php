<?php
class P { function __call($n, $a) { return $n; } }
foreach ([fn ($a) => 1, (new P)->x(...), strlen(...)] as $f) { $m = (new ReflectionObject($f))->getMethod('__invoke'); var_dump($m->getExtensionName(), $m->getExtension()?->name); $m = new ReflectionMethod($f, '__invoke'); var_dump($m->getExtensionName()); }
$m = (new ReflectionClass('Closure'))->getMethod('__invoke'); var_dump($m->getExtensionName(), $m->getNumberOfParameters()); echo $m; $m = (new ReflectionClass('Closure'))->getMethod('bind'); var_dump($m->getExtensionName());
foreach ((new ReflectionClass('Closure'))->getMethods() as $m) echo $m->name, ' '; var_dump(method_exists('Closure', '__invoke'), (new ReflectionClass('Closure'))->hasMethod('__invoke'));
foreach ([(new P)->x(...), strlen(...)] as $f) { $r = new ReflectionFunction($f); var_dump($r->getExtensionName()); echo $r; }
echo (new ReflectionObject(time(...)))->getMethod("__invoke"), (new ReflectionObject(function () {}))->getMethod("__invoke");
