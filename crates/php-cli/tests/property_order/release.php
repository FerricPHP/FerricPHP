<?php
// The properties of an object are released the undeclared ones first, then the
// declared ones in their order (zend_object_std_dtor()).
class N { function __construct(public $n) {} function __destruct() { echo $this->n, ' '; } }
#[AllowDynamicProperties] class A { public $x; public $y; }
class P { public $v; }
$a = new A; $a->x = new N('x'); $a->dyn = new N('dyn'); $a->y = new N('y'); unset($a); echo "\n";
$a = new A; $a->x = new P; $a->dyn = new P; $a->y = new P; $k = fn () => spl_object_id(new P); 
echo spl_object_id($a), spl_object_id($a->x), spl_object_id($a->dyn), spl_object_id($a->y), ' '; unset($a); $q = [new P, new P, new P, new P]; foreach ($q as $o) echo spl_object_id($o); unset($q, $o); echo "\n";
$a = new A; $a->x = new P; $a->dyn = new P; (array) $a; get_object_vars($a); foreach ($a as $z); unset($z);
echo spl_object_id($a), spl_object_id($a->x), spl_object_id($a->dyn), ' '; unset($a); $q = [new P, new P, new P, new P]; foreach ($q as $o) echo spl_object_id($o); echo "\n";
