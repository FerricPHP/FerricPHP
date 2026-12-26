<?php
namespace App;

class Gone {
    function __construct(public string $n) {}
    function __destruct() { echo "[gone {$this->n}]"; }
}

class Base {
    public static int $n = 0;
    public static ?string $s = null;
    public static array $list = [];
    public static ?Gone $o = null;
    public static int|float $num = 0;
    public static int $late;
    protected static int $prot = 1;
    private static int $priv = 2;
    public private(set) static int $ro = 3;
    public static $plain = 'p';
    public static int $shared = 10;
    public static int $own = 20;

    static function set($v) { static::$n = $v; return static::$n; }
    static function chain($v) { return [$x = self::$n = $v, $x]; }
    static function inner($v) { self::$prot = $v; self::$priv = $v; self::$ro = $v; return [self::$prot, self::$priv, self::$ro]; }
    static function poly($v) { static::$shared = $v; static::$own = $v; }
}

class Child extends Base {
    public static int $own = 30;
}

trait Counts {
    public static int $hits = 0;
}
class Uses { use Counts; }

function by_val($a) { return \is_array($a) ? \count($a) : \var_export($a, true); }
function by_ref(&$a) { if (\is_array($a)) { $a[] = \count($a); } else { $a .= '!'; } return 'ref'; }
function show(...$a) { echo \implode(' ', \array_map(fn ($v) => \var_export($v, true), $a)), "\n"; }

echo "-- a typed property assigned at one site\n";
foreach ([1, '2', 3.0, true, '4 ', 'x', 5.5, null, [], 6] as $v) {
    try {
        show(Base::set($v), Base::$n);
    } catch (\TypeError $e) {
        echo \get_class($e), ': ', $e->getMessage(), "\n";
    }
}
foreach ([7, '8', 'no'] as $v) {
    try {
        show(...Base::chain($v));
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}

echo "-- values of every kind of operand\n";
for ($i = 0; $i < 3; $i++) {
    Base::$s = 'a' . $i;
    Base::$list = [$i, $i + 1];
    Base::$num = $i / 2;
    Base::$s = null;
    Base::$s = "lit";
    $t = Base::$num = $i * 2;
    show(Base::$s, Base::$list, Base::$num, $t);
}
for ($i = 0; $i < 3; $i++) {
    try {
        Base::$n = $undefined;
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
    Base::$s = $undefined;
    show(Base::$n, Base::$s);
}

echo "-- the value replaced is released at once\n";
for ($i = 0; $i < 3; $i++) {
    Base::$o = new Gone("o$i");
    echo "(set $i)";
}
Base::$o = null;
echo "\n";

echo "-- a property that holds a reference\n";
$r = &Base::$n;
for ($i = 0; $i < 3; $i++) {
    try {
        Base::$n = $i === 1 ? 'bad' : "1$i";
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
    show($r, Base::$n);
}
$r = 99;
show(Base::$n);
unset($r);

echo "-- before it is initialized\n";
for ($i = 0; $i < 2; $i++) {
    try {
        echo by_val(Base::$late), "\n";
    } catch (\Error $e) {
        echo $e->getMessage(), "\n";
    }
}
for ($i = 0; $i < 2; $i++) {
    Base::$late = $i + 40;
    echo by_val(Base::$late), "\n";
}

echo "-- from inside and outside the class\n";
for ($i = 0; $i < 2; $i++) {
    show(...Base::inner($i + 5));
    foreach (['prot', 'priv', 'ro'] as $p) {
        try {
            match ($p) {
                'prot' => Base::$prot = 1,
                'priv' => Base::$priv = 1,
                'ro' => Base::$ro = 1,
            };
        } catch (\Error $e) {
            echo $e->getMessage(), "\n";
        }
    }
    try {
        echo by_val(Base::$prot), "\n";
    } catch (\Error $e) {
        echo $e->getMessage(), "\n";
    }
    echo by_val(Base::$ro), "\n";
}

echo "-- one site, the called class's property\n";
foreach ([Base::class, Child::class, Base::class, Child::class] as $i => $c) {
    $c::poly($i);
    show(Base::$shared, Child::$shared, Base::$own, Child::$own);
}

echo "-- an argument by value or by reference at one site\n";
Base::$list = [1];
Base::$plain = 'p';
foreach (['App\by_val', 'App\by_ref', 'App\by_val', 'App\by_ref', 'App\by_val'] as $f) {
    echo $f(Base::$list), ' ', $f(Base::$plain), ' ', $f(Base::$s), "\n";
}
show(Base::$list, Base::$plain, Base::$s);
$keep = &Base::$plain;
foreach (['App\by_val', 'App\by_val'] as $f) {
    $keep .= '+';
    echo $f(Base::$plain), "\n";
}
unset($keep);
foreach ([1, 2] as $i) {
    Base::$plain = $i;
    echo by_val(Base::$plain), by_val(Child::$plain), by_val(Child::$own), "\n";
}

echo "-- what is told each time\n";
foreach ([1, 2] as $i) {
    try {
        echo by_val(Base::$nope), "\n";
    } catch (\Error $e) {
        echo $e->getMessage(), "\n";
    }
    try {
        echo by_val(Base::$priv), "\n";
    } catch (\Error $e) {
        echo $e->getMessage(), "\n";
    }
    echo by_val(Counts::$hits), "\n";
    Counts::$hits = $i;
    echo by_val(Uses::$hits), "\n";
    Uses::$hits = $i * 10;
}
show(Counts::$hits, Uses::$hits);
