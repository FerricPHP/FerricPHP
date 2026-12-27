<?php
// A method call site's first call in a request, then its next ones: by
// the kind of the object's operand, the scope calling, and the method found.
class Base {
    private function secret() { return "Base::secret"; }
    protected function prot() { return "Base::prot"; }
    public function pub($a = 1, ...$more) { return "Base::pub($a" . ($more ? "," . implode(",", $more) : "") . ")"; }
    public function viaThis() { return $this->secret() . "|" . $this->prot() . "|" . $this->pub(); }
    public function callSecretOn($o) { return $o->secret(); }
    public function callProtOn($o) { return $o->prot(); }
    public static function stat() { return "Base::stat called on " . static::class; }
    public function __invoke($x) { return "invoke $x"; }
    public function inc(&$x, $by = 1) { $x += $by; return $this; }
    public function gen() { yield 1; yield static::class; }
}
class Child extends Base {
    public function secret() { return "Child::secret"; }
    protected function prot() { return "Child::prot"; }
    public function pub($a = 2, ...$more) { return "Child::pub($a)"; }
}
class Magic {
    public function __call($n, $a) { return "__call $n(" . implode(",", $a) . ")"; }
    private function hidden() { return "hidden"; }
    public function inside() { return $this->hidden(); }
}
class Other {
    public $dep;
    public function pub() { return "Other::pub"; }
    public function onDep() { return $this->dep->pub(7); }
}
trait Helps {
    public function tm() { return static::class . "::tm " . $this->helper(); }
    private function helper() { return "helped " . self::class; }
}
class UsesA { use Helps; }
class UsesB { use Helps; private function helper() { return "own helper"; } }
interface Goes { function go(); }
class GoA implements Goes { function go() { return "GoA"; } }
class GoB implements Goes { function go() { return "GoB"; } }
abstract class Shape { abstract protected function area(); public function show() { return static::class . " " . $this->area(); } }
class Sq extends Shape { protected function area() { return 4; } }
class Ci extends Shape { protected function area() { return 3; } }
enum Suit { case Hearts; case Spades; public function label() { return ucfirst(strtolower($this->name)) . "!"; } }
function make($c) { return new $c; }
function t(callable $f) {
    try { $r = $f(); echo is_object($r) ? get_class($r) : var_export($r, true), "\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
function onCv($o) { return $o->pub(); }
function onVar($c) { return make($c)->pub(5, 6); }
function onNew() { return (new Child)->pub(); }
function go(Goes $g) { return $g->go(); }

echo "-- a variable's object, class after class\n";
foreach (['Base', 'Base', 'Child', 'Other', 'Base', 'Child'] as $c) { t(fn() => onCv(new $c)); }
echo "-- a call's result and a new object\n";
foreach (['Child', 'Base', 'Base', 'Other'] as $c) { t(fn() => onVar($c)); }
t(fn() => onNew()); t(fn() => onNew());
echo "-- \$this, from the declaring class and below it\n";
foreach ([new Base, new Child, new Child, new Base] as $o) { t(fn() => $o->viaThis()); }
echo "-- a private method of the calling scope before the object's own\n";
foreach ([new Child, new Base, new Child] as $o) { t(fn() => (new Base)->callSecretOn($o)); }
foreach ([new Child, new Base] as $o) { t(fn() => (new Child)->callSecretOn($o)); }
echo "-- from outside\n";
foreach ([new Child, new Base, new Child, new Base] as $o) { t(fn() => $o->secret()); }
foreach ([new Child, new Base] as $o) { t(fn() => $o->prot()); }
foreach ([new Child, new Base, new Child] as $o) { t(fn() => (new Base)->callProtOn($o)); }
echo "-- one closure, two scopes\n";
$f = function ($o) { return $o->secret(); };
$inBase = Closure::bind($f, null, Base::class);
$inChild = Closure::bind($f, null, Child::class);
foreach ([[$inBase, 'Child'], [$f, 'Child'], [$f, 'Base'], [$inBase, 'Base'], [$inChild, 'Base'], [$inChild, 'Child'], [$f, 'Child']] as [$g, $c]) {
    t(fn() => $g(new $c));
}
$g = function () { return $this->secret() . "/" . $this->prot(); };
foreach ([new Base, new Child, new Base] as $o) { t(fn() => $g->call($o)); t(fn() => Closure::bind($g, $o, Base::class)()); }
t(fn() => Closure::bind($g, new Child, null)());
echo "-- static, __invoke, by reference, a generator\n";
foreach ([new Base, new Child, new Base] as $o) { t(fn() => $o->stat()); t(fn() => $o->__invoke(3)); }
$n = 1;
foreach ([new Base, new Child] as $o) { $o->inc($n)->inc($n, 10); }
echo $n, "\n";
foreach ([new Base, new Child] as $o) { foreach ($o->gen() as $v) { echo $v, " "; } }
echo "\n";
$h = fn($x) => $x * 2;
t(fn() => $h->__invoke(4)); t(fn() => $h->__invoke(5)); t(fn() => $h->call(new Base, 6));
echo "-- __call\n";
$m = new Magic;
for ($i = 0; $i < 2; $i++) { t(fn() => $m->nope(1, $i)); t(fn() => $m->hidden()); t(fn() => $m->inside()); }
echo "-- builtin methods\n";
$ao = new ArrayObject([1, 2, 3]);
for ($i = 0; $i < 2; $i++) { t(fn() => $ao->count()); t(fn() => (new Exception("x$i"))->getMessage()); t(fn() => $ao->getIterator()); }
t(fn() => (new DateTime('2020-02-03 04:05:06', new DateTimeZone('UTC')))->format('Y-m-d H:i'));
foreach ([$ao, new Base, new ArrayIterator([1])] as $o) { t(fn() => $o->count()); }
echo "-- traits, interfaces, abstract methods, enums, a property's object\n";
foreach ([new UsesA, new UsesB, new UsesA, new UsesB] as $o) { t(fn() => $o->tm()); }
foreach ([new GoA, new GoB, new GoA] as $o) { t(fn() => go($o)); }
foreach ([new Sq, new Ci, new Sq] as $o) { t(fn() => $o->show()); }
foreach ([Suit::Hearts, Suit::Spades] as $s) { t(fn() => $s->label()); }
$ot = new Other; $ot->dep = new Base;
t(fn() => $ot->onDep()); $ot->dep = new Child; t(fn() => $ot->onDep()); $ot->dep = null; t(fn() => $ot->onDep());
echo "-- no object, no method\n";
foreach ([null, 3, "Base", [1], new Base] as $v) { t(fn() => $v->pub()); }
t(fn() => $undefined->pub());
foreach ([new Base, new Other, new Child] as $o) { t(fn() => $o->missing()); }
t(fn() => (new Base)->PUB(9, 8, 7)); t(fn() => (new Child)->Pub());
echo "done\n";
