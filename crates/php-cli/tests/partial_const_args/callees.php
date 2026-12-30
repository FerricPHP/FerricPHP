<?php
// Which partial applications have their literal arguments compiled in: those opcache's optimizer knows the callee of.
function used($what, Closure $c) { echo $what, ': ', json_encode((new ReflectionFunction($c))->getClosureUsedVariables()), "\n"; }
function f($a, $b = 2, ...$c) { return [$a, $b, $c]; }
interface I { function i($a, $b); }
class Bound { function m($a, $b) {} private function priv($a, $b) {} protected static function prot($a, $b) {} static function stat($a, $b) {} final function fin($a, $b) {}
    static function inside(Bound $o) {
        used('self::stat', self::stat(1, ?)); used('self::prot', self::prot(1, ?)); used('static::stat', static::stat(1, ?)); used('Bound::prot in Bound', Bound::prot(1, ?)); used('$o->m', $o->m(1, ?)); }
    function on() {
        used('$this->m', $this->m(1, ?)); used('$this->priv', $this->priv(1, ?)); used('$this->fin', $this->fin(1, ?)); used('$this->later', $this->later(1, ?)); used('$this->magic', $this->magic(1, ?));
        used('self::m', self::m(1, ?)); used('$this->{m}', $this->{'m'}(1, ?)); $n = 'm'; used('$this->$n', $this->$n(1, ?)); $t = $this; used('$t->m', $t->m(1, ?));
        (function () { used('$this->m in a closure', $this->m(1, ?)); used('self::stat in a closure', self::stat(1, ?)); used('f in a closure', f(1, ?)); used('Bound::stat in a closure', Bound::stat(1, ?)); used('Bound::prot in a closure', Bound::prot(1, ?)); })(); }
    function later($a, $b) {} function __call($n, $a) {} }
class Kid extends Bound { function kid() { used('inherited $this->m', $this->m(1, ?)); used('inherited $this->fin', $this->fin(1, ?)); used('parent::m', parent::m(1, ?)); used('self::stat inherited', self::stat(1, ?)); used('self::prot inherited', self::prot(1, ?)); used('Bound::prot from Kid', Bound::prot(1, ?)); } }
final class Last extends Kid { static function st() { used('static::stat of a final class', static::stat(1, ?)); used('Last::stat', Last::stat(1, ?)); } }
class Impl implements I { function i($a, $b) {} static function s($a, $b) {} private static function p($a, $b) {} function on() { used('own $this->i', $this->i(1, ?)); used('own self::s', self::s(1, ?)); used('own self::p', self::p(1, ?)); used('own Impl::s', Impl::s(1, ?)); } }
class KidImpl extends Impl { function on() { parent::on(); used('$this->i of an unbound parent', $this->i(1, ?)); used('Impl::s', Impl::s(1, ?)); used('self::s of an unbound parent', self::s(1, ?)); } }
trait T { function t($a, $b) {} static function ts($a, $b) {} function onT() { used('trait $this->t', $this->t(1, ?)); used('trait self::ts', self::ts(1, ?)); used('trait f', f(1, ?)); } }
class UsesT { use T; function u($a, $b) {} function on() { used('$this->u with a trait', $this->u(1, ?)); used("\$this->t, a trait's", $this->t(1, ?)); used('self::ts', self::ts(1, ?)); } }
abstract class Abs { abstract function a($x, $y); abstract static function as($x, $y); function on() { used('abstract $this->a', $this->a(1, ?)); } } class AbsKid extends Abs { function a($x, $y) {} static function as($x, $y) {} }
enum En { case A; static function s($a, $b) {} function on() { used('enum self::s', self::s(1, ?)); used('enum $this->on2', $this->on2(1, ?)); } function on2($a, $b) {} }
class Hooked { function m($a, $b) {} public $p { get { used('$this->m in a hook', $this->m(1, ?)); return 1; } } }
if (true) { function cond($a, $b) {} class CondC { static function s($a, $b) {} function m($a, $b) { return $this->m2(1, ?); } function m2($a, $b) {} } }
const K = f('k', ?);
used('f', f(1, ?)); used('later function', after(1, ?)); used('F', F(1, ?)); used('\f', \f(1, ?)); used('conditional function', cond(1, ?)); used('strrpos', strrpos('abc', ?)); used('internal static', DateTime::createFromFormat('Y', ?)); used('internal method', (new DateTime)->setDate(1, ?, ?));
used('Bound::stat', Bound::stat(1, ?)); used('later class', After::stat(1, ?)); used('Impl::s outside', Impl::s(1, ?)); used('En::s outside', En::s(1, ?)); used('CondC::s', CondC::s(1, ?)); used('UsesT::ts', UsesT::ts(1, ?)); used('Kid::stat', Kid::stat(1, ?));
$c = function ($a, $b) {}; used('$closure', $c(1, ?)); used('$closure->__invoke', $c->__invoke(1, ?)); used('$name', ('f')(1, ?)); $n = 'f'; used('$n', $n(1, ?)); used('constant expression', K); used('(function)()', (function ($a, $b) {})(1, ?)); $cl = 'Bound'; used('$cl::stat', $cl::stat(1, ?)); used('[array]', ['Bound', 'stat'](1, ?));
Bound::inside(new Bound); (new Bound)->on(); (new Kid)->kid(); Last::st(); (new Impl)->on(); (new KidImpl)->on(); (new UsesT)->onT(); (new UsesT)->on(); (new AbsKid)->on(); En::A->on(); (new Hooked)->p; used('$this->m2 of a conditional class', (new CondC)->m(1, 2));
function after($a, $b) {} class After { static function stat($a, $b) {} }
function values() { $v = 'var'; used('literals', f('a', ?, 3, ...)); used('array literal', f([1, 'x'], ?)); used('null', f(null, ?)); used('expression', f(1 + 2, ?)); used('named', f(b: 5, a: ?)); used('named, position', f(?, b: 5)); used('constant', f(PHP_INT_SIZE, ?)); used('new', f(new stdClass, ?)); used('extra', f(1, 2, 3, ?)); used('nested', f(f(1, 2), ?)); used('f in the argument', f(f(1, ?), ?)); }
values();
function tries() { try { used('in a function with try', f(1, ?)); } finally { } } tries();
function dynamics($n) { $$n = 1; used('beside $$n', f(1, ?)); } dynamics('q'); function extracts() { extract(['e' => 1]); used('beside extract()', f(1, ?)); } extracts(); function compacts() { $z = 1; compact('z'); used('beside compact()', f(1, ?)); } compacts();
function gen() { used('in a generator', f(1, ?)); yield 1; } foreach (gen() as $_) { } function globals() { global $n; used('beside global', f(1, ?)); } globals();
function bycall() { return (f(...))(1) && used('beside f(...)', f(1, ?)); } bycall(); $arrow = fn() => used('in an arrow function', f(1, ?)); $arrow();
