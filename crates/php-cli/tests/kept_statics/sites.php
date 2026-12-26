<?php
class P {
    const BASE = 3;
    public static $plain = 'plain'; public static $none; public static $num = 1;
    public static int $typed = 5; public static int $bare; public static ?array $list = null; public static float $f = 1;
    public static $expr = LIMIT . '!'; public static int|string $code = self::BASE * LIMIT;
    protected static $prot = 'prot'; private static $priv = 'P priv';
    public private(set) static string $seen = 'seen';
    static function mine() { return self::$priv . ' ' . static::$plain . ' ' . self::$plain . ' ' . self::$prot; }
    static function late() { return static::$priv; }
    static function see($x) { self::$seen = $x; return self::$seen; }
    static function count() { self::$num++; ++static::$num; self::$num += 2; return self::$num . '/' . static::$num; }
}
class Q extends P {
    public static $plain = 'Q plain'; private static $priv = 'Q priv'; public static $num = 10;
    static function up() { parent::$prot .= '+'; parent::$plain .= '^'; return parent::$prot . ' ' . parent::$plain . ' ' . self::$prot . ' ' . static::$plain; }
    static function hers() { return parent::$priv; }
}
class R extends P { }
trait T { public static $t = 'trait'; static function t() { self::$t .= '.'; return self::$t . static::$t; } }
class U1 { use T; } class U2 { use T; }
function val($x) { return $x; } function ref(&$x) { $x .= '&'; return $x; }
class Dies { function __construct(public $n) {} function __destruct() { echo '[', $this->n, ' sees ', get_debug_type(P::$plain), ']'; P::$plain = 'by the destructor'; } }
return [
    'read' => fn () => K::$s,
    'read again' => fn () => K::$s . K::$s,
    'write' => function () { K::$s = 'w'; return K::$s; },
    'append' => function () { K::$s .= 'a'; return K::$s; },
    'inc' => fn () => ++K::$n . K::$n++ . K::$n-- . --K::$n,
    'op' => function () { K::$n += 1.5; return K::$n; },
    'bad' => function () { K::$n = 'x'; return K::$n; },
    'isset' => fn () => [isset(K::$s), empty(K::$s), isset(K::$none), K::$none ?? 'else', isset(K::$s[0]), K::$missing ?? 'gone'],
    'arg' => fn () => val(K::$s) . ref(K::$s) . K::$s,
    'dim' => function () { K::$list[] = 1; K::$list['x']['y'] = 2; return K::$list; },
    'dynamic' => function () { $n = 's'; $k = 'K'; return K::$$n . $k::$s . $k::$$n; },
    'bind' => function () { $r = &K::$s; $r .= '='; $x = 'bound'; K::$s = &$x; $x .= '!'; $y = K::$s; K::$s = 'through'; return [$r, $x, $y, K::$s]; },
    'null' => function () { K::$s = null; return [isset(K::$s), empty(K::$s), K::$s ?? 'null']; },
    'unset' => fn () => K::$gone,
    'P' => fn () => [P::$plain, P::$none, P::$typed, P::$list, P::$f, isset(P::$none), empty(P::$typed)],
    'P bare' => fn () => P::$bare,
    'P bare isset' => fn () => [isset(P::$bare), P::$bare ?? 'none', empty(P::$bare)],
    'P bare set' => function () { P::$bare = '12'; $x = P::$bare; P::$bare++; return [$x, P::$bare, isset(P::$bare)]; },
    'P typed' => function () { P::$typed = 7; P::$typed += 2; P::$f = 3; P::$f++; return [P::$typed++, P::$typed, P::$f]; },
    'P wrong' => function () { P::$typed = []; return 1; },
    'P expr' => fn () => [P::$expr, P::$code, R::$expr, Q::$code],
    'P expr set' => function () { P::$expr = 'e'; P::$code .= '1'; return [P::$expr, P::$code, Q::$expr]; },
    'P prot' => fn () => P::$prot,
    'P priv' => fn () => P::$priv,
    'P seen' => fn () => [P::$seen, P::see('s'), R::see('r'), P::$seen],
    'P seen set' => function () { P::$seen = 'no'; return 1; },
    'mine' => fn () => [P::mine(), Q::mine(), R::mine(), P::mine()],
    'late' => fn () => [P::late(), R::late(), P::late()],
    'late Q' => fn () => Q::late(),
    'up' => fn () => [Q::up(), Q::up()],
    'hers' => fn () => Q::hers(),
    'count' => fn () => [P::count(), Q::count(), R::count(), P::count()],
    'T' => fn () => [U1::t(), U2::t(), U1::$t, U2::$t],
    'T read' => fn () => T::$t . T::$t,
    'T write' => function () { T::$t = 'x'; T::$t .= 'y'; ++T::$t; return isset(T::$t); },
    'dies' => function () { P::$plain = new Dies(1); P::$plain = 'next'; $x = P::$plain; P::$plain = new Dies(2); P::$plain = null; P::$plain .= new class { function __toString() { return 'str'; } }; return [$x, P::$plain]; },
    'closure' => fn () => [(fn () => self::$priv)->bindTo(null, P::class)(), (fn () => self::$priv)->bindTo(null, Q::class)(), (fn () => static::$plain)->bindTo(null, R::class)()],
    'nowhere' => fn () => (fn () => self::$plain)(),
];
