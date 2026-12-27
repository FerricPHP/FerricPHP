<?php
// `new ArrayObject($array)` / `new ArrayIterator($array)` and the same
// constructors called again, with every kind of argument; and what
// `foreach`, `is_iterable()`, the spread and `yield from` ask of a class
// (whether it is Traversable, an Iterator, an IteratorAggregate).

function line(string $s): void { echo $s, "\n"; }
function j($v): string { return json_encode($v); }
function caught(callable $f): void {
    try { $f(); line('no error'); }
    catch (Throwable $e) { line(get_class($e) . ': ' . $e->getMessage()); }
}

line('== 1 the array is copied');
foreach (['ArrayObject', 'ArrayIterator', 'RecursiveArrayIterator'] as $class) {
    $src = ['a' => 1, 'b' => [1, 2], 5 => 'five'];
    $o = new $class($src);
    $src['a'] = 'changed'; $src[] = 'added';
    $o['b'] = 'through the object'; $o['new'] = true;
    line("$class: " . j($src) . ' ' . j($o->getArrayCopy()) . ' ' . count($o));
}
$packed = [10, 20, 30];
$ao = new ArrayObject($packed);
$packed[] = 40; unset($packed[0]);
$ao[] = 'x';
line(j($packed) . ' ' . j($ao->getArrayCopy()));
$holes = [1, 2, 3, 4]; unset($holes[1]);
$ao = new ArrayObject($holes); $ao[] = 'next';
line(j($ao->getArrayCopy()) . ' ' . j($holes));
$empty = [];
$ao = new ArrayObject($empty); $ao[] = 1; $ao['k'] = 2;
line(j($ao->getArrayCopy()) . ' ' . j($empty));
function make() { return ['made' => 1, 2]; }
$ao = new ArrayObject(make()); $ao[] = 3;
line(j($ao->getArrayCopy()));
$ao = new ArrayObject([1, 2, 3]); $ao[] = 4;
$again = new ArrayObject([1, 2, 3]);
line(j($ao->getArrayCopy()) . ' ' . j($again->getArrayCopy()));
const LIST_ = ['c' => 1];
$ao = new ArrayObject(LIST_); $ao['d'] = 2;
line(j($ao->getArrayCopy()) . ' ' . j(LIST_));

line('== 2 references and objects inside');
$x = 1; $obj = new stdClass; $obj->p = 'p';
$src = ['ref' => &$x, 'obj' => $obj, 'plain' => 1];
$ao = new ArrayObject($src);
$ao['ref'] = 2; $ao['plain'] = 2; $ao['obj']->p = 'q';
line("$x $src[plain] $obj->p " . j($ao->getArrayCopy()));
$x = 3;
line(j($ao['ref']));
$arr = [1, 2];
$r = &$arr;
$ao = new ArrayObject($r); $r[] = 3; $ao[] = 'own';
line(j($arr) . ' ' . j($ao->getArrayCopy()));
unset($r);
function byRef(array &$a) { $o = new ArrayIterator($a); $a[] = 'after'; $o[] = 'in'; return $o; }
$arr = [1];
line(j(byRef($arr)->getArrayCopy()) . ' ' . j($arr));
$it = new ArrayIterator($src);
foreach ($it as $k => $v) { if ($k === 'plain') { $it[$k] = 'set in loop'; } }
line(j($it->getArrayCopy()) . ' ' . $src['plain']);

line('== 3 the position and the internal pointer');
$src = [1, 2, 3];
next($src);
$it = new ArrayIterator($src);
line($it->current() . ' ' . current($src) . ' ' . $it->key());
$it->next(); $it->next();
$copy = new ArrayIterator($src);
line(j($it->current()) . ' ' . j($copy->current()) . ' ' . j($it->valid()));

