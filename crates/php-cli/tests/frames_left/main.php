<?php
// What a returning frame releases, and in which order: compiled variables,
// extra arguments, extra named arguments, then $this or the closure.
class D {
    public $o;
    public function __construct(public string $n, $o = null) { $this->o = $o; }
    public function __destruct() { echo "~{$this->n} "; }
    public function same() { return $this; }
    public function hold($x) { $y = [$x]; return count($y); }
    public function two($a) { return func_num_args(); }
}
class T {
    public function __construct(public string $n) {}
    public function __destruct() { echo "!{$this->n} "; throw new Exception("from {$this->n}"); }
}
function none() {}
function vars() { $a = new D('a'); $b = new D('b'); $c = [new D('c1'), new D('c2')]; $s = str_repeat('x', 20); $i = 5; $r = &$i; }
function extra($p) { $l = new D('local'); return func_num_args(); }
function named(...$rest) { $l = new D('nl'); return array_keys($rest); }
function shared($a, $b) { $c = $a; $d = $b; $e = &$c; return $a; }
function gives(array $a) { return $a; }

none(1, 2, 3); none([1], new D('unused1'), "s" . mt_getrandmax()); echo "|\n";
vars(); echo "|\n";
echo extra(1), "|\n";
echo extra(new D('p'), new D('e1'), new D('e2')), "|\n";
$k = new D('kept'); $arr = [1, [2, 3], $k];
echo extra($k, $k, $arr, [$k]), "|\n";
echo implode(',', named(new D('v0'), x: new D('x'), y: new D('y'))), "|\n";
for ($i = 0; $i < 3; $i++) { $z = shared($arr, $k); $z = shared($z, $arr); }
echo count($z), "|\n";
echo (new D('temp'))->hold(new D('arg')), "|\n";
echo (new D('temp2'))->two(1, 2, new D('more')), "|\n";
(new D('temp3'))->same()->same(); echo "|\n";
// $this held elsewhere too, once not a possible root yet and once one already.
$r = new D('root'); echo $r->two(1), $r->two(1, 2), ' '; $s = $r; unset($s); echo $r->two(1), $r->two(1, $r), ' '; $r = null; echo "|\n";
$r = new D('ring'); $r->o = $r; $r->two(1); $s = $r->same(); unset($s); $r->two(1, 'x'); $r = null; echo gc_collect_cycles(), "|\n";
$f = (function () { $q = new D('q'); return static function (...$x) use ($q) { return count($x) . $q->n; }; })();
echo $f(1, 2), "|\n"; echo $f(), "|\n"; $f = null; echo "|\n";
(function () { $in = new D('in closure'); })(); echo "|\n";
echo (function () { return $this->n; })->call(new D('bound')), "|\n";

// A throw from what is released is the caller's, at the call.
function thrower() { $t = new T('var'); return 1; }
function thrower2($a) { return 2; }
foreach ([fn() => thrower(), fn() => thrower2(1, new T('extra')), fn() => (new T('this'))->n, function () { $a = new T('first'); $b = new T('second'); }] as $g) {
    try { echo $g(), "\n"; } catch (Exception $e) {
        echo $e->getMessage(), ' prev=', $e->getPrevious()?->getMessage() ?? '-', ' line ', $e->getLine(), "\n";
    }
}
// An exception passing through frames releases the same.
function deep($n, ...$r) { $d = new D("d$n"); if ($n === 0) { throw new Exception('deep'); } deep($n - 1, ...$r); }
try { deep(2, new D('var1'), k: new D('var2')); } catch (Exception $e) { echo $e->getMessage(), "|\n"; unset($e); }
echo "|\n";
// Frames with a symbol table.
function table($p) { extract(['v' => new D('ex')]); $$p = new D('dyn'); return get_defined_vars() !== []; }
var_dump(table('name', new D('table extra'))); echo "|\n";
// References left behind, and cycles found later.
function cyc() { $a = []; $a['self'] = &$a; $a['d'] = new D('cycle'); $o = new D('o1'); $o->o = new D('o2', $o); return 1; }
gc_collect_cycles(); cyc(); echo gc_collect_cycles() > 0 ? 'collected' : 'none', "|\n";
// The collection a release of $this makes due runs before the next op.
class Self_ { public $me; public function __construct() { $this->me = $this; } public function id() { return 1; } }
$runs = gc_status()['runs'];
for ($i = 0; $i < 10050; $i++) { $x = new Self_; }
echo gc_status()['runs'] - $runs, "|\n";
$x = null; gc_collect_cycles();
for ($i = 0, $n = 0; $i < 30000; $i++) { $n += (new Self_)->id(); }
echo $n, ' ', gc_status()['runs'] - $runs, "|\n";
function gen($a) { $l = new D('gen local'); yield $a; }
foreach (gen(new D('ga'), new D('gx')) as $v) { echo $v->n, ' '; } unset($v); echo "|\n";
gen(new D('never run'), 5); echo "|\n";
echo "end\n";
