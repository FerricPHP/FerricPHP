<?php
class C { static function __callStatic($name, $args) {} }
$a = str_repeat('a', 1*1024*1024);
C::test(1, 2, 3, 4, $a.$a);
