<?php
// A call an iterator hands on is the inner iterator's: `$this`, the called
// class, references, traces, callables and the caches of call sites.
class Inner extends ArrayIterator
{
    public int $calls = 0;
    public function who() { $this->calls++; return static::class . ' ' . get_class($this); }
    public function add(array &$to, $what) { $to[] = $what; }
    public static function make() { return static::class; }
    public function fails() { throw new LogicException('inside'); }
    private function hidden() { return 'hidden'; }
    protected function Guarded() { return 'guarded'; }
}
class Magic extends ArrayIterator
{
    public function __call($name, $args) { return get_class($this) . "::$name(" . implode(',', $args) . ')'; }
}
class Outer extends IteratorIterator
{
    public function own($name) { return $this->who() . '|' . $this->$name(); }
    public function magic(...$a) { return $this->unknown(...$a); }
}
function show(string $what, callable $f): void
{
    try {
        echo $what, ': ', json_encode($f()), "\n";
    } catch (Throwable $e) {
        echo $what, ': ', get_class($e), ': ', $e->getMessage(), ' <', implode(' ', array_map(fn ($t) => ($t['class'] ?? '') . ($t['type'] ?? '') . $t['function'], $e->getTrace())), ">\n";
    }
}
$inner = new Inner([1, 2]);
$outer = new Outer($inner);
$deep = new LimitIterator(new Outer(new NoRewindIterator($inner)));
$magic = new Outer(new Magic([]));
foreach (['one' => $outer, 'three' => $deep, 'magic' => $magic, 'one again' => $outer] as $name => $it) {
    show("$name, who", fn () => $it->who());
    show("$name, make", fn () => $it->make());
    show("$name, add", function () use ($it) { $list = ['a']; $it->add($list, 'b'); return $list; });
    show("$name, fails", fn () => $it->fails());
    show("$name, hidden", fn () => $it->hidden());
    show("$name, Hidden", fn () => $it->Hidden());
    show("$name, guarded", fn () => $it->guarded());
    show("$name, Guarded", fn () => $it->Guarded());
    show("$name, own", fn () => $it->own('make'));
    show("$name, unknown", fn () => $it->unknown(1, 2));
    foreach (['who', 'WHO', 'make', 'hidden', 'guarded', 'unknown', 'Outer::who', 'parent::who'] as $m) {
        show("$name, [\$it, '$m']", fn () => [is_callable([$it, $m]), is_callable([$it, $m]) ? call_user_func([$it, $m]) : null]);
    }
    foreach (['who', 'Who', 'hidden', 'unknown'] as $m) {
        show("$name, method_exists $m", fn () => method_exists($it, $m));
    }
    show("$name, a closure of it", fn () => ($it->who(...))());
    show("$name, fromCallable", fn () => (new ReflectionFunction(Closure::fromCallable([$it, 'who'])))->getClosureThis() === $inner);
    show("$name, array_map", fn () => array_map([$it, 'who'], [1]));
}
echo $inner->calls, "\n";
// One call site, iterators of the same class around objects of different classes.
$sites = [$magic, new Outer(new Magic([1])), $outer, $magic, new Outer(new ArrayIterator([])), $outer];
foreach ($sites as $it) {
    show('a site', fn () => $it->who());
}
foreach ($sites as $it) {
    show('a site on $this', fn () => $it->magic(7));
}
// The iterator goes, the call's object stays.
show('a temporary', fn () => (new Outer(new Inner([])))->who());
show('a temporary, magic', fn () => (new Outer(new Magic([])))->who(3));
$tree = new RecursiveIteratorIterator(new RecursiveArrayIterator([1, [2, 3]]));
foreach ($tree as $v) {
    show("tree at $v", fn () => $tree->getArrayCopy());
}
class BareTree extends RecursiveIteratorIterator { function __construct() {} }
class Bare extends IteratorIterator { function __construct() {} }
show('not constructed', fn () => (new BareTree)->who());
show('not constructed, IteratorIterator', fn () => (new Bare)->who());
