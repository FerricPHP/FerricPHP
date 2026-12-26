<?php
// Calls whose method is not known where they are written: a name in a
// variable, arguments unpacked from an array, a missing static method that
// `__callStatic` answers, and the shapes a framework builds of them.
class Base {
    public function pub($a, $b = 'd') { return "pub:$a:$b"; }
    protected function prot($a) { return "prot:$a"; }
    private function priv($a) { return "priv:$a"; }
    public static function stat($a) { return "stat:$a:" . static::class; }
    public function viaThis($m, ...$args) { return $this->$m(...$args); }
    public function byRef(&$x, $y) { $x .= "+$y"; return $x; }
    public function variadic(...$all) { return implode(',', $all); }
    public function refVariadic($first, &...$rest) { foreach ($rest as &$r) { $r++; } return $first; }
    public function named($a, $b = 'B', $c = 'C') { return "$a|$b|$c"; }
    public function __invoke($a) { return "invoke:$a"; }
}
class Child extends Base {
    private function priv($a) { return "child-priv:$a"; }
    public function callPriv($m) { return $this->$m('x'); }
}
class Magic {
    public function __call($n, $a) { return "__call:$n:" . json_encode($a); }
    public static function __callStatic($n, $a) { return static::class . "::__callStatic:$n:" . json_encode($a); }
    public function real($a) { return "real:$a"; }
    private function hidden($a) { return "hidden:$a"; }
    public function inside($m) { return [$this->$m(1), self::$m(2), static::$m(3), Magic::$m(4)]; }
    public static function sinside($m) { return [self::$m(2), static::$m(3), Magic::$m(4), self::lit(5), static::lit(6)]; }
}
class MagicChild extends Magic {
    public static function viaParent() { return parent::missing(7); }
}
class OnlyStatic {
    public static function __callStatic($n, $a) { return "only:$n:" . json_encode($a) . ':' . static::class; }
    public function fromObject() { return [self::x(1), static::y(2), OnlyStatic::z(3)]; }
}
class OnlyStaticChild extends OnlyStatic {}
class Facade {
    public static $inst;
    public static function __callStatic($method, $args) { $instance = static::$inst; return $instance->$method(...$args); }
}
class Forwarder {
    private $t;
    public function __construct($t) { $this->t = $t; }
    public function __call($method, $parameters) { return $this->t->{$method}(...$parameters); }
}
class Thrower {
    public static function __callStatic($n, $a) { throw new RuntimeException("thrown from $n with " . count($a)); }
}
class RefStatic {
    public static function __callStatic($n, $a) { $a[0] = 'changed'; return $n; }
}
class Tracer {
    public static function __callStatic($n, $a) {
        return array_map(fn($f) => ($f['class'] ?? '') . ($f['type'] ?? '') . $f['function'] . '/' . count($f['args'] ?? []), debug_backtrace());
    }
}
class Chain {
    public static function __callStatic($n, $a) { return $n === 'stop' ? 'end:' . json_encode($a) : static::stop($n, ...$a); }
}
function show($label, callable $f) {
    try {
        $r = $f();
        echo $label, ': ', is_string($r) ? $r : json_encode($r), "\n";
    } catch (Throwable $e) {
        echo $label, ': ', get_class($e), ': ', $e->getMessage(), "\n";
    }
}
function gen() { yield 1; yield 2; }
function boom() { throw new LogicException('argument failed'); }
function plain($a, $b = 'B', ...$rest) { return "$a|$b|" . implode(',', $rest); }
function refs(&$a, &$b) { $a++; $b++; return $a + $b; }

