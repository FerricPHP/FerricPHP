<?php
enum Suit: string { case Hearts = 'h'; case Spades = 's'; const Wild = self::Spades; static function wild() { return self::Wild; } function next() { return $this === self::Hearts ? static::Spades : self::Hearts; } }
enum Size: int { case Small = 1; const Max = LIMIT; }
interface HasI { const I = 'of I'; const J = LIMIT; }
class C implements HasI {
    const LIT = 'lit'; const int NUM = 7; const float F = 3; const ARR = ['a' => 1, 'b' => [2]];
    const EXPR = LIMIT . 'x'; const REF = self::EXPR . self::PRIV; const OBJ = Suit::Hearts;
    private const PRIV = 'priv'; protected const PROT = 'prot'; protected const PEXPR = 'p' . LIMIT;
    #[\Deprecated] const OLD = 'old'; #[\Deprecated(message: 'use NEW')] const OLDX = 'old' . PHP_INT_SIZE;
    const CHAIN = self::PRIV . D::LIT . K::X;
    static function mine() { return [self::LIT, static::LIT, self::PRIV, self::PROT, self::EXPR, static::EXPR, self::ARR['b'], self::OBJ, self::I, static::J, self::PEXPR]; }
    static function late() { return static::PRIV; }
    static function old() { return self::OLD . self::OLDX . static::OLD; }
}
class D extends C {
    const LIT = 'D lit'; const EXPR = 'D' . LIMIT; private const PRIV = 'D priv';
    static function up() { return [parent::LIT, parent::PROT, parent::EXPR, parent::PEXPR, self::LIT, self::PRIV]; }
    static function hers() { return parent::PRIV; }
}
class E2 extends C { }
class V { const LIT = 'v'; const EXPR = PHP_INT_SIZE . 'v'; protected const PROT = 'v prot'; function of($o) { return [$o::LIT, $o::EXPR, $o::PROT]; } }
class V2 extends V { const LIT = 'v2'; protected const PROT = 'v2 prot'; }
trait T { const TC = 'tc'; const TX = LIMIT; static function t() { return [self::TC, static::TX, self::OWN]; } }
class U1 { use T; const OWN = 1; } class U2 { use T; const OWN = 2; }
function preset($a = C::EXPR, $b = K::X, $c = Suit::Hearts) { return [$a, $b, $c]; }
return [
    'K' => fn () => K::X,
    'K twice' => fn () => [K::X, K::X, K::Y],
    'K missing' => fn () => K::Z,
    'K var' => function () { $k = 'K'; return $k::X; },
    'K name' => fn () => [K::class, defined('K::X'), K::{'X'}],
    'K static' => function () { static $s = K::X; return $s; },
    'C' => fn () => [C::LIT, C::NUM, C::F, C::ARR, C::I, E2::LIT, D::LIT],
    'C expr' => fn () => [C::EXPR, C::J, HasI::J, D::EXPR, E2::EXPR, C::OBJ, C::OBJ === Suit::Hearts],
    'C chain' => fn () => C::CHAIN,
    'C priv' => fn () => C::PRIV,
    'C prot' => fn () => C::PROT,
    'C old' => fn () => C::OLD . C::OLD,
    'C oldx' => fn () => C::OLDX,
    'old' => fn () => C::old() . D::old(),
    'mine' => fn () => [C::mine(), D::mine(), E2::mine(), C::mine()],
    'late' => fn () => [C::late(), E2::late(), C::late()],
    'late D' => fn () => D::late(),
    'of' => fn () => [(new V)->of(new V), (new V)->of(new V2), (new V)->of('V2'), (new V2)->of(new V)],
    'up' => fn () => D::up(),
    'hers' => fn () => D::hers(),
    'T' => fn () => [U1::t(), U2::t(), U1::TC, U2::TX],
    'T of trait' => fn () => T::TC,
    'Suit' => fn () => [Suit::Hearts, Suit::Spades, Suit::Wild, Suit::wild(), Suit::Hearts->next()->next()->next(), Suit::Hearts->value, Suit::from('s') === Suit::Spades, Suit::Wild === Suit::Spades],
    'Suit max' => fn () => Size::Max,
    'Suit missing' => fn () => Suit::Clubs,
    'preset' => fn () => preset(),
    'preset K' => fn () => preset(1),
    'match' => fn () => array_map(fn ($s) => match ($s) { Suit::Hearts => 'H', Suit::Spades => 'S' }, Suit::cases()),
    'array' => function () { $a = C::ARR; $a['b'][] = 3; $x = C::ARR['b']; $x[] = 4; return [$a, $x, C::ARR]; },
    'closure' => fn () => [(fn () => self::PRIV)->bindTo(null, C::class)(), (fn () => self::PRIV)->bindTo(null, D::class)(), (fn () => static::PROT)->bindTo(null, E2::class)()],
    'nowhere' => fn () => (fn () => self::LIT)(),
    'inside' => fn () => [ArrayObject::ARRAY_AS_PROPS, DateTimeInterface::ATOM, ReflectionMethod::IS_FINAL],
];
