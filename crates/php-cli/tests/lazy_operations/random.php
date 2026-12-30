<?php // random.php FROM TO: random operations on the properties of lazy objects, a program a seed
set_error_handler(function ($n, $m) { echo "[$m]"; return true; });
class P {
    private $p = 'P'; private ?int $t = 5; public $u; protected $prot = 'x';
}
#[AllowDynamicProperties] class C0 extends P {
    public $p = 'C'; public $t = 'ct'; protected int $q; public int $ty; public readonly int $ro; public static $s = 1; protected static $z = 2;
    public $h { get { echo '(get h)'; return $this->u; } set { echo '(set h)'; $this->u = $value; } }
    public $b = 7 { get { echo '(get b)'; return $this->b; } set { echo '(set b)'; $this->b = $value; } }
}
#[AllowDynamicProperties] class C1 extends C0 { function __get($n) { echo "(__get $n)"; return 'magic'; } function __isset($n) { echo "(__isset $n)"; return $n !== 'u'; } }
#[AllowDynamicProperties] class C2 extends C0 { function __set($n, $v) { echo "(__set $n)"; $this->$n = $v; } function __unset($n) { echo "(__unset $n)"; unset($this->$n); } }
#[AllowDynamicProperties] class C3 extends C0 { function __get($n) { echo "(__get $n)"; return $this->$n; } function __set($n, $v) { echo "(__set $n)"; $this->$n = $v; } function __isset($n) { echo "(__isset $n)"; return isset($this->$n); } function __unset($n) { echo "(__unset $n)"; unset($this->$n); } }
#[AllowDynamicProperties] class C4 extends C0 { function __isset($n) { echo "(__isset $n)"; return true; } }
class C5 extends C0 { function __set($n, $v) { echo "(__set $n)"; } }
function pick(...$a) { return $a[mt_rand(0, count($a) - 1)]; }
function show($v) { return is_object($v) ? $v::class : (is_array($v) ? json_encode($v) : var_export($v, true)); }
$ops = ['read' => 'return $o->N;', 'coalesce' => 'return $o->N ?? "none";', 'isset' => 'return isset($o->N);', 'empty' => 'return empty($o->N);', 'write' => 'return $o->N = $v;', 'unset' => 'unset($o->N); return "done";',
    'inc' => 'return $o->N++;', 'add' => 'return $o->N .= 1;', 'or' => 'return $o->N ??= $v;', 'ref' => '$r = &$o->N; $r = $v; return $o->N;', 'bind' => '$x = $v; $o->N = &$x; $x = 8; return $o->N;', 'append' => '$o->N[] = $v; return $o->N;', 'exists' => 'return property_exists($o, "N");',
    'nested' => 'return isset($o->N[0]);'];
function op($op, $n, $scope) { global $ops; static $made = [];
    return $made["$op $n $scope"] ??= Closure::bind(eval('return static function ($o, $v) { ' . str_replace('N', $n, $ops[$op]) . ' };'), null, $scope ?: null); }
function make($c) {
    $r = new ReflectionClass($c); $fails = mt_rand(0, 5) == 0; $sets = array_filter(['u' => 'iu', 'ty' => 3, 'p' => 'ip', 'dyn' => 'id'], fn() => mt_rand(0, 1)); $unset = pick('', '', '', 'p', 'u');
    $fill = function ($o) use (&$fails, $sets, $unset) { if ($fails) { $fails = false; throw new Exception('not yet'); } foreach ($sets as $n => $v) (function () use ($n, $v) { if ($n !== 'dyn' || !$this instanceof C5) $this->$n = $v; })->call($o); if ($unset) unset($o->$unset); };
    $o = mt_rand(0, 1) ? $r->newLazyGhost(function ($o) use ($fill) { echo '(init)'; $fill($o); }) : $r->newLazyProxy(function () use ($c, $fill) { echo '(proxy)'; $i = new $c; $fill($i); return $i; });
    if (mt_rand(0, 3) == 0) { try { $r->initializeLazyObject($o); } catch (Exception) { echo '(failed)'; } }
    foreach (['p', 'u', 't', 'ty'] as $n) if ($r->isUninitializedLazyObject($o)) { $x = mt_rand(0, 5); $p = new ReflectionProperty($n === 't' ? pick('P', 'C0') : 'C0', $n); if ($x == 0) $p->setRawValueWithoutLazyInitialization($o, 7); if ($x == 1) $p->skipLazyInitialization($o); if ($x < 2) echo "$n is set, "; }
    return $o;
}
for ($s = (int)$argv[1]; $s < (int)$argv[2]; $s++) {
    mt_srand($s); $c = pick('C0', 'C1', 'C2', 'C3', 'C4', 'C5'); echo "== $s $c: "; $o = make($c); echo "\n";
    $get = $c === 'C1' || $c === 'C3'; // C hands out its own null for writing there
    for ($i = 0; $i < 9; $i++) {
        $n = pick('p', 'p', 't', 'q', 'u', 'u', 'ty', 'ro', 'h', 'b', 's', 'z', 'dyn', 'dyn', 'prot'); $x = pick(...array_keys($ops)); $scope = pick('', '', 'P', 'C0'); $v = pick(1, 'v', 2, null);
        if ($get && in_array($x, ['ref', 'append', 'bind'])) $x = 'write';
        if ($x === 'append' && in_array($n, ['q', 'ty'])) $x = 'read'; // another text with us
        if (in_array($n, ['s', 'z']) && in_array($x, ['inc', 'add'])) $x = 'isset'; // one notice more with us
        echo "$x $scope::$n ", show($v), ': ';
        try {
            if (mt_rand(0, 4)) echo show(op($x, $n, $scope)($o, $v));
            else { $p = property_exists(C0::class, $n) || $n === 'prot' ? new ReflectionProperty($n === 'prot' ? 'P' : 'C0', $n) : null; if ($p && !$p->isStatic()) { $m = pick('getValue', 'setValue', 'isInitialized', 'getRawValue', 'setRawValue', 'isLazy', 'isReadable', 'isWritable'); if ($n === 'b') $m = str_replace('Raw', '', $m); echo "$m "; $a = str_starts_with($m, 'set') ? [$o, $v] : (str_starts_with($m, 'is') && str_ends_with($m, 'able') ? [$scope ?: null, $o] : [$o]); echo show($p->$m(...$a)); } }
        } catch (Error | Exception $e) { for (; $e; $e = $e->getPrevious()) echo $e::class, ': ', $e->getMessage(), '; '; }
        echo (new ReflectionClass($o))->isUninitializedLazyObject($o) ? " lazy\n" : "\n";
        if (mt_rand(0, 19) == 0) { try { $o = clone $o; echo "clone\n"; } catch (Exception $e) { echo $e->getMessage(), "\n"; } }
    }
    foreach (get_mangled_object_vars($o) as $k => $v) echo str_replace("\0", '|', $k), '=', show($v), ' ';
    echo "\n";
}
