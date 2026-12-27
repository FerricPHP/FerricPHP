<?php
interface IA {} interface IB {}
class P { function p(?P $x = null, self|int $y = 1) {} }
class Kä extends P implements IA, IB {
    public int $pi = 0; public ?Kä $pk = null; public int|string|null $pu = null; public IA&IB $px; public mixed $pm; public self $ps; public iterable $pit = [];
    public static ?self $sp = null;
    function m(int $a, ?int $b, string $c, array $d, bool $e, false $f, true $g, null $h, mixed $i, float $j,
        callable $k, object $l, iterable $m, ?iterable $n, self $o, Kä $p, ?Kä $q, Kä|null $r, Kä|int $s, int|string $t,
        int|string|null $u, IA&IB $v, (IA&IB)|Kä $w, (IA&IB)|null $x, Traversable|array $y, parent $z, ?callable $aa,
        int|float|bool $ab, ?object $ac, array|bool $ad, ?bool $ae, string|false $af, \Stringable|string $ag, ?array $ah,
        $none, int ...$rest): static { return $this; }
    function v(): void {} function n(): never { exit; } function s(): ?static { return null; } function u(): int|false { return 1; }
    function ni(): ?int { return 1; } function k(): Kä { return $this; } function nk(): ?self { return null; } function it(): iterable { return []; }
    function nul(): null { return null; } function mx(): mixed { return 1; } function sf(): self|false { return false; }
}
function ff(Kä $a, ?Closure $c = null, int|Kä|null $d = null): ?Kä { return null; }
function show(?ReflectionType $t, string $label) {
    if ($t === null) { echo "$label: none\n"; return; }
    $parts = [get_class($t), (string)$t, var_export($t->allowsNull(), true)];
    if ($t instanceof ReflectionNamedType) { $parts[] = $t->getName(); $parts[] = var_export($t->isBuiltin(), true); }
    else { foreach ($t->getTypes() as $i => $s) { $parts[] = "[$i " . get_class($s) . ' ' . $s . ' ' . var_export($s->allowsNull(), true) . ($s instanceof ReflectionNamedType ? ' ' . $s->getName() . ' ' . var_export($s->isBuiltin(), true) : ' ' . implode('&', array_map(fn($x) => $x->getName(), $s->getTypes()))) . ']'; } }
    echo "$label: ", implode(' | ', $parts), "\n";
}
$rc = new ReflectionClass('Kä');
foreach ($rc->getMethods() as $m) {
    foreach ($m->getParameters() as $p) {
        show($p->getType(), $m->class . '::' . $m->name . ' $' . $p->name);
        $dc = $p->getDeclaringClass(); echo '  declared in ', $dc ? $dc->name : 'none', ', has ', var_export($p->hasType(), true), ', null ', var_export($p->allowsNull(), true), "\n";
    }
    show($m->getReturnType(), $m->class . '::' . $m->name . ' returns');
}
foreach ($rc->getProperties() as $pr) { show($pr->getType(), 'property ' . $pr->name); }
$rf = new ReflectionFunction('ff');
foreach ($rf->getParameters() as $p) { show($p->getType(), 'ff $' . $p->name); var_dump($p->getDeclaringClass()); }
show($rf->getReturnType(), 'ff returns');
foreach (['strlen', 'array_map', 'str_replace', 'round', 'intdiv', 'array_pop', 'usort', 'iterator_to_array', 'max', 'json_encode', 'number_format', 'in_array', 'range', 'abs', 'array_sum', 'date', 'mktime', 'implode', 'setcookie', 'password_hash', 'random_int', 'fopen', 'spl_autoload_register'] as $fn) {
    $rf = new ReflectionFunction($fn);
    foreach ($rf->getParameters() as $p) { show($p->getType(), "$fn \$" . $p->name); }
    show($rf->getReturnType(), "$fn returns");
}
foreach ([['ArrayObject', '__construct'], ['DateTime', 'modify'], ['Closure', 'bind'], ['Closure', 'call'], ['ReflectionClass', 'newInstanceArgs'], ['Iterator', 'current'], ['SplObjectStorage', 'attach'], ['Exception', '__construct']] as [$c, $m]) {
    if (!class_exists($c) && !interface_exists($c)) { continue; }
    $rm = new ReflectionMethod($c, $m);
    foreach ($rm->getParameters() as $p) { show($p->getType(), "$c::$m \$" . $p->name); $dc = $p->getDeclaringClass(); echo '  declared in ', $dc ? $dc->name : 'none', "\n"; }
    show($rm->getReturnType(), "$c::$m returns"); show($rm->getTentativeReturnType(), "$c::$m tentatively");
}
// one type object read many times, and types of closures
$t = (new ReflectionMethod('Kä', 'm'))->getParameters()[16]->getType();
for ($i = 0; $i < 3; $i++) { echo $t->getName(), var_export($t->allowsNull(), true), var_export($t->isBuiltin(), true), $t, ' '; }
echo "\n";
$cl = function (int $a, ?Kä $b, self|int $c): ?static { return null; };
$cl = Closure::bind($cl, null, 'Kä');
$rcf = new ReflectionFunction($cl);
foreach ($rcf->getParameters() as $p) { show($p->getType(), 'closure $' . $p->name); $dc = $p->getDeclaringClass(); echo '  declared in ', $dc ? $dc->name : 'none', "\n"; }
show($rcf->getReturnType(), 'closure returns');
try { (new ReflectionClass('ReflectionNamedType'))->newInstanceWithoutConstructor()->getName(); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { (new ReflectionClass('ReflectionNamedType'))->newInstanceWithoutConstructor()->allowsNull(); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { (new ReflectionClass('ReflectionParameter'))->newInstanceWithoutConstructor()->getType(); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
try { (new ReflectionClass('ReflectionParameter'))->newInstanceWithoutConstructor()->getDeclaringClass(); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
echo "end\n";
