<?php
// count() of objects: Countable on a user class, a builtin class's own
// count, what a count() that throws leaves in the trace, objects that
// cannot be counted, sizeof(), the recursive mode.
class C1 implements Countable { function __construct(public $n) {} function count(): int { return $this->n; } }
class C2 implements Countable { function count(): int { throw new LogicException('no count'); } }
class C3 extends ArrayObject {}
class C4 extends ArrayObject { function count(): int { return 99; } }
class C5 implements Countable { #[ReturnTypeWillChange] function count() { return '7 apples'; } }
class C6 implements Countable { #[ReturnTypeWillChange] function count() { return 2.9; } }
class C7 implements Countable { function count(): int { echo "counting\n"; return count([1, 2]) + sizeof([3]); } function __destruct() { echo "C7 gone\n"; } }
function show($v) { var_dump($v); }
function all() {
    $a = new C1(3);
    show(count($a)); show(sizeof($a)); show(count($a, COUNT_RECURSIVE)); show(count(new C1(-4)));
    show(count(new ArrayObject([1, 2])) + count(new SplObjectStorage) + count(new C3([1])) + count(new C4([1])));
    show(count(new SplFixedArray(4))); show(count(new ArrayIterator([1, 2, 3]))); show(count(new SplQueue));
    try { show(count(new C2)); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n", $e->getTraceAsString(), "\n"; }
    try { show(count(new stdClass)); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n", $e->getTraceAsString(), "\n"; }
    try { show(sizeof(function () {})); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { show(count(new C5)); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    show(count(new C6));
    show(count(new C7));
    echo "after C7\n";
    $r = new C1(5); $ref = &$r; show(count($ref));
    show(count(...[$a])); show(call_user_func('count', $a)); show(array_map('count', [$a, [1]]));
    try { show(count(null)); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { show(count("str")); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    show(count($undef ?? []));
}
all();
all();

// ArrayAccess: the methods the class recorded, and the classes without a record.
class AA implements ArrayAccess {
    public array $d = [1 => 'one', 'k' => null];
    function offsetGet(mixed $k): mixed { echo "get(", var_export($k, true), ")\n"; return $this->d[$k] ?? 'none'; }
    function offsetSet(mixed $k, mixed $v): void { echo "set(", var_export($k, true), ")\n"; if ($k === null) { $this->d[] = $v; } else { $this->d[$k] = $v; } }
    function offsetExists(mixed $k): bool { echo "exists(", var_export($k, true), ")\n"; return array_key_exists($k, $this->d); }
    function offsetUnset(mixed $k): void { echo "unset(", var_export($k, true), ")\n"; unset($this->d[$k]); }
}
class AB extends AA {
    function offsetGet(mixed $k): mixed { echo "AB "; return parent::offsetGet($k); }
}
class AT extends AA {
    function offsetGet(mixed $k): mixed { throw new LogicException("no $k"); }
    function offsetExists(mixed $k): bool { return true; }
}
class AO extends ArrayObject {
    function offsetGet(mixed $k): mixed { echo "AO get\n"; return parent::offsetGet($k); }
    function offsetSet(mixed $k, mixed $v): void { echo "AO set\n"; parent::offsetSet($k, $v); }
    function offsetExists(mixed $k): bool { echo "AO exists\n"; return parent::offsetExists($k); }
}
class AR implements ArrayAccess {
    private $d = [];
    function &offsetGet(mixed $k): mixed { if (!isset($this->d[$k])) { $this->d[$k] = null; } return $this->d[$k]; }
    function offsetSet(mixed $k, mixed $v): void { $this->d[$k] = $v; }
    function offsetExists(mixed $k): bool { return isset($this->d[$k]); }
    function offsetUnset(mixed $k): void { unset($this->d[$k]); }
}
foreach ([new AA, new AB, new AT, new AO([1 => 'x']), new AR] as $a) {
    echo get_class($a), "\n";
    for ($n = 0; $n < 2; $n++) {
        try {
            var_dump($a[1]);
            $a[2] = 'two';
            $a[] = 'pushed';
            var_dump(isset($a[2]), isset($a['zz']), empty($a[2]), isset($a['k']));
            var_dump($a['zz'] ?? 'dflt');
            $a[2] .= '!';
            var_dump($a[2]);
            unset($a[2]);
            var_dump(isset($a[2]));
            $a[3][] = 1;
            var_dump($a[3]);
        } catch (Throwable $e) {
            echo get_class($e), ': ', $e->getMessage(), "\n";
        }
    }
}
$r = new AR; $r['x']['y'] = 5; $r['x']['z'][] = 6; var_dump($r['x']);
$o = new stdClass;
try { $o[1] = 2; } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { var_dump($o[1]); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { var_dump(isset($o[1])); } catch (Error $e) { echo $e->getMessage(), "\n"; }
