<?php
class Kinds {
    public static $untyped; public static $null = null; public static $lit = 'literal'; public static $arr = [1, ['k' => 2]];
    public static int $late; public static ?array $typed = null; public static float $float = 2; public static int|string $union = 5;
    public static $expr = N . '?'; public static array $exprs = [self::K, N, 'k' => self::T]; const K = N . '!'; const int T = 7; const L = [1, 2];
    public static $obj; private static $priv = 1; protected static $prot = ['p'];
    static function priv() { return ++self::$priv; }
    static function names($n) { return static::$$n; }
}
class Heir extends Kinds {
    public static $lit = 'own'; public $list = [self::K, 'x' => self::L];
    static function both() { return [static::$lit, parent::$lit, self::$arr, static::$expr, ++static::$prot[0]]; }
}
class Grand extends Heir { public static $more = ['x']; public $p = self::K; public $q = [1, 'two']; protected $r = 3.5; public ?int $i; public float $f = 1; const OWN = parent::K . N; }
trait Counts {
    private static int $n = 0; public static $seen = []; public static $u; public static $c = N . 'c';
    static function hit($k) { static $v = 0; self::$seen[$k] = ++self::$n; return [self::$n, self::$seen, ++$v, self::$c, self::$u ??= $k]; }
}
class One { use Counts; }
class Two { use Counts; public static $seen = []; }
class OneHeir extends One { public static $c = 'heir'; }
readonly class Ro { const C = 'c' . N; function __construct(public string $x = self::C) {} static function n() { static $n = 0; return ++$n; } }
enum E: string { case A = 'a'; case B = 'b' . 'x'; const D = self::B; static function n() { static $n = N; return $n .= '+'; } }
class Failed extends RuntimeException { public static $made = 0; protected $code = 5; static function make() { self::$made++; return new self('m' . self::$made); } }
class Dies { public static $all = []; function __construct(public $how) { self::$all[] = $how; } function __destruct() { echo "~{$this->how}:", count(self::$all), Kinds::$union, "\n"; Kinds::$union = 'dtor'; self::$all[] = 'd'; if ($this->how === 'exit') { exit; } } }
