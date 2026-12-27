<?php
// Calls through a class to methods of internal classes, each site run more
// than once.

class Stamp extends DateTime {
    function __construct(string $t = '2020-01-02 03:04:05', ?DateTimeZone $tz = null) {
        parent::__construct($t, $tz ?? new DateTimeZone('UTC'));
    }
    function format(string $f): string { return '[' . parent::format($f) . ']'; }
    function year() { return DateTime::format('Y') . self::format('m'); }
    function named() { return parent::format(format: 'D'); }
    function later() { $f = parent::format(...); return $f('H'); }
    function spread(...$a) { return parent::format(...$a); }
    static function viaParent($s) { return parent::createFromFormat('Y-m-d', $s, new DateTimeZone('UTC')); }
    static function viaSelf($s) { return self::createFromFormat('Y-m-d', $s, new DateTimeZone('UTC')); }
    static function viaStatic($s) { return static::createFromFormat('Y-m-d', $s, new DateTimeZone('UTC')); }
    static function noThis() { return parent::format('Y'); }
}
class Sub extends Stamp {}
class Own extends Stamp {
    static function createFromFormat($f, $s, $tz = null): DateTime|false {
        echo '(own)';
        return parent::createFromFormat($f, $s, $tz);
    }
}

echo "-- the caller's object\n";
foreach ([new Stamp, new Sub('2021-06-07 08:09:10'), new Stamp('1999-12-31 23:59:59')] as $d) {
    echo get_class($d), ' ', $d->format('Y-m-d'), ' ', $d->year(), ' ', $d->named(), ' ',
        $d->later(), ' ', $d->spread('i'), "\n";
}

echo "-- the called scope\n";
foreach ([Stamp::class, Sub::class, Own::class, Stamp::class, Own::class, Sub::class] as $c) {
    echo $c, ': ', get_class($c::viaParent('2020-02-03')), ' ', get_class($c::viaSelf('2020-02-03')), ' ',
        get_class($c::viaStatic('2020-02-03')), "\n";
}
for ($i = 1; $i < 4; $i++) {
    $d = DateTime::createFromFormat('Y-m-d', "202$i-01-01", new DateTimeZone('UTC'));
    $e = datetime::CREATEFROMFORMAT('Y-m-d', "202$i-01-01", new DateTimeZone('UTC'));
    $f = Stamp::createFromFormat('Y-m-d', "202$i-01-01", new DateTimeZone('UTC'));
    echo get_class($d), get_class($e), get_class($f), ' ', $d->format('Y'), $e->format('Y'), $f->format('Y'), "\n";
}

