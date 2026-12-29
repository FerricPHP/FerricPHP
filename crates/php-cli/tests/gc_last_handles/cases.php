<?php
// Objects that hold each other, in an array or a reference whose last handle
// native code lets go of: what the collector finds then. In each way the
// first `yield` stands before the act, and nothing is a possible root there.
// The numbers: the roots the act noted, what a run collects after it, and
// what one collects when the way is over.
error_reporting(E_ALL & ~E_DEPRECATED);

class Node
{
    public $a;
    public $list;
}

class Typed
{
    public static int|array $shared = 0;
    public int|array $x = 0;
}

class Taking extends Node
{
    public function __set($name, $value)
    {
    }
}

class Once implements Iterator
{
    private int $at = 0;

    public function __construct(private mixed $value)
    {
    }

    public function current(): mixed
    {
        [$value, $this->value] = [$this->value, null];
        return $value;
    }

    public function key(): mixed
    {
        return $this->at;
    }

    public function next(): void
    {
        $this->at++;
    }

    public function valid(): bool
    {
        return $this->at < 2;
    }

    public function rewind(): void
    {
        $this->at = 0;
    }
}

function pair(): Node
{
    $x = new Node;
    $x->a = new Node;
    $x->a->a = $x;
    return $x;
}

function box(): array
{
    return [pair()];
}

function way(string $name, Closure $steps): void
{
    $g = $steps();
    $g->current();
    gc_collect_cycles();
    gc_collect_cycles();
    $before = gc_status()['roots'];
    $g->next();
    $noted = gc_status()['roots'] - $before;
    $found = gc_collect_cycles();
    $g = null;
    printf("%-34s %d %d %d\n", $name, $noted, $found, gc_collect_cycles());
}

// Array functions, and values written over by them.
way('array_pop, unused', function () { $k = [box()]; yield; array_pop($k); yield; });
way('array_splice', function () { $k = [box(), 1]; yield; array_splice($k, 0, 1, [3]); yield; });
way('array_walk writes', function () { $k = [box()]; yield; array_walk($k, function (&$x) { $x = 1; }); yield; });
way('settype', function () { $k = box(); yield; settype($k, 'int'); yield; });
way('typed static property', function () { Typed::$shared = box(); yield; Typed::$shared = 0; yield; });
way('array_pop by call_user_func_array', function () { $k = [box()]; yield; call_user_func_array('array_pop', [&$k]); yield; });

// SPL.
way('SplStack::pop', function () { $k = new SplStack; $k[] = box(); yield; $k->pop(); yield; });
way('SplDoublyLinkedList, deleting', function () { $k = new SplQueue; $k->setIteratorMode(SplQueue::IT_MODE_DELETE); $k[] = box(); $k[] = 1; $k->rewind(); yield; $k->next(); yield; });
way('SplMinHeap::extract', function () { $k = new SplMinHeap; $k->insert(box()); yield; $k->extract(); yield; });
way('SplMinHeap::next', function () { $k = new SplMinHeap; $k->insert(box()); yield; $k->next(); yield; });
way('SplPriorityQueue::extract', function () { $k = new SplPriorityQueue; $k->insert(box(), 1); yield; $k->extract(); yield; });
way('SplFixedArray, written over', function () { $k = new SplFixedArray(2); $k[0] = box(); yield; $k[0] = 1; yield; });
way('SplFixedArray, unset', function () { $k = new SplFixedArray(2); $k[0] = box(); yield; unset($k[0]); yield; });
way('SplObjectStorage, data', function () { $k = new SplObjectStorage; $o = new Node; $k[$o] = box(); yield; $k[$o] = 1; yield; });
way('SplObjectStorage::setInfo', function () { $k = new SplObjectStorage; $o = new Node; $k[$o] = box(); $k->rewind(); yield; $k->setInfo(1); yield; });
way('SplObjectStorage, unset', function () { $k = new SplObjectStorage; $o = new Node; $k[$o] = box(); yield; unset($k[$o]); yield; });
way('ArrayObject, written over', function () { $k = new ArrayObject([box()]); yield; $k[0] = 1; yield; });
way('ArrayObject, unset', function () { $k = new ArrayObject([box()]); yield; unset($k[0]); yield; });
way('ArrayObject::exchangeArray', function () { $k = new ArrayObject([box()]); yield; $k->exchangeArray([]); yield; });
way('ArrayObject over an object', function () { $o = new Node; $o->a = box(); $k = new ArrayObject($o); yield; unset($k['a']); yield; });
way('IteratorIterator::next', function () { $k = new IteratorIterator(new ArrayIterator([box(), 1])); $k->rewind(); $k->getInnerIterator()->offsetSet(0, 1); yield; $k->next(); yield; });
way('CachingIterator::rewind', function () { $k = new CachingIterator(new ArrayIterator([1]), CachingIterator::FULL_CACHE); $k->rewind(); $k[9] = box(); yield; $k->rewind(); yield; });
way('CallbackFilterIterator', function () { $k = new CallbackFilterIterator(new Once(box()), fn($x) => false); yield; $k->rewind(); yield; });
way('foreach over a user iterator', function () { $k = new Once(box()); yield; foreach ($k as $x) { } $x = null; yield; });

