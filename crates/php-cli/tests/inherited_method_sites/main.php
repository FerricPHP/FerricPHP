<?php
// Every property site of Base's methods sees objects of many subclasses in turn.
set_error_handler(function ($no, $msg) { echo "  [$msg]\n"; return true; });
class Base
{
    public $plain = 'p';
    protected $prot = 'q';
    private $priv = 'r';
    public int $num = 1;
    public ?array $list = null;
    protected $sub;
    function set($v) { $this->plain = $v; $this->prot = $v; $this->priv = $v; }
    function get() { return [$this->plain, $this->prot, $this->priv, $this->num]; }
    function num($v) { $this->num = $v; $this->num += 2; $this->num++; --$this->num; return $this->num; }
    function text($v) { $this->plain = 'a'; $this->plain .= $v; return $this->plain; }
    function add($v) { $this->list[] = $v; $this->list['k'] = [$v]; $this->list['k']['l'] = $v; return count($this->list); }
    function has() { return [isset($this->plain), isset($this->prot), isset($this->priv), empty($this->num), $this->priv ?? 'none', $this->plain ?? 'none']; }
    function drop() { unset($this->plain); }
    function ref() { $r = &$this->plain; $r = 'by ref'; $q = &$this->num; try { $q = 'x'; } catch (TypeError $e) { echo '  ', $e->getMessage(), "\n"; } $q = '12'; return [$this->plain, $this->num]; }
    function later() { return $this->sub; }
    function nowhere() { return $this->missing; }
    function make($v) { $this->made = $v; return $this->made; }
    function args() { by_ref($this->plain); by_value($this->prot); return $this->plain; }
    function gen() { foreach ([1, 2] as $i) { yield $this->plain; $this->plain = $i; } }
    function inc() { return include __DIR__ . '/inc.php'; }
    function lambda() { return fn() => $this->prot . $this->priv; }
    static function many(array $all) { foreach ($all as $o) { $o->plain = $o->plain . '!'; echo '  ', $o->plain, "\n"; } }
}
function by_ref(&$x) { $x = "$x&"; }
function by_value($x) { echo '  value ', var_export($x, true), "\n"; }
class Same extends Base {}
class More extends Base { public $before = 1; private $priv = 'own'; public $more = 2; function own() { return $this->priv; } }
class Again extends Base { public $plain = 'again'; public $prot = 'wider'; public int $num = 7; }
class Deeper extends Again { public $priv = 'public here'; protected $sub = 'sub'; }
class Hooked extends Base
{
    public $plain = 'h' { get { echo "  get\n"; return $this->plain; } set($v) { echo "  set\n"; $this->plain = "<$v>"; } }
    public int $num = 3 { set(int $v) { echo "  num\n"; $this->num = $v * 10; } }
}
class BelowHooked extends Hooked { public $x; }
class SetOnce extends Base { public private(set) string $title = 't'; function title($v) { $this->title = $v; return $this->title; } }
class Magic extends Base
{
    function __get($n) { echo "  __get $n\n"; return "magic $n"; }
    function __set($n, $v) { echo "  __set $n\n"; }
    function __isset($n) { echo "  __isset $n\n"; return true; }
}
class Fault extends Exception
{
    public $extra = 0;
    function note($v) { $this->extra = $v; $this->message .= $v; $this->code = 5; return [$this->message, $this->extra, $this->code]; }
}
class Fault2 extends Fault { protected $code = 9; }
class Fault3 extends Fault { public $other; protected $message = 'own'; }
class Bag extends ArrayObject { public $a = 1; function a($v) { $this->a = $v; return $this->a; } }
class Bag2 extends Bag { public $b = 2; }
trait T { public $t = 't'; function t($v) { $old = $this->t; $this->t = $v; return [$old, $this->t]; } }
class U1 { public $u = 0; use T; }
class U2 { public $a, $b; use T; }
class U3 extends U2 { public $t = 't3'; }

function all() { return [new Same, new More, new Again, new Deeper, new Hooked, new BelowHooked, new SetOnce, new Magic, new Base]; }
function show($what, $f, ?array $all = null)
{
    foreach ([1, 2] as $round) {
        foreach ($all ?? all() as $o) {
            echo $what, ' ', $o::class, "\n";
            try { $r = $f($o); echo '  ', $r instanceof Closure ? 'closure' : json_encode($r), "\n"; }
            catch (Error $e) { echo '  ', $e::class, ': ', $e->getMessage(), "\n"; }
        }
    }
}
show('get', fn($o) => $o->get());
show('set', function ($o) { $o->set('v'); return $o->get(); });
show('num', fn($o) => [$o->num(4), $o->num]);
show('bad num', fn($o) => $o->num('abc'));
show('coerced', fn($o) => $o->num('41'));
show('text', fn($o) => $o->text('b'));
show('add', fn($o) => [$o->add(5), $o->add(6), $o->list]);
show('has', fn($o) => $o->has());
show('drop', function ($o) { $o->drop(); $a = $o->has(); $b = $o->get(); $o->set('again'); return [$a, $b, $o->get()]; });
show('ref', fn($o) => $o->ref());
show('later', fn($o) => $o->later());
show('nowhere', fn($o) => $o->nowhere());
show('make', fn($o) => [$o->make(1), $o->make(2)]);
show('args', fn($o) => $o->args());
show('gen', fn($o) => iterator_to_array($o->gen(), false));
show('inc', fn($o) => $o->inc());
show('lambda', fn($o) => $o->lambda()());
show('title', fn($o) => $o instanceof SetOnce ? $o->title('new') : null);
echo json_encode((new More)->own()), "\n";
Base::many(all());
show('fault', fn($o) => $o->note('n'), [new Fault('m'), new Fault2('m'), new Fault3, new Fault3('m')]);
show('bag', fn($o) => $o->a(3), [new Bag([1]), new Bag2, new Bag]);
show('trait', fn($o) => $o->t(3), [new U1, new U2, new U3, new U2]);

// A closure may be bound to an object that is no object of its scope.
class Other { public $first = 'f', $second = 's', $plain = 'other', $prot = 'open'; }
class Other2 extends Other { public $third = 3; }
$f = function () { return [$this->plain, $this->prot]; };
$g = function () { $this->plain = $this->plain . '+'; return $this->plain; };
foreach ([1, 2, 3] as $round) {
    foreach ([new Same, new Other, new More, new Other2, new Again] as $o) {
        echo json_encode([Closure::bind($f, $o, Base::class)(), Closure::bind($g, $o, Base::class)(), $g->call($o)]), "\n";
    }
}
$h = (new Same)->get(...);
foreach ([new More, new Again, new Same, new Other] as $o) {
    $b = @$h->bindTo($o); echo $b ? json_encode($b()) : 'not bound', "\n";
}
// Lazy objects, and clones.
foreach ([1, 2] as $round) {
    foreach ([Same::class, More::class, Again::class] as $c) {
        $ghost = (new ReflectionClass($c))->newLazyGhost(function ($o) { echo "  init\n"; $o->set('lazy'); });
        echo json_encode($ghost->get()), "\n";
        $proxy = (new ReflectionClass($c))->newLazyProxy(function () use ($c) { echo "  make\n"; $o = new $c; $o->set('real'); return $o; });
        $proxy->set('written'); echo json_encode([$proxy->get(), (clone $proxy)->get()]), "\n";
    }
}
// Values that go away with a write, in order.
class Dies { function __construct(public $n) {} function __destruct() { echo "  gone {$this->n}\n"; } }
foreach ([new Same, new More, new Again, new Same] as $i => $o) { $o->set(new Dies($i)); echo "  held\n"; $o->set(1); }
