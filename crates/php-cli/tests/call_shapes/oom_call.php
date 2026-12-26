<?php
class C { function __call($name, $args) {} }
$a = str_repeat('a', 1*1024*1024);
$o = new C;
$o->test(1, 2, 3, 4, $a.$a);
