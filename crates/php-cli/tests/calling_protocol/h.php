<?php
// Enum::from() / tryFrom(): cases made already, and cases still to make.
enum S: string { case A = 'a'; case B = 'b'; case N = '12'; const X = self::B; }
enum I: int { case One = 1; case Two = 2; case Neg = -3; case Big = PHP_INT_MAX; }
enum Lazy: int { case P = LZ + 1; case Q = LZ + 2; }
enum Dup: int { case P = D1; case Q = D2; }
enum Bad: int { case P = 1; case Q = UNDEFINED_CONST_HERE; }
enum Typ: string { case P = 'p'; case Q = TQ; }
function show(callable $f) {
    try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
const LZ = 10; const D1 = 5; const D2 = 5; const TQ = 7;
for ($n = 0; $n < 3; $n++) {
    show(fn() => S::from('b'));
    show(fn() => S::from('b') === S::B);
    show(fn() => S::tryFrom('zz'));
    show(fn() => S::from('zz'));
    show(fn() => S::from(12));
    show(fn() => S::from('A'));
    show(fn() => S::tryFrom(null));
    show(fn() => S::from(1.5));
    show(fn() => S::from([]));
    show(fn() => S::tryFrom(true));
    show(fn() => I::from(2));
    show(fn() => I::from('2'));
    show(fn() => I::from(' 2'));
    show(fn() => I::from('2x'));
    show(fn() => I::from(-3));
    show(fn() => I::from(2.0));
    show(fn() => I::from(2.5));
    show(fn() => I::tryFrom(PHP_INT_MAX));
    show(fn() => I::tryFrom(0));
    show(fn() => I::from(0));
    show(fn() => I::from('abc'));
    show(fn() => I::tryFrom(null));
    show(fn() => Lazy::from(12));
    show(fn() => Lazy::tryFrom(11)->name);
    show(fn() => Lazy::tryFrom(1));
    show(fn() => Dup::tryFrom(5));
    show(fn() => Dup::P);
    show(fn() => Dup::tryFrom(5));
    show(fn() => Bad::P);
    show(fn() => Bad::from(1));
    show(fn() => Bad::tryFrom(9));
    show(fn() => Typ::P->value);
    show(fn() => Typ::from('p'));
    show(fn() => array_map(fn($c) => $c->name, S::cases()));
    show(fn() => S::X->value . S::N->name);
    $f = 'from'; $c = 'I';
    show(fn() => $c::$f(1));
    show(fn() => call_user_func([S::class, 'tryFrom'], 'a'));
}
