<?php
// Objects and closures made at the same sites again and again, of classes
// and from functions that answer differently.

echo "-- who may call new\n";
class Hidden
{
    private function __construct(public string $by) {}
    public static function make(): static { return new static('make'); }
    public static function own(): self { return new self('own'); }
}
class Guarded
{
    protected function __construct() { echo "guarded "; }
    public static function make(string $c): object { return new $c; }
}
class Ward extends Guarded {}
class Open extends Guarded
{
    public function __construct() { echo "open "; parent::__construct(); }
}
abstract class Half { public function __construct() { echo "never"; } }
class Whole extends Half {}
interface Shape {}
trait Built
{
    public int $n = 0;
    public function __construct(int ...$n) { $this->n = array_sum($n); echo static::class, '/', self::class, '/', __CLASS__, ' '; }
}
class BuiltA { use Built; }
class BuiltB { use Built { __construct as private; } }
class BuiltC extends BuiltA {}
enum Suit { case One; }
class Bare { public $a = [1]; public ?Bare $next = null; public int $unset; }

function attempt(string $c, ...$args): void
{
    try {
        $o = new $c(...$args);
        echo get_class($o), ' ', json_encode($o), "\n";
    } catch (Error $e) {
        echo get_class($e), ': ', $e->getMessage(), "\n";
    }
}
function plain(string $c): void
{
    try {
        $o = new $c;
        echo get_class($o), "\n";
    } catch (Error $e) {
        echo get_class($e), ': ', $e->getMessage(), "\n";
    }
}
for ($i = 0; $i < 3; $i++) {
    foreach (['Hidden', 'Guarded', 'Ward', 'Open', 'Half', 'Whole', 'Shape', 'Built', 'BuiltA', 'BuiltB', 'BuiltC', 'Suit', 'Bare', 'stdClass', 'ArrayObject'] as $c) {
        plain($c);
    }
    attempt('BuiltA', 1, 2);
    attempt('BuiltC', 3, 4);
    attempt('Bare', 1, 2);
    attempt('Bare');
    echo Hidden::make()->by, ' ', Hidden::own()->by, ' ', get_class(Guarded::make('Ward')), "\n";
}

echo "-- arguments of a class without a constructor are not evaluated\n";
function told(string $s): string { echo $s, ' '; return $s; }
for ($i = 0; $i < 2; $i++) {
    $o = new Bare(told('a'), told('b'));
    echo get_class($o), "\n";
}

echo "-- handles and destructors\n";
class Last
{
    public function __construct(public string $n, public ?object $holds = null) {}
    public function __destruct() { echo '~', $this->n, ' '; }
}
class Quiet { public ?object $holds = null; }
class Loud extends Quiet { public function __destruct() { echo '~loud '; } }
for ($i = 0; $i < 3; $i++) {
    $a = new Last('a', new Last('b', new Quiet));
    $q = new Quiet;
    $q->holds = new Last('c');
    $l = new Loud;
    $l->holds = $q;
    $ids = [spl_object_id($a), spl_object_id($a->holds), spl_object_id($q), spl_object_id($l)];
    $q = null;
    $l = null;
    $a = null;
    $again = [new Quiet, new Quiet, new Quiet, new Quiet];
    echo '| ', implode(',', array_map(fn($o) => array_search(spl_object_id($o), $ids, true), $again)), "\n";
    $again = null;
}

echo "-- variables a closure takes\n";
function binds(int $n, ...$rest): array
{
    $s = str_repeat('s', $n);
    $arr = [$n];
    $o = new Last("o$n");
    $ref = $n;
    $alias = &$ref;
    $all = function (int $x = 1, ...$more) use ($s, $arr, $o, &$ref, $alias, $rest, $n) {
        $ref += $x;
        $arr[] = $x;
        return [$s, count($arr), $o->n, $ref, $alias, $rest, $n, $more];
    };
    $short = fn($x) => fn($y) => $x . $s . $y . count($arr) . $alias;
    $gone = function () use ($nothing) { return $nothing; };
    return [$all, $short, $gone, static fn() => $n];
}
for ($i = 1; $i < 4; $i++) {
    [$all, $short, $gone, $static] = binds($i, 'r', $i);
    echo json_encode([$all(), $all(2, 3), $short('<')('>'), $gone(), $static()]), "\n";
    echo json_encode(array_keys((new ReflectionFunction($all))->getStaticVariables())), "\n";
    $all = $short = $gone = $static = null;
    echo "\n";
}

echo "-- closures inside closures, called for the first time or again\n";
$outer = function (int $n) {
    static $calls = 0;
    $calls++;
    return array_map(fn($x) => (function () use ($x, $n) { return $x * $n; })(), range(1, 3 + $calls));
};
for ($i = 0; $i < 3; $i++) {
    echo implode(',', $outer($i)), "\n";
}

echo "-- one declaration in several scopes\n";
trait Scoped
{
    private static string $s = 'none';
    public static function set(string $v): void { self::$s = $v; }
    public function read(): Closure { return function () { return self::class . ':' . static::class . ':' . self::$s . ':' . get_class($this); }; }
    public static function still(): Closure { return static fn() => self::class . ':' . static::class . ':' . self::$s; }
}
class ScopeA { use Scoped; }
class ScopeB { use Scoped; }
class ScopeC extends ScopeA {}
ScopeA::set('a');
ScopeB::set('b');
class Reader
{
    private $secret = 'reader';
    public function get(): Closure { return function () { return $this->secret . '/' . self::class; }; }
}
class Other { private $secret = 'other'; }
for ($i = 0; $i < 2; $i++) {
    foreach ([new ScopeA, new ScopeB, new ScopeC, new ScopeA] as $o) {
        echo $o->read()(), ' ', $o::still()(), "\n";
    }
    $get = (new Reader)->get();
    echo $get(), ' ', Closure::bind($get, new Other, Other::class)(), ' ', $get->call(new Other), ' ', $get(), "\n";
    try {
        echo Closure::bind($get, new Other, null)(), "\n";
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
}
echo "-- end\n";