function names() {
    $o = new Base; $c = new Child;
    foreach (['pub', 'PUB', 'prot', 'priv', 'stat', '__invoke', 'nope', 'viaThis'] as $m) {
        show("name $m", fn() => $o->$m('1'));
    }
    foreach ([12, null, ['pub'], 1.5, true, new Base] as $m) {
        show('name ' . gettype($m), fn() => $o->$m('1'));
    }
    show('name undefined', function () use ($o) { return @$o->$undefined('1'); });
    show('on null', function () { $n = null; $m = 'pub'; return $n->$m(1); });
    show('this prot', fn() => $o->viaThis('prot', 'p'));
    show('this priv', fn() => $o->viaThis('priv', 'p'));
    show('child this priv', fn() => $c->viaThis('priv', 'p'));
    show('child own priv', fn() => $c->callPriv('priv'));
    show('child prot', fn() => $c->callPriv('prot'));
    $m = 'pub';
    $r = [];
    for ($i = 0; $i < 4; $i++) { $r[] = ($i % 2 ? $o : $c)->$m($i); }
    echo 'two classes: ', implode(' ', $r), "\n";
    $names = ['pub', 'variadic', 'named'];
    $r = [];
    for ($i = 0; $i < 6; $i++) { $n = $names[$i % 3]; $r[] = $o->$n($i); }
    echo 'three names: ', implode(' ', $r), "\n";
    $g = new Magic;
    foreach (['real', 'hidden', 'missing', 'inside'] as $m) {
        show("magic $m", fn() => $g->$m('x'));
    }
    show('magic static inside', fn() => Magic::sinside('missing'));
    show('magic child inside', fn() => (new MagicChild)->inside('hidden'));
}

function unpacks() {
    $o = new Base;
    show('list 1', fn() => $o->pub(...[1]));
    show('list 2', fn() => $o->pub(...[1, 2]));
    show('list 0', fn() => $o->pub(...[]));
    show('list 3', fn() => $o->pub(...[1, 2, 3]));
    show('after positional', fn() => $o->pub(1, ...[2]));
    show('two lists', fn() => $o->variadic(...[1, 2], ...[3], ...[], ...[4, 5]));
    show('named key', fn() => $o->named(...['a' => 1, 'c' => 3]));
    show('mixed keys', fn() => $o->named(...[1, 'c' => 3]));
    show('positional after named', fn() => $o->named(...['a' => 1, 5 => 2]));
    show('unknown name', fn() => $o->named(...['a' => 1, 'zz' => 2]));
    show('holes', function () use ($o) { $h = [1, 2, 3, 4]; unset($h[1], $h[2]); return $o->variadic(...$h); });
    show('not a list', function () use ($o) { $h = [5 => 'a', 2 => 'b']; return $o->variadic(...$h); });
    show('generator', fn() => $o->variadic(...gen()));
    show('iterator', fn() => $o->variadic(...new ArrayIterator(['x', 'y'])));
    show('string', fn() => $o->variadic(...'abc'));
    show('null', fn() => $o->variadic(...null));
    show('references inside', function () use ($o) { $v = 'v'; $a = [&$v, 'w']; $r = $o->variadic(...$a); $v = 'changed'; return $r; });
    show('by reference', function () use ($o) { $a = ['x', 'y']; $r = $o->byRef(...$a); return [$r, $a]; });
    show('by reference of a copy', function () use ($o) { $a = ['x', 'y']; $b = $a; $r = $o->byRef(...$a); return [$r, $a, $b]; });
    show('by reference of a temporary', fn() => $o->byRef(...['x', 'y']));
    show('reference variadic', function () use ($o) { $a = ['f', 1, 2]; $r = $o->refVariadic(...$a); return [$r, $a]; });
    show('function', fn() => plain(...[1, 2, 3, 4]));
    show('function refs', function () { $a = [1, 2]; $r = refs(...$a); return [$r, $a]; });
    show('closure', fn() => (fn($a, $b) => "$a-$b")(...['p', 'q']));
    show('internal', fn() => [max(...[3, 9, 4]), str_replace(...['a', 'b', 'banana']), implode(...[',', [1, 2]])]);
    show('internal by reference', function () { $a = [[3, 1, 2]]; sort(...$a); return $a; });
    show('internal push', function () { $list = [1]; array_push($list, ...[2, 3]); return $list; });
    show('internal too many', fn() => strlen(...['a', 'b']));
    show('new', fn() => (new ArrayObject(...[[1, 2]]))->count());
    show('static', fn() => Base::stat(...['s']));
    $big = range(1, 70);
    show('seventy', fn() => strlen($o->variadic(...$big)));
    show('dynamic and list', function () use ($o) { $m = 'named'; $args = ['x', 'y']; return $o->$m(...$args); });
    show('forwarder', fn() => (new Forwarder($o))->named('f', 'g'));
    show('forwarder missing', fn() => (new Forwarder($o))->nothing('f'));
    show('forwarder reference', function () use ($o) { $x = 'x'; $r = (new Forwarder($o))->byRef($x, 'y'); return [$r, $x]; });
}

