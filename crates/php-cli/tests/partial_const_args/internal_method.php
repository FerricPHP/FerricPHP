<?php
class D extends DateTime { function __destruct() { echo "gone\n"; } }
function f() {
    $o = new D('2020-01-01'); $x = $o->setDate(1999, ?, ?); $x(2, 3); echo $o->format('Y-m-d'), "\n";
    $o = null; echo "still held\n"; $x(5, 6); $x = null; echo "end\n";
}
for ($i = 0; $i < 3; $i++) f();
class A extends ArrayObject {
    function get() { return $this->offsetGet(?); }
    function named() { return $this->offsetSet(value: ?, key: 'k'); }
}
$a = new A([7, 8]);
for ($i = 0; $i < 3; $i++) { $g = $a->get(); echo $g(0), $g(1), "\n"; $s = $a->named(); $s($i); echo $a['k'], "\n"; }
$w = WeakReference::create($a); $a = $s = null; var_dump($w->get() !== null); $g = null; var_dump($w->get());
echo (new ArrayObject([3, 1, 2]))->offsetGet(?)(1), "\n";
$d = (new DateTime('2020-01-01'))->setDate(1999, ?, ?);
echo json_encode((new ReflectionFunction($d))->getStaticVariables()), get_debug_type((new ReflectionFunction($d))->getClosureThis()), "\n";
