<?php
// The array given to an ArrayObject or an ArrayIterator is stored itself when
// nobody else holds it (`spl_array_set_array`), else the object gets a copy of
// its own.
class Node
{
}

class Passing extends ArrayObject
{
    public function __construct(array $given)
    {
        parent::__construct($given);
    }
}

class PassingOn extends ArrayObject
{
    public function __construct(array $given)
    {
        parent::__construct($given);
        $given[0] = 'changed';
        $given[] = 'added';
        echo '  the parameter: ', json_encode($given), "\n";
    }
}

const FIXED = ['a', 'b'];

// 1. What a large array costs beside its own size.
function large(): array
{
    $a = [];
    for ($i = 0; $i < 200000; $i++) {
        $a[] = $i;
    }
    return $a;
}

function cost(string $name, Closure $act): void
{
    $before = memory_get_usage();
    memory_reset_peak_usage();
    $kept = $act();
    $arrays = (memory_get_peak_usage() - $before) / 4194304;
    printf("%-34s %d, %d elements\n", $name, round($arrays), count($kept));
}

$empty = new ArrayObject();
$held = large();
echo "Arrays of 200,000 elements at the peak:\n";
cost('new ArrayObject(result)', fn() => new ArrayObject(large()));
cost('new ArrayIterator(result)', fn() => new ArrayIterator(large()));
cost('exchangeArray(result)', function () use ($empty) { $empty->exchangeArray(large()); return $empty; });
cost('exchangeArray(result) again', function () use ($empty) { $empty->exchangeArray(large()); return $empty; });
cost('__construct(result)', function () { $o = new ArrayObject(); $o->__construct(large()); return $o; });
cost('array: result', fn() => new ArrayObject(array: large()));
cost('[...result]', fn() => new ArrayObject([...large()]));
cost('__unserialize([0, result, []])', function () { $o = new ArrayObject(); $o->__unserialize([0, large(), []]); return $o; });
cost('new ArrayObject(variable)', fn() => new ArrayObject($held));
cost('exchangeArray(variable)', function () use ($held) { $o = new ArrayObject(); $o->exchangeArray($held); return $o; });
cost('a subclass passes its parameter', fn() => new Passing(large()));
unset($held);
$empty = null;

// 2. An array somebody else holds: writes to one don't show in the other.
function separate(string $name, ArrayObject|ArrayIterator $o, Closure $write, Closure $read): void
{
    echo $name, "\n";
    $o[0] = 'object';
    $o[] = 'object';
    echo '  after the object: ', json_encode($read()), "\n";
    $write();
    echo '  after the array:  ', json_encode($o->getArrayCopy()), ' ', json_encode($read()), "\n";
}

$a = ['a', 'b'];
$a[] = 'c';
separate('a variable', new ArrayObject($a), function () use (&$a) { $a[1] = 'array'; }, function () use (&$a) { return $a; });

function by_value(array $p): void
{
    separate('a parameter', new ArrayObject($p), function () use (&$p) { $p[1] = 'array'; }, function () use (&$p) { return $p; });
}
$a = array_reverse(['a', 'b', 'c']);
by_value($a);
echo '  the caller\'s: ', json_encode($a), "\n";
by_value(array_reverse(['a', 'b', 'c']));

function kept(array $p): ArrayObject
{
    return new ArrayObject($p);
}
separate('a parameter, the caller holds it', kept($a), function () use (&$a) { $a[1] = 'array'; }, function () use (&$a) { return $a; });

separate('a constant', new ArrayObject(FIXED), function () { }, fn() => FIXED);

function literal(): ArrayObject
{
    return new ArrayObject(['a', 'b']);
}
separate('a literal', literal(), function () { }, fn() => literal()->getArrayCopy());

function &counted(): array
{
    static $s = null;
    $s ??= array_reverse(['a', 'b', 'c']);
    return $s;
}
separate('a static variable', new ArrayObject(counted()), function () { $s = &counted(); $s[1] = 'array'; }, fn() => counted());

$r = array_reverse(['a', 'b', 'c']);
$ref = &$r;
separate('in a reference', new ArrayObject($ref), function () use (&$r) { $r[1] = 'array'; }, function () use (&$r) { return $r; });

$outer = ['in' => array_reverse(['a', 'b', 'c'])];
separate('an element', new ArrayObject($outer['in']), function () use (&$outer) { $outer['in'][1] = 'array'; }, function () use (&$outer) { return $outer['in']; });

