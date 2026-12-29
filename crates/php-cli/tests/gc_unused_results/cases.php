<?php
// Objects that hold each other, given back by an internal function or method
// whose result is not used: what the collector finds then. In each way the
// first `yield` stands before the act, and nothing is a possible root there.
// The numbers: the roots the act noted, what a run collects after it, and
// what one collects when the way is over.
class Node
{
    public $a;
}

function pair(): Node
{
    $x = new Node;
    $x->a = new Node;
    $x->a->a = $x;
    return $x;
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

// Functions: the result was the last thing outside the cycle to hold it.
way('array_pop', function () { $k = [pair()]; yield; array_pop($k); yield; });
way('array_shift', function () { $k = [pair(), 1]; yield; array_shift($k); yield; });

// Methods, in each way they are called.
way('SplStack::pop', function () { $k = new SplStack; $k[] = pair(); yield; $k->pop(); yield; });
way('SplQueue::dequeue', function () { $k = new SplQueue; $k[] = pair(); yield; $k->dequeue(); yield; });
way('SplMinHeap::extract', function () { $k = new SplMinHeap; $k->insert(pair()); yield; $k->extract(); yield; });
way('SplPriorityQueue::extract', function () { $k = new SplPriorityQueue; $k->insert(pair(), 1); yield; $k->extract(); yield; });
way('SplStack::top', function () { $k = new SplStack; $k[] = pair(); yield; $k->top(); yield; });
way('SplFixedArray::offsetGet', function () { $k = new SplFixedArray(1); $k[0] = pair(); yield; $k->offsetGet(0); yield; });
way('ArrayObject::offsetGet, named', function () { $k = new ArrayObject([pair()]); yield; $k->offsetGet(key: 0); yield; });
way('ArrayIterator::current', function () { $k = new ArrayIterator([pair()]); yield; $k->current(); yield; });
way('Generator::current', function () { $k = (function () { yield pair(); })(); $k->current(); yield; $k->current(); yield; });
way('WeakReference::get', function () { $o = pair(); $k = WeakReference::create($o); yield; $k->get(); yield; });
way('ReflectionProperty::getValue', function () { $o = new Node; $o->a = pair(); $k = new ReflectionProperty('Node', 'a'); yield; $k->getValue($o); yield; });

// Handlers replaced.
way('set_error_handler', function () { $o = pair(); set_error_handler(function () use ($o) { }); $o = null; yield; set_error_handler(null); yield; restore_error_handler(); restore_error_handler(); });
way('set_exception_handler', function () { $o = pair(); set_exception_handler(function () use ($o) { }); $o = null; yield; set_exception_handler(null); yield; restore_exception_handler(); restore_exception_handler(); });
