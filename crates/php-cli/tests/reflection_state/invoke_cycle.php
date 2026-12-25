<?php
// new ReflectionMethod($closure, '__invoke') keeps the closure, as php-src
// master does (php_reflection.c, "Store the original closure object so we
// can validate it in invoke/invokeArgs"); PHP 8.5.12 does not, and frees
// the object at unset() there.
#[AllowDynamicProperties]
class Node {
    public $r;
    function __construct(public string $name) {}
    function __destruct() { echo "~{$this->name}\n"; }
}
gc_collect_cycles();
$o = new Node('f');
$o->r = new ReflectionMethod(function () use ($o) {}, '__invoke');
unset($o);
echo "unset\n";
var_dump(gc_collect_cycles());
echo "end\n";
