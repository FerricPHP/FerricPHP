<?php
declare(strict_types=1);
// `Cls::$typed = $value` when the type takes the value as it is, and when
// it does not.
class D
{
    public function __construct(public string $n, public ?Closure $f = null) {}
    public function __destruct()
    {
        echo "~$this->n ";
        if ($this->f) {
            ($this->f)();
        }
    }
    public function __toString(): string
    {
        return "D$this->n";
    }
}
class A
{
    public static ?D $d = null;
    public static int $i = 1;
    public static float $f = 1.0;
    public static ?string $s = null;
    public static string $noDefault;
    public static ?int $nullable;
    public static int|string|null $u = null;
    public static iterable $it = [];
    public static object $o;
    public static ?self $self = null;
    public static D|array|false $x = false;
    public static bool $b = false;
    public static $plain;
    public static string $const = self::C . 'x';
    const C = 'c';

    public static function set(string $p, $v)
    {
        try {
            switch ($p) {
                case 'd': $r = self::$d = $v; break;
                case 'i': $r = static::$i = $v; break;
                case 'f': $r = self::$f = $v; break;
                case 's': $r = static::$s = $v; break;
                case 'noDefault': $r = self::$noDefault = $v; break;
                case 'nullable': $r = self::$nullable = $v; break;
                case 'u': $r = A::$u = $v; break;
                case 'it': $r = self::$it = $v; break;
                case 'o': $r = self::$o = $v; break;
                case 'self': $r = self::$self = $v; break;
                case 'x': $r = self::$x = $v; break;
                case 'b': $r = self::$b = $v; break;
                case 'const': $r = self::$const = $v; break;
            }
            echo "$p = ", is_object($r) ? get_class($r) : json_encode($r), "\n";
        } catch (Throwable $t) {
            echo get_class($t), ': ', $t->getMessage(), "\n";
        }
    }
}
class B extends A
{
    public static int $i = 2;
}

function all($v)
{
    foreach (['d', 'i', 'f', 's', 'noDefault', 'nullable', 'u', 'it', 'o', 'self', 'x', 'b', 'const'] as $p) {
        A::set($p, $v);
    }
}
foreach ([new D('one'), null, 5, '7', 'text', 2.0, 2.5, true, false, [1], new ArrayObject([1]), new B, new D('two')] as $k => $v) {
    echo "-- $k\n";
    all($v);
    all($v);
    $v = null;
}

echo "-- inheritance\n";
B::set('i', 10);
B::set('s', 'shared');
A::set('i', 20);
var_dump(A::$i, B::$i, A::$s, B::$s);

echo "-- uninitialized\n";
class U
{
    public static ?int $a;
    public static string $b;
    public static function a($v) { self::$a = $v; }
    public static function b($v) { self::$b = $v; }
}
foreach (['a', 'b'] as $p) {
    try {
        var_dump(U::$$p);
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
}
var_dump(isset(U::$a), isset(U::$b));
U::a(null);
var_dump(U::$a);
U::a(3);
U::a(null);
U::a(null);
var_dump(U::$a);
U::b('x');
U::b('y');
var_dump(U::$b);

echo "-- references\n";
class R
{
    public static ?int $n = 1;
    public static ?string $s = 's';
    public static $any;
    public static function n($v) { self::$n = $v; }
    public static function s($v) { self::$s = $v; }
}
$n = &R::$n;
R::n(2);
var_dump($n);
try {
    R::n('no');
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
R::n('12');
var_dump($n);
try {
    $n = 'bad';
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
R::$any = &R::$n;
try {
    R::n(null);
    R::$any = 'x';
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
unset($n);
$x = 'from a reference';
$y = &$x;
$set = function () use (&$y) { R::$s = $y; };
$set();
$set();
$y = 'changed';
var_dump(R::$s, $x);

echo "-- destructors\n";
class W
{
    public static ?D $d = null;
    public static D|string|null $e = null;
    public static function d($v) { return self::$d = $v; }
    public static function e($v) { return self::$e = $v; }
}
W::d(new D('a', function () { echo '[', W::$d?->n ?? 'null', '] '; W::d(new D('b')); }));
var_dump(W::d(null));
var_dump(W::$d?->n);
W::d(new D('c', function () { throw new Exception('from a destructor'); }));
try {
    W::d(new D('d'));
} catch (Exception $e) {
    echo $e->getMessage(), ' ', W::$d->n, "\n";
}
W::e(new D('e', function () { W::$e = 'written by the destructor'; }));
echo W::e('plain'), ' / ', W::$e, "\n";
W::e(new D('f', function () { W::e(null); }));
var_dump(W::e(new D('g'))->n, W::$e);
W::d(null);

echo "-- in a loop, as an expression\n";
class L
{
    public static int $sum = 0;
    public static ?array $last = null;
    public static array|int $mixed = 0;
}
for ($i = 0; $i < 5; $i++) {
    L::$sum = L::$sum + $i;
    L::$last = [$i, L::$last];
    L::$mixed = $i % 2 ? $i : [$i];
}
var_dump(L::$sum, json_encode(L::$last), L::$mixed);
$a = L::$last = [1];
$a[] = 2;
var_dump(count(L::$last), count($a));
var_dump(L::$sum = $undefined ?? 9, L::$sum);
try {
    L::$sum = $undefined;
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
echo "end\n";