line('== 4 constructed again');
$ao = new ArrayObject([1, 2, 3], ArrayObject::ARRAY_AS_PROPS);
$it = $ao->getIterator();
$it->next();
$second = ['x' => 'X', 'y' => 'Y'];
$ao->__construct($second);
line(j($ao->getArrayCopy()) . ' flags ' . $ao->getFlags() . ' ' . j($ao->x) . ' ' . j($it->valid()) . ' ' . j($it->current()));
$ao->__construct([7], 0);
line(j($ao->getArrayCopy()) . ' flags ' . $ao->getFlags());
$it = new ArrayIterator([1, 2, 3]);
$seen = [];
$next = ['p' => 'P', 'q' => 'Q', 'r' => 'R'];
foreach ($it as $k => $v) {
    $seen[] = "$k=$v";
    if ($k === 0) $it->__construct($next);
}
line(implode(' ', $seen) . ' | ' . j($it->getArrayCopy()));
class Loud { function __construct(public string $n) {} function __destruct() { echo "<$this->n gone>"; } }
$ao = new ArrayObject([new Loud('first'), new Loud('second')]);
$other = ['kept'];
echo 'before ';
$ao->__construct($other);
line(' after ' . j($ao->getArrayCopy()));
$ao = new ArrayObject([1, 2, 3, 4]);
$it = $ao->getIterator();
$it->next(); $it->next();
$wide = ['a' => 'A', 'b' => 'B', 'c' => 'C', 'd' => 'D'];
$ao->exchangeArray($wide);
$row = [j($it->key()), j($it->current())];
$it->next();
$row[] = j($it->key());
$one = [9];
$ao->__construct($one);
$row[] = j($it->valid()) . j($it->key()) . j($it->current());
$it->rewind();
$row[] = j($it->current());
$it->next();
$row[] = j($it->valid());
$ao->__construct($wide);
$row[] = j($it->key());
line(implode(' ', $row));
foreach (['__construct', 'exchangeArray'] as $how) {
    $ao = new ArrayObject([1, 2, 3]);
    $seen = [];
    $three = ['x' => 'X', 'y' => 'Y', 'z' => 'Z'];
    foreach ($ao as $k => $v) { $seen[] = "$k=$v"; if ($k === 1) $ao->$how($three); }
    $it = new ArrayIterator([1, 2, 3]);
    foreach ($it as $k => $v) { $seen[] = "$k=$v"; if ($k === 1 && $how === '__construct') $it->$how($three); }
    $it = $ao->getIterator();
    $two = ['only', 'two'];
    foreach ($it as $k => $v) { $seen[] = "$k=$v"; if ($k === 'y') $ao->$how($two); }
    line("$how: " . implode(' ', $seen));
}
$self = new ArrayObject(['s' => 1]);
$own = $self->getArrayCopy();
$self->__construct($own);
line(j($self->getArrayCopy()));

line('== 5 other arguments');
$a = [1, 2];
$ao = new ArrayObject($a, ArrayObject::STD_PROP_LIST);
line($ao->getFlags() . ' ' . $ao->getIteratorClass());
$ao = new ArrayObject($a, 0, 'RecursiveArrayIterator');
line($ao->getFlags() . ' ' . $ao->getIteratorClass() . ' ' . get_class($ao->getIterator()));
$ao = new ArrayObject(array: $a);
line(j($ao->getArrayCopy()));
$ao = new ArrayObject(flags: 2, array: $a);
line(j($ao->getArrayCopy()) . ' ' . $ao->getFlags());
$ao = new ArrayObject();
line(j($ao->getArrayCopy()) . ' ' . count($ao));
caught(fn() => new ArrayObject(5));
caught(fn() => new ArrayObject('str'));
caught(fn() => new ArrayObject(null));
caught(fn() => new ArrayIterator(1.5));
caught(fn() => new ArrayObject($a, 'x'));
caught(fn() => new ArrayObject($a, 0, 'ArrayIterator', 4));
caught(fn() => new ArrayIterator($a, 0, 'ArrayIterator'));
caught(fn() => new ArrayObject(...[$a]));
caught(fn() => new ArrayObject(...['array' => $a]));
$std = new stdClass; $std->prop = 'v';
$ao = new ArrayObject($std);
$ao['more'] = 1;
line(j($ao->getArrayCopy()) . ' ' . j($std));
$inner = new ArrayObject(['in' => 1], ArrayObject::ARRAY_AS_PROPS);
$outer = new ArrayObject($inner);
$outer['out'] = 2;
line(j($inner->getArrayCopy()) . ' ' . $outer->getFlags() . ' ' . count($outer));
$it = new ArrayIterator(new ArrayIterator([1, 2]));
line(j(iterator_to_array($it)));
enum Suit { case Hearts; }
caught(fn() => new ArrayObject(Suit::Hearts));
caught(fn() => new ArrayObject(new SplFixedArray(2)));

line('== 6 subclasses');
class Plain extends ArrayObject {}
class WithCtor extends ArrayObject {
    public array $log = [];
    function __construct(array $a, public string $tag = 't') { $this->log[] = 'ctor'; parent::__construct($a); }
}
class NoParent extends ArrayIterator { function __construct(public array $mine = []) {} }
class Hooks extends ArrayObject {
    function offsetSet($k, $v): void { echo "(set " . j($k) . ")"; parent::offsetSet($k, $v); }
    function getIterator(): Iterator { echo '(getIterator)'; return parent::getIterator(); }
    function count(): int { return 100 + parent::count(); }
}
$src = ['s' => 1];
$p = new Plain($src); $p['t'] = 2;
$w = new WithCtor($src); $w[] = 3;
$n = new NoParent($src);
$h = new Hooks($src); $h['u'] = 4;
line(' ' . j($p->getArrayCopy()) . ' ' . j($w->getArrayCopy()) . ' ' . j($w->log) . ' ' . j($src));
line(count($h) . ' ' . j($h->getArrayCopy()));
caught(fn() => count($n));
caught(function () use ($n) { foreach ($n as $v) {} });
$r = new ReflectionClass('ArrayObject');
$made = $r->newInstanceWithoutConstructor();
$made->__construct($src);
$made[] = 'late';
line(j($made->getArrayCopy()) . ' ' . j($r->newInstance($src)->getArrayCopy()) . ' ' . j($r->newInstanceArgs([$src])->getArrayCopy()));
$viaCall = new ArrayObject();
call_user_func([$viaCall, '__construct'], $src);
call_user_func_array([$viaCall, 'append'], ['appended']);
line(j($viaCall->getArrayCopy()));
$clone = clone $p; $clone['only in clone'] = 1;
line(j($p->getArrayCopy()) . ' ' . j($clone->getArrayCopy()));
line(serialize(new ArrayObject($src)) . ' ' . j(unserialize(serialize(new ArrayIterator($src)))->getArrayCopy()));
var_dump(new ArrayObject($src));