function statics() {
    show('static', fn() => Magic::foo(1, 'two'));
    show('static none', fn() => Magic::foo());
    show('static child', fn() => MagicChild::foo(1));
    show('static parent', fn() => MagicChild::viaParent());
    show('static only', fn() => [OnlyStatic::a(1), OnlyStaticChild::b(2)]);
    show('static from object', fn() => (new OnlyStaticChild)->fromObject());
    show('static class in variable', function () { $c = 'OnlyStaticChild'; return $c::fromVariable(1); });
    show('static both in variables', function () { $c = 'OnlyStatic'; $m = 'dyn'; return $c::$m(1); });
    show('static on object', function () { $o = new OnlyStaticChild; return $o::onObject(1); });
    show('static named', fn() => OnlyStatic::n(a: 1, b: 2));
    show('static mixed named', fn() => OnlyStatic::n(1, b: 2));
    show('static list', fn() => OnlyStatic::u(...[1, 2, 3]));
    show('static named list', fn() => OnlyStatic::u(...['k' => 1, 'l' => 2]));
    show('static many', fn() => OnlyStatic::m(1, 2, 3, 4, 5, 6, 7, 8, 9, 10));
    show('static keeps the variable', function () { $v = 'orig'; $r = RefStatic::x($v); return [$r, $v]; });
    show('static reference in list', function () { $v = 'orig'; $a = [&$v]; $r = RefStatic::x(...$a); return [$r, $v]; });
    show('static throws', fn() => Thrower::fail(1, 2));
    show('static argument throws', fn() => OnlyStatic::x(1, boom()));
    show('static after a throw', fn() => OnlyStatic::x(1));
    show('static trace', fn() => Tracer::where(1, 2));
    show('static chain', fn() => Chain::first(1, 2));
    show('static nested', fn() => OnlyStatic::outer(OnlyStatic::inner(1), Magic::other(2)));
    show('static callable', function () { $f = OnlyStatic::made(...); return [$f(1, 2), (new ReflectionFunction($f))->getName()]; });
    show('static child callable', function () { $f = OnlyStaticChild::made(...); return $f(3); });
    show('static call_user_func', fn() => [call_user_func('OnlyStatic::cuf', 1), call_user_func(['OnlyStaticChild', 'cufa'], 2), call_user_func_array('Magic::arr', [3, 4])]);
    show('static is_callable', fn() => [is_callable('OnlyStatic::any'), is_callable(['Base', 'any']), method_exists('OnlyStatic', 'any')]);
    show('static missing', fn() => Base::nothing(1));
    show('static generator argument', fn() => OnlyStatic::g(...gen()));
    Facade::$inst = new Base;
    show('facade', fn() => [Facade::pub('f'), Facade::named('x', 'y', 'z'), Facade::variadic(), Facade::variadic(1, 2, 3)]);
    show('facade missing', fn() => Facade::nothing(1));
    show('facade protected', fn() => Facade::prot(1));
    show('facade reference', function () { $x = 'x'; $r = Facade::byRef($x, 'y'); return [$r, $x]; });
    Facade::$inst = new Magic;
    show('facade to magic', fn() => [Facade::real('r'), Facade::unknown('u', 'v')]);
    $r = [];
    for ($i = 0; $i < 300; $i++) { $r[$i % 3] = Chain::loop($i) . OnlyStatic::loop($i); }
    echo 'static loop: ', implode(' ', $r), "\n";
}

names();
unpacks();
statics();
names();
statics();
echo "done\n";
