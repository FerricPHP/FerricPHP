<?php
// Compound assignment to a static property: the cached cell's fast path
// (longs, + - *), overflow, other types, typed properties, references,
// visibility, inheritance, `static::`, results used, undefined ones.
class A {
    public static $n = 0; public static int $t = 1; public static $s = 'a'; public static $f = 1.5;
    public static $arr = []; private static $priv = 1; protected static $prot = 2; public static $max = PHP_INT_MAX;
    public static ?int $ni = null; public static $u;
    const K = 3;
    static function bump($by) { static::$n += $by; return self::$n; }
    static function priv() { self::$priv *= 2; return self::$priv; }
}
class B extends A { public static $n = 100; static function prot() { parent::$prot -= 5; return static::$prot; } }
function all($i) {
    A::$n += A::K; A::$n -= 1; A::$n *= 2; var_dump(A::$n);
    var_dump(A::$n += $i, A::$n .= 'x', A::$n);
    A::$n = 0;
    A::$max += 1; var_dump(A::$max); A::$max = PHP_INT_MAX; A::$max *= 2; var_dump(A::$max); A::$max = PHP_INT_MIN; A::$max -= 1; var_dump(A::$max); A::$max = PHP_INT_MAX;
    A::$t += 2; var_dump(A::$t);
    try { A::$t .= 'x'; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { A::$t += 1.5; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    var_dump(A::$t); A::$t = 1;
    try { A::$ni += 1; var_dump(A::$ni); A::$ni = null; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    A::$s .= 'b'; A::$f += 1; A::$f *= 2; var_dump(A::$s, A::$f); A::$s = 'a'; A::$f = 1.5;
    A::$arr += ['k' => $i]; A::$arr[] = 1; var_dump(A::$arr); A::$arr = [];
    A::$u += 5; var_dump(A::$u); A::$u = null;
    A::$u ??= 7; var_dump(A::$u); A::$u = null;
    try { A::$n += []; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { A::$n %= 0; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    A::$n += '5'; A::$n += true; A::$n += null; var_dump(A::$n); A::$n = 0;
    $r = &A::$n; $r = 10; A::$n += 1; var_dump($r, A::$n); unset($r); A::$n = 0;
    var_dump(A::bump(2), B::bump(3), A::$n, B::$n, A::priv(), B::prot()); A::$n = 0; B::$n = 100;
    try { A::$priv += 1; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { A::$nope += 1; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { Nope::$x += 1; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { A::$n += $undef; var_dump(A::$n); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    $c = 'A'; $p = 'n'; $c::$n += 4; A::$$p += 4; $c::$$p <<= 1; var_dump(A::$n); A::$n = 0;
    A::$n **= 2; A::$n |= 6; A::$n ^= 3; A::$n /= 2; var_dump(A::$n); A::$n = 0;
}
for ($i = 0; $i < 3; $i++) { all($i); }
