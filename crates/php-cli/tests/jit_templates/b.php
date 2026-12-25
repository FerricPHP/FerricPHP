<?php
// Builtin methods called on an object: every parameter passed, defaults
// omitted, coerced and refused types, by-reference parameters, results
// unused and by reference, exceptions, failing constructors.
declare(ticks=1);
function show($v) { var_dump($v); }
class Sub extends ArrayObject {
    public function __destruct() { echo "Sub gone\n"; }
}
function all() {
    $a = new ArrayObject([3, 1, 2]);
    show($a->count());
    show($a->offsetExists(1));
    show($a->offsetGet(2));
    $a->offsetSet(5, "five");
    $a->offsetSet(null, "tail");
    $a->count();
    show($a->getArrayCopy());
    $a->uasort(fn($x, $y) => strcmp((string)$x, (string)$y));
    show($a->getArrayCopy());
    try { $a->offsetGet(); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { $a->count(1); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { $a->uasort("nope"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    show(@$a->offsetGet(99));
    $a->offsetGet(99);

    $d = new DateTime('2024-02-29 12:00:00', new DateTimeZone('UTC'));
    show($d->format('Y-m-d H:i'));
    show($d->setDate(2025, 1, 31)->format('c'));
    show($d->setDate("2026", 2.0, true)->format('c'));
    try { $d->setDate(2026, "x", 1); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { $d->setDate(2026, 1.5, 1); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { $d->format([]); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    show($d->setTime(1, 2)->format('H:i:s.u'));
    show($d->setTime(1, 2, 3, 4)->format('H:i:s.u'));
    show($d->getTimestamp());
    try { $d->modify(''); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { new DateTime('garbage in'); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { new DateTimeZone('No/Where'); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { new ReflectionClass('Missing'); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }

    $r = new ReflectionClass('ArrayObject');
    show($r->isInstantiable());
    show($r->hasMethod('count'));
    show($r->hasMethod(new class { function __toString() { return 'COUNT'; } }));
    show($r->getMethod('count')->getNumberOfParameters());
    show(count($r->getMethods(ReflectionMethod::IS_STATIC)));
    show($r->newInstance([1, 2])->count());
    show($r->newInstanceArgs([[1]])->count());
    show($r->getName());
    try { $r->getMethod('zip'); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }

    // By-reference parameters and results.
    $m = [];
    $st = new SplObjectStorage;
    $o1 = new stdClass;
    $st->offsetSet($o1, 'one');
    show($st->offsetGet($o1));
    show($st->contains($o1));
    $ao = new ArrayObject(['k' => [1]]);
    $it = $ao->getIterator();
    show($it->current());
    show($it->key());
    $it->next();
    show($it->valid());
    $f = new SplFixedArray(2);
    $f->offsetSet(0, 'z');
    show($f->toArray());
    try { $f->offsetSet(7, 1); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    $c = function ($x) { return $this->count() + $x; };
    show($c->call($a, 10));
    show($c->bindTo($a)->__invoke(1));
    $h = new SplMinHeap;
    foreach ([5, 1, 3] as $v) { $h->insert($v); }
    show($h->extract());
    show($h->top());
    $q = new SplQueue;
    $q->push(new Sub([1]));
    show($q->pop()->count());
    echo "after pop\n";
    $s = new Sub([1, 2]);
    show($s->count());
    $s = null;
    echo "end\n";
    // A reference argument where a value is declared, a value kept in a variable.
    $n = 1; $ref = &$n;
    show($a->offsetExists($ref));
    $fmt = 'Y'; $rf = &$fmt;
    show($d->format($rf));
    // Strict types are per file: this file coerces.
    show($a->offsetExists("1"));
    show((new ArrayIterator([1, 2, 3]))->count());
    $e = new Exception("msg", 3);
    show($e->getMessage()); show($e->getCode()); show($e->getLine());
    $g = (function () { $x = yield 1; echo "got $x\n"; yield 2; })();
    show($g->current());
    show($g->send('S'));
    $g->next();
    show($g->valid());
    try { $g->throw(new LogicException('late')); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
all();
all();
