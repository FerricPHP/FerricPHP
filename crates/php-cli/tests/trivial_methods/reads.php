<?php
// Methods that only return a property or a literal: what a call of one does
// must be what its frame would have done.
function show(string $what, callable $f): void
{
    try {
        $r = $f();
        echo $what, ': ', is_object($r) ? get_class($r) : json_encode($r), "\n";
    } catch (Throwable $e) {
        echo $what, ': ', get_class($e), ': ', $e->getMessage(), ' at ', $e->getLine(), "\n";
        foreach ($e->getTrace() as $f) {
            echo '    ', $f['class'] ?? '', $f['type'] ?? '', $f['function'], ' ', $f['line'] ?? '-', "\n";
        }
    }
}

class Box
{
    public $any = 'any';
    protected string $s = 'text';
    private array $list = [1, 2];
    public ?Box $next = null;
    public int|string $u = 5;
    public int $unset;
    public readonly int $ro;
    public $hinted = '12';
    private $own = 'Box';

    public function getAny() { return $this->any; }
    public function getS(): string { return $this->s; }
    public function getList(): array { return $this->list; }
    public function getNext(): ?Box { return $this->next; }
    public function getU(): int|string { return $this->u; }
    public function getUInt(): int { return $this->u; }
    public function getUnset(): int { return $this->unset; }
    public function getRo(): int { return $this->ro; }
    public function setRo(): void { $this->ro = 7; }
    public function getHinted(): int { return $this->hinted; }
    public function getHintedSelf(): self { return $this->hinted; }
    public function getOwn() { return $this->own; }
    public function getNone() { return $this->none; }
    public function name(): string { return 'box'; }
    public function flag() { return true; }
    public function none() { return []; }
    public function nothing(): void {}
    public function viaThis() { return [$this->getAny(), $this->getS(), $this->getOwn(), $this->name()]; }
    public function takes($x = 1) { return $this->any; }
    public function __toString(): string { return $this->s; }
}

class Child extends Box
{
    private $own = 'Child';
    public $any = 'child';
    public function name(): string { return 'child'; }
    public function childOwn() { return $this->own; }
}

class Magic
{
    private $hidden = 'h';
    public $plain = 'p';
    public function __get($n) { echo "[get $n]"; return "magic $n"; }
    public function getPlain() { return $this->plain; }
    public function getMissing() { return $this->missing; }
    public function drop() { unset($this->plain); }
}

class Hooked
{
    public string $h { get { echo '[hook]'; return 'from hook'; } }
    public string $b = 'b' { get => strtoupper($this->b); }
    public function getH() { return $this->h; }
    public function getB(): string { return $this->b; }
}

trait T
{
    private $t = 'trait';
    public function getT() { return $this->t; }
    public function getSelfName() { return self::class; }
}
class UseT { use T; }
class UseT2 { use T; public function getT() { return 'own'; } }

enum Suit: string
{
    case A = 'a';
    public function v() { return $this->value; }
    public function n(): string { return $this->name; }
    public function lit() { return 1; }
}

// One site, several rounds: the first call fills it.
$b = new Box;
$c = new Child;
$b->next = $c;
for ($i = 0; $i < 3; $i++) {
    echo "round $i\n";
    show('any', fn() => $b->getAny());
    show('string', fn() => $b->getS());
    show('list', fn() => $b->getList());
    show('next', fn() => $b->getNext());
    show('chain', fn() => $b->getNext()->getAny());
    show('chain of temporaries', fn() => (new Child)->getOwn());
    show('union', fn() => $b->getU());
    show('union as int', fn() => $b->getUInt());
    show('uninitialised', fn() => $b->getUnset());
    show('readonly', fn() => $b->getRo());
    show('coerced', fn() => $b->getHinted());
    show('wrong class', fn() => $b->getHintedSelf());
    show('undeclared', fn() => $b->getNone());
    show('literal', fn() => $b->name());
    show('bool', fn() => $b->flag());
    show('empty array', fn() => $b->none());
    show('void', fn() => $b->nothing());
    show('this', fn() => $b->viaThis());
    show('child this', fn() => $c->viaThis());
    show('child own', fn() => [$c->getOwn(), $c->childOwn()]);
    show('extra arguments', fn() => $b->getAny(1, 2));
    show('unpacked none', fn() => $b->getAny(...[]));
    show('named', fn() => $b->getAny(x: 1));
    show('default parameter', fn() => $b->takes());
    show('first class', fn() => $b->getS(...)());
    show('to string', fn() => "$b" . $b->__toString());
    if ($i == 1) {
        $b->setRo();
        $b->u = 'five';
        $b->hinted = '13';
        $b->unset = 3;
    }
}

echo "== several classes at one site\n";
foreach ([new Box, new Child, new UseT, new UseT2, new Child, new Box] as $o) {
    foreach (['getOwn', 'getT'] as $m) {
        if (method_exists($o, $m)) {
            echo get_class($o), ' ', $m == 'getT' ? $o->getT() : $o->getOwn(), "\n";
        }
    }
}
echo (new UseT)->getSelfName(), "\n";
foreach ([1, 2] as $_) {
    echo Suit::A->v(), Suit::A->n(), Suit::A->lit(), "\n";
}

