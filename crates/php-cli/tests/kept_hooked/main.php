<?php
$v = (int) $_GET['v'];
function said($f) {
    try { return var_export($f(), true); } catch (Error $e) { return get_class($e) . ': ' . $e->getMessage(); }
}
class Box {
    public $any = 'first' { set { echo "[set any ", $this->any ?? '-', "]"; $this->any = $value; } }
    public int $num { set(int|string $n) { $this->num = (int) $n; } }
    public array $list = [1, 2] { set => array_values($value); }
    protected $prot = 'p' { set => "p$value"; }
    private $priv = 'q' { set => "q$value"; }
    public private(set) string $seen = 's' { set => "s$value"; }
    public $virtual { set { $this->any = $value; } }
    public $both = 1 { get => "got {$this->both}"; set => $value; }
    public $plain = 'plain';
    function own() { return $this->prot . $this->priv . $this->seen; }
    function change($x) { $this->prot = $x; $this->priv = $x; $this->seen = $x; return $this->own(); }
}
class Got extends Box {
    public $any { get => 'child ' . parent::$any::get(); }
    public $plain { get => 'hooked ' . $this->plain; }
}
class Again extends Box { public $any = 'again' { set => "again $value"; } }
class Magic { private $any = 'mine' { set => $value; } function __get($n) { return "__get $n"; } function __isset($n) { return true; } function own() { return $this->any; } }
if ($v === 1) { class Late { public $any = 'late' { set => $value; } } }
elseif ($v === 2) { class Late { public $any { get => 'computed'; set => $value; } } }
elseif ($v === 3) { class Late { public $any = 'no hooks'; } }
else { class Late { function __get($n) { return "late $n"; } } }

function any($o) { return $o->any; }
function plain($o) { return $o->plain; }
function has($o) { return [isset($o->any), empty($o->any), $o->any ?? 'none', isset($o->list[1]), $o->list[1] ?? 'none']; }
function each_read($o, $n) { $s = ''; for ($i = 0; $i < $n; $i++) { $s .= $o->any; } return strlen($s); }
foreach (['Box', 'Got', 'Again', 'Magic', 'Late', 'Box'] as $c) {
    $o = new $c;
    echo "$c: ", said(fn () => any($o)), ' ', said(fn () => has($o)), ' ', said(fn () => each_read($o, 3000)), "\n";
    if ($c !== 'Magic') {
        echo ' set: ', said(fn () => $o->any = 'x'), ' ', said(fn () => any($o)), ' ', said(fn () => $o->any .= 'y'), ' ', said(fn () => any($o)), "\n";
    } else {
        echo ' ', $o->own(), "\n";
    }
    if (!$o instanceof Box) { continue; }
    echo ' plain: ', said(fn () => plain($o)), "\n";
    echo ' own: ', $o->own(), ' ', $o->change('Z'), ' ', $o->seen, ' ', said(fn () => $o->prot), ' ', said(fn () => $o->priv), ' ', said(fn () => $o->seen = 1), "\n";
    echo ' num: ', said(fn () => $o->num), ' ', said(fn () => $o->num ?? 'unset'), ' ', said(fn () => isset($o->num)), ' ', said(fn () => $o->num = '12'), ' ', said(fn () => $o->num), ' ', said(fn () => $o->num++), ' ', said(fn () => $o->num), ' ', said(fn () => $o->num = 'x' . 1), ' ', said(fn () => $o->num), ' ', said(fn () => $o->num = []), "\n";
    echo ' list: ', said(fn () => $o->list[] = 3), ' ', said(function () use ($o) { $r = &$o->list; return $r; }), ' ', said(function () use ($o) { unset($o->list); }), ' ', said(function () use ($o) { $o->list = ['a' => 5]; return $o->list; }), ' ', said(function () use ($o) { foreach ($o->list as $k => $x) { return "$k$x"; } }), "\n";
    echo ' virtual: ', said(fn () => $o->virtual = 'v'), ' ', said(fn () => any($o)), ' ', said(fn () => $o->both), ' ', said(fn () => $o->both = 2), ' ', said(fn () => $o->both), "\n";
    $d = clone $o;
    $o->any = 'other';
    echo ' clone: ', said(fn () => any($d)), ' ', said(fn () => any($o)), "\n";
    if ($c === 'Got') { continue; }
    $r = new ReflectionClass($c);
    $l = $r->newLazyGhost(function ($o) { echo '[init]'; });
    echo ' lazy: ', said(fn () => any($l)), ' ', said(fn () => any($l)), ' ', said(fn () => $l->list), "\n";
    $l = $r->newLazyProxy(function ($o) use ($c) { echo '[proxy]'; return new $c; });
    echo ' proxy: ', said(fn () => any($l)), ' ', said(fn () => any($l)), ' ', said(fn () => $l->any = 'of the proxy'), ' ', said(fn () => any($l)), "\n";
}
