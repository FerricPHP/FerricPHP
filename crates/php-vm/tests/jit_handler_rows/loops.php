<?php
class Typed { public int $n = 0; public string $s = ""; public array $a = []; public ?Typed $next = null; public float $f = 0.5; }
class Magic { private $d = []; public function __get($k) { return $this->d[$k] ?? 7; } public function __set($k, $v) { $this->d[$k] = $v; } public function __isset($k) { return isset($this->d[$k]); } }
class Acc {
    public $log = ""; public $count = 0; public array $items = [];
    function run($n) {
        for ($i = 0; $i < $n; $i++) {
            $this->log .= "x";
            $this->count++;
            $this->items[] = $i;
        }
        return [strlen($this->log), $this->count, count($this->items)];
    }
    function rd($n) {
        $s = 0;
        for ($i = 0; $i < $n; $i++) { $v = $this->count; $l = $this->log; $s += $v + strlen($l); }
        return $s;
    }
}
function dynprops() {
    $o = new stdClass; $o->v = 1; $o->w = "s";
    $s = 0;
    for ($i = 0; $i < 3000; $i++) { $s += $o->v; $o->v = $i; $o->w = "n$i"; $t = $o->w; }
    return [$s, $o->v, $o->w, $t];
}
function dynmissing() {
    $o = new stdClass; $o->v = 1;
    $s = 0;
    for ($i = 0; $i < 3000; $i++) { $s += $o->v ?? 3; if ($i == 2000) { unset($o->v); } $s += $o->v ?? 5; }
    return $s;
}
function typedprops() {
    $o = new Typed;
    for ($i = 0; $i < 3000; $i++) { $o->n = $i; $o->s = "k$i"; $o->f = $o->n + 0.5; $o->n += 2; $o->n++; }
    $r = [$o->n, $o->s, $o->f];
    try { for ($i = 0; $i < 3000; $i++) { $o->n = $i == 2900 ? "abc" : $i; } } catch (TypeError $e) { $r[] = $e->getMessage(); $r[] = $o->n; }
    return $r;
}
function typedarr() {
    $o = new Typed; $o->next = new Typed;
    for ($i = 0; $i < 3000; $i++) { $o->a[] = $i; $o->next->n = $i; $x = $o->next->n; $c = count($o->a); }
    return [count($o->a), $o->next->n, $x, $c, isset($o->next), isset($o->a), empty($o->s)];
}
function issets() {
    $o = new stdClass; $o->a = 0; $o->b = null; $o->c = "x"; $r = [0, 0, 0, 0];
    for ($i = 0; $i < 3000; $i++) {
        if (isset($o->a)) $r[0]++;
        if (isset($o->b)) $r[1]++;
        if (empty($o->a)) $r[2]++;
        if (isset($o->zz)) $r[3]++;
    }
    return $r;
}
function magic() {
    $o = new Magic; $s = 0;
    for ($i = 0; $i < 3000; $i++) { $o->q = $i; $s += $o->q; $s += $o->nothing; if (isset($o->q)) $s++; }
    return $s;
}
function arrays() {
    $rows = [];
    for ($i = 0; $i < 3000; $i++) {
        $rows[] = ["id" => $i, "name" => "n$i", "tags" => [$i, $i + 1, "t"], "ok" => $i % 2 == 0, "f" => $i * 1.5];
    }
    $s = 0;
    foreach ($rows as $r) { $s += $r["id"] + count($r["tags"]); }
    return [count($rows), $rows[2999], $s];
}
function arrays_vars() {
    $a = 1; $b = "two"; $c = null; $d = 2.5; $out = [];
    for ($i = 0; $i < 3000; $i++) {
        if ($i == 2000) { $a = [1]; $c = new stdClass; }
        $out[$i % 5] = [$a, $b, $c, $d, $i, "k" => $i, 7 => $b];
    }
    return $out;
}
function casts() {
    $s = 0; $str = ""; $v = "12abc"; $f = 3.7; $arr = [];
    for ($i = 0; $i < 3000; $i++) {
        $s += (int)$f + (int)"5" + (int)($i / 3) + (int)true;
        $b = (bool)$i;
        $x = (string)$i . (string)$f;
        $q = (float)$i;
        $arr = (array)$i;
        if ($i == 2500) { $f = "9.9"; }
        if ($i == 2700) { $f = null; }
    }
    return [$s, $b, $x, $q, $arr];
}
$a = new Acc;
var_dump((new Acc)->run(3000), $a->run(10), $a->rd(3000));
var_dump(dynprops(), dynmissing(), typedprops(), typedarr(), issets(), magic());
var_dump(arrays());
echo json_encode(arrays_vars()), "\n";
var_dump(casts());
