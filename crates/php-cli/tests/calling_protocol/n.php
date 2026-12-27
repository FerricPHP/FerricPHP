<?php
// Objects called through __invoke.
class Inv { public $n = 0; function __invoke($a = 'dflt', ...$rest) { $this->n++; return [$a, $rest, static::class]; } function __destruct() { echo "Inv gone {$this->n}\n"; } }
class Sub extends Inv {}
trait TI { function __invoke(int $x, string $s = 's'): string { return self::class . ":$x$s"; } }
class UsesT { use TI; }
class ByRef { function __invoke(array &$a, &$n) { $a[] = 1; $n++; } }
class Thrower { function __invoke($x) { throw new RuntimeException("no $x"); } }
class Tracer { function __invoke() { debug_print_backtrace(); return (new Exception)->getTraceAsString(); } }
class Dep { #[Deprecated("use other")] function __invoke() { return 'dep'; } }
class Rec { function __invoke($n) { return $n <= 0 ? 0 : $n + $this($n - 1); } }
class Gen { function __invoke($n) { for ($i = 0; $i < $n; $i++) { yield $i; } } }
class ViaCall { function __call($n, $a) { return "__call($n)"; } }
class Plain {}
function show(callable $f) {
    try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
for ($k = 0; $k < 3; $k++) {
    $o = new Inv; $s = new Sub; $u = new UsesT; $b = new ByRef;
    show(fn() => $o());
    show(fn() => $o(1, 2, 3));
    show(fn() => $s(a: 'named'));
    show(fn() => $s(...[1, 2]));
    show(fn() => (new Inv)('tmp'));
    show(fn() => $u(5));
    show(fn() => $u('7', 8));
    show(fn() => $u('x'));
    show(fn() => $u());
    show(function () use ($b) { $a = []; $n = 1; $b($a, $n); $b($a, $n); return [$a, $n]; });
    show(fn() => (new Thrower)('t'));
    show(fn() => (new Tracer)());
    show(fn() => (new Dep)());
    show(fn() => (new Rec)(4));
    show(fn() => iterator_to_array((new Gen)(3)));
    show(fn() => (new ViaCall)());
    show(fn() => (new Plain)());
    show(fn() => array_map($o, [1, 2]));
    show(fn() => $o(...)('fcc'));
    show(fn() => call_user_func($o, 'cuf'));
    show(fn() => is_callable($o) && !is_callable(new Plain));
    $arr = [$o]; show(fn() => $arr[0]('dim'));
    $h = new stdClass; $h->p = $s; show(fn() => ($h->p)('prop'));
    var_dump($o->n, $s->n);
    unset($o, $s, $arr, $h);
    echo "end of round\n";
}
