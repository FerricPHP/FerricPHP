<?php
// The numbers of the next three objects after a text that was cut off, at every place: they show what the
// failed unserialize() freed, and in which order. `cut.php show` prints them with the texts.
set_error_handler(fn () => true); $o = new stdClass; $o->x = [1]; $r = [1, 2];
function even() { $x = []; for ($j = 0; $j < 60; $j++) { $n = new stdClass; $x[spl_object_id($n)] = $n; } unset($n); ksort($x); while ($x) array_pop($x); }
class Typed { public int $i = 1; protected ?Typed $t = null; private array $l = []; public $any; function __construct($d) { if ($d) $this->t = new self($d - 1); $this->l = [new stdClass, 'k' => $this->t]; } }
class Wakes { public $a; function __wakeup() {} } class Own { public $d; function __serialize(): array { return [$this->d, 1]; } function __unserialize(array $d): void { $this->d = $d[0]; } }
$w = new Wakes; $w->a = [$o, new stdClass]; $own = new Own; $own->d = [$w, new stdClass];
$make = ['ArrayObject' => new ArrayObject(['a' => $o, 'b' => $o]), 'ArrayIterator' => new ArrayIterator([1, [2]]), 'SplObjectStorage' => new SplObjectStorage, 'SplDoublyLinkedList' => new SplDoublyLinkedList, 'SplQueue' => new SplQueue,
    'SplFixedArray' => new SplFixedArray(3), 'stdClass' => (object) ['a' => $o, 'b' => $o, 'c' => (object) ['q' => new stdClass]], 'Typed' => new Typed(2), 'Wakes' => $w, 'Own' => $own];
$make['SplObjectStorage'][$o] = ['data', &$r]; $make['SplDoublyLinkedList'][] = $o; $make['SplQueue'][] = $o; $make['SplFixedArray'][1] = $o;
even();
foreach ($make as $k => $m) {
    $s = serialize([$m, $o, $m]); echo "$k\n"; $line = [];
    for ($i = 0; $i <= strlen($s); $i++) {
        try { $v = unserialize(substr($s, 0, $i)); } catch (Throwable $t) { unset($t); }
        unset($v); $a = new stdClass; $b = new stdClass; $c = new stdClass; $n = implode(',', array_map('spl_object_id', [$a, $b, $c])); unset($a, $b, $c); even();
        if (isset($argv[1])) echo "$i $n ", substr($s, 0, $i), "\n"; elseif (($line[array_key_last($line) ?? 0][0] ?? '') === $n) $line[array_key_last($line)][1] = $i; else $line[] = [$n, $i];
    }
    foreach ($line as [$n, $to]) echo "  up to $to: $n\n";
}
