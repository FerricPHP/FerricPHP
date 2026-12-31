<?php
// eval() of code that only declares: what it declares works as if it were
// written in a file, and what goes wrong is reported as from there.
function e(string $c): mixed { try { return eval($c); } catch (Throwable $t) { return get_class($t) . ': ' . $t->getMessage() . ' in ' . basename($t->getFile()) . ':' . $t->getLine(); } }

for ($i = 0; $i < 3; $i++) {
    var_dump(e("class K$i { public \$a = $i; const X = 1; function f() { return \$this->a; } }"));
    var_dump(e("final class P$i extends K$i implements Countable { private \$n = [1, 2]; function count(): int { return count(\$this->n); } function f() { return parent::f() + self::X + 10; } static function make(...\$a): static { return new static(...\$a); } }"));
    $o = ("P$i")::make(); var_dump($o->f(), count($o), $o);
    var_dump(e("function g$i(int \$x, ?string \$s = null, \$l = []): string { static \$n = 0; \$n++; return \"\$x:\$s:\$n\"; }"), ("g$i")(1), ("g$i")(2, 'b'));
    var_dump(e("function h$i(int \$x, string \$s = 'd') { if (\$x > 1) { return h$i(\$x - 1) . \$s; } return __FUNCTION__ . __LINE__ . basename(__FILE__); }"), ("h$i")(3));
}
// Generators, exceptions, references, visibility, abstract and interfaces.
e('abstract class A1 { abstract protected function v(int $n): int; public function all(int $n) { for ($i = 0; $i < $n; $i++) { yield $i => $this->v($i); } return "done"; } }');
e('class A2 extends A1 { protected function v(int $n): int { if ($n === 2) { throw new DomainException("two at " . __METHOD__); } return $n * $n; } }');
$g = (new A2)->all(4);
try { foreach ($g as $k => $v) { echo "$k=>$v\n"; } } catch (DomainException $x) { echo $x->getMessage(), ' ', $x->getLine(), ' ', basename($x->getFile()), "\n", preg_replace('/^#\d+ .*\/(?=[^\/]+$)/m', '', $x->getTraceAsString()), "\n"; }
e('interface I1 { function i(); } interface I2 extends I1 {}');
var_dump(interface_exists('I2'), class_implements('I2'));
e('function swap(&$a, &$b) { $t = $a; $a = $b; $b = $t; }'); $p = 1; $q = 2; swap($p, $q); echo "$p $q\n";
var_dump(e('class S1 { public string $s = "x"; function __toString(): string { return $this->s; } }'), (string) new S1);
// Several at once, each using the next.
var_dump(e("function one() { return two() + 1; }\nfunction two() { return (new Three)->n(); }\nclass Three { function n() { return Four::N; } }\nclass Four { const N = 40; }"), one());
// Reflection of what has not been called.
e("/** doc */ function r1(int \$a, \$b = 5) { return \$a; }");
$r = new ReflectionFunction('r1'); var_dump($r->getDocComment(), $r->getNumberOfRequiredParameters(), $r->getStartLine(), (string) $r->getParameters()[1], $r->getStaticVariables(), $r->isGenerator());
e('class R2 { /** d */ private function p(self $x, int ...$r): ?static { return null; } function y() { yield 1; } }');
foreach ((new ReflectionClass('R2'))->getMethods() as $m) { var_dump($m->name, $m->isPrivate(), $m->isGenerator(), (string) $m->getReturnType(), $m->getDocComment()); }
$c = Closure::fromCallable('r1'); var_dump($c(7)); $m = new ReflectionMethod('R2', 'p'); var_dump($m->getClosure(new R2)(new R2, 1, 2));
// Errors.
var_dump(e('class Broken { function f( }'));
var_dump(e('function broken() { return 1 }'));
e('class D1 { function __construct(private int $x, protected $y = 2) { } function s() { return $this->x + $this->y; } }'); var_dump((new D1(3))->s());
var_dump(e('class T1 { function f() { return undefined_function_here(); } }')); var_dump((function () { try { (new T1)->f(); } catch (Error $e) { return $e->getMessage() . ' ' . $e->getLine(); } })());
e('trait Tr { private $v = 3; function t() { return $this->v . static::class . self::class . __CLASS__ . __TRAIT__; } }'); e('class UsesT { use Tr; }'); e('class UsesT2 { use Tr; }'); var_dump((new UsesT)->t(), (new UsesT2)->t());
e('function autos() { return isset($_SERVER["argv"]) . $GLOBALS["p"]; }'); var_dump(autos());
define('LATE', 'late'); e('function late() { return LATE . \PHP_VERSION_ID > 0 ? strlen("abc") : 0; }'); var_dump(late());
e("function lines() {\n  \$a = 1;\n  return __LINE__ + \$a;\n}"); var_dump(lines());
var_dump(function_exists('lines'), get_defined_functions()['user'] === array_unique(get_defined_functions()['user']), array_slice(get_declared_classes(), -3));
