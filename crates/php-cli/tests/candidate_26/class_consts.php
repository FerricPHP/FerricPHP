<?php
// Class constants fetched in every way, with and without opcache folding them.
namespace App;
set_error_handler(function ($n, $m, $f, $l) { echo "[$l: $m] "; return true; });
define('App\LATE', 'late');
interface I { const FROM_I = 'i'; }
trait T { const IN_TRAIT = 'trait'; public const OWN = 'trait-own';
  function t() { return [self::A, self::IN_TRAIT, static::A, P::A, User::IN_TRAIT]; } }
class P {
  const A = 'p-a'; const NUM = 7; const FL = 1.5; const NO = false; const NIL = null;
  const MAP = ['x' => ['y' => 'map'], 1 => 'one', 'k' => [1, 2, 3]];
  protected const PROT = 'prot'; private const PRIV = 'priv';
  final const FIN = 'fin';
  const EXPR = LATE . '!'; const SELF_EXPR = self::A . '+' . self::NUM;
  #[\Deprecated] const OLD = 'old';
  function early() { return [self::A, self::PRIV, self::PROT, static::A, static::FIN, self::LATER, static::LATER]; }
  const LATER = 'p-later';
  function cl() { return [(function () { return self::A . P::A . static::A; })(), (fn() => self::PRIV)(), (static fn() => static::FIN)()]; }
  function old() { return self::OLD . P::OLD . static::OLD; }
  static function st() { return static::A . '/' . self::A; }
}
class K extends P {
  function m() { return [self::A, parent::A, static::A, self::NUM, self::PROT, parent::PROT, self::FIN, parent::NUM, K::A, P::A, self::LATER]; }
  const A = 'k-a'; const LATER = 'k-later';
  function priv() { return self::PRIV; }
  function priv2() { return P::PRIV; }
}
final class F extends P { const Z = 'z'; function m() { return [static::Z, static::A, self::A, static::NUM]; } }
class User implements I { use T; const A = 'u-a'; function m() { return [self::FROM_I, static::FROM_I, I::FROM_I, self::A, self::IN_TRAIT]; } }
class Kid extends User { const A = 'kid-a'; }
enum E: string { case One = '1'; case Two = '2'; const DEF = self::One; const TXT = 'txt';
  function m() { return [self::TXT, self::DEF->name, E::Two->value, static::TXT, self::One === E::One]; } }
abstract class Abs { const A = 'abs'; static function make() { return [static::A, self::A]; } }
class Conc extends Abs { const A = 'conc'; }
if (\PHP_VERSION_ID > 0) { class Cond { const A = 'cond'; function m() { return self::A . Cond::A; } } }
function f() {
  return [P::A, K::A, K::NUM, F::A, F::Z, Kid::A, Kid::FROM_I, Cond::A, After::A, E::TXT, P::NO, P::NIL, P::FL,
    \DateTimeInterface::ATOM, \DateTime::ATOM, \ReflectionMethod::IS_PUBLIC, \ArrayObject::ARRAY_AS_PROPS, \Exception::class];
}
function j(array $a) { echo json_encode($a, JSON_PRESERVE_ZERO_FRACTION), "\n"; }
function t(callable $c) { try { echo json_encode($c()), "\n"; } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), ' ', $e->getLine(), "\n"; } }
j(f()); j((new P)->early()); j((new K)->early()); j((new P)->cl()); j((new K)->cl());
j((new K)->m()); j((new F)->m()); j((new User)->t()); j((new Kid)->t()); j((new User)->m()); j((new Kid)->m());
j(E::One->m()); j(Abs::make()); j(Conc::make()); j([P::st(), K::st(), F::st(), (new Cond)->m()]);
t(fn() => (new P)->old()); t(fn() => (new K)->old()); t(fn() => P::OLD); t(fn() => K::OLD);
t(fn() => (new K)->priv()); t(fn() => (new K)->priv2()); t(fn() => P::PRIV); t(fn() => K::PROT); t(fn() => P::GONE); t(fn() => Gone::A);
t(fn() => T::IN_TRAIT); t(fn() => E::Three); t(fn() => \DateTime::GONE);
t(fn() => [P::EXPR, K::EXPR, P::SELF_EXPR, K::SELF_EXPR]);
$k = 'x'; $l = 'y';
echo P::MAP['x']['y'], P::MAP[$k][$l], P::MAP[1], K::MAP['k'][2], count(P::MAP), P::MAP['gone'] ?? 'none', isset(P::MAP[$k][$l]) ? 'set' : 'unset', "\n";
echo json_encode(P::MAP['gone']), json_encode(P::MAP['x']['gone']), "\n";
$m = P::MAP; $m['x']['y'] = 'mine'; $m[] = 1; echo $m['x']['y'], P::MAP['x']['y'], count(P::MAP), "\n";
if (P::NO) { echo "never\n"; } else { echo "always\n"; }
if (P::NUM === 7 && !P::NO) echo "seven\n"; while (P::NO) echo "loop";
echo P::NUM + 1, P::NUM . '|', -P::NUM, P::FL * 2, P::A . K::A, "in " . P::A . " text {${'k'}}", "\n";
switch ('k-a') { case P::A: echo "P\n"; break; case K::A: echo "K\n"; break; }
echo match (true) { P::NO => 'no', P::NUM > 6 => 'big', default => 'def' }, "\n";
P::A; $c = 'App\P'; $o = new K; echo $c::A, $o::A, $o::NUM, constant('App\K::A'), constant("$c::NUM"), P::{'A'}, "\n";
echo P::NIL ?? 'nil', P::NO ?: 'falsy', P::A ?: 'x', "\n";
function d(string $a = P::A, array $m = K::MAP, $e = E::Two) { static $s = P::NUM + 1; $s++; return $a . $m[1] . $e->name . $s; }
echo d(), d(K::A), "\n";
debug_zval_dump(P::A, P::NUM, P::NIL);
class After { const A = 'after'; const B = P::A; function m() { return self::B . P::A; } }
echo After::B, (new After)->m(), "\n";
try { $f = function (&$r) {}; $f(P::A); } catch (\Error $e) { echo $e->getMessage(), "\n"; }