line('== 7 what a loop asks of the class');
class OnlyAgg implements IteratorAggregate { function getIterator(): Iterator { return new ArrayIterator(['agg' => 1]); } }
class AggOfAgg implements IteratorAggregate { function getIterator(): Traversable { return new OnlyAgg; } }
class OnlyIt implements Iterator {
    private $i = 0;
    function rewind(): void { $this->i = 0; } function valid(): bool { return $this->i < 2; }
    function current(): mixed { return "it$this->i"; } function key(): mixed { return $this->i; } function next(): void { $this->i++; }
}
class SubIt extends OnlyIt {}
class SubAgg extends AggOfAgg {}
interface MyTraversable extends IteratorAggregate {}
class ViaInterface implements MyTraversable { function getIterator(): Generator { yield 'via' => 'interface'; } }
abstract class AbstractIt implements Iterator { function rewind(): void {} function next(): void {} function key(): mixed { return 0; } function current(): mixed { return 0; } }
class NeverValid extends AbstractIt { function valid(): bool { return false; } }
#[\AllowDynamicProperties] class NotAtAll { public $a = 1; protected $b = 2; public $c = 3; }
class_alias('OnlyIt', 'AliasedIt');
function gen() { yield 'g' => 1; }
function pairs($x): string { $s = []; foreach ($x as $k => $v) $s[] = "$k=" . (is_scalar($v) ? $v : get_debug_type($v)); return implode(' ', $s); }
function it(iterable $x): string { return 'ok'; }
function delegate($x) { yield from $x; }
$subjects = [
    'OnlyAgg' => fn() => new OnlyAgg, 'AggOfAgg' => fn() => new AggOfAgg, 'OnlyIt' => fn() => new OnlyIt,
    'SubIt' => fn() => new SubIt, 'SubAgg' => fn() => new SubAgg, 'ViaInterface' => fn() => new ViaInterface,
    'NeverValid' => fn() => new NeverValid, 'NotAtAll' => fn() => new NotAtAll, 'AliasedIt' => fn() => new AliasedIt,
    'generator' => fn() => gen(), 'ArrayObject' => fn() => new ArrayObject(['ao' => 1]),
    'ArrayIterator' => fn() => new ArrayIterator(['ai' => 1]), 'SplFixedArray' => fn() => SplFixedArray::fromArray([7]),
    'SplObjectStorage' => fn() => new SplObjectStorage, 'stdClass' => fn() => (object)['p' => 1],
    'closure' => fn() => fn() => 1, 'DatePeriod' => fn() => new DatePeriod(new DateTime('2024-01-01'), new DateInterval('P1D'), 1),
    'anonymous' => fn() => new class implements IteratorAggregate { function getIterator(): Iterator { return new EmptyIterator; } },
    'WeakMap' => fn() => new WeakMap,
];
for ($round = 0; $round < 2; $round++) {
    foreach ($subjects as $name => $make) {
        $o = $make();
        $row = [$name, j(is_iterable($o)), j($o instanceof Traversable), j($o instanceof Iterator), j($o instanceof IteratorAggregate)];
        $row[] = '[' . pairs($o) . ']';
        try { $row[] = it($o); } catch (TypeError $e) { $row[] = 'TypeError'; }
        try { $row[] = j([...$make()]); } catch (Throwable $e) { $row[] = get_class($e) . ': ' . $e->getMessage(); }
        try { $row[] = '[' . pairs(delegate($make())) . ']'; } catch (Throwable $e) { $row[] = get_class($e) . ': ' . $e->getMessage(); }
        try { $row[] = j(iterator_to_array($make())); } catch (Throwable $e) { $row[] = get_class($e); }
        try { $row[] = j(array_map(fn($v) => 1, [$name => 0]) + ['n' => iterator_count($make())]); } catch (Throwable $e) { $row[] = get_class($e); }
        line(implode(' | ', $row));
    }
}
line('== 8 many constructions');
$src = range(1, 50);
$t = 0;
for ($i = 0; $i < 3000; $i++) {
    $o = $i % 2 ? new ArrayObject($src) : new ArrayIterator($src);
    $o[] = $i;
    foreach ($o as $v) { $t += $v; }
    if ($i % 1000 == 0) { $src[] = $i; }
}
line("$t " . count($src));
line('done');
