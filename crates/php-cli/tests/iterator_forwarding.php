<?php
// Calls an IteratorIterator hands on to its inner iterator are no __call()
// of its own: nothing lists one, and a subclass declares its own freely.
class Inner extends ArrayIterator
{
    public function hello(...$a) { return 'hello ' . implode(',', $a); }
    private function hidden() {}
}
class Plain extends IteratorIterator {}
class Two extends IteratorIterator
{
    public function __call($name, $args) { return "$name(" . implode(',', $args) . ')'; }
}
class Three extends Two {}
class Typed extends RecursiveIteratorIterator
{
    public function __call(string $name, array $args): mixed { return "typed $name"; }
}
class Wide extends FilterIterator
{
    public function accept(): bool { return true; }
    public function __call($name, $args) { return parent::hello(...$args); }
}
$inner = new Inner([1, 2]);
$tree = new RecursiveArrayIterator([1]);
foreach ([new IteratorIterator($inner), new Plain($inner), new Two($inner), new Three($inner), new LimitIterator($inner), new RecursiveIteratorIterator($tree), new Typed($tree)] as $o) {
    $c = get_class($o);
    $r = new ReflectionClass($o);
    echo "$c: ", count($r->getMethods()), ' ', count(get_class_methods($o)), ' ',
        json_encode([$r->hasMethod('__call'), method_exists($o, '__call'), method_exists($c, '__call'), method_exists($o, 'hello'), method_exists($c, 'hello'), is_callable([$o, 'hello']), is_callable([$o, 'nothing'])]), "\n";
    foreach (['hello', 'hidden', 'nothing', 'count', '__call'] as $m) {
        try {
            echo "  $m: ", json_encode($o->$m(3, 4)), "\n";
        } catch (Throwable $e) {
            echo "  $m: ", get_class($e), ': ', $e->getMessage(), "\n";
        }
    }
}
try {
    echo (new Wide($inner))->anything(5), "\n";
} catch (Throwable $e) {
    echo get_class($e), ': ', $e->getMessage(), "\n";
}
try {
    new ReflectionMethod('IteratorIterator', '__call');
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}