echo "-- without an object of the class\n";
for ($i = 0; $i < 2; $i++) {
    try {
        echo Stamp::noThis(), "\n";
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
    try {
        echo DateTime::format('Y'), "\n";
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
}
$count = function () { return ArrayObject::count(); };
foreach ([new ArrayObject([1, 2]), new stdClass, new ArrayObject([1]), null, new ArrayObject([])] as $o) {
    try {
        $g = $o ? Closure::bind($count, $o, null) : $count;
        echo $g(), "\n";
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
}

echo "-- constructors of exceptions\n";
class Mine extends RuntimeException {
    function __construct(string $m, public int $n = 0) { parent::__construct("mine: $m", $n * 2); }
    function __toString(): string { return 'S:' . parent::getMessage() . '/' . parent::getCode(); }
}
class Deeper extends Mine {
    function __construct(string $m) { parent::__construct("deeper $m", 21); }
}
foreach (['a', 'b', 'c'] as $i => $m) {
    $e = $i === 1 ? new Deeper($m) : new Mine($m, $i);
    echo get_class($e), ' ', $e->getMessage(), ' ', $e->getCode(), ' ', $e, "\n";
}

echo "-- no access, abstract, undefined\n";
class Copy extends Exception {
    function dup() { return parent::__clone(); }
    function gone() { return parent::nothing(); }
}
for ($i = 0; $i < 2; $i++) {
    foreach (['dup', 'gone'] as $m) {
        try {
            (new Copy)->$m();
        } catch (Error $e) {
            echo $e->getMessage(), "\n";
        }
    }
    try {
        Countable::count();
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
}

echo "-- an internal method, then a user one at the same site\n";
class Bag extends ArrayObject {
    function size() { return static::class . ':' . parent::count(); }
    static function build(array $a) { return new static($a); }
}
class Odd extends Bag {
    function count(): int { return 100 + parent::count(); }
    function total() { return self::count() + ArrayObject::count(); }
}
foreach ([Bag::build([1]), Odd::build([1, 2]), Bag::build([]), Odd::build([1, 2, 3])] as $b) {
    echo $b->size(), ' ', count($b), ' ', $b instanceof Odd ? $b->total() : '-', "\n";
}

echo "-- one site, an object of the class and one that is not\n";
class Wide extends ArrayObject {
    function viaNarrow() { return Narrow::count(); }
    static function make(array $a) { return new static($a); }
}
class Narrow extends Wide {}
trait Counts {
    function n() { return ArrayObject::count(); }
}
class WithList extends ArrayObject { use Counts; }
class Without { use Counts; }
foreach ([Narrow::make([1, 2, 3]), Wide::make([1]), Narrow::make([]), Wide::make([1, 2])] as $o) {
    try {
        echo get_class($o), ' ', $o->viaNarrow(), "\n";
    } catch (Error $e) {
        echo get_class($o), ' ', $e->getMessage(), "\n";
    }
}
foreach ([new WithList([1, 2]), new Without, new WithList([1]), new Without] as $o) {
    try {
        echo get_class($o), ' ', $o->n(), "\n";
    } catch (Error $e) {
        echo get_class($o), ' ', $e->getMessage(), "\n";
    }
}

echo "-- constructors through a class\n";
class Base0 {
    public $log = [];
    function __construct($x = 'b') { $this->log[] = "Base0($x)"; }
}
class Prot0 extends Base0 {
    protected function __construct($x = 'p') { parent::__construct($x); $this->log[] = "Prot0($x)"; }
    static function make(...$a) { return new static(...$a); }
}
class Kid0 extends Prot0 {
    function __construct($x = 'k') { parent::__construct($x . '!'); $this->log[] = "Kid0($x)"; }
    function again() { self::__construct('again'); Base0::__construct('named'); static::__construct('late'); return $this; }
}
class Kid1 extends Kid0 {
    function __construct($x = 'k1') { $this->log[] = "Kid1($x)"; if ($x !== 'late') { parent::__construct($x); } }
}
foreach ([new Kid0, new Kid0('z'), Prot0::make('m'), new Kid1, new Kid1('y')] as $o) {
    echo get_class($o), ': ', implode(' ', $o->log), "\n";
}
echo implode(' ', (new Kid0)->again()->log), "\n";
echo implode(' ', (new Kid1)->again()->log), "\n";

class Priv0 {
    public $n = 0;
    private function __construct() { $this->n++; }
    static function make() { return new static; }
    function re() { self::__construct(); return $this->n; }
    function st() { static::__construct(); return $this->n; }
    static function noThis() { self::__construct(); }
}
class PrivKid extends Priv0 {
    function viaParent() { parent::__construct(); return $this->n; }
    static function kidNoThis() { parent::__construct(); }
}
foreach ([Priv0::make(), PrivKid::make(), Priv0::make(), PrivKid::make()] as $o) {
    foreach (['re', 'st', 'viaParent', 'noThis', 'kidNoThis'] as $m) {
        if (!method_exists($o, $m)) {
            continue;
        }
        try {
            echo get_class($o), "->$m: ", $o->$m(), "\n";
        } catch (Error $e) {
            echo get_class($o), "->$m: ", $e->getMessage(), "\n";
        }
    }
}

class NoCtor {}
class NoCtorKid extends NoCtor {
    function __construct() {
        try {
            parent::__construct();
        } catch (Error $e) {
            echo $e->getMessage(), "\n";
        }
    }
}
class Unrelated {
    function f() { Base0::__construct(); }
    static function s() { Base0::__construct(); }
    function wide() { Kid0::__construct('w'); }
}
for ($i = 0; $i < 2; $i++) {
    new NoCtorKid;
    foreach ([[new Unrelated, 'f'], ['Unrelated', 's'], [new Unrelated, 'wide']] as $c) {
        try {
            $c();
        } catch (Error $e) {
            echo $e->getMessage(), "\n";
        }
    }
}

class Lst extends ArrayObject {
    function __construct(array $a = []) { parent::__construct($a); }
    function refill(array $a) { ArrayObject::__construct($a); return count($this); }
    function viaSelf(array $a) { self::__construct($a); return count($this); }
}
$l = new Lst([1, 2]);
echo count($l), $l->refill([1]), $l->refill([1, 2, 3]), $l->viaSelf([]), $l->viaSelf([4, 5, 6, 7]), count(new Lst), "\n";
class Boom extends LogicException {
    function __construct($m) { parent::__construct(strtoupper($m), 7); }
    function redo($m) { Exception::__construct($m); return $this->getMessage() . $this->getCode(); }
}
foreach (['x', 'y'] as $m) {
    $b = new Boom($m);
    echo $b->getMessage(), $b->getCode(), ' ', $b->redo("re$m"), "\n";
}
