<?php
// Methods the engine itself calls: destructors, __toString, magic methods,
// the methods of Iterator, ArrayAccess, Countable and JsonSerializable.
function show(string $title, callable $f): void {
    echo "-- $title\n";
    try {
        $r = $f();
        if ($r !== null) { var_dump($r); }
    } catch (Throwable $e) {
        do {
            echo get_class($e), ': ', $e->getMessage(), ' @', $e->getLine(), "\n";
            foreach ($e->getTrace() as $i => $t) {
                echo "  #$i ", isset($t['line']) ? $t['line'] : '[internal]', ' ', $t['class'] ?? '', $t['type'] ?? '', $t['function'], '(', count($t['args'] ?? []), ")\n";
            }
        } while ($e = $e->getPrevious());
    }
}

class Text {
    public static ?Text $only = null;
    public function __construct(private string $s) {}
    public function __toString(): string { self::$only = null; $x = str_repeat('x', 40); return $this->s . strlen($x) . func_num_args(); }
    public function __destruct() { echo "gone {$this->s}\n"; }
}
show('__toString drops the last handle', function () { Text::$only = new Text('a'); return 'v' . Text::$only . 'w'; });
show('strlen of an object', function () { Text::$only = new Text('b'); return strlen(Text::$only); });
show('implode', fn() => implode(',', [new Text('c'), new Text('d')]));

class Bad {
    public function __construct(private int $n) {}
    public function __toString(): string { throw new LogicException("text {$this->n}"); }
    public function __destruct() { throw new RuntimeException("destruct {$this->n}"); }
}
show('__toString throws, then the destructor', fn() => 'x' . new Bad(1));
show('unset throws', function () { $b = new Bad(2); unset($b); });
show('destructor while an exception passes', function () { $b = new Bad(3); throw new DomainException('first'); });
show('two at once', function () { $a = [new Bad(4), new Bad(5)]; $a = null; });

class Back {
    public static array $kept = [];
    public int $n = 0;
    public function __destruct() { $this->n++; self::$kept[] = $this; echo "kept {$this->n}\n"; }
}
show('resurrected', function () { $b = new Back; $b = null; echo count(Back::$kept), Back::$kept[0]->n, "\n"; Back::$kept = []; });

class Trace {
    public function __destruct() { foreach (debug_backtrace() as $t) { echo $t['class'] ?? '', $t['type'] ?? '', $t['function'], ' ', $t['line'] ?? '-', isset($t['object']) ? ' obj' : '', "\n"; } }
    public function __toString(): string { ob_start(); debug_print_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS); return preg_replace('~/\S*/~', '', ob_get_clean()); }
}
show('trace of a destructor', function () { $t = new Trace; $t = null; });
show('trace of __toString', function () { $t = new Trace; $s = trim($t); unset($t); return $s; });

class P { private int $secret = 1; private function hid() { return 'P::hid'; } public function __destruct() { echo $this->hid(), $this->secret, ' ', static::class, ' ', self::class, ' ', get_called_class(), "\n"; } }
class K extends P { private int $secret = 2; private function hid() { return 'K::hid'; } }
show('scope of an inherited method', function () { $k = new K; $k = null; });

class Private_ { private function __destruct() { echo "never\n"; } }
show('private destructor', function () { $p = new Private_; $p = null; });

class Magic implements ArrayAccess, Countable, IteratorAggregate, JsonSerializable {
    private array $d = ['k' => 1];
    public function __get($n) { return "get $n " . func_num_args(); }
    public function __set($n, $v) { echo "set $n ", json_encode($v), "\n"; }
    public function __isset($n) { return $n === 'yes'; }
    public function __unset($n) { echo "unset $n\n"; }
    public function __call($n, $a) { return "$n(" . implode(',', $a) . ')'; }
    public static function __callStatic($n, $a) { return "static $n(" . implode(',', $a) . ')'; }
    public function __invoke(...$a) { return array_sum($a); }
    public function offsetGet(mixed $o): mixed { return $this->d[$o] ?? "none $o"; }
    public function offsetSet(mixed $o, mixed $v): void { if ($o === null) { $this->d[] = $v; } else { $this->d[$o] = $v; } }
    public function offsetExists(mixed $o): bool { return isset($this->d[$o]); }
    public function offsetUnset(mixed $o): void { unset($this->d[$o]); }
    public function count(): int { return count($this->d); }
    public function getIterator(): Iterator { yield from $this->d; }
    public function jsonSerialize(): mixed { return $this->d; }
}
show('magic methods', function () {
    $m = new Magic; $m->a = [1]; unset($m->b);
    $m['z'] = 5; $m[] = 6; unset($m['k']);
    return [$m->q, isset($m->yes), isset($m->no), $m->go(1, 2), Magic::st(3), $m(1, 2, 3), array_map($m, [1, 2]), $m['z'], $m['nope'], isset($m['z']), empty($m['y']), count($m), iterator_to_array($m), json_encode($m)];
});

class Untyped { public function __toString(): string { return 5; } }
show('return type', fn() => (string) new Untyped);
class Steps implements Iterator {
    private int $i = 0;
    public function current(): mixed { return $this->i * 2; }
    public function key(): mixed { return "k{$this->i}"; }
    public function next(): void { $this->i++; }
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { if ($this->i === 3) { throw new RangeException('end'); } return true; }
}
show('iterator', function () { foreach (new Steps as $k => $v) { echo "$k=$v\n"; } });
show('iterator_to_array', fn() => iterator_to_array(new Steps));
class Order implements Countable {
    public function count(): int { static $n = 0; return ++$n; }
    #[Deprecated('old')] public function __toString(): string { return 'dep'; }
}
show('static variable', function () { $o = new Order; return count($o) . count($o) . count(new Order); });
show('deprecated', fn() => 'x' . new Order);
class Deep { public function __construct(public ?Deep $in, private int $n) {} public function __destruct() { if ($this->n % 100 === 0) { echo $this->n, ' '; } } }
show('nested destructors', function () { $d = null; for ($i = 1; $i <= 300; $i++) { $d = new Deep($d, $i); } $d = null; echo "\n"; });
class Ends { public function __construct(private string $n) {} public function __destruct() { echo "end {$this->n}\n"; if ($this->n === 'two') { exit(0); } } }
$one = new Ends('one'); $two = new Ends('two'); $three = new Ends('three');
echo "done\n";