function all(): void
{
    $o = new ArrayObject(func_get_args());
    $o[0] = 'object';
    echo 'func_get_args()', "\n  ", json_encode(func_get_args()), ' ', json_encode($o->getArrayCopy()), "\n";
    $x = new ArrayObject(func_get_arg(0));
    $x[0] = 'object';
    $y = new ArrayObject(func_get_args()[0]);
    $y[] = 'object';
    echo 'func_get_arg(0)', "\n  ", json_encode(func_get_args()), ' ', json_encode($x->getArrayCopy()), ' ', json_encode($y->getArrayCopy()), "\n";
}
all(array_reverse(['a', 'b']), 2);

function variadic(...$rest): void
{
    $o = new ArrayObject($rest);
    $o[0] = 'object';
    $rest[1] = 'array';
    echo 'a variadic parameter', "\n  ", json_encode($rest), ' ', json_encode($o->getArrayCopy()), "\n";
}
variadic('a', 'b');

echo "a subclass's parameter\n";
$o = new PassingOn($a);
echo '  the object: ', json_encode($o->getArrayCopy()), ', the variable: ', json_encode($a), "\n";
$o = new PassingOn(array_reverse(['a', 'b']));
echo '  the object: ', json_encode($o->getArrayCopy()), "\n";

$args = [array_reverse(['a', 'b'])];
$o = new ArrayObject(...$args);
$o[0] = 'object';
$o = (new ReflectionClass('ArrayObject'))->newInstanceArgs($args);
$o[1] = 'object';
$o->exchangeArray(...$args);
$o[] = 'object';
call_user_func_array([$o, 'exchangeArray'], $args);
$o[] = 'object';
echo "unpacked and by callback\n  ", json_encode($args), ' ', json_encode($o->getArrayCopy()), "\n";

$data = [0, array_reverse(['a', 'b']), []];
$o->__unserialize($data);
$data[1][0] = 'array';
$o[0] = 'object';
echo "__unserialize()\n  ", json_encode($data), ' ', json_encode($o->getArrayCopy()), "\n";

$first = new ArrayObject(array_reverse(['a', 'b']));
$copy = $first->getArrayCopy();
$second = new ArrayObject($copy);
$second[0] = 'object';
$clone = clone $first;
$clone[1] = 'clone';
$old = $first->exchangeArray(['new']);
$old[] = 'old';
echo "copies\n  ", json_encode([$first->getArrayCopy(), $copy, $second->getArrayCopy(), $clone->getArrayCopy(), $old]), "\n";

$x = 1;
$with = [&$x, 2];
$o = new ArrayObject($with);
$o[0] = 5;
$o[1] = 6;
echo "elements that are references\n  ", json_encode($with), ' ', $x, "\n";

// 3. The possible roots.
function way(string $name, Closure $steps): void
{
    $g = $steps();
    $g->current();
    gc_collect_cycles();
    gc_collect_cycles();
    $before = gc_status()['roots'];
    $g->next();
    printf("%-34s %d\n", $name, gc_status()['roots'] - $before);
}

function passed(array $p): ArrayObject
{
    return new ArrayObject($p);
}

function first_of(): ArrayObject
{
    return new ArrayObject(func_get_arg(0));
}

echo "Possible roots:\n";
way('ArrayObject, a literal', function () { $n = new Node; yield; $o = new ArrayObject([$n]); yield; });
way('ArrayObject, a variable', function () { $n = new Node; $v = [$n]; yield; $o = new ArrayObject($v); yield; });
way('ArrayObject, a reference', function () { $n = new Node; $v = [$n]; $r = &$v; yield; $o = new ArrayObject($r); yield; });
way('ArrayObject, integers', function () { $n = mt_rand(1, 2); yield; $o = new ArrayObject([$n]); yield; });
way('ArrayObject, a parameter', function () { $n = new Node; yield; $o = passed([$n]); yield; });
way('ArrayObject, a held parameter', function () { $n = new Node; $v = [$n]; yield; $o = passed($v); yield; });
way('ArrayObject, func_get_arg', function () { $n = new Node; yield; $o = first_of([$n]); yield; });
way('ArrayObject, a subclass', function () { $n = new Node; yield; $o = new Passing([$n]); yield; });
way('ArrayIterator, a literal', function () { $n = new Node; yield; $o = new ArrayIterator([$n]); yield; });
way('exchangeArray, a literal', function () { $n = new Node; $o = new ArrayObject; yield; $o->exchangeArray([$n]); yield; });
way('exchangeArray, a variable', function () { $n = new Node; $v = [$n]; $o = new ArrayObject; yield; $o->exchangeArray($v); yield; });
way('exchangeArray, over objects', function () { $n = new Node; $o = new ArrayObject([$n]); yield; $o->exchangeArray([]); yield; });
way('__construct, a literal', function () { $n = new Node; $o = new ArrayObject; yield; $o->__construct([$n]); yield; });
way('__unserialize, a literal', function () { $n = new Node; $o = new ArrayObject; yield; $o->__unserialize([0, [$n], []]); yield; });