echo "== magic, unset and hooks\n";
$m = new Magic;
foreach ([1, 2, 3] as $n) {
    echo $m->getPlain(), ' ', $m->getMissing(), "\n";
    if ($n == 2) $m->drop();
}
$h = new Hooked;
foreach ([1, 2] as $_) echo $h->getH(), ' ', $h->getB(), "\n";

echo "== references\n";
$r = new Box;
$ref = &$r->any;
for ($i = 0; $i < 3; $i++) {
    $ref = "ref $i";
    $got = $r->getAny();
    $got .= '!';
    echo $r->any, ' ', $got, "\n";
}
unset($ref);
echo $r->getAny(), "\n";
$l = $r->getList();
$l[] = 3;
echo json_encode([$l, $r->getList()]), "\n";

echo "== a changed value at the same site\n";
$v = new Box;
foreach ([1, 1.5, null, true, 'str', [1], new Child, fopen('php://memory', 'r')] as $value) {
    $v->any = $value;
    $x = $v->getAny();
    echo gettype($x), ' ', $x === $value ? 'same' : 'other', "\n";
    $v->getAny();
}

echo "== destructors\n";
class D
{
    public $held;
    public function __construct(public string $n) {}
    public function getHeld() { return $this->held; }
    public function getN(): string { return $this->n; }
    public function lit() { return 'lit'; }
    public function __destruct()
    {
        echo "[~{$this->n} ";
        foreach (debug_backtrace() as $f) echo $f['function'], ':', $f['line'] ?? '-', ' ';
        echo "]";
    }
}
function make($n) { $d = new D($n); $d->held = new D("$n held"); return $d; }
for ($i = 0; $i < 2; $i++) {
    echo make('a')->getN(), "\n";
    echo make('b')->getHeld()->getN(), "\n";
    echo make('c')->lit(), "\n";
    make('d')->getHeld();
    echo "\n";
    make('e')->lit();
    echo "\n";
    $d = make('f');
    $d->getHeld();
    $d = $d->getHeld();
    echo "\n", $d->getN(), "\n";
    $d = null;
    echo "\n";
}

echo "== possible roots\n";
gc_collect_cycles();
$roots = [];
for ($i = 0; $i < 3; $i++) {
    $o = new Box;
    $before = gc_status()['roots'];
    $o->getAny();
    $one = gc_status()['roots'] - $before;
    $o->getAny();
    $o->name();
    $two = gc_status()['roots'] - $before;
    $roots[] = "$one $two";
}
echo implode(', ', $roots), "\n";

echo "== lazy objects\n";
$rc = new ReflectionClass(Box::class);
$ghost = $rc->newLazyGhost(function (Box $o) { echo '[init]'; $o->any = 'made'; });
echo $ghost->name(), ' ';
echo $ghost->getAny(), ' ', $ghost->getAny(), "\n";
$proxy = $rc->newLazyProxy(function () { echo '[real]'; $r = new Box; $r->any = 'real'; return $r; });
for ($i = 0; $i < 3; $i++) echo $proxy->getAny(), ' ';
echo "\n";

echo "== attributes, statics, by reference\n";
class Marked
{
    public $p = 'p';
    #[Deprecated('use q')] public function old() { return $this->p; }
    #[NoDiscard] public function keep() { return $this->p; }
    #[NoDiscard] public function keepLit() { return 1; }
    public static function st() { return 'static'; }
    public function &byRef() { return $this->p; }
    public function gen() { return $this->p; yield 1; }
}
set_error_handler(function ($no, $msg, $file, $line) { echo "[$msg at $line]"; return true; });
$k = new Marked;
for ($i = 0; $i < 2; $i++) {
    echo $k->old(), ' ';
    $k->keep();
    $k->keepLit();
    echo $k->st(), ' ';
    $q = &$k->byRef();
    $q .= $i;
    echo $k->p, ' ', get_class($k->gen()), ' ', $k->gen()->valid() ? 'y' : 'n', "\n";
}

echo "== handed over as arguments and nested\n";
function two($a, $b) { return "$a-$b"; }
class N
{
    public $a = 'A';
    public ?N $n = null;
    public function a() { return $this->a; }
    public function n() { return $this->n; }
    public function both() { return two($this->a(), two($this->n()->a(), $this->n()?->n()?->a())); }
}
$n = new N;
$n->n = new N;
$n->n->a = 'B';
$n->n->n = $n;
for ($i = 0; $i < 3; $i++) echo $n->both(), ' ', $n->n()->n()->n()->a(), "\n";
try { $n->n->n = null; echo $n->n()->n()->a(); } catch (Error $e) { echo $e->getMessage(), ' at ', $e->getLine(), "\n"; }

echo "== the result as a statement's condition\n";
$z = new Box;
$z->any = 0;
for ($i = 0; $i < 3; $i++) {
    if ($z->getAny()) echo 'yes '; else echo 'no ';
    echo $z->flag() ? 'T' : 'F', $z->nothing() ?? 'null', "\n";
    $z->any++;
}