// Generators, weak maps, reflection.
way('a yielded value', function () { $k = (function () { yield box(); yield 1; })(); $k->current(); yield; $k->next(); yield; });
way('a value sent', function () { $k = (function () { while (true) { yield; } })(); $k->current(); yield; $k->send(box()); yield; });
way('WeakMap, written over', function () { $k = new WeakMap; $o = new Node; $k[$o] = box(); yield; $k[$o] = 1; yield; });
way('WeakMap, unset', function () { $k = new WeakMap; $o = new Node; $k[$o] = box(); yield; unset($k[$o]); yield; });
way('WeakMap, its key gone', function () { $k = new WeakMap; $o = new Node; $k[$o] = box(); yield; $o = null; yield; });
way('ReflectionProperty::setValue', function () { $o = new Node; $o->a = box(); $k = new ReflectionProperty('Node', 'a'); yield; $k->setValue($o, 1); yield; });
way('setStaticPropertyValue', function () { Typed::$shared = box(); $k = new ReflectionClass('Typed'); yield; $k->setStaticPropertyValue('shared', 1); yield; });
way('resetAsLazyGhost', function () { $o = new Node; $o->a = box(); $k = new ReflectionClass('Node'); yield; $k->resetAsLazyGhost($o, function () { }); yield; });
way('a dynamic property, unset', function () { $o = new stdClass; $o->x = box(); yield; unset($o->x); yield; });
way('__set', function () { $k = new Taking; yield; $k->other = box(); yield; });
way('a static variable', function () { $k = function ($x) { static $s; $s = $x; }; $k(box()); yield; $k(null); yield; });

// Data, streams, extensions.
way('unserialize, unused', function () { yield; unserialize('a:1:{i:0;O:4:"Node":1:{s:1:"a";r:2;}}'); yield; });
way('unserialize, a key twice', function () { yield; $x = unserialize('a:2:{i:0;a:1:{i:0;O:4:"Node":1:{s:1:"a";r:3;}}i:0;i:1;}'); yield; });
way('a stream context option', function () { $k = stream_context_create(); stream_context_set_option($k, 'a', 'b', box()); yield; stream_context_set_option($k, 'a', 'b', 1); yield; });
way('SQLite3Stmt::clear', function () { $d = new SQLite3(':memory:'); $k = $d->prepare('SELECT ?'); $x = box(); $k->bindParam(1, $x); unset($x); yield; $k->clear(); yield; });

// What php-src looks at in place: no root by it.
way('var_export', function () { $h = new Node; $o = new Node; $o->a = $h; $o->list = [$h]; $l = $o->list; yield; $x = var_export($o, true); yield; });
way('count of ArrayObject', function () { $h = new Node; $o = new Node; $o->a = $h; $k = new ArrayObject($o); yield; $x = count($k); yield; });
way('current of an object', function () { $h = new Node; $o = new Node; $o->a = $h; yield; $x = @current($o); $x = null; yield; });
way('xml_parse_into_struct', function () { $k = box(); $i = box(); $p = xml_parser_create(); yield; xml_parse_into_struct($p, '<a/>', $k, $i); yield; });
