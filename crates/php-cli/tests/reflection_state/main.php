<?php
// Reflection objects keep their native state in their own block: what
// they give, show and hold is what it was.
class K { public int $a = 1; private ?K $next = null; function m(int $x, string ...$rest): ?static { return null; } const C = 3; }
enum E: string { case A = 'a'; case B = 'b'; }
#[Attribute] class At { function __construct(public int $v = 0) {} }
#[At(5)] function f(K|int $p = 3) { yield 1; }

// 1. Every kind, created and read back.
$rc = new ReflectionClass('K');
var_dump($rc->name, $rc->getName(), $rc->getShortName());
$rm = new ReflectionMethod('K', 'm');
var_dump($rm->name, $rm->class, $rm->getNumberOfParameters());
foreach ($rm->getParameters() as $p) { var_dump($p->name, $p->getPosition(), (string) $p->getType(), $p->isVariadic()); }
var_dump((string) $rm->getReturnType(), $rm->getReturnType()->allowsNull());
$rp = new ReflectionProperty('K', 'next');
var_dump($rp->name, $rp->class, (string) $rp->getType(), $rp->isPrivate());
$rcc = new ReflectionClassConstant('K', 'C');
var_dump($rcc->name, $rcc->class, $rcc->getValue());
$re = new ReflectionEnum('E');
foreach ($re->getCases() as $c) { var_dump(get_class($c), $c->name, $c->getBackingValue()); }
$rf = new ReflectionFunction('f');
var_dump($rf->name, $rf->isGenerator());
foreach ($rf->getAttributes() as $a) { var_dump($a->getName(), $a->getArguments(), $a->newInstance()->v); }
$t = $rf->getParameters()[0]->getType();
var_dump(get_class($t), (string) $t);
foreach ($t->getTypes() as $u) { var_dump(get_class($u), $u->getName(), $u->isBuiltin()); }
$ro = new ReflectionObject(new K);
var_dump($ro->name, $ro->hasProperty('a'));
$g = f(); $rg = new ReflectionGenerator($g);
var_dump($rg->getExecutingLine() > 0, $rg->getFunction()->name);
$ref = [1]; $rr = ReflectionReference::fromArrayElement([&$ref[0]], 0);
var_dump($rr instanceof ReflectionReference);
$rx = new ReflectionExtension('standard'); var_dump($rx->name, $rx->getName());
$rk = new ReflectionConstant('PHP_INT_SIZE'); var_dump($rk->name, $rk->getValue());
$rfi = new ReflectionFiber(new Fiber(function () {})); var_dump(get_class($rfi->getFiber()));

// 2. Dumps, casts and property tables.
var_dump($rc, $rm, $rp);
var_dump((array) $rc, get_object_vars($rm), (array) $t);
print_r($rcc); echo "\n";
var_export($rc); echo "\n";
echo json_encode([$rc, $rm, $t]), "\n";
foreach ($rm as $k => $v) { echo "$k=$v\n"; }
var_dump(isset($rc->name), isset($rc->nope), property_exists($rc, 'name'));
try { $rc->name = 'X'; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
var_dump($rc == new ReflectionClass('K'), $rc == new ReflectionClass('E'), $rm == new ReflectionMethod('K', 'm'));

// 3. Subclasses: own properties, no constructor call, a late constructor.
class MyRC extends ReflectionClass { public $extra = [1, 2]; public string $s = 'x'; function who() { return $this->getName() . '/' . $this->s; } }
$m = new MyRC('K');
var_dump($m->who(), $m->name, $m->extra, $m);
class NoCtor extends ReflectionClass { public $p = 1; function __construct() {} }
$n = new NoCtor;
try { var_dump($n->getName()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
var_dump($n, (array) $n, get_object_vars($n));
try { var_dump($n->name); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
$n->__construct();
$w = (new ReflectionClass('ReflectionMethod'))->newInstanceWithoutConstructor();
var_dump($w);
try { var_dump($w->getName()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
$w->__construct('K', 'm');
var_dump($w->getName(), $w->class);
$w->__construct('K::m');
var_dump($w->getName());
class Late extends ReflectionMethod { public $a = 1, $b = 2, $c = 3; function __construct() {} function init($c, $m) { parent::__construct($c, $m); } }
$l = new Late; $l->init('K', 'm'); var_dump($l->getName(), $l->a + $l->b + $l->c, $l->name, $l->class);
// More properties than a block with the state's room holds.
eval('class Wide extends ReflectionClass { public $p' . implode(', $p', range(1, 20)) . '; }');
$wide = new Wide('K'); $wide->p20 = 'last'; $wide->p1 = [1];
var_dump($wide->getName(), $wide->p20, $wide->p1, count((array) $wide));
eval('class Wider extends ReflectionClass { public $p' . implode(', $p', range(1, 70)) . '; }');
$wider = new Wider('E'); $wider->p70 = 'last';
var_dump($wider->getName(), $wider->p70, count(get_object_vars($wider)));

// 4. Dynamic properties, clone, serialize.
class Dyn extends ReflectionClass {}
$d = new Dyn('K');
@$d->dyn = 5; var_dump($d->dyn, (array) $d, get_object_vars($d));
foreach ([$rc, $rm, $t] as $o) {
    try { $c = clone $o; var_dump(get_class($c)); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
    try { echo serialize($o), "\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
try { var_dump(unserialize('O:15:"ReflectionClass":0:{}')); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }

// 5. What a reflection object holds lives as long as it does; weak
// references and maps see the reflection object go.
class Node { public $r; public $name; function __construct($n) { $this->name = $n; } function __destruct() { echo "~{$this->name}\n"; } }
$ro2 = new ReflectionObject($x = new Node('e'));
unset($x);
echo "held\n";
unset($ro2);
echo "released\n";
$r = new ReflectionObject($y = new Node('f'));
$wr = WeakReference::create($r);
$wm = new WeakMap; $wm[$r] = 'v';
var_dump(count($wm), $wr->get() === $r);
unset($r);
var_dump(count($wm), $wr->get());
unset($y);
$cl = function () { return 1; };
$rf2 = new ReflectionFunction($cl);
$rp2 = $rf2->getParameters();
unset($cl);
var_dump($rf2->invoke(), $rf2->isClosure(), count($rp2));
unset($rf2);
echo "closure released\n";

// 6. Handles and ids are those of plain objects.
$ids = [];
for ($i = 0; $i < 3; $i++) { $r = new ReflectionClass('K'); $ids[] = spl_object_id($r); unset($r); }
var_dump(count(array_unique($ids)));
echo "end\n";
